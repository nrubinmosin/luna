//! The chats and the boards as the window works with them: the state the
//! host keeps (state.rs) and what is only this run's beside it, each chat's
//! session as the core last told it (status, title, context, draft), the
//! accounts to start sessions on, and the choices the person makes on the
//! board and in the sidebar.
//!
//! - The state comes from the host at start (`cmd::WINDOW_STATE`), or from
//!   0.19's chat list (import.rs) where there is none, and goes back as the
//!   page's throttled storage wrote it (`Saver`): a change after a quiet
//!   spell at once, then at most one write per `GAP`; a change of the chats
//!   themselves, their sessions, accounts or boards at once; what waits when
//!   the app quits written then (`flush`). The host says of each write
//!   whether it was made (`on_saved`). A list the host could not read is
//!   never written over, a failed import never written in place of one, and
//!   each is said in a notice above the board (`notices`), with Retry. One
//!   read is asked at a time, and its answer is let go of where the list
//!   was changed meanwhile (`read_state`).
//! - The app quits only once the host says the latest state is written
//!   (`quit`, `cmd::FLUSH_WINDOW_STATE`, whose answer carries the `seq` it
//!   wrote: a change made after it is flushed again); where it is not, the window stays,
//!   shown, with a notice offering Retry or Quit anyway. The Windows
//!   session's end does not ask: the host tries once more and logs.
//! - An update's install freezes the list (`freeze`): from its last write,
//!   held to the same rule (`save_for_install`), until the installer has it
//!   or the update is called off (`thaw`), the person's changes are refused
//!   and a notice says why. What the sessions change meanwhile (an exit, a
//!   title) is still written.
//! - Every chat with an account is looked at every `EVERY` through
//!   `sessions_meta`, as the page's `useSessionWatch` did: status, title,
//!   context, draft and session id, a session that is not running resting.
//!   No timer runs while no chat can be looked at; hidden to the tray for
//!   `HIDDEN_AFTER`, the looks come every `HIDDEN_EVERY`, and one comes at
//!   once as the window is shown again.
//! - The core is told every chat's name and board (`chat_names`, the page's
//!   bridge), for list names and group filters: once the list is read, when
//!   one changes and for each new core.
//!   An answer is taken only for the core and the sessions it was asked of
//!   (`Fence`); a call that fails or hangs changes nothing. The accounts
//!   are asked for again, ever later, until a list comes, and when the core
//!   comes up without one. A chat turning
//!   to waiting is a desktop notification, once per wait, as is what the
//!   core asks to be one (`event::NOTIFY`); a click on one opens the chat.
//! - What another slice adds (the new-chat, quick-chat and delete dialogs)
//!   comes in through `Seams`.

use crate::desktop::{CoreId, GsyncProfileApps, GsyncStatus, Notice, OpenChat};
use crate::dialogs::{cmd as dialogs_cmd, rows::HELD_AS_HELPER};
use crate::dto::{LinkState, Question};
use crate::host::{Answer, Host, cmd};
use crate::models::CoreLink;
use crate::panels::cmd as panels_cmd;
use crate::panels::{NewChatStart, Prefs};
use crate::state::{Chat, Listed, NameSource, Placed, Status, WindowState};
use crate::term::SessionSpec;
use crate::term::paste::Provider;
use gpui::{App, Context, Entity, Global, Task, WeakEntity, Window};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often every chat's session is looked at.
pub const EVERY: Duration = Duration::from_secs(4);
/// How long the window is hidden to the tray before the looks slow to
/// `HIDDEN_EVERY`, as Chromium slowed the hidden page's timers to once a
/// minute after five minutes (its intensive wake-up throttling).
pub const HIDDEN_AFTER: Duration = Duration::from_secs(5 * 60);
pub const HIDDEN_EVERY: Duration = Duration::from_secs(60);
/// How long a look waits for its answer: past it, the round is given up and
/// the next tick asks again.
pub const POLL_TIMEOUT: Duration = Duration::from_secs(20);
/// The least time between two writes of the state.
pub const GAP: Duration = Duration::from_millis(500);
/// How many times a quit asks the host to flush again, because the list
/// changed while it did.
const QUIT_FLUSHES: usize = 5;
/// How long an update's last write of the list waits for what was under way
/// as the list froze (a round of looks, a rename, a helper being opened as
/// a chat) to land in it (`Workspace::settle`): past a round's own
/// `POLL_TIMEOUT` and the retries a promotion holds it through
/// (dialogs/helpers.rs `SETTLE_HELD`).
pub const SETTLE_LIMIT: Duration = Duration::from_secs(25);
/// How long a state the host could not take waits before it is sent again.
pub const SEND_RETRY: Duration = Duration::from_secs(1);
/// How long the accounts wait to be asked for again after a failure, at
/// first and at most.
pub const ACCOUNTS_RETRY_FIRST: Duration = Duration::from_secs(1);
pub const ACCOUNTS_RETRY_MAX: Duration = Duration::from_secs(30);
/// How long a core's first list of helpers that could not be had waits to be
/// asked for again (`load_helpers`), at first and at most.
pub const HELPERS_RETRY_FIRST: Duration = Duration::from_secs(3);
pub const HELPERS_RETRY_MAX: Duration = Duration::from_secs(30);
/// How long that list is waited for before it counts as failed.
pub const HELPERS_ASK: Duration = Duration::from_secs(10);

/// A chat whose worktree Claude Code is removing on its way out, as the core
/// names it (`event::PTY_REMOVING`): a deleted chat's, by then gone from the
/// list, or one the person ended with `/exit`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Removing {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// A notice above the board (root.rs draws them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateNotice {
    /// Names its element and buttons (`<key>-notice`, `-retry`, `-ok`, `-quit`).
    pub key: &'static str,
    pub text: String,
    /// It offers Retry (`Workspace::retry`).
    pub retry: bool,
    /// It offers OK (`Workspace::dismiss`).
    pub ok: bool,
    /// It offers Quit anyway (`Workspace::quit_anyway`).
    pub quit_anyway: bool,
    /// Buttons of its own, (name, label): `<key>-notice-<name>`, pressed
    /// through `Workspace::choose`.
    pub choices: Vec<(&'static str, &'static str)>,
}

/// The host's word that NVIDIA's driver takes no profile of Luna's for its
/// exe, as the profile `profile` holds its name `exe`
/// (`desktop::event::GSYNC_OFFER`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct GsyncOffer {
    pub profile: String,
    pub exe: String,
    #[serde(default)]
    pub apps: GsyncProfileApps,
}

/// What the host's answer said of the chat list's file, this run only.
#[derive(Default)]
struct FileNotices {
    /// It could not be read: nothing is written over it until it is.
    read_error: Option<String>,
    /// It did not all read: what was left out, and where the host kept the
    /// file as it was.
    kept: Option<(String, String)>,
    /// It was no JSON, and the host put it aside here.
    aside: Option<String>,
    /// The host's last write of it failed, and it tries again.
    save_error: Option<String>,
    /// The app was to quit and the host could not write the latest state.
    quit_error: Option<String>,
}

/// An account Luna knows (`AccountInfo` in src/ipc/accounts.ts).
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Account {
    pub provider: Provider,
    pub name: String,
    pub path: String,
}

/// What a chat's session is doing now, as the core last said: never kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// The context used, 0 to 1.
    pub context: Option<f64>,
    /// The tokens it can take in before its CLI compacts its context, as
    /// the core estimates them.
    pub context_auto_compact: bool,
    pub to_compact: Option<u64>,
    /// An unsent draft in its composer.
    pub draft: bool,
    /// Messages Luna holds back for it.
    pub held: u64,
    /// Codex has no readable prompt for those messages.
    pub prompt_hidden: bool,
    /// What its last report asks of the person.
    pub question: Option<Question>,
    /// The current directory reported by the CLI.
    pub cwd: Option<String>,
}

impl Live {
    /// The tag a row and a pane wear for the draft, or None.
    pub fn draft_tag(&self) -> Option<String> {
        match (self.draft, self.held) {
            (true, 0) => Some("draft".into()),
            (true, n) => Some(format!("draft · {n}")),
            (false, 0) => None,
            (false, n) => Some(format!("{n} held")),
        }
    }

    /// The mark a row, a pane and the status bar wear beside a chat's state for
    /// what it asks, `short` where there is no room for the word.
    pub(crate) fn question_tag(&self, short: bool) -> Option<String> {
        self.question.as_ref().map(|q| question_label(q.count as usize, short))
    }

    pub(crate) fn question_tip(&self) -> Option<gpui::SharedString> {
        let q = self.question.as_ref()?;
        if q.count == 0 {
            return Some("Its last report waits for you".into());
        }
        let questions = question_label(q.count as usize, false);
        Some(match (q.waits, q.goes_on) {
            (true, _) => format!("{questions} for you · waits for you").into(),
            (false, true) => format!("{questions} for you · goes on meanwhile").into(),
            (false, false) => format!("{questions} for you").into(),
        })
    }

    fn waiting_for_prompt(&self) -> bool {
        self.prompt_hidden && !self.draft && self.held > 0
    }

    /// The sidebar has room for the reason. The pane gives it in the balloon.
    pub(crate) fn row_draft_tag(&self) -> Option<String> {
        if self.waiting_for_prompt() { Some(format!("{} · no prompt", self.held)) } else { self.draft_tag() }
    }

    pub(crate) fn draft_tip(&self) -> Vec<gpui::SharedString> {
        if self.waiting_for_prompt() {
            return vec![
                format!("{} held · prompt not visible", self.held).into(),
                "Close the overlay or press Esc to return to the Codex prompt.".into(),
            ];
        }
        self.draft_tag().into_iter().map(Into::into).collect()
    }
}

/// The menu item that puts a chat's question away, in the list and the pane.
pub(crate) const CLEAR_QUESTION: &str = "Clear question";
pub(crate) const CLEAR_QUESTION_TIP: &str = "Until the chat has something new to ask";

/// `n` questions, in words or, `short`, as a sign with the number.
pub(crate) fn question_label(n: usize, short: bool) -> String {
    match (n, short) {
        (0, true) => "?".into(),
        (n, true) => format!("? {n}"),
        (0, false) => "waits for you".into(),
        (1, false) => "1 question".into(),
        (n, false) => format!("{n} questions"),
    }
}

/// The notification of what a chat's report asks: with how many questions, and
/// whether it waits or goes on, where the report says either.
fn question_notice(q: &Question, provider: &str, name: &str) -> (String, String) {
    let questions = question_label(q.count as usize, false);
    let waits = q.waits || q.count == 0;
    let title = if waits { format!("{provider} is waiting") } else { format!("{provider} has {questions}") };
    let body = match (waits, q.goes_on) {
        (true, _) if q.count == 0 => format!("\u{201c}{name}\u{201d} waits for you"),
        (true, _) => format!("\u{201c}{name}\u{201d} waits for you, with {questions}"),
        (false, true) => format!("\u{201c}{name}\u{201d} goes on, with {questions} for you"),
        (false, false) => format!("\u{201c}{name}\u{201d} has {questions} for you"),
    };
    (title, body)
}

/// `SessionMetaDto`, as far as the window reads it.
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Meta {
    pub status: Option<String>,
    pub cwd: Option<String>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub context: Option<f64>,
    pub context_auto_compact: bool,
    pub context_to_compact: Option<u64>,
    pub title: Option<String>,
    pub title_renamed: bool,
    pub first_prompt: Option<String>,
    pub draft: bool,
    pub held: u64,
    pub prompt_hidden: bool,
    pub question: Option<Question>,
}

/// `ChatLookDto`: a chat and its session, None when its CLI does not run.
#[derive(Deserialize, Debug)]
pub struct Look {
    pub id: String,
    #[serde(default)]
    pub meta: Option<Meta>,
    /// Without one: what the chat's last report still asks.
    #[serde(default)]
    pub question: Option<Question>,
}

/// What a look was asked under: the core's epoch (models.rs `CoreLink`) and
/// each chat's exits heard by then (`Workspace::apply`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Fence {
    pub epoch: u64,
    pub exits: HashMap<String, u64>,
}

/// `CliTitleDto`.
#[derive(Deserialize)]
pub(crate) struct SavedTitle {
    title: String,
    #[serde(default)]
    renamed: bool,
}

/// Something done for the window by a dialog of another slice: its window
/// and the app to open in.
pub type Seam = Rc<dyn Fn(&mut Window, &mut App)>;
/// The same, about one chat.
pub type ChatSeam = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Where the dialogs of the next slices plug in. Until they do, what calls
/// for one is logged and does nothing.
#[derive(Default, Clone)]
pub struct Seams {
    /// The New chat button and Ctrl+N: the new-chat dialog, which then
    /// calls `Workspace::add_chat`.
    pub new_chat: Option<Seam>,
    /// Ctrl+Shift+N: a chat in the last folder and account, at once.
    pub quick_chat: Option<Seam>,
    /// A chat's Delete: the dialog that asks first, with "stop or keep its
    /// helpers", which then calls `Workspace::remove_chat`.
    pub delete_chat: Option<ChatSeam>,
    /// The Background count's click: the helpers' popover.
    pub helpers: Option<Seam>,
}

/// Why a change to the chat list is refused while an update installs.
pub const FROZEN: &str = "an update is being installed: the chat list takes no changes until it is installed or called off";

/// The state's writes, as the page's throttled storage made them.
#[derive(Default)]
struct Saver {
    /// The last write's time.
    last_at: Option<Instant>,
    /// What it wrote, and the chats it had: a write of the same text is
    /// skipped, one of other chats never waits.
    last_text: Option<String>,
    last_key: Option<crate::state::CriticalKey>,
    /// A write waits for the gap, or to be sent again.
    waiting: Option<Task<()>>,
    /// The number of the last state sent; the host says of each whether it
    /// was written (`event::STATE_SAVED`).
    seq: u64,
    /// The newest state the host wrote, and the newest it failed to.
    saved: u64,
    failed: u64,
}

/// The import took 0.19's theme, none having been kept here
/// (`import_prefs`): the window shows it (models.rs `Shell`).
pub struct ThemeTaken(pub crate::dto::ThemePref);

impl gpui::EventEmitter<ThemeTaken> for Workspace {}
impl gpui::EventEmitter<GsyncStatus> for Workspace {}

/// The workspace the app's quit flushes (`flush`).
struct Current(WeakEntity<Workspace>);

impl Global for Current {}

/// Window-wide preferences belong to This PC, even on a guest board.
pub(crate) fn preferences(workspace: &Entity<Workspace>, cx: &App) -> Entity<Workspace> {
    cx.try_global::<Current>().and_then(|c| c.0.upgrade()).unwrap_or_else(|| workspace.clone())
}

struct DeletingChat {
    name: String,
    /// `Chat::given_name`.
    given: bool,
    board: usize,
    core: Option<CoreId>,
    epoch: u64,
    interrupted: bool,
}

/// Start belongs to the target, even after the initiating view closes.
pub(crate) enum EnvironmentStart {
    Idle,
    Starting,
    Attaching { _timeout: Task<()> },
    Failed(String),
}

impl EnvironmentStart {
    pub(crate) fn pending(&self) -> bool {
        matches!(self, Self::Starting | Self::Attaching { .. })
    }
}

pub struct Workspace {
    host: Arc<dyn Host>,
    core: Entity<CoreLink>,
    pub(crate) state: WindowState,
    /// The host's state has come: before it, nothing is written.
    loaded: bool,
    live: HashMap<String, Live>,
    /// None until the host has listed them.
    accounts: Option<Vec<Account>>,
    /// What the window keeps of its own beside its theme (`window_prefs`),
    /// which Settings writes: the defaults stand until the host has answered.
    prefs: Prefs,
    /// The preferences were taken from the host or Settings (`hold_prefs`):
    /// an answer to the first ask, come after, is older.
    prefs_taken: bool,
    /// Settings' changes of the preferences (`take_prefs`): the import's
    /// answer, asked before one, is older.
    prefs_changes: u64,
    /// 0.19's choices are with the host (`import_prefs`): Settings waits for
    /// its answer (`settled_prefs`).
    prefs_importing: bool,
    /// Sessions that exited: a pane showing one again starts it anew.
    ended: HashSet<String>,
    attachment_notices: HashSet<String>,
    /// Chats whose saved title was looked up this run.
    title_looked: HashSet<String>,
    /// Only the shared board keeps the last click while either read is pending.
    pub(crate) pending_open: Option<crate::state::Place>,
    /// Catalog edits can arrive before the shared board's read completes.
    pending_evictions: HashSet<crate::state::Place>,
    /// The chat whose terminal should take the keyboard, for the board.
    pub(crate) focus_request: Option<crate::state::Place>,
    saver: Saver,
    pub seams: Seams,
    /// Times the meta was asked, for the tests.
    pub(crate) rounds: usize,
    /// A round is under way: the next tick waits for it to end.
    polling: bool,
    /// Each chat's session's exits heard this run: a look asked before one
    /// says nothing of the session after it (`apply`).
    exits: HashMap<String, u64>,
    /// Chats whose wait was told as a notification, until they stop waiting.
    announced: HashSet<String>,
    last_guest_notice: Option<Instant>,
    last_guest_approval: Option<Instant>,
    /// What the core's lifecycle record says each session does, by chat id
    /// (`set_lives`, from the power state): where it has one it is the status
    /// shown, as the counts have it at once; `sessions_meta` says the same
    /// from the same record, a round later.
    lives: HashMap<String, Status>,
    notices: FileNotices,
    /// The background helpers as the core last listed them: what a pane's
    /// pills say (`helper_counts`).
    helpers: Vec<crate::dialogs::rows::Helper>,
    /// Lists of them heard as events: an answer to `background_helpers`
    /// asked before the last one is older than it, and is dropped.
    helpers_heard: u64,
    /// Helpers this window is opening as chats right now
    /// (dialogs/helpers.rs `open_as_chat`, `settle_openings`): one opening
    /// of each at a time, which the settling as a core comes up leaves be.
    opening: HashSet<crate::identity::Qualified<String>>,
    /// A core came up, at the window's start or since: the openings a
    /// window or a core gone meanwhile left unsettled are settled from the
    /// first list of helpers it gives (`settle_openings`), once the chat
    /// list is read; `helpers_listed` once one has come.
    openings_due: bool,
    helpers_listed: bool,
    /// The host's word that G-SYNC is not off for Luna's exe in NVIDIA's
    /// driver profiles (`desktop::event::GPU_HINT`), until dismissed.
    gpu_hint: Option<String>,
    /// The host's offer to turn G-SYNC off in the NVIDIA profile that holds
    /// the exe's name, until answered (`choose`); asked only while the
    /// preferences say to (`Prefs::gsync_ask`) and Not now was not pressed
    /// this run (`gsync_later`).
    gsync_offer: Option<GsyncOffer>,
    pub(crate) gsync_later: bool,
    /// Why the orphan line's last Adopt listed nothing (`say_orphan`), until
    /// dismissed.
    orphan_note: Option<String>,
    /// What the person allowed a chat to change was not changed
    /// (`event::SETTINGS_NOT_MADE`), until dismissed.
    not_made: bool,
    /// Chats off the list whose delete is pending or lost its reply. Keep
    /// their IDs for orphan scans and their names for worktree-removal notices.
    deleting: HashMap<String, DeletingChat>,
    delete_errors: Vec<String>,
    selector_error: Option<String>,
    /// The chats whose worktrees Claude Code is removing, as the core up now
    /// last said (`on_removing`, `ask_removals`): shown until none is.
    removing: Vec<Removing>,
    /// How many lists of removals the core has sent: an answer to
    /// `ask_removals` asked before one of them came is older than it.
    removing_heard: u64,
    /// The core was up when last looked at.
    core_was_up: bool,
    /// The core's epoch the names were last told to, and what was told
    /// (`tell_names`): None when it is to be told again.
    names_epoch: u64,
    names_told: Option<String>,
    /// Since when the window is hidden to the tray (`desktop::Shown`).
    hidden_since: Option<Instant>,
    /// The reads of the state (`read_state`): the number of the latest
    /// asked, and whether it is under way.
    read_id: u64,
    reading: bool,
    /// The changes made to the state since it was loaded (`changed`).
    edits: u64,
    /// The app is to quit once the host says the state is written.
    quitting: bool,
    /// An update is being installed: the person's changes are refused.
    frozen: bool,
    maintenance: bool,
    pub(crate) environment_start: EnvironmentStart,
    /// The list's last write for an update is acknowledged
    /// (`save_for_install`): what changes after it, the core's looks
    /// included, is kept in memory only, so that nothing is written after
    /// the drain, until the update is called off (`thaw`).
    sealed: bool,
    /// Work let through before the list froze that changes it once it
    /// ends: a rename (`rename_account_on_host`), a helper opened as a chat
    /// (`admit`). The last write waits for it (`settle`).
    admitted: usize,
    /// Rounds whose saved titles are being looked up (`poll`).
    titles: usize,
    /// What waits for the work under way to end (`settle`), and its bound.
    settling: Vec<Then>,
    _settle_limit: Option<Task<()>>,
    /// The accounts are being asked for, and are to be asked again once
    /// they come; after a failure, the wait before the next ask and the
    /// task waiting it out.
    accounts_loading: bool,
    accounts_again: bool,
    accounts_wait: Duration,
    _accounts_retry: Option<Task<()>>,
    _poll: Option<Task<()>>,
}

/// What an import of 0.19's list came to.
enum Import {
    /// The state it made: written at once, so the next start imports nothing.
    Done(WindowState),
    /// It failed: the list starts empty and says why, and is not written, so
    /// a later start (or Retry) tries again while it stays empty.
    Failed(WindowState),
    /// There was nothing to import: no store, or one with no chat list.
    Nothing,
}

/// What a pane of a chat says while it cannot show a terminal.
pub type Why = String;

/// What an acknowledged flush (`Workspace::flush_acked`) does once it knows.
type Then = Box<dyn FnOnce(&mut Workspace, Result<(), String>, &mut Context<Workspace>)>;

impl Workspace {
    fn on_core(&mut self, cx: &mut Context<Self>) {
        let (up, epoch) = (self.core.read(cx).link().state == LinkState::Up, self.core.read(cx).epoch());
        if self.started(cx) && matches!(self.environment_start, EnvironmentStart::Failed(_) | EnvironmentStart::Attaching { .. }) {
            self.environment_start = EnvironmentStart::Idle;
            cx.notify();
        }
        let came_up = up && (!self.core_was_up || epoch != self.names_epoch);
        if up != self.core_was_up {
            self.core_was_up = up;
            cx.notify();
        }
        // A core gone took its removals' word with it; a new one says
        // its own.
        if (!up || came_up) && !self.removing.is_empty() {
            self.removing.clear();
            cx.notify();
        }
        if up && (self.accounts.is_none() || came_up && self.host.session_paths().is_guest()) {
            self.reload_accounts(cx);
        }
        if came_up {
            self.drop_interrupted_deletes(cx);
            if epoch != self.names_epoch {
                self.names_epoch = epoch;
                self.names_told = None;
            }
            self.tell_names(cx);
            self.poll(cx);
            // Found again or new: what it was told of an opening may
            // never have reached it, and is told again.
            self.openings_due = true;
            self.helpers_listed = false;
            self.load_helpers(cx);
            self.ask_removals(cx);
        }
    }

    pub fn new(host: Arc<dyn Host>, core: Entity<CoreLink>, cx: &mut Context<Self>) -> Workspace {
        let me = cx.weak_entity();
        if !host.session_paths().is_guest() {
            cx.set_global(Current(me));
        }
        cx.observe_global::<OpenChat>(|this, cx| {
            // Taken only when there is one: taking it is a change of the
            // global too, which calls this again.
            if this.host.session_paths().is_guest() {
                return;
            }
            let id = cx.global::<OpenChat>().0.clone();
            if let Some(id) = id {
                cx.global_mut::<OpenChat>().0 = None;
                this.open_chat(&id, cx);
            }
        })
        .detach();
        // A core that comes up is asked at once, not at the next tick, and
        // told the chats' names; one that comes or goes changes what every
        // row shows (`shown_status`).
        cx.observe(&core, |this, _, cx| this.on_core(cx)).detach();
        // Starting may coalesce into an identical-looking up. In that case
        // there is an epoch event but no redraw notification.
        cx.subscribe(&core, |this, _, _: &crate::models::NewEpoch, cx| {
            if this.names_epoch != this.core.read(cx).epoch() {
                this.on_core(cx);
            }
        })
        .detach();
        // Hidden to the tray the looks slow down; shown, one comes at once.
        cx.observe_global::<crate::desktop::Shown>(|this, cx| {
            let hidden = cx.global::<crate::desktop::Shown>().hidden;
            this.set_hidden(hidden, cx);
        })
        .detach();
        let state = WindowState { session_paths: host.session_paths(), ..WindowState::default() };
        Workspace {
            host,
            core,
            state,
            loaded: false,
            live: HashMap::new(),
            accounts: None,
            prefs: Prefs::default(),
            prefs_taken: false,
            prefs_changes: 0,
            prefs_importing: false,
            ended: HashSet::new(),
            attachment_notices: HashSet::new(),
            title_looked: HashSet::new(),
            pending_open: None,
            pending_evictions: HashSet::new(),
            focus_request: None,
            saver: Saver::default(),
            seams: Seams::default(),
            rounds: 0,
            polling: false,
            exits: HashMap::new(),
            announced: HashSet::new(),
            last_guest_notice: None,
            last_guest_approval: None,
            lives: HashMap::new(),
            notices: FileNotices::default(),
            gpu_hint: None,
            gsync_offer: None,
            gsync_later: false,
            orphan_note: None,
            not_made: false,
            deleting: HashMap::new(),
            delete_errors: Vec::new(),
            selector_error: None,
            removing: Vec::new(),
            removing_heard: 0,
            helpers: Vec::new(),
            helpers_heard: 0,
            opening: HashSet::new(),
            openings_due: false,
            helpers_listed: false,
            core_was_up: false,
            names_epoch: 0,
            names_told: None,
            hidden_since: None,
            read_id: 0,
            reading: false,
            edits: 0,
            quitting: false,
            frozen: false,
            maintenance: false,
            environment_start: EnvironmentStart::Idle,
            sealed: false,
            admitted: 0,
            titles: 0,
            settling: Vec::new(),
            _settle_limit: None,
            accounts_loading: false,
            accounts_again: false,
            accounts_wait: ACCOUNTS_RETRY_FIRST,
            _accounts_retry: None,
            _poll: None,
        }
    }

    /// Asks the host for the state and the accounts; the sessions are
    /// looked at once both have come and the core is up (`poll`).
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.read_state(cx);
        self.reload_accounts(cx);
        if self.host.session_paths().is_guest()
            && let Some(native) = cx.try_global::<Current>().and_then(|c| c.0.upgrade())
        {
            self.hold_prefs(native.read(cx).prefs.clone(), cx);
            cx.observe(&native, |this, native, cx| this.hold_prefs(native.read(cx).prefs.clone(), cx)).detach();
        } else {
            self.load_prefs(cx);
        }
    }

    /// Asks the host for the accounts again: one ask at a time (one asked
    /// meanwhile is asked once that one is answered), and one that fails is
    /// asked again `ACCOUNTS_RETRY_FIRST` later, twice as long each time up
    /// to `ACCOUNTS_RETRY_MAX`, until a list comes.
    pub fn reload_accounts(&mut self, cx: &mut Context<Self>) {
        if self.accounts_loading {
            self.accounts_again = true;
            return;
        }
        self.accounts_loading = true;
        self._accounts_retry = None;
        let answer = self.host.call(cmd::LIST_ACCOUNTS, json!({}));
        cx.spawn(async move |this, cx| {
            let accounts = answer.await.and_then(|v| serde_json::from_value::<Vec<Account>>(v).map_err(|e| e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.accounts_loading = false;
                match accounts {
                    Ok(accounts) => {
                        this.accounts = Some(accounts);
                        this.accounts_wait = ACCOUNTS_RETRY_FIRST;
                        cx.notify();
                        if std::mem::take(&mut this.accounts_again) {
                            return this.reload_accounts(cx);
                        }
                        // The chats with an account are looked at now, not
                        // at the next tick.
                        this.poll(cx);
                    }
                    Err(e) => {
                        let asked_again = std::mem::take(&mut this.accounts_again);
                        let waiting = e == crate::identity::GUEST_NOT_CONNECTED && this.host.session_paths().is_guest();
                        // The guest link's Up event restarts the read. Keep
                        // the timer only if the connection closed ahead of
                        // its state notification or the error was unrelated.
                        if waiting {
                            if this.core.read(cx).link().state != LinkState::Up {
                                return;
                            }
                            if asked_again {
                                return this.reload_accounts(cx);
                            }
                        }
                        let wait = this.accounts_wait;
                        this.accounts_wait = (wait * 2).min(ACCOUNTS_RETRY_MAX);
                        if !waiting {
                            log::warn!("list_accounts: {e}; asked again in {} ms", wait.as_millis());
                        }
                        this._accounts_retry = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(wait).await;
                            let _ = this.update(cx, |this, cx| this.reload_accounts(cx));
                        }));
                    }
                }
            });
        })
        .detach();
    }

    /// Asks the host for the state: at start, and for a notice's Retry. One
    /// read at a time, its answer taken only where it is the latest asked
    /// and the list was not changed since it was asked: a Retry answered
    /// late must not put a list back over what was done meanwhile.
    fn read_state(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            return;
        }
        self.reading = true;
        self.read_id += 1;
        let (id, at_edit) = (self.read_id, self.edits);
        let state = self.host.call(cmd::WINDOW_STATE, json!({}));
        cx.spawn(async move |this, cx| {
            let answer = state.await;
            let _ = this.update(cx, |this, cx| {
                if id != this.read_id {
                    return;
                }
                this.reading = false;
                if this.loaded && this.edits != at_edit {
                    log::warn!("a read of the chat list was answered after the list was changed, and let go");
                    return;
                }
                this.loaded(answer, cx);
            });
        })
        .detach();
    }

    /// The host's state, or 0.19's chat list on the first start. A file the
    /// host could not read is no list at all: nothing is imported and
    /// nothing written over it until a read (Retry, or the next start) gets
    /// it.
    fn loaded(&mut self, answer: Result<Value, String>, cx: &mut Context<Self>) {
        let answer = answer.unwrap_or_else(|e| json!({ "readError": format!("the host did not answer: {e}") }));
        let text = |key: &str| answer.get(key).and_then(Value::as_str).map(str::to_owned);
        if let Some(why) = text("readError") {
            log::warn!("the chat list could not be read: {why}");
            self.notices.read_error = Some(why);
            cx.notify();
            return;
        }
        self.notices.read_error = None;
        self.notices.aside = text("aside");
        let saved = answer.get("saved").filter(|v| !v.is_null());
        let store = |key: &str| answer.get(key).and_then(|o| serde_json::from_value::<HashMap<String, String>>(o.clone()).ok());
        let (mut state, write) = match saved {
            Some(saved) => {
                let Some((state, lost)) = WindowState::read(saved) else {
                    self.notices.read_error = Some("the kept file holds no chat list".into());
                    cx.notify();
                    return;
                };
                // A missing guest record is not proof of deletion. Keep
                // the source intact across restarts and let Retry complete
                // migration only once both chats and layouts can be read.
                if self.host.session_paths().is_guest() && (lost.chats > 0 || lost.folders > 0 || lost.twice > 0 || lost.boards) {
                    self.notices.read_error = Some(format!("{}. Restore the environment list and retry", lost.words()));
                    cx.notify();
                    return;
                }
                if lost.any() {
                    let what = lost.words();
                    log::warn!("the chat list did not all read: {what}");
                    self.notices.kept = Some((what, text("kept").unwrap_or_else(|| "nowhere: the host kept no copy".into())));
                }
                // An import that failed and left the list empty is tried
                // again, where the host read the old store for it.
                let asked = answer.get("old").is_some_and(|o| !o.is_null()) || answer.get("oldError").is_some_and(|o| !o.is_null());
                match (state.import_retryable() && asked).then(|| self.import(&answer)) {
                    Some(Import::Done(imported)) => (imported, true),
                    Some(Import::Failed(failed)) => (failed, false),
                    Some(Import::Nothing) | None => (state, false),
                }
            }
            None => match self.import(&answer) {
                Import::Done(imported) => (imported, true),
                Import::Failed(failed) => (failed, false),
                // Written, so a later start does not look again; a store with
                // no list may still have choices (its theme, say).
                Import::Nothing => {
                    let prefs = store("old").map(|old| crate::import::prefs_of(&old)).filter(crate::import::OldPrefs::any);
                    (WindowState { prefs_to_import: prefs, ..WindowState::default() }, true)
                }
            },
        };
        // A list 0.20.0 imported 0.19's into, with the store read again for
        // what 0.20.0 did not keep of its choices (`reads_old_prefs_again`).
        if let Some(old) = store("oldPrefs") {
            let kept = state.prefs_to_import.take().unwrap_or_default();
            state.prefs_to_import = Some(crate::import::prefs_of(&old).or(kept)).filter(crate::import::OldPrefs::any);
        }
        // What was done before the state came (a board chosen) gives way to
        // it: nothing of it was kept.
        state.session_paths = self.host.session_paths();
        let write = write || !self.pending_evictions.is_empty();
        for place in self.pending_evictions.drain() {
            state.evict(place);
        }
        self.state = state;
        // The host keeps the move's mark beside the list too, where 0.20.0,
        // which rewrites the list without it, does not reach.
        if answer.get("codexBypassMoved") == Some(&Value::Bool(true)) {
            self.state.codex_bypass_moved = true;
        }
        let write = match self.state.move_codex_bypass() {
            Some(moved) => {
                for (id, name) in moved {
                    log::warn!("{}", WindowState::codex_bypass_moved_line(&id, name.as_deref()));
                }
                true
            }
            None => write,
        };
        // A chat kept as waiting was told of in the run that saw it begin.
        self.announced = self.state.chats().filter(|c| c.status == Status::Waiting).map(|c| c.id.clone()).collect();
        self.loaded = true;
        if write {
            self.write(cx);
        }
        self.import_prefs(cx);
        cx.notify();
        self.tell_names(cx);
        self.poll(cx);
        self.settle_openings(cx);
    }

    /// 0.19's chat list from the host's read of its store. No store at all
    /// (a machine 0.19 never ran on), or one that kept no chat list, is
    /// nothing to import and says nothing. What the import left out is said
    /// as for the window's own file, naming the copy the host kept of the
    /// list as it was (`oldKept`).
    fn import(&mut self, answer: &Value) -> Import {
        use crate::import::NotRead;
        let old = answer.get("old").and_then(|o| serde_json::from_value::<HashMap<String, String>>(o.clone()).ok());
        let error = answer.get("oldError").and_then(Value::as_str).map(str::to_owned);
        let why = match (old, error) {
            (Some(old), _) => match crate::import::from_storage(&old) {
                Ok(Some((state, found))) => {
                    log::warn!("imported 0.19's chat list: {} chats in {} folders, {} groups", found.chats, found.folders, found.groups);
                    if found.lost.any() {
                        let what = found.lost.words();
                        log::warn!("0.19's chat list did not all read: {what}");
                        let kept = answer.get("oldKept").and_then(Value::as_str).map(str::to_owned);
                        self.notices.kept = Some((what, kept.unwrap_or_else(|| "nowhere: the host kept no copy".into())));
                    }
                    return Import::Done(state);
                }
                Ok(None) => return Import::Nothing,
                Err(NotRead::Older(version)) => {
                    log::warn!("0.19's chat list was not imported: it is of version {version}, older than this Luna reads");
                    return Import::Failed(crate::import::older(version));
                }
                Err(NotRead::Broken(why)) => why,
            },
            (None, Some(why)) => why,
            (None, None) => return Import::Nothing,
        };
        log::warn!("0.19's chat list was not imported: {why}");
        Import::Failed(crate::import::failed(why))
    }

    /// The one-line notice that 0.19's chat list could not be read, until it
    /// is dismissed.
    pub fn notice(&self) -> Option<String> {
        let imported = self.state.imported.as_ref().filter(|i| !i.ok && !i.seen)?;
        if imported.older {
            return Some("The chat list from an older Luna could not be imported; the list starts empty.".into());
        }
        let why = imported.why.as_deref().unwrap_or("no reason given");
        Some(format!("Luna 0.19's chat list could not be read ({why}); the list starts empty until it can be."))
    }

    /// Every notice up now, the most pressing first.
    pub fn notices(&self) -> Vec<StateNotice> {
        let n = |key, text: String, retry, ok| StateNotice { key, text, retry, ok, quit_anyway: false, choices: Vec::new() };
        let mut out = Vec::new();
        if self.frozen && !self.maintenance {
            out.push(n(
                "frozen",
                "Installing the update: the chat list takes no changes until it is installed or called off.".into(),
                false,
                false,
            ));
        }
        if let Some(why) = &self.notices.quit_error {
            let text = format!(
                "The chat list could not be saved before quitting ({why}). Retry, or Quit anyway and lose what changed since it was last saved."
            );
            out.push(StateNotice { quit_anyway: true, ..n("quit", text, true, false) });
        }
        // A read while frozen would replace the list the update's last write
        // is to hold: Retry is back once the update is installed or off.
        let can_read = !self.frozen;
        if let Some(why) = &self.notices.read_error {
            out.push(n(
                "read",
                format!("The chat list could not be read ({why}). Nothing is saved over it until it is read: Retry reads it again."),
                can_read,
                false,
            ));
        }
        if let Some(why) = &self.notices.save_error {
            out.push(n("save", format!("The chat list could not be saved ({why}). Luna keeps trying."), false, false));
        }
        if let Some((what, path)) = &self.notices.kept {
            out.push(n(
                "kept",
                format!("Part of the chat list could not be read: {what}. The file as it was is kept as {path}."),
                false,
                true,
            ));
        }
        if let Some(path) = &self.notices.aside {
            out.push(n(
                "aside",
                format!("The chat list's file did not read and was put aside as {path}; the list starts empty."),
                false,
                true,
            ));
        }
        if let Some(text) = self.notice() {
            // Retry cannot help a list too old to read.
            let older = self.state.imported.as_ref().is_some_and(|i| i.older);
            out.push(n("import", text, can_read && !older, true));
        }
        if let Some(text) = &self.gpu_hint {
            out.push(n("gpu", text.clone(), false, true));
        }
        if let Some(GsyncOffer { profile, exe, apps }) = self.gsync_offer.as_ref().filter(|_| self.gsync_asks()) {
            let text = format!("NVIDIA's \"{profile}\" profile holds {exe}. Turn G-SYNC off in that profile? {}", apps.scope(profile));
            let choices = vec![("turn-off", "Turn off"), ("not-now", "Not now"), ("never", "Don't ask again")];
            out.push(StateNotice { choices, ..n("gsync", text, false, false) });
        }
        if let Some(text) = &self.orphan_note {
            out.push(n("orphan", text.clone(), false, true));
        }
        if self.not_made {
            let text = "The changes you allowed were not made, and nothing in Luna's settings was changed by them.";
            out.push(n("not-made", text.into(), false, true));
        }
        if let Some(why) = &self.selector_error {
            out.push(n("selectors", why.clone(), false, true));
        }
        if !self.delete_errors.is_empty() {
            out.push(n("delete", self.delete_errors.join(" "), false, true));
        }
        if !self.removing.is_empty() {
            let names: Vec<String> =
                self.removing.iter().map(|r| r.name.as_ref().map_or_else(|| r.id.clone(), |name| format!("\"{name}\""))).collect();
            let text = format!(
                "Claude Code is removing the worktree of {}. Luna lets it finish, and waits for it to quit or install an update.",
                names.join(", ")
            );
            out.push(n("removing", text, false, false));
        }
        out
    }

    /// The core's list of the worktrees Claude Code is removing
    /// (`event::PTY_REMOVING`), stamped with the core that sent it: one a
    /// core since replaced sent says nothing of now.
    pub fn on_removing(&mut self, rows: Vec<Removing>, core: Option<u64>, cx: &mut Context<Self>) {
        if !self.of_this_core(core, cx) {
            return log::info!("a list of worktree removals from a core since replaced dropped");
        }
        self.removing_heard += 1;
        self.set_removing(rows, cx);
    }

    fn set_removing(&mut self, rows: Vec<Removing>, cx: &mut Context<Self>) {
        if rows != self.removing {
            self.removing = rows;
            cx.notify();
        }
    }

    /// Asks the core that came up which worktrees Claude Code is removing:
    /// a window opened, or one that found its core again, while a removal
    /// runs heard none of the events before it, and would show nothing until
    /// the next. Its answer is dropped where a list came from the core since
    /// it was asked (newer than it), or the core is no longer the one asked.
    fn ask_removals(&mut self, cx: &mut Context<Self>) {
        let (heard, asked_of) = (self.removing_heard, self.this_core(cx));
        let answer = self.host.call(cmd::WORKTREE_REMOVALS, json!({}));
        cx.spawn(async move |this, cx| {
            let rows = answer.await.and_then(|v| serde_json::from_value::<Vec<Removing>>(v).map_err(|e| e.to_string()));
            let _ = this.update(cx, |this, cx| match rows {
                Ok(rows) if this.removing_heard == heard && this.of_this_core(asked_of, cx) => this.set_removing(rows, cx),
                Ok(_) => {}
                // An older core does not know the question: its removals
                // show from its next event on.
                Err(e) => log::info!("worktree_removals: {e}"),
            });
        })
        .detach();
    }

    /// The core's list of background helpers (`event::HELPERS`), stamped
    /// with the core that sent it (None: a host that does not stamp).
    pub fn on_helpers(&mut self, rows: Vec<crate::dialogs::rows::Helper>, core: Option<u64>, cx: &mut Context<Self>) {
        if core.is_some_and(|c| !self.of_this_core(Some(c), cx)) {
            return log::info!("a list of helpers from a core since replaced dropped");
        }
        self.helpers_heard += 1;
        self.set_helpers(rows, cx);
        self.settle_openings(cx);
    }

    /// Whether a list of helpers stamped with, or asked of, the core whose
    /// `up` was `core` is the current core's. Only that one's counts, as the
    /// list `held_by_opening` goes by and `settle_openings` settles from: an
    /// old core's, late, would omit the helpers its replacement restored, and
    /// Delete would take one's row away.
    fn of_this_core(&self, core: Option<u64>, cx: &App) -> bool {
        self.core_up(cx) && self.core.read(cx).up_revision() == core
    }

    /// The link revision of the current core's `up`, to stamp a question
    /// about its helpers with (`of_this_core`).
    pub fn this_core(&self, cx: &App) -> Option<u64> {
        self.core.read(cx).up_revision()
    }

    fn set_helpers(&mut self, rows: Vec<crate::dialogs::rows::Helper>, cx: &mut Context<Self>) {
        let first = !std::mem::replace(&mut self.helpers_listed, true);
        if first || rows != self.helpers {
            self.helpers = rows;
            cx.notify();
        }
    }

    /// The helpers as they stand when the core comes up: the event comes
    /// only with a change. One that fails is asked again, from
    /// `HELPERS_RETRY_FIRST` on, until a list of this core's has come: a
    /// quiet core sends none of its own, and until one comes Delete waits and
    /// what an opening left is not settled.
    fn load_helpers(&mut self, cx: &mut Context<Self>) {
        self.ask_helpers(HELPERS_RETRY_FIRST, cx);
    }

    /// `load_helpers`, asked again past `next` if it fails, twice as long
    /// each time up to `HELPERS_RETRY_MAX`.
    fn ask_helpers(&mut self, next: Duration, cx: &mut Context<Self>) {
        let (heard, asked_of) = (self.helpers_heard, self.this_core(cx));
        let answer = self.host.call(crate::dialogs::cmd::BACKGROUND_HELPERS, json!({}));
        cx.spawn(async move |this, cx| {
            // An answer that never comes, the core connected all the while, is
            // a failure too, and asked again as one.
            let timeout = cx.background_executor().timer(HELPERS_ASK);
            let answer = match futures::future::select(answer, timeout).await {
                futures::future::Either::Left((answer, _)) => answer,
                futures::future::Either::Right(_) => Err(format!("no answer within {} s", HELPERS_ASK.as_secs())),
            };
            let rows = answer.and_then(|v| serde_json::from_value::<Vec<crate::dialogs::rows::Helper>>(v).map_err(|e| e.to_string()));
            let wanted = |this: &Workspace, cx: &App| !this.helpers_listed && this.of_this_core(asked_of, cx);
            let again = this.update(cx, |this, cx| match rows {
                // Asked of a core since replaced: the new one is asked itself.
                Ok(_) if !this.of_this_core(asked_of, cx) => false,
                Ok(rows) => {
                    if this.helpers_heard == heard {
                        this.set_helpers(rows, cx);
                    }
                    this.settle_openings(cx);
                    false
                }
                Err(e) => {
                    log::warn!("background_helpers: {e}");
                    wanted(this, cx)
                }
            });
            if again.unwrap_or(false) {
                cx.background_executor().timer(next).await;
                let _ = this.update(cx, |this, cx| {
                    if wanted(this, cx) {
                        this.ask_helpers((next * 2).min(HELPERS_RETRY_MAX), cx);
                    }
                });
            }
        })
        .detach();
    }

    /// Begins opening helper `id` as a chat: false while it is being opened
    /// already, by a click or by `settle_openings`.
    pub fn begin_opening(&mut self, id: &str) -> bool {
        self.opening.insert(self.host.binding().qualify(id.to_owned()))
    }

    /// Its opening is over: the helpers popover, which observes this, shows
    /// its Open as chat again.
    pub fn end_opening(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.opening.remove(&self.host.binding().qualify(id.to_owned())) {
            cx.notify();
        }
    }

    pub fn is_opening(&self, id: &str) -> bool {
        self.opening.contains(&self.host.binding().qualify(id.to_owned()))
    }

    /// Row `id` is a helper's being opened as a chat: by this window now, or
    /// still held by the core for an opening. Not deleted meanwhile: the
    /// session's delete would clear the helper's registry and token and
    /// leave the helper (pty/control.rs), and a retry could hand it to a
    /// row that is gone.
    /// The current core has listed its helpers since it came up: until then
    /// `held_by_opening` cannot tell.
    pub fn helpers_known(&self) -> bool {
        self.helpers_listed
    }

    pub fn held_by_opening(&self, id: &str) -> bool {
        self.opening.contains(&self.host.binding().qualify(id.to_owned())) || self.helpers.iter().any(|h| h.id == id)
    }

    /// Answers once the host says the list as it stands now is written
    /// (`flush_acked`): what an opening waits for before it tells the core
    /// its row is made, so a window gone after that word leaves the row on
    /// disk for the next to find.
    pub(crate) fn written(
        &mut self,
        scope: crate::host::Attachment,
        cx: &mut Context<Self>,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        self.flush_acked(
            QUIT_FLUSHES,
            Some(scope),
            Box::new(move |_: &mut Workspace, wrote: Result<(), String>, _: &mut Context<Workspace>| {
                let _ = tx.send(wrote);
            }),
            cx,
        );
        rx
    }

    /// Openings a window that went away, or a core that did, left
    /// unsettled, settled by what this list holds, as 0.19's bridge did:
    /// its row made, the core is told so again and hands the helper over,
    /// and the row is seated; none, it goes on as its agent's helper. A row
    /// with a helper's id is made by nothing but an opening, so one whose
    /// opening the core has given up (PROMOTE_TIMEOUT_MS gave it back to its
    /// agent) is let go of. The core's word decides each, so a list a little
    /// behind it settles nothing wrongly; until the core lets go, a pane
    /// cannot start the row (pty/start.rs `not_a_helper`).
    ///
    /// As a core comes up (`openings_due`) all of them; at any later list,
    /// the rows made alone, so a row every word of whose opening went
    /// unanswered is not left listed and unstartable until a restart, nor
    /// one whose helper the core gave back meanwhile. Held off while frozen,
    /// until the update is called off (`thaw`).
    fn settle_openings(&mut self, cx: &mut Context<Self>) {
        if !self.helpers_listed || !self.loaded || self.frozen || !self.core_up(cx) {
            return;
        }
        let full = std::mem::take(&mut self.openings_due);
        let ws = cx.entity();
        for h in self.helpers.clone() {
            let made = self.state.find(&h.id).is_some();
            if !(made || (full && h.promoting)) || !self.begin_opening(&h.id) {
                continue;
            }
            // Work an update's last write of the list waits for (`settle`),
            // bounded as a click's held tries are; what is still unsettled then
            // is left to a later list.
            self.admitted += 1;
            let (host, ws) = (crate::host::Attachment::capture(&self.host), ws.clone());
            cx.spawn(async move |this, cx| {
                use crate::dialogs::helpers::{OPENING_HELD, SETTLE_HELD, SETTLE_RETRY, bounded, settle};
                let until = cx.background_executor().now() + OPENING_HELD;
                let handed = if made {
                    settle(&host, &ws, &h.id, &SETTLE_RETRY[..SETTLE_HELD], Some(until), cx).await
                } else {
                    let why = "the window that was opening it as a chat went away";
                    let told = bounded(cx, host.call(crate::dialogs::cmd::BACKGROUND_PROMOTED, json!({ "id": h.id, "error": why }))).await;
                    if let Err(e) = told {
                        log::warn!("settling the opening of helper {} failed: {e}", h.id);
                    }
                    None
                };
                let _ = this.update(cx, |this, cx| {
                    this.end_opening(&h.id, cx);
                    if host.ensure_current().is_ok() {
                        this.opening_settled(&h.id, handed, cx);
                    }
                    this.release(cx);
                });
            })
            .detach();
        }
    }

    /// The helpers popover's own look at the list (`LOOK_EVERY`): kept as
    /// the list, and what is left of an opening settled by it.
    /// `asked_of`: the core it was asked of (`this_core`), whose list alone counts.
    pub fn on_polled_helpers(&mut self, rows: Vec<crate::dialogs::rows::Helper>, asked_of: Option<u64>, cx: &mut Context<Self>) {
        if !self.of_this_core(asked_of, cx) {
            return;
        }
        self.set_helpers(rows, cx);
        self.settle_openings(cx);
    }

    /// What the core said of an opening whose row is made: the person's
    /// (`Some(true)`), the row seated; its agent's again (`Some(false)`),
    /// the row let go of, as it would only run the conversation beside the
    /// helper; nothing heard (None), the row stays listed for the next
    /// core to settle. Once an update's last write is made (`sealed`), what
    /// is on disk is what the next start settles: nothing changes here.
    pub fn opening_settled(&mut self, id: &str, handed: Option<bool>, cx: &mut Context<Self>) {
        if self.sealed {
            return log::warn!("helper {id}'s opening settled after the update's last write; the next start settles its row");
        }
        match handed {
            Some(true) => {
                self.place_chat(id, cx);
            }
            Some(false) => self.unlist_promoted(id, cx),
            None => {}
        }
    }

    pub fn helper_counts(&self, chat: Option<&str>) -> crate::dialogs::rows::HelperCounts {
        use crate::dialogs::rows::{HelperCounts, helpers_under};
        match chat {
            Some(id) => HelperCounts::of(&helpers_under(&self.helpers, id)),
            None => HelperCounts::of(&self.helpers),
        }
    }

    /// A start of `id`'s pane has answered, attached or started: an adopted
    /// orphan's next start is any chat's (`Chat::adopt`).
    pub(crate) fn start_answered(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.find_mut(id).is_some_and(|chat| chat.adopt.take().is_some()) {
            self.changed(cx);
        }
    }

    /// An adopted orphan's first start was refused: the session it was
    /// adopted for is gone, and nothing was started. The chat rests, as one
    /// whose session ended does (`on_exit`), so the pane that shows it next
    /// is a new one, whose start, the person's, is any chat's.
    pub(crate) fn adopt_refused(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.find(id).is_none() {
            return;
        }
        self.ended.insert(id.to_owned());
        self.rest(id);
        if let Some(c) = self.state.find_mut(id) {
            c.adopt = None;
            c.status = Status::Resting;
        }
        self.changed(cx);
    }

    /// Why an Adopt of the orphan line's listed nothing: a line among the
    /// notices until its OK.
    pub fn say_orphan(&mut self, text: String, cx: &mut Context<Self>) {
        self.orphan_note = Some(text);
        cx.notify();
    }

    pub fn changes_not_made(&mut self, cx: &mut Context<Self>) {
        self.not_made = true;
        cx.notify();
    }

    /// The account an orphan runs on, by its path, among those Luna lists
    /// for its CLI: the one its chat's pane can start on. None where none
    /// is, or the list has not come.
    pub fn orphan_account(&self, o: &crate::status::dto::Orphan) -> Option<&Account> {
        let provider = o.provider?;
        self.accounts()?.iter().find(|a| a.provider == provider && self.state.session_paths.same(&a.path, &o.account_path))
    }

    /// The host's G-SYNC hint (`desktop::event::GPU_HINT`): a line among the
    /// notices until its OK.
    pub fn on_gpu_hint(&mut self, text: String, cx: &mut Context<Self>) {
        self.gpu_hint = Some(text);
        cx.notify();
    }

    /// The host's offer to turn G-SYNC off in the NVIDIA profile that holds
    /// the exe's name (`desktop::event::GSYNC_OFFER`): a notice with its
    /// choices, where the preferences ask for it.
    pub fn on_gsync_offer(&mut self, offer: GsyncOffer, cx: &mut Context<Self>) {
        self.gsync_offer = Some(offer);
        cx.notify();
    }

    /// Whether the G-SYNC offer is asked now: not after Not now this run,
    /// and only once the preferences have settled and say to ask.
    fn gsync_asks(&self) -> bool {
        !self.gsync_later && self.settled_prefs().is_some_and(|p| p.gsync_ask)
    }

    /// A notice's button of its own (`StateNotice::choices`): the G-SYNC
    /// offer's Turn off, Not now (this run) and Don't ask again (kept in
    /// the preferences).
    pub fn choose(&mut self, key: &str, what: &str, cx: &mut Context<Self>) {
        match (key, what) {
            ("gsync", "turn-off") => self.gsync_turn_off(cx),
            ("gsync", "not-now") => self.gsync_later = true,
            ("gsync", "never") => {
                let Some(mut prefs) = self.settled_prefs().cloned() else { return };
                prefs.gsync_ask = false;
                if let Err(e) = self.host.send(panels_cmd::SET_WINDOW_PREFS, json!({ "prefs": prefs })) {
                    log::warn!("{}: {e}; the G-SYNC offer is not asked again this run", panels_cmd::SET_WINDOW_PREFS);
                    self.gsync_later = true;
                }
                self.take_prefs(prefs, cx);
            }
            _ => return log::warn!("the notice {key} has no choice {what}"),
        }
        cx.notify();
    }

    /// Turn off: the host sets it in the profile the offer named, where its
    /// exe still resolves to it; the notice goes, and where the host could
    /// not, why takes its place as the G-SYNC hint.
    fn gsync_turn_off(&mut self, cx: &mut Context<Self>) {
        let Some(GsyncOffer { profile, exe, .. }) = self.gsync_offer.take() else { return };
        let answer = self.host.call(crate::desktop::cmd::GSYNC_TURN_OFF, json!({ "profile": profile }));
        cx.spawn(async move |this, cx| {
            let why = match answer.await {
                Ok(value) => {
                    if let Ok(status) = serde_json::from_value::<GsyncStatus>(value) {
                        let _ = this.update(cx, |_, cx| cx.emit(status));
                    }
                    return;
                }
                Err(why) => why,
            };
            let _ = this.update(cx, |w, cx| {
                w.gpu_hint = Some(format!(
                    "G-SYNC could not be turned off in NVIDIA's \"{profile}\" profile ({why}). If the screen stutters while Luna is \
                     open, set {exe} to Fixed Refresh: the user guide's \"The window and panes\", G-SYNC."
                ));
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn clear_gsync_offer(&mut self, cx: &mut Context<Self>) {
        self.gsync_offer = None;
        self.gpu_hint = None;
        cx.notify();
    }

    /// A notice's OK.
    pub fn dismiss(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "kept" => self.notices.kept = None,
            "aside" => self.notices.aside = None,
            "gpu" => self.gpu_hint = None,
            "orphan" => self.orphan_note = None,
            "not-made" => self.not_made = false,
            "delete" => self.delete_errors.clear(),
            "selectors" => self.selector_error = None,
            "import" => return self.dismiss_notice(cx),
            _ => return,
        }
        cx.notify();
    }

    /// A notice's Retry: the file read again, or the import tried again;
    /// neither while frozen for an update (`notices` offers no Retry then).
    pub fn retry(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "quit" => self.quit(cx),
            "read" | "import" if self.frozen => log::warn!("the chat list is not read again: {FROZEN}"),
            "read" => self.read_state(cx),
            "import" if self.state.import_retryable() => self.read_state(cx),
            _ => {}
        }
    }

    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        if let Some(i) = self.state.imported.as_mut() {
            i.seen = true;
            self.changed(cx);
        }
    }

    pub fn loaded_yet(&self) -> bool {
        self.loaded
    }

    /// Why a chat cannot be made, nor an account renamed or deleted, yet:
    /// the list is still being read (an import of 0.19's can take seconds),
    /// and what was done before it came would be replaced by it. None once
    /// it has come.
    pub fn list_wait(&self) -> Option<String> {
        if self.loaded {
            return None;
        }
        Some(match &self.notices.read_error {
            Some(_) => "The chat list could not be read: Retry above the board first.".to_owned(),
            None => "Loading chats...".to_owned(),
        })
    }

    pub(crate) fn read_failed(&self) -> bool {
        self.notices.read_error.is_some()
    }

    /// The catalog and the shared board must both accept the new chat.
    pub(crate) fn creation_wait(&self, cx: &App) -> Option<String> {
        self.list_wait().or_else(|| {
            let owner = self.board_owner(cx)?;
            let board = owner.read(cx);
            if board.read_failed() {
                Some("This PC could not read the shared board. Use Retry above the board first.".into())
            } else if !board.loaded {
                Some("Loading the shared board on This PC...".into())
            } else {
                board.unfrozen().err()
            }
        })
    }

    pub fn live(&self, id: &str) -> Live {
        self.live.get(id).cloned().unwrap_or_default()
    }

    pub fn accounts(&self) -> Option<&[Account]> {
        self.accounts.as_deref()
    }

    /// The window's own preferences, as Settings last wrote them.
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    /// How the new-chat dialog's boxes start in a folder with no start of
    /// its own (Settings, New chats).
    pub fn new_chat_start(&self) -> NewChatStart {
        self.prefs.new_chat
    }

    /// The preferences for Settings to show and change: none until the
    /// host's are here, the list has come (with it, whether 0.19's choices
    /// are to go to the host) and the host has taken those. A change made
    /// from them is never one made over what the import is still writing.
    pub fn settled_prefs(&self) -> Option<&Prefs> {
        let listed = self.loaded || self.notices.read_error.is_some();
        (self.prefs_taken && listed && !self.prefs_importing).then_some(&self.prefs)
    }

    /// The host's preferences as Settings read them, as the first ask's
    /// answer is taken: where none was taken yet (that ask failed, say).
    pub fn offer_prefs(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        if !self.prefs_taken {
            self.hold_prefs(prefs, cx);
        }
    }

    /// Settings changed the preferences: the next dialog starts from these.
    pub fn take_prefs(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        self.prefs_changes += 1;
        self.hold_prefs(prefs, cx);
    }

    fn hold_prefs(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        self.prefs_taken = true;
        if self.prefs != prefs {
            self.prefs = prefs;
            cx.notify();
        }
    }

    /// Asks the host for the preferences: what Settings wrote in an earlier
    /// run. A failure leaves the defaults, which are what a first run has.
    fn load_prefs(&mut self, cx: &mut Context<Self>) {
        let answer = self.host.call(panels_cmd::WINDOW_PREFS, json!({}));
        cx.spawn(async move |this, cx| {
            let prefs = answer.await.and_then(|v| serde_json::from_value::<Prefs>(v).map_err(|e| e.to_string()));
            let _ = this.update(cx, |this, cx| match prefs {
                Ok(prefs) if !this.prefs_taken => this.hold_prefs(prefs, cx),
                Ok(_) => {}
                Err(e) => log::warn!("{}: {e}", panels_cmd::WINDOW_PREFS),
            });
        })
        .detach();
    }

    /// 0.19's choices the list holds (`WindowState::prefs_to_import`) to
    /// the host, which keeps each where Settings does unless one was made
    /// here already (`IMPORT_WINDOW_PREFS`). Once it has them written, they
    /// leave the list, which is written then; until then they stay in it, so
    /// a write that failed, or a quit before the answer, has the next start
    /// hand them over again. The answer, the preferences as they then are,
    /// is taken unless Settings changed them meanwhile, and a theme it took
    /// is told (`ThemeTaken`).
    fn import_prefs(&mut self, cx: &mut Context<Self>) {
        #[derive(serde::Deserialize)]
        struct Taken {
            prefs: Prefs,
            #[serde(default)]
            theme: Option<crate::dto::ThemePref>,
        }
        let Some(old) = self.state.prefs_to_import.clone().filter(|_| !self.prefs_importing) else { return };
        self.prefs_importing = true;
        let changes = self.prefs_changes;
        let answer = self.host.call(panels_cmd::IMPORT_WINDOW_PREFS, json!(old));
        cx.spawn(async move |this, cx| {
            let taken = answer.await.and_then(|v| serde_json::from_value::<Taken>(v).map_err(|e| e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.prefs_importing = false;
                match taken {
                    Ok(taken) => {
                        if this.prefs_changes == changes {
                            this.hold_prefs(taken.prefs, cx);
                        }
                        if let Some(theme) = taken.theme {
                            cx.emit(ThemeTaken(theme));
                        }
                        if this.state.prefs_to_import.as_ref() == Some(&old) {
                            this.state.prefs_to_import = None;
                            this.changed(cx);
                        }
                    }
                    Err(e) => {
                        log::warn!("{}: {e}; 0.19's choices are handed over again at the next start", panels_cmd::IMPORT_WINDOW_PREFS)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renames an account's folder (the accounts window's `rename_account`)
    /// and, once the host has, has the chats on it follow: here, so they do
    /// whether or not the window that asked is still open. The answer is
    /// told back for that window to show. Refused while an update installs:
    /// the chats on it could not follow. One let through before the list
    /// froze still has them follow, and the list's last write waits for it
    /// (`settle`).
    #[cfg(test)]
    pub(crate) fn rename_account_on_host(
        &mut self,
        provider: Provider,
        from: &str,
        to: &str,
        identity: &crate::accounts::Identity,
        cx: &mut Context<Self>,
    ) -> Answer {
        let scope = crate::host::Attachment::capture(&self.host);
        let request = crate::accounts::AccountRename {
            native: scope.clone(),
            scope,
            provider,
            from: from.into(),
            to: to.into(),
            identity: identity.clone(),
        };
        self.rename_account_on_attachment(request, None, cx)
    }

    pub(crate) fn rename_account_on_attachment(
        &mut self,
        request: crate::accounts::AccountRename,
        choice: Option<(String, bool)>,
        cx: &mut Context<Self>,
    ) -> Answer {
        if let Some(why) = self.list_wait().or_else(|| self.unfrozen().err()) {
            return Box::pin(async move { Err(why) });
        }
        let mut args = request.names();
        args["path"] = json!(request.identity.path);
        args["id"] = json!(request.identity.id);
        let guest = request.scope.session_paths().is_guest();
        if let Some((revision, move_shared)) = &choice
            && !guest
        {
            args["selectors"] = json!({"revision":revision, "moveShared":move_shared});
        }
        let guest_rules = if !guest { crate::library::guest_account_rule_notice(cx) } else { None };
        self.admitted += 1;
        let (tx, rx) = futures::channel::oneshot::channel();
        cx.spawn(async move |this, cx| {
            // Check even the no-question case. A rule for either name may
            // have appeared while the user was answering.
            let mut uncertain = false;
            let got = async {
                if guest {
                    let current = request.review().await?.map(|review| review.revision);
                    if current.as_ref() != choice.as_ref().map(|(revision, _)| revision) {
                        return Err("Shared account settings changed on This PC. Review the rename again.".into());
                    }
                    request.scope.ensure_current()?;
                }
                let reply = request.scope.call(panels_cmd::RENAME_ACCOUNT, args).await;
                if guest {
                    match &reply {
                        Ok(value) => {
                            if let Some(reason) = value["refused"].as_str() {
                                return Err(reason.to_owned());
                            }
                        }
                        Err(_) => uncertain = true,
                    }
                }
                reply
            }
            .await;
            let _ = this.update(cx, |w, cx| {
                if uncertain {
                    w.selector_error = Some(format!(
                        "The account {} may have been renamed to {}. Its chats and shared rules may still use the old name. \
                         Check Accounts and the rules on This PC.",
                        request.from, request.to
                    ));
                    cx.notify();
                }
                if got.is_ok() {
                    w.rename_account(request.provider, &request.from, &request.to, cx);
                }
                w.release(cx);
            });
            // A guest success commits the local rename even if This PC
            // subsequently refuses the independent selector change. Use
            // only the names the person confirmed, never guest reply data.
            if guest
                && got.is_ok()
                && let Some((revision, true)) = choice
            {
                let mut args = request.names();
                args["revision"] = json!(revision);
                if let Err(why) = request.native.call(panels_cmd::MOVE_ACCOUNT_SELECTORS, args).await {
                    let _ = this.update(cx, |w, cx| {
                        w.selector_error =
                            Some(format!("Account renamed. Check shared settings on This PC. The move was not confirmed. {why}"));
                        cx.notify();
                    });
                }
            }
            if got.is_ok()
                && let Some(warning) = guest_rules
            {
                let _ = this.update(cx, |w, cx| {
                    w.selector_error = Some(warning);
                    cx.notify();
                });
            }
            let _ = tx.send(got);
        })
        .detach();
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("no answer".into())) })
    }

    /// Lets through work that changes the list once it ends (a helper opened
    /// as a chat): refused while frozen for an update; one let through
    /// before is waited for by the list's last write (`settle`) until it is
    /// `release`d.
    pub fn admit(&mut self) -> Result<(), String> {
        self.unfrozen()?;
        self.admitted += 1;
        Ok(())
    }

    /// Work let through (`admit`) has ended, its change made.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        self.admitted = self.admitted.saturating_sub(1);
        self.check_settled(cx);
    }

    /// An account made or deleted (the accounts window): once the host has,
    /// the accounts are listed again here, whether or not that window is
    /// still open.
    pub fn accounts_changed_by(&mut self, answer: Answer, cx: &mut Context<Self>) -> Answer {
        self.then_here(answer, cx, |w, cx| w.reload_accounts(cx))
    }

    /// `answer`, with `then` run on the workspace once it is a success, on a
    /// task of the workspace's own: what asked may be gone by then.
    fn then_here(&mut self, answer: Answer, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) -> Answer {
        let (tx, rx) = futures::channel::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            if got.is_ok() {
                let _ = this.update(cx, then);
            }
            let _ = tx.send(got);
        })
        .detach();
        Box::pin(async move { rx.await.unwrap_or_else(|_| Err("no answer".into())) })
    }

    /// An account was renamed: the chats on it follow, and the accounts are
    /// listed again. Frozen or not: the rename was let through before the
    /// list froze, and its last write waits for this (`settle`).
    fn rename_account(&mut self, provider: Provider, from: &str, to: &str, cx: &mut Context<Self>) {
        if self.state.rename_account(provider, from, to) {
            self.changed(cx);
        }
        self.reload_accounts(cx);
    }

    /// The names of the chats set to an account, as the question to delete
    /// it lists them.
    pub fn chats_on(&self, provider: Provider, account: &str) -> Vec<String> {
        self.state.chats_on(provider, account).map(|c| c.name.clone()).collect()
    }

    // --------------------------------------------------------------- writes

    /// The state changed: the views redraw, and it goes to the host as the
    /// page's throttled storage wrote it.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !self.loaded {
            return;
        }
        self.edits += 1;
        // A chat added, renamed or moved: the core is told, and its session
        // is looked at from now on.
        self.tell_names(cx);
        self.schedule(cx);
        let critical = self.saver.last_key.as_ref() != Some(&self.state.critical_key());
        let now = cx.background_executor().now();
        let quiet = self.saver.last_at.is_none_or(|at| now.duration_since(at) >= GAP);
        if critical || quiet {
            self.write(cx);
        } else if self.saver.waiting.is_none() {
            let wait = GAP.saturating_sub(now.duration_since(self.saver.last_at.unwrap_or(now)));
            self.saver.waiting = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| this.write(cx));
            }));
        }
    }

    /// Writes the state now, unless it is the text written last, or the
    /// update's last write is made (`sealed`).
    fn write(&mut self, cx: &mut Context<Self>) {
        self.saver.waiting = None;
        if self.sealed {
            return;
        }
        self.saver.last_at = Some(cx.background_executor().now());
        self.saver.last_key = Some(self.state.critical_key());
        let text = self.state.to_text();
        if self.saver.last_text.as_ref() == Some(&text) {
            return;
        }
        let seq = self.saver.seq + 1;
        match self.host.send(cmd::SAVE_WINDOW_STATE, json!({ "text": text, "seq": seq })) {
            Ok(()) => {
                self.saver.seq = seq;
                self.saver.last_text = Some(text);
            }
            Err(e) => {
                // Not handed over: sent again in a moment, or sooner with
                // the next change.
                log::warn!("save_window_state: {e}");
                self.saver.last_text = None;
                self.saver.waiting = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SEND_RETRY).await;
                    let _ = this.update(cx, |this, cx| this.write(cx));
                }));
            }
        }
    }

    /// The host wrote state `seq`, or failed to (`event::STATE_SAVED`); it
    /// tries a failed one again itself, until a newer one replaces it. The
    /// notice says so until a write as new as the failure succeeds.
    pub fn on_saved(&mut self, seq: u64, error: Option<String>, cx: &mut Context<Self>) {
        match error {
            Some(e) => {
                self.saver.failed = self.saver.failed.max(seq);
                if self.notices.save_error.as_ref() != Some(&e) {
                    log::warn!("the chat list was not saved: {e}");
                    self.notices.save_error = Some(e);
                    cx.notify();
                }
            }
            None => {
                let advanced = self.saver.saved < seq;
                self.saver.saved = self.saver.saved.max(seq);
                let cleared = self.saver.saved >= self.saver.failed && self.notices.save_error.take().is_some();
                if advanced || cleared {
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn saved_sequence(&self) -> u64 {
        self.saver.saved
    }

    /// The last state sent was written: nothing of the list waits.
    pub fn saved_all(&self) -> bool {
        self.saver.waiting.is_none() && self.saver.saved >= self.saver.seq
    }

    /// What waits for the gap, written now: the app quits.
    pub fn flush_now(&mut self, cx: &mut Context<Self>) {
        if self.saver.waiting.is_some() {
            self.write(cx);
        }
    }

    /// The app is to quit (the tray's Quit, an update, a Restart, the window
    /// closed with no tray): what waits is sent, and the app quits once the
    /// host says the latest state is written. Where it is not, the window
    /// stays, shown, and says so, with Retry and Quit anyway. With nothing
    /// read there is nothing to lose: a list the host could not read was
    /// never written.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        if !self.loaded {
            return cx.quit();
        }
        if let Some(targets) = cx.try_global::<crate::Targets>() {
            for (_, models) in targets.0.clone() {
                if models.workspace != cx.entity() {
                    models.workspace.update(cx, |w, cx| w.flush_now(cx));
                }
            }
        }
        self.quitting = true;
        self.notices.quit_error = None;
        self.flush_acked(
            QUIT_FLUSHES,
            None,
            Box::new(|this: &mut Workspace, wrote: Result<(), String>, cx: &mut Context<Workspace>| match wrote {
                Ok(()) => cx.quit(),
                Err(why) => this.quit_failed(why, cx),
            }),
            cx,
        );
    }

    /// One flush that must be acknowledged, for a quit or an install: what
    /// waits is sent, the host is asked to write it, and `then` is told Ok
    /// only if the state the host says it wrote (its answer's `seq`) is the
    /// latest sent by the time the answer is handled. A change made
    /// meanwhile is a later state the answer does not cover (and the exit
    /// hook's own write, which can fail, would be the only one left): the
    /// flush is asked again, `left` more times at most.
    fn flush_acked(&mut self, left: usize, scope: Option<crate::host::Attachment>, then: Then, cx: &mut Context<Self>) {
        if let Some(scope) = &scope
            && let Err(why) = scope.ensure_current()
        {
            return then(self, Err(why), cx);
        }
        self.flush_now(cx);
        if self.saver.waiting.is_some() {
            return then(self, Err("the host did not take the last change".into()), cx);
        }
        let answer = match &scope {
            Some(scope) => scope.call(cmd::FLUSH_WINDOW_STATE, json!({})),
            None => self.host.call(cmd::FLUSH_WINDOW_STATE, json!({})),
        };
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(v) => {
                    let Some(wrote) = v.get("seq").and_then(Value::as_u64) else {
                        return then(this, Err("the host's answer names no state it wrote".into()), cx);
                    };
                    // What changed since is sent now, so that it is the
                    // latest this compares with.
                    this.flush_now(cx);
                    if this.saver.waiting.is_some() {
                        return then(this, Err("the host did not take the last change".into()), cx);
                    }
                    if wrote >= this.saver.seq {
                        then(this, Ok(()), cx);
                    } else if left > 0 {
                        this.flush_acked(left - 1, scope, then, cx);
                    } else {
                        then(this, Err("the chat list kept changing".into()), cx);
                    }
                }
                Err(why) => then(this, Err(why), cx),
            });
        })
        .detach();
    }

    /// An update is about to be installed: the person's changes are refused
    /// from here (the notice says why) until it is called off (`thaw`), so
    /// that none comes after the list's last write.
    pub fn freeze(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.frozen, true) {
            cx.notify();
        }
    }

    /// The update is off: the list takes changes again, and what changed
    /// since its last write (the core's looks) is written, as is a place of
    /// the window's held back.
    pub fn thaw(&mut self, cx: &mut Context<Self>) {
        self.maintenance = false;
        crate::desktop::unseal_places(cx);
        if std::mem::take(&mut self.sealed) && self.loaded {
            self.write(cx);
        }
        if std::mem::take(&mut self.frozen) {
            cx.notify();
        }
        // What a core come up during the freeze left to settle.
        self.settle_openings(cx);
    }

    /// Whether the update's last write is made, for the tests (the one
    /// that asks runs in debug builds alone, as the release-built Windows
    /// tests leave it out).
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn sealed(&self) -> bool {
        self.sealed
    }

    pub fn frozen(&self) -> bool {
        self.frozen
    }

    /// Ok unless an update is being installed: what a dialog asks before it
    /// does anything a chat-list change would follow (a chat made, deleted,
    /// promoted, an account renamed), so nothing is done that the list could
    /// not then record.
    pub fn unfrozen(&self) -> Result<(), String> {
        if self.maintenance {
            Err("The environment is under maintenance.".into())
        } else if self.frozen {
            Err(FROZEN.into())
        } else {
            Ok(())
        }
    }

    /// The list's last write for an install, made once the sessions are
    /// stopped or answered for (the status bar's `proceed`): first what was
    /// under way as the list froze lands in it (`settle`), then it is
    /// written by the quit's rule (`flush_acked`), and from the host's yes
    /// on nothing more is written (`sealed`): the core's looks still show,
    /// in memory only, until the update is called off. `then` is told Ok,
    /// or why not. With nothing read there is nothing to lose. The window's
    /// place still waiting to be kept is handed to the host first and later
    /// moves are held back (`desktop::seal_places`), so the install's drain
    /// of every writer (the chat list, the preferences, the theme, the
    /// place, the library's draft: native.rs `flush_for_install`) has the
    /// last; the others are sent as they change.
    pub fn save_for_install(&mut self, then: impl FnOnce(Result<(), String>, &mut App) + 'static, cx: &mut Context<Self>) {
        crate::desktop::seal_places(cx);
        self.save_and_seal(then, cx);
    }

    /// Finish admitted changes before retiring the workspace.
    /// This does not hold the native window's placement or stop its sessions.
    pub(crate) fn save_for_maintenance(
        &mut self,
        command: &str,
        then: impl FnOnce(Result<(), String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = self.unfrozen() {
            return then(Err(why), cx);
        }
        self.environment_start = if command == panels_cmd::ENVIRONMENT_START { EnvironmentStart::Starting } else { EnvironmentStart::Idle };
        self.maintenance = true;
        self.freeze(cx);
        self.save_and_seal(then, cx);
    }

    fn started(&self, cx: &App) -> bool {
        crate::models::reached(self.core.read(cx).link(), cx)
    }

    /// Either the coordinator reply or the UI link can arrive first.
    /// Replacing Attaching drops its timer, including on a later retry.
    pub(crate) fn finish_start(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.environment_start = if self.started(cx) {
            EnvironmentStart::Idle
        } else if let Some(why) = error {
            EnvironmentStart::Failed(why)
        } else {
            let timeout = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let _ = this.update(cx, |w, cx| {
                    if matches!(w.environment_start, EnvironmentStart::Attaching { .. }) {
                        w.finish_start(Some("Timed out waiting for the connection.".into()), cx);
                    }
                });
            });
            EnvironmentStart::Attaching { _timeout: timeout }
        };
        cx.notify();
    }

    fn save_and_seal(&mut self, then: impl FnOnce(Result<(), String>, &mut App) + 'static, cx: &mut Context<Self>) {
        // Asked again (Retry, Install anyway): written anew.
        self.sealed = false;
        if !self.loaded {
            return then(Ok(()), cx);
        }
        self.settle(
            Box::new(move |w: &mut Workspace, settled, cx: &mut Context<Workspace>| {
                if let Err(why) = settled {
                    return then(Err(why), cx);
                }
                w.flush_acked(
                    QUIT_FLUSHES,
                    None,
                    Box::new(move |w: &mut Workspace, wrote, cx: &mut Context<Workspace>| {
                        w.sealed = wrote.is_ok();
                        then(wrote, cx)
                    }),
                    cx,
                );
            }),
            cx,
        );
    }

    /// Something under way will still change the list: a round of looks or
    /// its saved titles, or work let through before the freeze (`admit`).
    /// The work let through and not yet released (`admit`), for the tests.
    #[cfg(test)]
    pub(crate) fn admitted_for_tests(&self) -> usize {
        self.admitted
    }

    fn unsettled(&self) -> bool {
        self.polling || self.titles > 0 || self.admitted > 0
    }

    /// `then`, once nothing under way will still change the list; no new
    /// round of looks starts meanwhile. Told why not if it has not ended in
    /// `SETTLE_LIMIT`.
    fn settle(&mut self, then: Then, cx: &mut Context<Self>) {
        if !self.unsettled() {
            return then(self, Ok(()), cx);
        }
        self.settling.push(then);
        if self._settle_limit.is_none() {
            self._settle_limit = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SETTLE_LIMIT).await;
                let _ = this.update(cx, |this, cx| {
                    this._settle_limit = None;
                    let why = format!("what was under way as the update began did not end within {} s", SETTLE_LIMIT.as_secs());
                    this.settled(Err(why), cx);
                });
            }));
        }
    }

    /// What `settle` waits for may have ended.
    fn check_settled(&mut self, cx: &mut Context<Self>) {
        if !self.settling.is_empty() && !self.unsettled() {
            self._settle_limit = None;
            self.settled(Ok(()), cx);
        }
    }

    fn settled(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        for then in std::mem::take(&mut self.settling) {
            then(self, result.clone(), cx);
        }
        // The looks held back meanwhile go on.
        self.schedule(cx);
    }

    /// Whether a quit is under way or done, for the tests.
    #[cfg(test)]
    pub(crate) fn quitting(&self) -> bool {
        self.quitting
    }

    fn quit_failed(&mut self, why: String, cx: &mut Context<Self>) {
        log::warn!("the app did not quit: the chat list could not be saved ({why})");
        // The host takes back the way out it claimed for this quit: the core
        // is still up, and a later Quit or Restart is not refused.
        if let Err(e) = self.host.send(crate::desktop::cmd::QUIT_REFUSED, json!({ "why": why })) {
            log::warn!("quit_refused: {e}");
        }
        self.quitting = false;
        self.notices.quit_error = Some(why);
        crate::desktop::on_request(crate::desktop::Request::Show, &*self.host, cx);
        cx.notify();
    }

    /// The quit notice's Quit anyway: the person lets go of what was not
    /// saved.
    pub fn quit_anyway(&mut self, cx: &mut Context<Self>) {
        log::warn!("quitting with the chat list's last change not saved, as the person chose");
        cx.quit();
    }

    // -------------------------------------------------------- the person's

    // The native workspace owns every layout. Guest catalogs keep their
    // old layouts for migration only. No chat data crosses this boundary.
    fn board_owner(&self, cx: &App) -> Option<Entity<Workspace>> {
        if self.host.session_paths().is_guest() { cx.try_global::<Current>().and_then(|c| c.0.upgrade()) } else { None }
    }

    pub(crate) fn boards<'a>(&'a self, cx: &'a App) -> &'a WindowState {
        self.board_owner(cx).map_or(&self.state, |owner| &owner.read(cx).state)
    }

    pub(crate) fn place(&self, id: &str, cx: &App) -> crate::state::Place {
        if self.board_owner(cx).is_some() { crate::state::Place::new(&self.host.binding().target, id) } else { id.into() }
    }

    pub(crate) fn remember_chat_target(&mut self, cx: &mut Context<Self>) {
        let last = match self.host.binding().target {
            crate::identity::Target::ThisPc => None,
            crate::identity::Target::Docker(id) => Some(id),
        };
        self.edit_board(cx, |board, cx| {
            if board.state.new_chat.last_environment != last {
                board.state.new_chat.last_environment = last;
                board.changed(cx);
            }
        });
    }

    fn edit_board<R>(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Workspace, &mut Context<Workspace>) -> R) -> R {
        if let Some(owner) = self.board_owner(cx) { owner.update(cx, edit) } else { edit(self, cx) }
    }

    pub(crate) fn focus_target(&mut self, target: crate::identity::Target, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.peek = None;
        let pane = (0..self.state.layout()).find(|&i| self.state.seat(i).is_some_and(|p| p.target() == target));
        if let Some(i) = pane {
            self.state.active_pane = i;
            self.state.active = self.state.seat(i).and_then(|p| p.local()).map(str::to_owned);
        } else {
            self.state.peek = Some(crate::state::Peek::Vacant(target));
        }
        self.focus_home(cx);
        self.changed(cx);
    }

    pub fn set_board(&mut self, board: usize, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.set_board(board);
        self.focus_home(cx);
        self.changed(cx);
    }

    pub fn next_board(&mut self, cx: &mut Context<Self>) {
        if let Some(board) = self.state.next_board(|n| {
            cx.try_global::<crate::Targets>()
                .is_some_and(|targets| targets.0.iter().skip(1).any(|(_, m)| !m.workspace.read(cx).state.folders_of_board(n).is_empty()))
        }) {
            self.set_board(board, cx);
        }
    }

    pub fn set_layout(&mut self, n: usize, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.set_layout(n);
        self.focus_home(cx);
        self.changed(cx);
    }

    /// A divider let go of (board.rs): kept where it was dropped.
    pub fn set_split(&mut self, board: usize, layout: usize, split: crate::state::Split, share: f32, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.set_split(board, layout, split, share);
        self.changed(cx);
    }

    pub fn clear_board(&mut self, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.clear_board(self.state.board);
        self.changed(cx);
    }

    pub fn set_auto_tile(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.auto_tile = on;
        self.changed(cx);
    }

    /// The window's scale, in percent (scale.rs): held to the steps, and
    /// applied by the root view as it hears of the change.
    pub fn set_ui_scale(&mut self, pct: u16, cx: &mut Context<Self>) {
        let pct = crate::scale::snap(pct);
        if self.frozen || pct == self.state.ui_scale {
            return;
        }
        self.state.ui_scale = pct;
        self.changed(cx);
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.sidebar.pinned = !self.state.sidebar.pinned;
        self.changed(cx);
    }

    /// Current helpers under chats that are listed on this board.
    pub fn sidebar_helper_count(&self, board: usize, cx: &App) -> usize {
        if !self.core_up(cx) || !self.helpers_known() {
            return 0;
        }
        self.helpers
            .iter()
            .filter(|h| h.tab().is_some())
            .filter_map(|h| h.top.as_deref().or(h.parent.as_deref()))
            .filter(|id| self.state.find(id).is_some_and(|chat| chat.board == board))
            .count()
    }

    pub fn toggle_folder(&mut self, folder_id: &str, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.toggle_folder(folder_id);
        self.changed(cx);
    }

    /// A row's click.
    pub fn show_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        let place = self.place(id, cx);
        self.edit_board(cx, |w, cx| {
            if w.frozen {
                return;
            }
            w.state.show_chat(place);
            w.focus_home(cx);
            w.changed(cx);
        });
    }

    /// A notification's click, or the host's `ui://open-chat`.
    pub fn open_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        let loaded = self.loaded;
        let board = self.state.find(id).map(|c| c.board);
        let place = self.place(id, cx);
        self.edit_board(cx, |w, cx| {
            if w.frozen {
                return;
            }
            if !loaded || !w.loaded {
                w.pending_open = Some(place);
                return;
            }
            w.pending_open = None;
            let Some(board) = board else { return };
            w.state.set_board(board);
            w.state.open_chat(&place);
            w.focus_request = Some(place);
            w.changed(cx);
        });
    }

    pub fn put(&mut self, pane: usize, id: impl Into<crate::state::Place>, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        let place = id.into();
        self.state.put(pane, &place);
        self.focus_request = Some(place);
        self.changed(cx);
    }

    /// A chat sent to a pane: a button of its row's menu, or carried there
    /// with the mouse (carry.rs).
    pub(crate) fn send(&mut self, pane: usize, place: crate::state::Place, cx: &mut Context<Self>) {
        if self.frozen || !self.state.send(pane, &place) {
            return;
        }
        self.focus_request = Some(place);
        self.changed(cx);
    }

    /// The row's menu's "+": one pane more, with the chat in it.
    pub(crate) fn add_pane(&mut self, place: crate::state::Place, cx: &mut Context<Self>) {
        if self.frozen || self.state.add_pane(&place).is_none() {
            return;
        }
        self.focus_request = Some(place);
        self.changed(cx);
    }

    pub fn swap(&mut self, a: usize, b: usize, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.swap(a, b);
        self.focus_home(cx);
        self.changed(cx);
    }

    pub fn unseat(&mut self, pane: usize, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        self.state.unseat(pane);
        self.focus_home(cx);
        self.changed(cx);
    }

    /// "To board" on the peek.
    pub fn to_board(&mut self, id: impl Into<crate::state::Place>, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        let place = id.into();
        self.state.to_board(&place);
        self.focus_request = Some(place);
        self.changed(cx);
    }

    /// Esc, or the peek's Close: false when nothing was up.
    pub fn close_peek(&mut self, cx: &mut Context<Self>) -> bool {
        if self.frozen || self.state.peek.take().is_none() {
            return false;
        }
        self.focus_home(cx);
        self.changed(cx);
        true
    }

    pub(crate) fn focus_terminal(&mut self, id: &str, cx: &mut Context<Self>) {
        let place = self.place(id, cx);
        self.edit_board(cx, |w, cx| {
            if w.state.peek.is_none()
                && let Some(pane) = w.state.pane_of(place)
            {
                w.set_active_pane(pane, cx);
            }
        });
    }

    /// The pane a click or a key put the keyboard in. Not while the list is
    /// frozen for an update: the chat that is active is written with it.
    pub fn set_active_pane(&mut self, pane: usize, cx: &mut Context<Self>) {
        if !self.frozen && self.state.active_pane != pane {
            self.state.activate_pane(pane);
            self.changed(cx);
        }
    }

    /// Ctrl+digit: false when it means nothing here, and the terminal takes
    /// the key.
    pub fn digit(&mut self, digit: usize, cx: &mut Context<Self>) -> bool {
        if self.frozen {
            // Taken, so it is not typed into the terminal either.
            return true;
        }
        let layout = self.state.layout();
        if digit == 0 || (layout > 1 && digit > layout) {
            return false;
        }
        if layout == 1
            && let Some(target @ crate::identity::Target::Docker(_)) = self.state.focus_target()
        {
            let Some(owner) = crate::target_models(&target, cx) else {
                return false;
            };
            if owner.workspace.read(cx).state.sidebar.folded {
                return false;
            }
            let Some(id) = owner.workspace.read(cx).state.numbered(self.state.board).get(digit - 1).cloned() else {
                return false;
            };
            let place = crate::state::Place::new(&target, &id);
            self.state.show_chat(&place);
            self.focus_request = Some(place);
        } else {
            if layout == 1 && self.state.sidebar.folded && cx.global::<crate::Targets>().0.len() > 1 {
                return false;
            }
            let chat = self.state.digit(digit);
            if layout == 1 && chat.is_none() {
                return false;
            }
            self.focus_request = chat;
        }
        self.changed(cx);
        true
    }

    /// Alt+digit (state.rs `toggle_peek`): false when it means nothing
    /// here, and the terminal takes the key. The keyboard goes as a click
    /// on the chat's row sends it: to the peek's frame, so Esc closes it
    /// until its terminal is clicked or typed in.
    pub fn peek_pane(&mut self, digit: usize, cx: &mut Context<Self>) -> bool {
        if self.frozen {
            return true;
        }
        if self.state.toggle_peek(digit).is_none() {
            return false;
        }
        self.focus_home(cx);
        self.changed(cx);
        true
    }

    /// Same order and same live status for the count and the shortcut,
    /// even if the currently focused pane has lost its own connection.
    pub(crate) fn waiting(&self, cx: &App) -> Vec<(crate::state::Place, usize)> {
        let own = self.host.binding().target;
        let mut waiting = Vec::new();
        for (_, models) in &cx.global::<crate::Targets>().0 {
            let target = models.host.binding().target;
            let ws = if target == own { self } else { models.workspace.read(cx) };
            if ws.core_up(cx) {
                waiting.extend(ws.state.waiting(&target, |c| ws.shown_status(c, cx) == Status::Waiting || ws.asks(&c.id)));
            }
        }
        waiting
    }

    /// The chats shown waiting. One that goes on with a question is counted as
    /// what it does.
    pub(crate) fn waiting_count(&self, cx: &App) -> usize {
        self.waiting(cx).iter().filter(|(place, _)| self.question_of(place, cx).is_none_or(|(_, waits)| waits)).count()
    }

    /// How many questions the chats have for the person, across all connected
    /// targets: as many as the list shows beside them, whether they wait for
    /// the answer or go on meanwhile.
    pub(crate) fn questions(&self, cx: &App) -> usize {
        self.waiting(cx).iter().filter_map(|(place, _)| self.question_of(place, cx)).map(|(n, _)| n).sum()
    }

    /// The questions of a chat's report, and whether it is shown waiting. One
    /// that says no number and waits has none beside its status.
    fn question_of(&self, place: &crate::state::Place, cx: &App) -> Option<(usize, bool)> {
        let of = |ws: &Workspace| {
            let chat = ws.state.find(place.id())?;
            let question = ws.live.get(&chat.id)?.question.as_ref()?;
            let waits = ws.shown_status(chat, cx) == Status::Waiting;
            Some(((question.count as usize).max(usize::from(!waits)), waits))
        };
        if place.target() == self.host.binding().target {
            of(self)
        } else {
            of(crate::target_models(&place.target(), cx)?.workspace.read(cx))
        }
    }

    /// Ctrl+Shift+W.
    pub fn next_waiting(&mut self, cx: &mut Context<Self>) {
        let waiting = self.waiting(cx);
        self.edit_board(cx, |w, cx| {
            if !w.frozen
                && let Some(place) = w.state.next_waiting(&waiting)
            {
                w.focus_request = Some(place);
                w.changed(cx);
            }
        });
    }

    /// A rename from the sidebar or a pane's menu: final.
    pub fn rename(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if self.frozen {
            return;
        }
        if self.state.set_name(id, name, NameSource::User) {
            self.changed(cx);
        }
    }

    /// A chat the new-chat dialog made, listed and seated where it will be
    /// seen (`WindowState::auto_place`).
    /// Return the refusal to the dialog or the orphan notice.
    pub fn add_chat(&mut self, folder: &str, chat: Chat, by_person: bool, cx: &mut Context<Self>) -> Result<Placed, String> {
        self.unfrozen()?;
        if let Some(why) = self.creation_wait(cx) {
            return Err(why);
        }
        let id = chat.id.clone();
        let n = self.state.folders.len();
        self.state.add_chat(folder, chat, by_person, || new_id("f", n));
        if self.board_owner(cx).is_some() {
            self.changed(cx);
        }
        self.place_chat(&id, cx).ok_or_else(|| "Could not place the chat on the shared board.".into())
    }

    /// Unlist at once, but hold the update's last write until the core replies.
    pub(crate) fn begin_delete(&mut self, scope: &crate::host::Attachment, id: &str, cx: &mut Context<Self>) -> Result<(), String> {
        if self.deleting.contains_key(id) {
            return Err("This chat is already being deleted.".into());
        }
        let chat = self.state.find(id).ok_or("This chat is no longer listed.")?;
        let deleting = DeletingChat {
            name: chat.name.clone(),
            given: chat.given_name().is_some(),
            board: chat.board,
            core: self.running_core(cx),
            epoch: self.core.read(cx).epoch(),
            interrupted: false,
        };
        self.admit()?;
        self.deleting.insert(id.to_owned(), deleting);
        self.remove_chat(id, cx);
        let id = id.to_owned();
        let answer = scope.call(dialogs_cmd::DELETE_SESSION, json!({ "id": id }));
        cx.spawn(async move |this, cx| {
            let error = answer.await.err();
            let _ = this.update(cx, |w, cx| w.finish_delete(id, error, cx));
        })
        .detach();
        Ok(())
    }

    fn finish_delete(&mut self, id: String, error: Option<String>, cx: &mut Context<Self>) {
        let Some(mut chat) = self.deleting.remove(&id) else { return };
        if let Some(error) = error {
            let helper = error.starts_with(&format!("{id} {HELD_AS_HELPER};"));
            let changed = !self.core_up(cx) || self.core.read(cx).epoch() != chat.epoch;
            // Host::call also returns the transport's errors as strings, and
            // those can arrive before the link publishes its new state.
            let disconnected = matches!(error.as_str(), "the core stopped" | "the core is not running" | "the core is not reachable")
                || error.starts_with("the core is not reachable: ");
            if !helper && (changed || disconnected) {
                log::warn!("the reply to deleting {id} was lost: {error}");
                chat.interrupted = true;
                self.deleting.insert(id, chat);
                // A second delete would run cleanup early if the first left
                // Claude Code finishing a worktree removal.
                self.drop_interrupted_deletes(cx);
            } else {
                let reason = if helper { "the session stays with its helper." } else { &error };
                self.delete_errors.push(format!("Could not delete \"{}\": {reason}", chat.name));
            }
        }
        // A refusal leaves the row off the list. Dropping its known ID lets
        // the next orphan scan offer a session still running on its own.
        self.tell_names(cx);
        cx.notify();
        self.release(cx);
    }

    fn running_core(&self, cx: &App) -> Option<CoreId> {
        let link = self.core.read(cx).link();
        link.core.as_ref().filter(|_| link.state == LinkState::Up).map(CoreId::of)
    }

    fn drop_interrupted_deletes(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.running_core(cx) else { return };
        let before = self.deleting.len();
        // With no identity from the original call, keep its ID known for
        // this window's run. A new link revision can be the same process.
        self.deleting.retain(|_, chat| !chat.interrupted || chat.core.as_ref().is_none_or(|asked| *asked == core));
        if self.deleting.len() != before {
            cx.notify();
        }
    }

    pub(crate) fn known_chat_ids(&self) -> impl Iterator<Item = &String> {
        self.state.chats().map(|c| &c.id).chain(self.deleting.keys())
    }

    /// Take a chat off every board and out of the list.
    pub fn remove_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        self.unlist(id, cx);
    }

    /// The row listed for a helper opened as a chat, taken off again where
    /// the core did not settle its opening: frozen or not, as the opening
    /// was let through before the list froze (`admit`), and the list's last
    /// write waits for this.
    pub fn unlist_promoted(&mut self, id: &str, cx: &mut Context<Self>) {
        self.unlist(id, cx);
    }

    fn unlist(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.delete_chat(id) {
            if let Some(owner) = self.board_owner(cx) {
                let place = self.place(id, cx);
                owner.update(cx, |w, cx| {
                    if w.loaded {
                        w.state.evict(place);
                        w.changed(cx);
                    } else {
                        w.pending_evictions.insert(place);
                    }
                });
            }
            self.live.remove(id);
            self.ended.remove(id);
            self.attachment_notices.remove(id);
            self.changed(cx);
        }
    }

    /// The keyboard goes back to the terminal it belongs in.
    pub(crate) fn focus_home(&mut self, cx: &mut Context<Self>) {
        self.edit_board(cx, |w, cx| {
            w.focus_request = w.state.home_chat().cloned();
            cx.notify();
        });
    }

    pub(crate) fn place_chat(&mut self, id: &str, cx: &mut Context<Self>) -> Option<Placed> {
        if self.frozen {
            return None;
        }
        let place = self.place(id, cx);
        self.edit_board(cx, |w, cx| {
            if w.frozen || !w.loaded {
                return None;
            }
            let placed = w.state.auto_place(&place);
            w.focus_request = Some(place);
            w.changed(cx);
            Some(placed)
        })
    }

    // ------------------------------------------------------------- sessions

    /// The person chose full access after a guest core refused this chat's
    /// sandbox. Keep the saved thread and account for the retry.
    pub(crate) fn choose_codex_full_access(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), Why> {
        self.unfrozen()?;
        let spec = self.spec_of(id, cx)?;
        if !self.state.session_paths.is_guest() || spec.provider != Provider::Codex {
            return Err("This choice is for a Codex chat in a Docker environment.".into());
        }
        let chat = self.state.find_mut(id).ok_or("This chat is no longer listed.")?;
        (chat.sandbox, chat.network) = (Some("danger-full-access".into()), false);
        self.changed(cx);
        Ok(())
    }

    /// The session a chat's pane starts or reattaches to, as the page's
    /// `startSession` asked for it; the reason when it cannot yet.
    pub fn spec_of(&self, id: &str, cx: &App) -> Result<SessionSpec, Why> {
        if let Some(reason) = self.list_wait() {
            return Err(reason);
        }
        let chat = self.state.find(id).ok_or_else(|| "This chat is no longer listed.".to_string())?;
        let folder = self.state.folder_of(id).map(|f| f.path.clone()).unwrap_or_default();
        let Some(accounts) = &self.accounts else {
            // While Luna's settings do not read there is no list to wait for.
            let unread = crate::banner::settings_said(self.core.read(cx));
            return Err(unread.unwrap_or_else(|| "Waiting for the list of accounts: the session starts once it has come.".into()));
        };
        let Some(account) = accounts.iter().find(|a| a.provider == chat.provider && a.name == chat.account) else {
            return Err(format!(
                "The {} account \"{}\" is not one Luna knows, so the session cannot start.",
                provider_label(chat.provider),
                chat.account
            ));
        };
        let mut spec = spec_for(self.state.session_paths, chat, &folder, &account.path);
        // An adopted orphan's first start attaches to the session it was
        // adopted for, or starts nothing: one gone since, or another under
        // its id, is not started in its place.
        if let Some(start) = &chat.adopt {
            spec.args["attach"] = json!(start);
        }
        // For the CLI's Ctrl+G. The setting names a program of This PC.
        if self.prefs_taken && !self.state.session_paths.is_guest() {
            spec.args["editor"] = json!(self.prefs.editor);
        }
        Ok(spec)
    }

    /// The account path a chat runs on, when known.
    fn account_path(&self, chat: &Chat) -> Option<String> {
        self.accounts.as_ref()?.iter().find(|a| a.provider == chat.provider && a.name == chat.account).map(|a| a.path.clone())
    }

    fn core_up(&self, cx: &App) -> bool {
        self.core.read(cx).link().state == LinkState::Up
    }

    /// The status a row or a pane shows for `chat`: the core's lifecycle
    /// record of it where it has one, else what it did last, while the core
    /// is up to say; `NoCore` while it is not, since whatever it was
    /// doing may have ended with the core. A chat at rest whose last report
    /// asks something waits for the person; one at work stays so, the question
    /// a mark beside it (`Live::question_tag`).
    pub fn shown_status(&self, chat: &Chat, cx: &App) -> Status {
        if !self.core_up(cx) {
            return Status::NoCore;
        }
        match self.lives.get(&chat.id).copied().unwrap_or(chat.status) {
            Status::Resting if self.asks(&chat.id) => Status::Waiting,
            status => status,
        }
    }

    /// The person has dealt with what `id`'s last report asks.
    pub(crate) fn clear_question(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(question) = self.live.get_mut(id).and_then(|live| live.question.take()) else { return };
        cx.notify();
        let answer = self.host.call(cmd::CLEAR_QUESTION, json!({ "id": id, "key": question.key }));
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = answer.await {
                    log::warn!("clear_question: {e}");
                }
            })
            .detach();
    }

    pub(crate) fn asks(&self, id: &str) -> bool {
        self.live.get(id).is_some_and(|live| live.question.is_some())
    }

    /// The core's lifecycle record of each session, as a status by chat id
    /// (the power state's, taken by the status bar): shown in place of the
    /// chat's own where there is one, as the bar's counts go by it.
    pub fn set_lives(&mut self, lives: HashMap<String, Status>, cx: &mut Context<Self>) {
        if lives != self.lives {
            self.lives = lives;
            cx.notify();
        }
    }

    /// The session of `id` runs no more: only what its last report asks is left.
    fn rest(&mut self, id: &str) {
        let question = self.live.remove(id).and_then(|live| live.question);
        if question.is_some() {
            self.live.insert(id.to_owned(), Live { question, ..Live::default() });
        }
    }

    /// A report's question is told once, by this window or the next, whether the
    /// chat's session still runs or not. One a guest's budget holds back is told
    /// by a later look. Whether it was told now.
    fn tell_question(&mut self, at: Listed, cx: &App) -> bool {
        let chat = self.state.listed(at);
        let asks = self.live.get(&chat.id).and_then(|live| live.question.clone());
        let Some(q) = asks.filter(|q| !q.tell.is_empty() && chat.question_told.as_ref() != Some(&q.tell)) else { return false };
        let (title, body) = question_notice(&q, provider_label(chat.provider), &self.notice_name(chat));
        let id = chat.id.clone();
        if !self.on_notice(title, body, Some(id), cx) {
            return false;
        }
        self.state.listed_mut(at).question_told = Some(q.tell);
        true
    }

    /// The session ended (`pty://exit`, of the generation its pane runs,
    /// models.rs): the chat rests, and a pane showing it again starts it
    /// anew. A look asked before it says nothing of the session now.
    pub fn on_exit(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.state.find(id).is_none() {
            return;
        }
        *self.exits.entry(id.to_owned()).or_default() += 1;
        self.announced.remove(id);
        self.ended.insert(id.to_owned());
        self.rest(id);
        if let Some(c) = self.state.find_mut(id)
            && c.status != Status::Resting
        {
            c.status = Status::Resting;
            self.changed(cx);
        } else {
            cx.notify();
        }
    }

    /// Whether `id` has exits counted, and a wait told.
    #[cfg(test)]
    pub(crate) fn kept_of(&self, id: &str) -> (bool, bool) {
        (self.exits.contains_key(id), self.announced.contains(id))
    }

    /// Whether `id`'s session ended since its pane started it; taken, so the
    /// next pane starts it anew.
    pub(crate) fn take_ended(&mut self, id: &str) -> bool {
        self.ended.remove(id)
    }

    pub(crate) fn attachment_left_board(&mut self, id: String, message: &str, cx: &App) {
        if self.state.find(&id).is_some() {
            self.attachment_notices.insert(id.clone());
        }
        self.show_notice(message.into(), String::new(), Some(id), cx);
    }

    pub(crate) fn take_attachment_notice(&mut self, id: &str) -> bool {
        self.attachment_notices.remove(id)
    }

    /// Only This PC issues OS notices. A guest wait is derived here
    /// from a known chat in an admitted poll, never a guest toast command.
    /// Whether it was shown.
    pub fn on_notice(&mut self, title: String, body: String, chat_id: Option<String>, cx: &App) -> bool {
        let origin = self.host.binding();
        if !self.host.attachment_current() {
            return false;
        }
        if origin.target != crate::identity::Target::ThisPc {
            // Alternating polls may report a new wait every few seconds.
            // Keep the budget with this catalog across reader replacements.
            let now = cx.background_executor().now();
            if self.last_guest_notice.is_some_and(|at| now.duration_since(at) < Duration::from_secs(30)) {
                return false;
            }
            self.last_guest_notice = Some(now);
        }
        self.show_notice(title, body, chat_id, cx);
        true
    }

    /// A chat's name as a notification says it: a guest's cut short, and
    /// without what could make it read as other words.
    fn notice_name(&self, chat: &Chat) -> String {
        if !self.host.session_paths().is_guest() {
            return chat.name.clone();
        }
        chat.name
            .chars()
            .filter(|c| !c.is_control() && !matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            .take(80)
            .collect()
    }

    /// The notification of a core's request to the person
    /// (dialogs/approval.rs), which shows with the window hidden to the tray.
    /// A guest's has a budget of its own, so that a chat's wait told just
    /// before does not use it up.
    pub(crate) fn approval_notice(&mut self, settings: bool, cx: &App) {
        if self.host.session_paths().is_guest() {
            let now = cx.background_executor().now();
            if self.last_guest_approval.is_some_and(|at| now.duration_since(at) < Duration::from_secs(30)) {
                return;
            }
            self.last_guest_approval = Some(now);
        }
        let (title, body) = crate::approval_words(settings);
        self.show_notice(title.into(), body.into(), None, cx);
    }

    fn show_notice(&self, title: String, body: String, chat_id: Option<String>, cx: &App) {
        let origin = self.host.binding();
        let Some((_, native)) = cx.global::<crate::Targets>().0.first() else { return };
        if native.host.binding().target != crate::identity::Target::ThisPc {
            return;
        }
        let paths = self.host.session_paths();
        let title = crate::target_text(&origin.target, paths.display_message(&title).into_owned(), cx);
        let notice =
            Notice { origin, title, body: paths.display_message(&body).into_owned(), chat_id, sound: self.prefs.sound, review: false };
        if let Err(e) = native.host.notify(notice) {
            log::warn!("notify: {e}");
        }
    }

    /// There is a chat to look at: the list has come, the core is up and a
    /// chat has an account Luna knows.
    fn lookable(&self, cx: &App) -> bool {
        self.loaded && self.core_up(cx) && self.state.chats().any(|c| self.account_path(c).is_some())
    }

    /// The wait before the next look: `EVERY`, or `HIDDEN_EVERY` once the
    /// window has been hidden to the tray for `HIDDEN_AFTER`.
    fn every(&self, cx: &App) -> Duration {
        match self.hidden_since {
            Some(at) if cx.background_executor().now().duration_since(at) >= HIDDEN_AFTER => HIDDEN_EVERY,
            _ => EVERY,
        }
    }

    /// Arms the next look, unless one is armed or under way, or an update's
    /// last write waits for the one under way (`settle`), or there is
    /// nothing to look at: then no timer runs (one armed before the last
    /// chat to look at went is let go), and what makes a chat lookable (the
    /// list, the accounts, the core, a chat added) looks.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        if !self.lookable(cx) {
            self._poll = None;
            return;
        }
        if self._poll.is_some() || self.polling || !self.settling.is_empty() {
            return;
        }
        let wait = self.every(cx);
        self._poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this._poll = None;
                this.poll(cx);
            });
        }));
    }

    /// Whether the next look waits armed, for the tests.
    #[cfg(test)]
    pub(crate) fn look_armed(&self) -> bool {
        self._poll.is_some()
    }

    /// The window was hidden to the tray or shown (`desktop::Shown`): shown
    /// again, the sessions are looked at now, not at the slow tick's end.
    fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        match (hidden, self.hidden_since) {
            (true, None) => self.hidden_since = Some(cx.background_executor().now()),
            (false, Some(_)) => {
                self.hidden_since = None;
                self.poll(cx);
            }
            _ => {}
        }
    }

    /// Tells the core every chat's name and board (`chat_names`), as the
    /// page's bridge did, for list names and group filters, and whose name the
    /// person gave (`Chat::given_name`), as the log takes no other. Only what differs from the last told, and
    /// once the list has come: the names sent replace the core's, and an
    /// empty list sent before it would take every name away. One the core
    /// did not take is told at the next change, or to the next core.
    fn tell_names(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || !self.core_up(cx) {
            return;
        }
        let mut names: serde_json::Map<String, Value> = self.state.chats().map(|c| (c.id.clone(), json!(c.name))).collect();
        let mut groups: serde_json::Map<String, Value> = self.state.chats().map(|c| (c.id.clone(), json!(c.board))).collect();
        for (id, chat) in &self.deleting {
            names.insert(id.clone(), json!(chat.name));
            groups.insert(id.clone(), json!(chat.board));
        }
        let listed = self.state.chats().filter(|c| c.given_name().is_some()).map(|c| c.id.as_str());
        let mut given: Vec<&str> = listed.chain(self.deleting.iter().filter(|(_, c)| c.given).map(|(id, _)| id.as_str())).collect();
        given.sort_unstable();
        let args = json!({ "names": names, "groups": groups, "given": given });
        let key = args.to_string();
        if self.names_told.as_ref() == Some(&key) {
            return;
        }
        self.names_told = Some(key.clone());
        let scope = crate::host::Attachment::capture(&self.host);
        let epoch = self.names_epoch;
        let answer = scope.call(cmd::CHAT_NAMES, args);
        cx.spawn(async move |this, cx| {
            if let Err(e) = answer.await {
                log::warn!("chat_names: {e}");
                let _ = this.update(cx, |this, _| {
                    if this.names_epoch == epoch && this.names_told.as_ref() == Some(&key) {
                        this.names_told = None;
                    }
                });
            }
        })
        .detach();
    }

    /// One look at every chat with an account, unless one is under way or
    /// the core is not up. The answer is taken only for the core it was
    /// asked of, and for each chat only if its session did not exit since
    /// (`Fence`): an older one would put back a status, a draft or a session
    /// that is gone. A call that fails, or does not answer in
    /// `POLL_TIMEOUT`, says nothing: the next tick asks again.
    fn poll(&mut self, cx: &mut Context<Self>) {
        // Nor while an update's last write waits for the round under way:
        // the looks go on once it is made (`settled`).
        if !self.loaded || self.polling || !self.settling.is_empty() || !self.core_up(cx) {
            return;
        }
        // A round asked now replaces the one the timer waits for: the next
        // is armed as this one ends (`schedule`).
        self._poll = None;
        let asked: Vec<(String, String)> =
            self.state.chats().filter_map(|c| self.account_path(c).map(|path| (c.id.clone(), path))).collect();
        // A chat deleted leaves the titles looked up, and its exits: only
        // here, between two rounds, as one under way tells its fence by them.
        let listed: HashSet<&str> = self.state.chats().map(|c| c.id.as_str()).collect();
        self.title_looked.retain(|id| listed.contains(id.as_str()));
        self.announced.retain(|id| listed.contains(id.as_str()));
        self.exits.retain(|id, _| listed.contains(id.as_str()));
        if asked.is_empty() {
            return;
        }
        self.rounds += 1;
        self.polling = true;
        let fence = Fence { epoch: self.core.read(cx).epoch(), exits: self.exits.clone() };
        let chats: Vec<Value> = asked.iter().map(|(id, path)| json!({ "id": id, "accountPath": path })).collect();
        let scope = crate::host::Attachment::capture(&self.host);
        let answer = scope.call(cmd::SESSIONS_META, json!({ "chats": chats }));
        cx.spawn(async move |this, cx| {
            let timeout = cx.background_executor().timer(POLL_TIMEOUT);
            let answer = match futures::future::select(answer, timeout).await {
                futures::future::Either::Left((answer, _)) => answer,
                futures::future::Either::Right(_) => Err(format!("no answer in {} s", POLL_TIMEOUT.as_secs())),
            };
            let looks = answer.and_then(|v| serde_json::from_value::<Vec<Look>>(v).map_err(|e| e.to_string()));
            let titles = this
                .update(cx, |this, cx| {
                    this.polling = false;
                    let titles = match looks {
                        Ok(looks) => this.apply(&asked, &fence, looks, cx),
                        // The core went as it was asked: the next round asks
                        // the one there is.
                        Err(e) if e == crate::host::Attachment::CHANGED => Vec::new(),
                        Err(e) => {
                            log::warn!("sessions_meta: {e}");
                            Vec::new()
                        }
                    };
                    if titles.is_empty() {
                        this.check_settled(cx);
                    } else {
                        this.titles += 1;
                    }
                    this.schedule(cx);
                    titles
                })
                .unwrap_or_default();
            if titles.is_empty() {
                return;
            }
            for (id, ask) in titles {
                let answer = scope.call(cmd::SAVED_TITLE, ask);
                if let Ok(Ok(saved)) = answer.await.map(serde_json::from_value::<Option<SavedTitle>>)
                    && let Some(saved) = saved
                {
                    let source = if saved.renamed { NameSource::Rename } else { NameSource::Cli };
                    let _ = this.update(cx, |this, cx| {
                        if scope.ensure_current().is_ok() && this.state.set_name(&id, &saved.title, source) {
                            this.changed(cx);
                        }
                    });
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.titles -= 1;
                this.check_settled(cx);
            });
        })
        .detach();
    }

    /// Each chat's look, all at once: the saved titles to look up after come
    /// back. Nothing of it is taken once the core it was asked of is gone,
    /// nor of a chat whose session exited since it was asked (`fence`).
    pub(crate) fn apply(
        &mut self,
        asked: &[(String, String)],
        fence: &Fence,
        looks: Vec<Look>,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Value)> {
        if !self.core_up(cx) || self.core.read(cx).epoch() != fence.epoch {
            return Vec::new();
        }
        let mut by: HashMap<String, Look> = looks.into_iter().map(|l| (l.id.clone(), l)).collect();
        let (mut changed, mut redraw) = (false, false);
        let mut titles = Vec::new();
        // Good for the whole pass: it adds, moves and removes no chat.
        let listed = self.state.places_by_id();
        for (id, path) in asked {
            let Some(&at) = listed.get(id) else { continue };
            let chat = self.state.listed(at).clone();
            if self.exits.get(id) != fence.exits.get(id) {
                continue;
            }
            let (meta, question) = by.remove(id).map_or((None, None), |look| (look.meta, look.question));
            let Some(meta) = meta else {
                // No live session: anything but resting would be a lie.
                self.announced.remove(id);
                if chat.status != Status::Resting {
                    self.state.listed_mut(at).status = Status::Resting;
                    changed = true;
                }
                let live = question.map(|q| Live { question: Some(q), ..Live::default() });
                if self.live.get(id) != live.as_ref() {
                    self.live.remove(id);
                    self.live.extend(live.map(|live| (id.clone(), live)));
                    redraw = true;
                }
                changed |= self.tell_question(at, cx);
                titles.extend(self.title_to_look(&chat, path));
                continue;
            };
            // A live session its CLI has left nothing on disk for yet answers
            // its record's status alone, with no title, prompt or session id:
            // its name is looked for as a resting chat's is.
            if meta.title.is_none() && meta.first_prompt.is_none() && meta.session_id.is_none() {
                titles.extend(self.title_to_look(&chat, path));
            }
            // The CLI's own title, a rename or the one it made up; the
            // opening prompt only until that exists.
            if let Some(title) = meta.title.as_deref().filter(|t| !t.trim().is_empty()) {
                let source = if meta.title_renamed { NameSource::Rename } else { NameSource::Cli };
                changed |= self.state.listed_mut(at).set_name(title, source);
            } else if let Some(prompt) = meta.first_prompt.as_deref() {
                changed |= self.state.listed_mut(at).set_name(prompt, NameSource::Prompt);
            }
            let paths = self.state.session_paths;
            let cwd = meta.cwd.filter(|cwd| paths.valid_reported_cwd(cwd));
            let live = Live {
                context: meta.context,
                context_auto_compact: meta.context_auto_compact,
                to_compact: meta.context_to_compact,
                draft: meta.draft,
                held: meta.held,
                prompt_hidden: meta.prompt_hidden,
                question: meta.question,
                cwd: cwd.clone(),
            };
            if self.live.get(id) != Some(&live) {
                self.live.insert(id.clone(), live);
                redraw = true;
            }
            let next = Status::of(meta.status.as_deref());
            // A wait is told once, however its status was shown meanwhile.
            if next != Status::Waiting {
                self.announced.remove(id);
            } else if self.announced.insert(id.clone()) {
                let name = self.notice_name(self.state.listed(at));
                self.on_notice(
                    format!("{} is waiting", provider_label(chat.provider)),
                    format!("\u{201c}{name}\u{201d} needs your input"),
                    Some(id.clone()),
                    cx,
                );
            }
            changed |= self.tell_question(at, cx);
            let c = self.state.listed_mut(at);
            if next != c.status {
                c.status = next;
                changed = true;
            }
            // Where the CLI's own worktree is, to resume in.
            if let Some(cwd) = cwd.filter(|cwd| is_worktree(paths, chat.provider, cwd) && c.worktree_path.as_ref() != Some(cwd)) {
                c.worktree_path = Some(cwd);
                changed = true;
            }
            if let Some(session) = meta.session_id.filter(|s| c.session_id.as_ref() != Some(s)) {
                c.session_id = Some(session);
                changed = true;
            }
            if c.provider == Provider::Codex
                && let Some(model) = meta.model.filter(|m| c.model_seen.as_ref() != Some(m))
            {
                c.model_seen = Some(model);
                changed = true;
            }
        }
        if changed {
            self.changed(cx);
        } else if redraw {
            cx.notify();
        }
        titles
    }

    /// The saved title to look up for `chat` (`saved_title`), once a chat:
    /// one with a session id and a name it may still lose.
    fn title_to_look(&mut self, chat: &Chat, path: &str) -> Option<(String, Value)> {
        let session = chat.session_id.as_ref().filter(|_| chat.name_source != Some(NameSource::User))?;
        if !self.title_looked.insert(chat.id.clone()) {
            return None;
        }
        let provider = if chat.provider == Provider::Claude { "claude" } else { "codex" };
        Some((chat.id.clone(), json!({ "provider": provider, "accountPath": path, "sessionId": session })))
    }
}

/// Writes what the state holds back, as the app quits (lib.rs).
pub fn flush(cx: &mut App) {
    if let Some(targets) = cx.try_global::<crate::Targets>() {
        for (_, models) in targets.0.clone() {
            models.workspace.update(cx, |w, cx| w.flush_now(cx));
        }
        return;
    }
    if let Some(ws) = cx.try_global::<Current>().and_then(|c| c.0.upgrade()) {
        ws.update(cx, |w, cx| w.flush_now(cx));
    }
}

/// The app is to quit: once the workspace's state is written
/// (`Workspace::quit`), at once where there is no workspace.
pub fn quit(cx: &mut App) {
    match cx.try_global::<Current>().and_then(|c| c.0.upgrade()) {
        Some(ws) => ws.update(cx, |w, cx| w.quit(cx)),
        None => cx.quit(),
    }
}

/// An id for something new: `prefix`, the time and a count.
pub fn new_id(prefix: &str, n: usize) -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    format!("{prefix}{ms:x}{n:x}")
}

pub fn provider_label(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
    }
}

/// `cwd` is a worktree the chat's CLI made: Claude Code's under
/// `.claude/worktrees/`, Codex's `worktrees/<4 hex>/<name>`.
pub(crate) fn is_worktree(paths: crate::SessionPaths, provider: Provider, cwd: &str) -> bool {
    let parts: Vec<String> = cwd
        .split(|c| paths.separator(c))
        .filter(|p| !p.is_empty())
        .map(|part| if paths.is_guest() { part.to_owned() } else { part.to_lowercase() })
        .collect();
    match provider {
        Provider::Claude => {
            parts.windows(2).any(|w| w[0] == ".claude" && w[1] == "worktrees") && parts.last().is_some_and(|l| l != "worktrees")
        }
        Provider::Codex => {
            let n = parts.len();
            n >= 3 && parts[n - 3] == "worktrees" && parts[n - 2].len() == 4 && parts[n - 2].chars().all(|c| c.is_ascii_hexdigit())
        }
    }
}

/// The name `claude --worktree <name>` knows `path` by, when it is a
/// worktree Claude Code made right in `folder`.
fn claude_worktree_name(paths: crate::SessionPaths, folder: &str, path: Option<&str>) -> Option<String> {
    let sep = |c| paths.separator(c);
    let path = path?.trim_end_matches(sep);
    let (root, name) = path.rsplit_once(sep)?;
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if paths.is_guest() {
        let project = root.strip_suffix("/.claude/worktrees")?;
        return (ok && paths.same(project, folder)).then(|| name.to_owned());
    }
    let root = root.strip_suffix("worktrees")?.trim_end_matches(sep);
    let root = root.strip_suffix(".claude")?.trim_end_matches(sep);
    let norm = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    (ok && norm(root) == norm(folder)).then(|| name.to_owned())
}

/// The folder a Claude Code worktree at `cwd` was made in
/// (`<folder>/.claude/worktrees/<name>`): its chat's, which resumes it there.
pub(crate) fn claude_worktree_folder(paths: crate::SessionPaths, cwd: &str) -> Option<String> {
    let sep = |c| paths.separator(c);
    let path = cwd.trim_end_matches(sep);
    let (root, _) = path.rsplit_once(sep)?;
    let root = root.strip_suffix("worktrees")?.trim_end_matches(sep);
    let root = root.strip_suffix(".claude")?.trim_end_matches(sep);
    (!root.is_empty() && claude_worktree_name(paths, root, Some(path)).is_some()).then(|| root.to_owned())
}

/// The session spec of a chat in `folder` on the account at `account`: the
/// page's `startSession`, without the handoff 0.20 cut.
pub fn spec(chat: &Chat, folder: &str, account: &str) -> SessionSpec {
    spec_for(crate::SessionPaths::ThisPc, chat, folder, account)
}

/// A setting not picked goes as empty or null: the core passes no flag for it
/// (pty/start.rs).
fn spec_for(paths: crate::SessionPaths, chat: &Chat, folder: &str, account: &str) -> SessionSpec {
    let wt_path = chat.worktree_path.as_deref().filter(|p| !p.is_empty());
    match chat.provider {
        Provider::Claude => {
            let name = if chat.worktree { claude_worktree_name(paths, folder, wt_path) } else { None };
            SessionSpec {
                id: chat.id.clone(),
                provider: Provider::Claude,
                start: cmd::ENSURE_CLAUDE_SESSION,
                args: json!({
                    "id": chat.id,
                    "folder": if name.is_some() { folder } else { wt_path.unwrap_or(folder) },
                    "accountPath": account,
                    "model": chat.model.as_deref().unwrap_or_default(),
                    "effort": chat.effort,
                    "permissionMode": chat.perm.as_deref().unwrap_or_default(),
                    "worktree": chat.worktree && (wt_path.is_none() || name.is_some()),
                    "worktreeName": name,
                    "resume": chat.session_id,
                    "tools": chat.tools,
                    "readOnly": chat.read_only,
                    "agent": chat.agent,
                }),
            }
        }
        Provider::Codex => SessionSpec {
            id: chat.id.clone(),
            provider: Provider::Codex,
            start: cmd::ENSURE_CODEX_SESSION,
            args: json!({
                "id": chat.id,
                "folder": wt_path.unwrap_or(folder),
                "worktree": chat.worktree && wt_path.is_none(),
                "accountPath": account,
                "model": chat.model,
                "effort": chat.effort,
                "approval": chat.approval.as_deref().unwrap_or_default(),
                "approvalsReviewer": chat.reviewer,
                "sandbox": chat.sandbox.as_deref().unwrap_or_default(),
                "networkEnabled": chat.network,
                "resume": chat.session_id,
                "login": false,
                "tools": chat.tools,
                "trustFolder": chat.codex_trust,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktrees_are_told_by_each_clis_own_layout() {
        use crate::SessionPaths::{GuestLinux, ThisPc};
        assert!(is_worktree(ThisPc, Provider::Claude, "C:\\repo\\.claude\\worktrees\\fix"));
        assert!(is_worktree(ThisPc, Provider::Claude, "/repo/.Claude/worktrees/fix/"));
        assert!(!is_worktree(ThisPc, Provider::Claude, "/repo/src"));
        assert!(is_worktree(ThisPc, Provider::Codex, "C:\\acct\\worktrees\\1a2b\\repo"));
        assert!(!is_worktree(ThisPc, Provider::Codex, "C:\\acct\\worktrees\\zzzz\\repo"));
        assert_eq!(claude_worktree_name(ThisPc, "C:\\repo", Some("C:/repo/.claude/worktrees/fix-1")).as_deref(), Some("fix-1"));
        assert_eq!(claude_worktree_name(ThisPc, "C:\\other", Some("C:/repo/.claude/worktrees/fix-1")), None);
        assert_eq!(claude_worktree_folder(ThisPc, "C:\\repo\\.claude\\worktrees\\fix-1\\").as_deref(), Some("C:\\repo"));
        assert_eq!(claude_worktree_folder(ThisPc, "/repo/.claude/worktrees/fix-1").as_deref(), Some("/repo"));
        assert_eq!(claude_worktree_folder(ThisPc, "C:\\repo\\src"), None);
        assert_eq!(claude_worktree_folder(ThisPc, "C:\\repo\\.claude\\worktrees"), None);
        assert_eq!(claude_worktree_name(ThisPc, "C:\\repo", Some("C:/repo/src")), None);
        assert_eq!(claude_worktree_name(GuestLinux(1), "/Repo", Some("/repo/.claude/worktrees/fix-1")), None);
        assert!(!is_worktree(GuestLinux(1), Provider::Claude, r"/repo/.claude\worktrees\fix-1"));
    }

    #[test]
    fn drafts_read_as_the_page_tagged_them() {
        assert_eq!(Live { draft: true, ..Live::default() }.draft_tag().as_deref(), Some("draft"));
        assert_eq!(Live { draft: true, held: 2, ..Live::default() }.draft_tag().as_deref(), Some("draft · 2"));
        assert_eq!(Live { held: 1, ..Live::default() }.draft_tag().as_deref(), Some("1 held"));
        let hidden = Live { held: 2, prompt_hidden: true, ..Live::default() };
        assert_eq!(hidden.row_draft_tag().as_deref(), Some("2 · no prompt"));
        assert_eq!(hidden.draft_tag().as_deref(), Some("2 held"));
        assert_eq!(Live { held: 0, ..hidden }.row_draft_tag(), None);
        assert_eq!(Live::default().draft_tag(), None);
    }
}
