//! What the host's answers and events carry, as the window reads them: the
//! shapes `src/ipc/*.ts` declares for the page. luna_lib's tests serialize its
//! own types and read them back as these, so the two cannot drift apart.

use serde::{Deserialize, Serialize};

pub use crate::settings::Environments;

mod properties;
pub use properties::*;

/// One stretch of PTY output up to a reattach, in the same UTF-8 byte
/// offsets as output events, at the PTY size before the repaint nudge.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklogPart {
    pub end: u64,
    pub rows: u16,
    pub cols: u16,
}

/// Bound the extra work and wire size even for a session repeatedly
/// moved between panes while it prints very little.
pub const MAX_REATTACHES: usize = 128;

/// The project directory shown when the person decides whether to grant trust.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTrust {
    pub key: String,
    pub canonical_path: String,
    pub file_id: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CodexFolderTrust {
    pub trusted: bool,
    pub project: Option<ProjectTrust>,
}

/// Claude Code reads the mode from its own settings on each start.
pub const CLAUDE_OWN_MODE: &str = "claude";

/// A guest core's refusal that lets a Codex pane offer an explicit retry.
pub const CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE: &str = "This Docker environment cannot provide the Codex sandbox. Codex needs \
    unprivileged user namespaces, which Docker's default profile does not allow. Choose danger-full-access to run within the \
    container's limits, or run the session on This PC.";

/// What the account and project select when Luna leaves the sandbox to Codex.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CodexOwnSandbox {
    FullAccess,
    Sandboxed,
    #[default]
    Unknown,
}

/// The source and flags resolved by a chat's first successful start.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPermission {
    pub mode_from: ModeSource,
    #[serde(flatten)]
    pub flags: PermissionFlags,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ModeSource {
    Cli,
    Luna,
    Closed,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum PermissionFlags {
    Claude { permission_mode: String },
    Codex { approval: String, sandbox: String },
}

/// The window's line to the core (corelink.rs `LinkState`; `CoreStateDto` in
/// src/ipc/coreProcess.ts).
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CoreState {
    pub state: LinkState,
    #[serde(default)]
    pub core: Option<Core>,
    #[serde(default)]
    pub error: Option<String>,
    /// Counts up with every change of the line (corelink.rs `set`): a state
    /// older than one already taken is stale, however late it arrives. 0 from
    /// a host that does not count.
    #[serde(default)]
    pub revision: u64,
}

impl CoreState {
    /// The same state for whoever shows it, whatever the revisions.
    pub fn shows_as(&self, other: &CoreState) -> bool {
        (self.state, &self.core, &self.error) == (other.state, &other.core, &other.error)
    }
}

/// Where the line to the core stands.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LinkState {
    /// Being found, started, or replaced: what asks for it waits.
    #[default]
    Starting,
    Up,
    /// It stopped, and its sessions with it.
    Down,
    /// A registered environment is stopped. Its chats stay listed.
    Stopped,
    /// One of another build runs the sessions.
    Mismatch,
    /// No core that is not run as administrator.
    Elevated,
}

/// Who the core is (ipc.rs `Welcome`; `CoreDto`).
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Core {
    pub pid: u32,
    pub version: String,
    pub build: String,
    pub fingerprint: String,
    /// Epoch ms.
    pub started: u64,
    #[serde(default)]
    pub sessions: usize,
    /// Why it starts no session: it runs as administrator.
    #[serde(default)]
    pub refused: Option<String>,
    #[serde(default)]
    pub codex_sandbox_available: Option<bool>,
}

/// The theme the person chose (`ThemePref` in src/app/shell.store.ts).
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ThemePref {
    /// As the window's appearance: the system's, on every platform.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    /// The next one the theme button goes to, in the page's order.
    pub fn next(self) -> ThemePref {
        match self {
            ThemePref::System => ThemePref::Light,
            ThemePref::Light => ThemePref::Dark,
            ThemePref::Dark => ThemePref::System,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
        }
    }
}
