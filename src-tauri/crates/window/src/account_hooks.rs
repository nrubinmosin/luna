//! An account's own hooks as the core lists them for the window, and the
//! changes the window asks for. Shared by both, on This PC and in an
//! environment.
use crate::kit::text::visible;
use serde::{Deserialize, Serialize};

/// Characters of one text a listing carries. A longer one is cut, and its
/// hook is not edited here.
pub const MAX_TEXT: usize = 4096;
/// Hooks one listing carries.
pub const MAX_HOOKS: usize = 512;
/// Fields of one hook a listing names.
pub const MAX_FIELDS: usize = 32;
/// Hooks a change may have an effect on. All of them are named, so a change with
/// more is refused.
pub const MAX_EFFECTS: usize = 512;

/// Claude Code's events, in the order its reference has them (2.1.354).
pub const CLAUDE_EVENTS: [&str; 35] = [
    "SessionStart",
    "Setup",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PreSkillShellCommand",
    "PreToolUse",
    "PermissionRequest",
    "PermissionDenied",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "MessageDisplay",
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "Stop",
    "StopFailure",
    "Interrupt",
    "TeammateIdle",
    "InstructionsLoaded",
    "ConfigChange",
    "CwdChanged",
    "DirectoryAdded",
    "FileChanged",
    "WorktreeCreate",
    "WorktreeRemove",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "Elicitation",
    "ElicitationResult",
    "SessionEnd",
];

/// Codex's events (0.179.0 `config/src/hook_config.rs`).
pub const CODEX_EVENTS: [&str; 14] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreModelRequest",
    "PostModelRequest",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "PostCompact",
    "Stop",
    "Interrupt",
    "SessionEnd",
];

/// The files of an account folder a CLI reads its own hooks from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookFile {
    #[serde(rename = "settings.json")]
    Settings,
    #[serde(rename = "config.toml")]
    Config,
    #[serde(rename = "hooks.json")]
    Hooks,
}

impl HookFile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings.json",
            Self::Config => "config.toml",
            Self::Hooks => "hooks.json",
        }
    }

    pub fn events(self) -> &'static [&'static str] {
        match self {
            Self::Settings => &CLAUDE_EVENTS,
            Self::Config | Self::Hooks => &CODEX_EVENTS,
        }
    }
}

/// Where a hook stands in its file: `hooks.<event>[group].hooks[handler]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub event: String,
    pub group: usize,
    pub handler: usize,
}

/// What Codex's saved state says of a hook as it now stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Review {
    Needed,
    Off,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hook {
    pub at: Place,
    pub matcher: Option<String>,
    /// The handler's `type` as the file has it.
    pub kind: String,
    /// What it runs: the command, or what stands for one in its type.
    pub runs: String,
    /// The field `runs` is from, where the CLI here runs another than `command`.
    pub runs_key: Option<String>,
    /// The timeout as the file spells it.
    pub timeout: Option<String>,
    /// The handler's other fields, each with its value where that is short.
    pub fields: Vec<String>,
    /// A digest of what this listing leaves out or cuts of the hook, for two to be
    /// told apart by; None where it says all of it, or from an older core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others: Option<String>,
    /// A command whose event, matcher, command and timeout the form can hold.
    pub editable: bool,
    /// A handler in its place, rather than something the file has instead.
    pub removable: bool,
    /// The script the command names, where that is known not to exist.
    pub missing: Option<String>,
    pub review: Option<Review>,
    /// The Library's hook whose entry this is. An environment has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHooks {
    pub file: HookFile,
    /// None: there is no such file yet.
    pub revision: Option<String>,
    pub hooks: Vec<Hook>,
    /// Why the file's hooks cannot be listed.
    pub error: Option<String>,
    /// The CLI exits on the file as it is, so nothing of the account runs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stops_cli: bool,
    /// The file has more hooks than a listing carries.
    pub cut: bool,
    /// What makes Codex load no hook of this file at all.
    pub not_loaded: Option<String>,
    /// The file has the setting that turns the CLI's hooks off.
    pub off: bool,
    pub will_overwrite_on_sync: bool,
}

/// A command hook as the form has it. An empty matcher or timeout is none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub event: String,
    pub matcher: String,
    pub command: String,
    pub timeout: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Change {
    Add { hook: Draft },
    Edit { at: Place, hook: Draft },
    Remove { at: Place },
}

/// What a change does to a hook besides what it says, since Codex keeps a hook's
/// approval and its "off" by the hook's place in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fate {
    /// Its new place is turned off.
    Off,
    /// It was off, and its new place is not, with an approval that fits it.
    On,
    /// It was off, and now waits for a review.
    OnNeedsReview,
    /// It was approved, or may have been.
    NeedsReview,
    /// Its new place has an approval that fits it.
    Approved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    pub event: String,
    pub runs: String,
    /// The hook the change is of, rather than another.
    pub own: bool,
    pub fate: Fate,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    pub hooks: Vec<Effect>,
}

/// The answer to what a change would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Outlook {
    Effects { effects: Effects },
    Conflict { revision: Option<String> },
}

/// A command without the files its output goes to or its input comes from:
/// they are not what it runs.
fn without_targets(runs: &str) -> String {
    let mut out = String::new();
    let mut quote = None;
    let mut chars = runs.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if q == c => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None if matches!(c, '>' | '<') => {
                while chars.next_if(|c| matches!(c, '>' | '<' | '&') || c.is_whitespace()).is_some() {}
                let end = chars.next_if(|c| matches!(c, '"' | '\''));
                while chars.next_if(|c| end.map_or(!c.is_whitespace() && !matches!(c, ';' | '&' | '|'), |end| *c != end)).is_some() {}
                chars.next_if(|c| Some(*c) == end);
                out.push(' ');
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// A short name for what a hook runs.
pub fn name_of(kind: &str, runs: &str) -> String {
    let first = |text: &str| text.split_whitespace().next().unwrap_or(kind).to_owned();
    let name = if kind == "http" {
        let host = runs.split_once("://").map_or(runs, |(_, rest)| rest);
        host.split(['/', '?', '#']).next().unwrap_or(host).to_owned()
    } else {
        let script = |word: &str| {
            let leaf = word.rsplit(['/', '\\']).next().unwrap_or(word);
            let (stem, end) = leaf.rsplit_once('.')?;
            let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
            (plain(stem) && plain(end) && end.len() <= 5 && end.chars().any(char::is_alphabetic) && !leaf.ends_with(".exe"))
                .then(|| leaf.to_owned())
        };
        let runs = &without_targets(runs);
        // The last is the mark `shortened` leaves on either side of a name.
        let mut words = runs.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ';' | '&' | '|' | '>' | '<' | '…'));
        words.find_map(script).unwrap_or_else(|| {
            let word = first(runs.trim_start_matches(['"', '\'']));
            let word = word.trim_end_matches(['"', '\'']);
            word.rsplit(['/', '\\']).next().unwrap_or(word).to_owned()
        })
    };
    let name = visible(if name.is_empty() { kind } else { &name });
    match name.char_indices().nth(60) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name,
    }
}

/// `text` whole, or one of more than `max` characters by its start and its
/// end, with `name` between them where neither has it.
pub fn shortened(text: &str, name: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.into();
    }
    let ends = |room: usize| {
        let head = room / 3;
        (chars[..head].iter().collect::<String>(), chars[chars.len() - (room - head)..].iter().collect::<String>())
    };
    let (head, tail) = ends(max.saturating_sub(1));
    if head.contains(name) || tail.contains(name) {
        return format!("{head}…{tail}");
    }
    let (head, tail) = ends(max.saturating_sub(name.chars().count() + 2));
    format!("{head}…{name}…{tail}")
}

pub fn valid_outlook(value: &serde_json::Value) -> bool {
    Outlook::deserialize(value).is_ok_and(|outlook| match outlook {
        Outlook::Effects { effects } => {
            effects.hooks.len() <= MAX_EFFECTS && effects.hooks.iter().all(|e| [&e.event, &e.runs].into_iter().all(|s| short(s)))
        }
        Outlook::Conflict { revision } => revision.is_none_or(|r| r.len() <= 128),
    })
}

fn short(text: &str) -> bool {
    text.len() <= (MAX_TEXT + 1) * 4
}

/// Whether a reply off a guest wire is a listing within its bounds.
pub fn valid_listing(value: &serde_json::Value) -> bool {
    Vec::<FileHooks>::deserialize(value).is_ok_and(|files| {
        files.len() <= 2
            && files.iter().all(|f| {
                f.hooks.len() <= MAX_HOOKS
                    && f.revision.as_ref().is_none_or(|r| r.len() <= 128)
                    && [&f.error, &f.not_loaded].into_iter().flatten().all(|s| short(s))
                    && f.hooks.iter().all(|h| {
                        [&h.at.event, &h.kind, &h.runs].into_iter().all(|s| short(s))
                            && [&h.matcher, &h.timeout, &h.missing, &h.runs_key, &h.others, &h.library]
                                .into_iter()
                                .flatten()
                                .all(|s| short(s))
                            && h.fields.len() <= MAX_FIELDS
                            && h.fields.iter().all(|s| short(s))
                    })
            })
    })
}
