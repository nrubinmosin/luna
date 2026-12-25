//! The Library's hooks as the core hands them to the window, and what the
//! window asks for (docs/adr/0049). Shared by both.
use crate::account_hooks::{Effects, HookFile, Place};
use serde::{Deserialize, Serialize};

/// Bytes of a script.
pub const MAX_SCRIPT: usize = 64 * 1024;

/// What may run a script. Never anything else, so that a command is always one
/// program and one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interpreter {
    Bash,
    Sh,
    Pwsh,
    Powershell,
    Python,
    Node,
}

impl Interpreter {
    pub const ALL: [Self; 6] = [Self::Bash, Self::Sh, Self::Pwsh, Self::Powershell, Self::Python, Self::Node];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Sh => "sh",
            Self::Pwsh => "pwsh",
            Self::Powershell => "powershell",
            Self::Python => "python",
            Self::Node => "node",
        }
    }
}

/// All that the person decides of a hook, its script's text included. An empty
/// matcher is none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Form {
    pub event: String,
    #[serde(default)]
    pub matcher: String,
    /// In seconds; None: the CLI's own.
    #[serde(default)]
    pub timeout: Option<u32>,
    pub interpreter: Interpreter,
    /// The script's file name.
    pub script: String,
    pub text: String,
}

/// What a hook runs in one CLI, word for word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    /// The program and each of its arguments, where the CLI starts it without a
    /// shell; else the one line its shell gets.
    /// None: this CLI never gets the hook.
    pub words: Vec<String>,
    /// Why this CLI does not get the hook, now or ever. Once what is missing is
    /// there, it gets `words` without another yes.
    pub problem: Option<String>,
}

/// What to say above the script, besides what every hook has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Note {
    /// Its `bash` or `sh` is the one that came with Git, not WSL's.
    GitShell,
    /// It names its own folder. Luna runs a copy, with nothing beside it.
    ReadsBesideIt,
    /// Codex runs the hook on every such event, whatever the matcher.
    CodexNoMatcher,
    /// The matcher takes in Codex's shell tool, which goes by `Bash`.
    CodexShell,
    /// It takes in Codex's edits, which the script gets as `apply_patch`.
    CodexEdits,
    /// It names no tool that Codex has by a name of Claude Code's.
    CodexNoTool,
    /// Codex stops it after 3 seconds.
    CodexShort,
}

/// What a yes is given to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub digest: String,
    /// The interpreter by its full path. None: there is none, so no yes.
    pub program: Option<String>,
    pub claude: Command,
    pub codex: Command,
    pub notes: Vec<Note>,
    /// The person has Codex ask about hooks in sessions Luna starts too.
    pub codex_asks: bool,
    /// What was approved before, for all that changes to be shown beside it.
    pub approved: Option<Was>,
    /// Every account that the yes covers, those that are not here now too.
    pub covers: Vec<Covered>,
}

/// The version that a yes takes the place of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Was {
    pub digest: String,
    /// None: its copy was changed or cannot be read, so nothing is held to it.
    pub form: Option<Form>,
    pub program: String,
    /// Its program is there.
    pub there: bool,
    pub claude: Command,
    pub codex: Command,
}

/// An account that a yes or a deletion reaches, and what comes of it there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Covered {
    pub account: String,
    /// A CLI of Luna's runs on it now.
    pub running: bool,
    /// How the hook would stand there, with nothing written yet. None: nothing
    /// of it is there or comes there.
    pub standing: Option<Standing>,
    /// The account's own hook that this one was made from goes.
    pub replaces: bool,
    /// Other hooks of the account that run the same script, and stay.
    pub beside: Vec<Named>,
    /// The environment that the account is in, by its name: ticked there, with
    /// no `standing`. None: This PC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Of one in an environment: why what a yes or a deletion says does not come
    /// to pass there by itself. None: it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays: Option<Stays>,
}

/// What keeps Luna from changing a hook on an account of an environment, as it
/// last told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stays {
    /// Its entry was changed by hand.
    Changed,
    /// A change would do something to other hooks of the account.
    Moves,
    /// The account's settings could not be read or changed.
    Unread,
    /// There is no such account any more, so there is nothing to change.
    Gone,
    /// The environment's Luna takes no hooks.
    Old,
}

impl Covered {
    /// Whether both say the same of the hook: a session that began or ended
    /// meanwhile changes nothing of what was agreed to.
    pub fn agrees(&self, other: &Self) -> bool {
        Self { running: other.running, ..self.clone() } == *other
    }
}

/// An account's own hook that a shared one was made from, as it stood there.
/// It gives way to Luna's in each account, whatever was changed in the form
/// since: beside it, a script would run twice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replaced {
    pub event: String,
    #[serde(default)]
    pub matcher: String,
    #[serde(default)]
    pub timeout: Option<u32>,
    pub interpreter: Interpreter,
    /// The script's full path.
    pub source: String,
}

/// What of Luna's is in an account's file until a change is written there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Now {
    #[default]
    Nothing,
    /// An entry that runs nothing, or of which it cannot be told.
    Entry,
    /// An entry that the CLI runs.
    Runs,
}

/// What stands between a tick and a hook that runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Standing {
    /// In the account's file, and the CLI runs it.
    Runs,
    /// Codex asks about it, in sessions Luna starts too.
    Asks {
        why: String,
    },
    /// Its place in the account's file is switched off in Codex.
    Off,
    /// All hooks are off in the account.
    AllOff,
    /// Codex drops the whole file.
    NotLoaded {
        why: String,
    },
    /// Written once no CLI runs on the account.
    Waits {
        now: Now,
        /// Why the approved version may not run there, so that the entry is to
        /// come out.
        #[serde(default)]
        out: Option<String>,
    },
    /// This CLI does not get the approved version, for as long as `why` holds.
    Never {
        why: String,
        /// The version before, which stays meanwhile.
        #[serde(default)]
        now: Now,
    },
    /// The account's file no longer has what Luna wrote. `named` are the
    /// handlers that still run a script of the hook.
    Changed {
        file: HookFile,
        revision: Option<String>,
        named: Vec<Named>,
    },
    /// Taking it out, or with `update` putting the approved version in its place,
    /// does something to other hooks of the account too, so it waits for the
    /// person. Until then the entry stays as it is.
    Moves {
        effects: Effects,
        update: bool,
        now: Now,
    },
    /// The account's own hook with the same script has more than the form holds.
    Own {
        why: String,
    },
    Failed {
        why: String,
    },
    /// The account is not here now. `there`: Luna wrote an entry there.
    Away {
        there: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub at: Place,
    pub runs: String,
}

/// A hook on one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct On {
    /// `claude/<name>` or `codex/<name>`.
    pub account: String,
    /// Off, with an entry that is still to go.
    pub ticked: bool,
    pub standing: Standing,
}

/// What the Library folder has beside what is approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Folder {
    Same,
    Changed,
    Gone,
}

/// Whether the interpreter of the yes is still there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Program {
    There,
    Gone { found: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedHook {
    pub name: String,
    /// None: in the Library folder alone, and it runs nowhere.
    pub approved: Option<Approved>,
    /// The hook is deleted, and an entry of it is left.
    #[serde(default)]
    pub deleted: bool,
    /// None: not known, or nothing is approved to hold it to.
    pub folder: Option<Folder>,
    pub accounts: Vec<On>,
    /// Its accounts in environments: ticked there, or with something left.
    #[serde(default)]
    pub away: Vec<OnAway>,
}

/// An environment, as far as the Library's hooks go.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub contact: Contact,
    /// Its accounts, as it last told them.
    pub accounts: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Contact {
    /// It answers.
    Here,
    /// It runs, and does not answer now.
    Silent,
    Stopped,
    /// Its Luna is one that takes no hooks, so none are sent.
    Old,
}

/// A hook on one account of an environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnAway {
    /// The environment's id.
    pub environment: String,
    pub account: String,
    pub ticked: bool,
    pub there: There,
}

/// What This PC can say of a hook in an environment. That it runs is only
/// ever the environment's own word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum There {
    /// The environment's word on just this version and this tick, and its
    /// newest.
    Told { code: Code },
    /// It has not answered to them yet.
    Sending { last: Last },
    /// Its newest word is that the version did not get there. It is sent again.
    Unsent { now: Now },
    /// It was not to be asked since, or gave no answer.
    Asleep { last: Last },
}

impl There {
    /// The environment's last word, whatever it was of.
    pub fn code(self) -> Option<Code> {
        match self {
            Self::Told { code } => Some(code),
            Self::Unsent { now } => Some(Code::Missing { now }),
            Self::Sending { last } | Self::Asleep { last } => last.code,
        }
    }
}

/// What is known of a hook on an account that the environment did not speak of
/// just now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Last {
    /// Its last word, if it had one.
    pub code: Option<Code>,
    /// That was of just this version and this tick.
    pub same: bool,
    /// More was sent since, or was still to be written then: an entry may be
    /// there of which it said nothing.
    pub open: bool,
}

impl Last {
    pub fn now(self) -> Now {
        self.code.map_or(Now::Nothing, Code::now)
    }
}

/// All that an environment can say of a hook on one of its accounts: one of
/// these, and never a text of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Code {
    Runs,
    Asks,
    Off,
    AllOff,
    NotLoaded,
    /// The version is not there yet, nor the one before for an account that
    /// had none.
    Missing {
        now: Now,
    },
    /// Written once no CLI runs on the account.
    Waits {
        now: Now,
    },
    /// Taken out before the next session.
    Leaves {
        now: Now,
    },
    Lacks {
        what: Lack,
        now: Now,
    },
    /// The entry in `file` is not as Luna wrote it.
    Changed {
        file: HookFile,
    },
    /// A hook of the account's own in `file` runs a script with the same text.
    Twin {
        file: HookFile,
    },
    /// Writing to `file` would do something to other hooks there, and nobody
    /// can be asked.
    Moves {
        file: HookFile,
        now: Now,
    },
    /// There is no such account there.
    NoAccount,
    /// The account's settings, or the version itself, could not be read or
    /// written.
    Failed {
        now: Now,
    },
}

/// What the environment lacks to run a hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lack {
    Interpreter,
    /// A Claude Code, or one new enough.
    Cli,
    /// The CLI has no such event.
    Event,
    /// Anything else, which its log says.
    Other,
}

impl OnAway {
    /// What keeps Luna from changing the hook there. `contact`: its
    /// environment's.
    pub fn stays(&self, contact: Contact) -> Option<Stays> {
        match self.there.code() {
            Some(Code::NoAccount) => Some(Stays::Gone),
            _ if contact == Contact::Old => Some(Stays::Old),
            Some(Code::Changed { .. }) => Some(Stays::Changed),
            Some(Code::Moves { .. }) => Some(Stays::Moves),
            Some(Code::Failed { .. }) => Some(Stays::Unread),
            _ => None,
        }
    }
}

impl Code {
    /// What of Luna's is in the account's file.
    pub fn now(self) -> Now {
        match self {
            Self::Runs => Now::Runs,
            Self::Missing { now }
            | Self::Waits { now }
            | Self::Leaves { now }
            | Self::Lacks { now, .. }
            | Self::Moves { now, .. }
            | Self::Failed { now } => now,
            Self::Asks | Self::Off | Self::AllOff | Self::NotLoaded | Self::Changed { .. } => Now::Entry,
            Self::Twin { .. } | Self::NoAccount => Now::Nothing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Approved {
    /// None: `broken`, or its copy cannot be read just now.
    pub form: Option<Form>,
    pub digest: String,
    pub program: String,
    pub stands: Program,
    /// What the yes covers, as `View` has it.
    pub claude: Command,
    pub codex: Command,
    /// Its copy in Luna's data was changed and could not be put right, so its
    /// entries came out.
    pub broken: Option<String>,
    /// This Luna would run it with other flags of its own.
    pub outdated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub hooks: Vec<SharedHook>,
    /// Why the folder of the Library cannot be read.
    pub problem: Option<String>,
    /// The accounts that a CLI of Luna's runs on now.
    #[serde(default)]
    pub running: Vec<String>,
    #[serde(default)]
    pub environments: Vec<Environment>,
}

/// A script's file, as the form takes it in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    pub script: String,
    pub text: String,
}

/// An account's own hook, as the form takes it in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shared {
    pub form: Form,
    pub replaces: Replaced,
    /// The accounts with an equal hook.
    pub equal: Vec<String>,
    /// Those with one that only differs in what the form does not hold.
    pub other: Vec<OtherOwn>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherOwn {
    pub account: String,
    pub why: String,
}

/// What the person makes of a hook that waits for them on an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Choice {
    /// Luna's entry again, and of the handlers that name its script those that
    /// go, in the file as it was shown. `effects`: what the person was told
    /// that this does to other hooks, where it does anything.
    PutBack {
        remove: Vec<Place>,
        revision: Option<String>,
        #[serde(default)]
        effects: Option<Effects>,
    },
    /// The account's entry is its own from now on. For an account that is not
    /// here: whatever it has.
    Keep,
    /// Take it out, knowing what that does.
    TakeOut { effects: Effects },
    /// Put the approved version in the place of the one before, knowing what
    /// that does.
    Update { effects: Effects },
}
