//! The canary: the first sessions on a version that has just become current,
//! watched for what the offline probe cannot see. A session whose CLI exits
//! with an error within `EARLY` of starting counts as a failure;
//! `ROLL_BACK_AT` failures among the first `WATCH` sessions trip it, and Luna
//! rolls back on its own to the version kept before (`cli.rs` `roll_back`),
//! turns the failed one away until a newer one is out, and says so in the log
//! and a desktop notice (ADR-0030). With nothing to go back to, the notice
//! says that instead and the version stays.
//!
//! An exit that says nothing of the version does not count, and gives its
//! watch to the next session: one whose last words name a cause outside the
//! CLI (`NOT_THE_VERSION`), and one Luna stopped itself (`session_stopped`).
//! A start Luna refuses (pty/folder.rs) never runs, so it is never watched.
//! Known causes, not "only exits after the CLI's startup succeeded": a
//! version that dies as it starts is the very thing this is for, and a pane's
//! CLI gives no sign of a finished startup both CLIs share.
//!
//! The window's update pass starts a canary for the version it makes current
//! (`fresh`, in the same write as the flip); the core starts and reaps the
//! sessions, counts them and rolls back. So the count lives in the tree's
//! one record (`cli/state.rs`), each change of it one write under its lock.

use crate::provider::Provider;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// In the test build only: a file of this name at the provider's root makes
/// each watched session a failure as it starts, for the live check of the
/// rollback.
const FORCE_FAIL: &str = "canary-fail";

/// How many sessions on a new version are watched.
pub(crate) const WATCH: u32 = 3;
/// How many of them failing roll the version back.
pub(crate) const ROLL_BACK_AT: usize = 2;
/// An exit with an error sooner than this after the start is a failure: a
/// CLI that cannot run its session at all, not one stopped after work.
const EARLY: Duration = Duration::from_secs(30);
/// How long after `EARLY` a session still running is taken to be: a pane's
/// exit is seen by a look once a second (pty/spawn.rs), so one gone just
/// inside `EARLY` is reaped, and judged by `session_ended`, by then.
const REAP_SLACK: Duration = Duration::from_secs(2);

/// The line a CLI writes as it gives up on a start for a cause outside
/// itself, by how that line begins, and the cause; each as it was seen
/// (docs/cli-compatibility.md). An exit that wrote one is the folder's doing,
/// not the version's. Claude Code 2.1.319 (stderr, in a pane and under `-p`)
/// and `codex exec` 0.167.0 (stderr) on `--worktree` outside a repository.
/// Codex's interactive start there is refused before it runs (pty/folder.rs),
/// so its own words are not needed.
const NOT_THE_VERSION: &[(&str, &str)] = &[
    ("Error: Can only use --worktree in a git repository, but ", "a worktree asked for outside a git repository"),
    ("Error: git command failed: fatal: not a git repository", "a worktree asked for outside a git repository"),
];

const SIGN_IN: &str = "a sign-in missing or expired";
const LIMIT: &str = "a usage limit";
const SERVICE: &str = "the network or the provider's service";
const ACCOUNT_REFUSED: &str = "the provider blocked the account";
const GUEST_SANDBOX: &str = "the Docker environment denied the Codex sandbox's user namespace";

/// What a CLI gives as the failure a turn ended on, for want of a sign-in,
/// of usage left, or of the network or the API: none of it the version's
/// doing, and each ends a session fast. Lowercase, a typographic apostrophe
/// read as a plain one; each as the binary carries it, Claude Code 2.1.325
/// and Codex 0.169.0 and 0.177.4 (docs/cli-compatibility.md). Read only in the failure
/// (`LastWords::failure`): a helper's is what its own stream said the turn
/// failed on (background/run.rs), a pane's the last line it printed, so
/// such words further up (a reconnect it got past, a prompt) do not hide a
/// crash below them.
const OUTSIDE_ANYWHERE: &[(&str, &str)] = &[
    // Codex: "unexpected status 401 Unauthorized", its `error`.
    ("401 unauthorized", SIGN_IN),
    ("device code login is not enabled", SIGN_IN),
    // Claude Code: "Not logged in · Please run /login", "Session expired.
    // Please run /login to sign in again.", "Not logged in · Run /login",
    // "Invalid API key · Fix external API key", "Authentication required ·
    // Sign in again", "Authentication error · Try again".
    ("please run /login", SIGN_IN),
    ("not logged in", SIGN_IN),
    ("invalid api key", SIGN_IN),
    ("authentication required", SIGN_IN),
    ("authentication error", SIGN_IN),
    // Claude Code 2.1.356: "Failed to authenticate. API Error: 401 …".
    ("failed to authenticate. api error: 401", SIGN_IN),
    // Codex: "Your access token could not be refreshed. Please log out and
    // sign in again.", "… Please sign in again.".
    ("token could not be refreshed", SIGN_IN),
    ("sign in again", SIGN_IN),
    // Claude Code: "You've hit your session limit", "… · usage limit reached
    // · …", "Your credit balance is too low …". Codex: "You've hit your usage
    // limit.", "Quota exceeded. Check your plan and billing details."
    ("you've hit your session limit", LIMIT),
    ("you've hit your usage limit", LIMIT),
    ("usage limit reached", LIMIT),
    ("credit balance is too low", LIMIT),
    ("quota exceeded", LIMIT),
    // Claude Code: "Connection error.", "Request timed out.", "API Error:
    // 500 …", "… 529 … Overloaded". Codex: "error sending request",
    // "Reconnecting... waiting for network", "stream disconnected",
    // "exceeded retry limit, last status: …", "HTTP status server error".
    ("connection error", SERVICE),
    ("request timed out", SERVICE),
    ("api error: 5", SERVICE),
    // Claude Code 2.1.356: "API Error: Request rejected (429) · …".
    ("api error: request rejected (429)", SERVICE),
    ("overloaded", SERVICE),
    ("error sending request", SERVICE),
    ("waiting for network", SERVICE),
    ("stream disconnected", SERVICE),
    ("exceeded retry limit", SERVICE),
    ("http status server error", SERVICE),
];

/// The cause outside the CLI that a session's last words name: a line of
/// what it said that begins as one of `NOT_THE_VERSION`'s, or the failure it
/// gave holding one of `OUTSIDE_ANYWHERE`'s. `NOT_THE_VERSION`'s words
/// anywhere else (a prompt on the screen, a folder named so, a path in
/// another error) name nothing, and an exit beside them still counts; the
/// other words count only in the failure itself, not in what it said before
/// (a prompt, a reconnect it got past). Colors are taken out first. A pane's
/// screen keeps a line its width wrapped as one; a line broken before its
/// first words end is not known, and counts.
pub(crate) fn cause_outside(words: &LastWords) -> Option<&'static str> {
    let start = words.said.lines().map(without_escapes).find_map(|line| {
        let line = line.trim_start();
        NOT_THE_VERSION.iter().find(|(start, _)| line.starts_with(start)).map(|&(_, cause)| cause)
    });
    start.or_else(|| {
        let failure = without_escapes(words.failure.as_deref()?).to_lowercase().replace('\u{2019}', "'");
        if verification_refusal(&failure) {
            return Some(ACCOUNT_REFUSED);
        }
        OUTSIDE_ANYWHERE.iter().find(|(words, _)| failure.contains(words)).map(|&(_, cause)| cause)
    })
}

fn guest_sandbox_refusal(provider: Provider, guest: bool, words: &LastWords) -> Option<&'static str> {
    if !guest || provider != Provider::Codex {
        return None;
    }
    (words.failure.as_deref().is_some_and(guest_sandbox_thread_open) || words.namespace_bootstrap).then_some(GUEST_SANDBOX)
}

const OPEN_ERRORS: [&str; 2] = ["error creating thread: ", "error resuming thread: "];
const NAMESPACE_ERROR: &str = "bwrap: No permissions to create a new namespace";

pub(crate) fn guest_sandbox_thread_open(failure: &str) -> bool {
    let Some(failure) = failure.strip_prefix("the thread would not open: ") else { return false };
    OPEN_ERRORS.into_iter().any(|open| failure.starts_with(open) && has_namespace_error(failure, open))
}

fn has_namespace_error(text: &str, open: &str) -> bool {
    let Some((_, rest)) = text.split_once(open) else { return false };
    let Some(rest) = rest.strip_prefix("failed to load AGENTS.md instructions for environment local: fs sandbox helper failed") else {
        return false;
    };
    rest.contains(NAMESPACE_ERROR)
}

/// Codex 0.179's TUI wraps the RPC error, and its final nonblank row can
/// be a location or the end of bubblewrap's advice. Require the complete
/// bootstrap diagnosis in the retained output, with start and resume
/// matched to their respective RPC errors.
pub(crate) fn guest_sandbox_bootstrap(screen: &str) -> bool {
    let clean = without_escapes(screen);
    let boundary = clean
        .lines()
        .rev()
        .take_while(|line| {
            let line = line.trim_start();
            !line.starts_with("Fatal:") && !line.starts_with("thread '")
        })
        .count();
    let lines: Vec<_> = clean.lines().collect();
    let lines = &lines[lines.len() - boundary..];
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim_start();
        let line = line.strip_prefix("0: ").or_else(|| line.strip_prefix("Error: ")).unwrap_or(line);
        for (method, open) in ["thread/start", "thread/resume"].into_iter().zip(OPEN_ERRORS) {
            if line.strip_prefix(method).is_some_and(|line| line.starts_with(" failed during TUI bootstrap:")) {
                let text = lines[i..].iter().take(16).flat_map(|line| line.split_whitespace()).collect::<Vec<_>>().join(" ");
                if has_namespace_error(&text, open) {
                    return true;
                }
            }
        }
    }
    false
}

fn verification_refusal(line: &str) -> bool {
    line.trim_start_matches(|c: char| c.is_whitespace() || c == '⎿')
        .starts_with(&format!("api error: {}", crate::account_blocks::CLAUDE_VERIFICATION.to_ascii_lowercase()))
}

/// A transcript can explain a short exit even when the screen ends with
/// the verification instructions or terminal chrome. A distinct diagnostic
/// after the refusal still counts against the version.
fn account_refusal_explains(words: &LastWords, reason: crate::account_blocks::Reason) -> bool {
    use crate::account_blocks::Reason;
    let normalize = |line: &str| without_escapes(line).to_lowercase().replace('\u{2019}', "'");
    let footer = |line: &str| {
        let line = line.trim();
        line.chars().all(|c| c.is_whitespace() || "─━❯›>".contains(c))
            || line.starts_with("https://portal.anthropic.com/verify")
            // A helper's stderr comes without a URL's path (background/run.rs `redact_lines`).
            || line == "https://portal.anthropic.com/<redacted>"
            || line.starts_with("you can find the next step in the")
            || line.starts_with("anthropic verification portal")
            || line.starts_with("esc to ")
            || line.starts_with("? for shortcuts")
    };
    let refusal = |line: &str| {
        let line = line.trim_start_matches(|c: char| c.is_whitespace() || c == '⎿');
        Reason::from_claude(line) == Some(reason)
            || match reason {
                Reason::VerificationRequired => verification_refusal(line),
                Reason::AccountOnHold => {
                    let line = line.strip_prefix("api error: ").unwrap_or(line);
                    line.starts_with("your account is on hold") || line == "oauth account is on hold"
                }
                Reason::OrganizationNotAllowed => false,
            }
    };
    let diagnostics = words.account_diagnostics.as_deref().unwrap_or(&words.said);
    let last = diagnostics.lines().rev().map(normalize).find(|line| !footer(line));
    last.as_deref().is_none_or(refusal)
        && words.failure.as_deref().is_none_or(|line| {
            let line = normalize(line);
            footer(&line) || refusal(&line)
        })
}

/// `line` without its escape sequences (a color, a cursor move): CSI ones to
/// their final byte, any other to the character after the escape.
fn without_escapes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// The canary of one version, as Settings shows it.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Canary {
    pub version: String,
    /// New with each reset, so a session watched for an earlier watch of the
    /// same version (flipped away and back meanwhile) counts for none.
    #[serde(default)]
    pub run: String,
    /// Sessions started on it so far, up to `WATCH`.
    pub watched: u32,
    /// Watched sessions past `EARLY` with no failure: ended well, stopped,
    /// or still running. `WATCH` of them with no failures is a version that
    /// got through its first sessions; a core that went away with some
    /// still inside `EARLY` leaves them uncounted, and the count short.
    #[serde(default)]
    pub settled: u32,
    /// Why each watched session failed.
    pub failures: Vec<String>,
    /// `ROLL_BACK_AT` failures were seen: it tripped, and Luna is to roll
    /// back from it.
    pub warned: bool,
    /// Why the rollback it calls for could not be made. None while it is to
    /// be made: a core gone before it was is followed by one that makes it
    /// (`cli.rs` `finish_rollbacks`). A rollback made starts the canary of
    /// the version gone back to in the same write, so this one goes with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

/// Reads, changes and writes back the canary, as one change of the record.
fn locked<T>(root: &Path, f: impl FnOnce(&mut Option<Canary>) -> T) -> Result<T, String> {
    super::state::change(root, |s| f(&mut s.canary))
}

#[cfg(test)]
pub(crate) fn read_in(root: &Path) -> Option<Canary> {
    super::state::read_in(root).ok()?.canary
}

/// The watch over a version that has just become current, for the write
/// that makes it so.
pub(super) fn fresh(version: &str) -> Canary {
    Canary { version: version.to_string(), run: crate::secret::random_hex(8), ..Default::default() }
}

/// A canary of `version` and nothing else, as a flip would leave it.
#[cfg(test)]
pub(super) fn reset_in(root: &Path, version: &str) -> Result<(), String> {
    locked(root, |c| *c = Some(fresh(version)))
}

/// Which watch a session counts for: a version, as one reset began watching it.
#[derive(Clone, Debug, PartialEq)]
struct Watch {
    version: String,
    run: String,
}

impl Watch {
    fn of(&self, c: &Canary) -> bool {
        c.version == self.version && c.run == self.run
    }
}

/// A session starts on `version`: the watch it counts for, if the canary
/// watches it.
fn watch_in(root: &Path, version: &str) -> Result<Option<Watch>, String> {
    locked(root, |c| match c {
        Some(c) if c.version == version && c.watched < WATCH => {
            c.watched += 1;
            Some(Watch { version: c.version.clone(), run: c.run.clone() })
        }
        _ => None,
    })
}

/// A watched session said nothing of its version: its watch goes to the next
/// session.
fn unwatch_in(root: &Path, w: &Watch) -> Result<(), String> {
    locked(root, |c| {
        if let Some(c) = c.as_mut().filter(|c| w.of(c)) {
            c.watched = c.watched.saturating_sub(1);
        }
    })
}

/// A watched session failed for `why`: the canary as it now stands when this
/// failure is the one that trips it.
fn fail_in(root: &Path, w: &Watch, why: &str) -> Result<Option<Canary>, String> {
    locked(root, |c| match c {
        Some(c) if w.of(c) => {
            c.failures.push(why.to_string());
            let raised = !c.warned && c.failures.len() >= ROLL_BACK_AT;
            c.warned |= raised;
            raised.then(|| c.clone())
        }
        _ => None,
    })
}

/// A watched session ended well or got past `EARLY` with no failure: the
/// canary as it now stands when this one is the last of `WATCH` and none
/// failed.
fn settle_in(root: &Path, w: &Watch) -> Result<Option<Canary>, String> {
    locked(root, |c| match c {
        Some(c) if w.of(c) && c.settled < WATCH => {
            c.settled += 1;
            (c.settled == WATCH && c.failures.is_empty()).then(|| c.clone())
        }
        _ => None,
    })
}

/// Settles a watched session; once its version is through, the log says so
/// and the window reads the versions again (`cli://canary`) for Settings' tag.
fn settled(provider: Provider, root: &Path, w: &Watch) {
    match settle_in(root, w) {
        Ok(Some(c)) => {
            crate::log::info(
                "cli",
                &format!("canary: {} {}: its first {WATCH} sessions got past their start", provider.as_str(), c.version),
            );
            crate::emit::to_ui("cli://canary", serde_json::json!({ "provider": provider, "version": c.version }));
        }
        Ok(None) => {}
        Err(e) => crate::log::warn("cli", &format!("canary: {e}")),
    }
}

/// A session the canary watches, in this core.
struct Watched {
    provider: Provider,
    root: std::path::PathBuf,
    watch: Watch,
    /// Its CLI's start.
    at: Instant,
    /// Its process is up (`session_running`): one whose spawn failed never
    /// is, and is not counted either way.
    running: bool,
    /// When its CLI's process was reaped (`session_exited`): what it left on
    /// its pipes may take a while yet to be read before `session_ended`.
    exited: Option<Instant>,
    /// Its start is a handshake that may outlast EARLY (a Codex helper's
    /// server until `turn/start` is answered, `session_awaits_start`): it is
    /// not settled by the clock until that is through, and an error before
    /// it counts however late.
    awaiting: bool,
    account: Option<crate::account_blocks::Observation>,
}

impl Watched {
    /// How long its CLI ran, or has run so far.
    fn ran(&self) -> Duration {
        self.exited.unwrap_or_else(Instant::now).saturating_duration_since(self.at)
    }
}

type Watching = HashMap<String, Watched>;

fn watching() -> &'static Mutex<Watching> {
    static W: OnceLock<Mutex<Watching>> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// The core starts `session`'s CLI from `version` under `root`.
pub(super) fn session_started(provider: Provider, root: &Path, version: &str, session: &str) {
    let watch = match watch_in(root, version) {
        Ok(Some(w)) => w,
        Ok(None) => return,
        Err(e) => {
            crate::log::warn("cli", &format!("canary: {e}"));
            return;
        }
    };
    if crate::paths::is_test() && fs::symlink_metadata(root.join(FORCE_FAIL)).is_ok() {
        failed(provider, root, &watch, &format!("{session}: forced by the test build's {FORCE_FAIL} switch"));
        return;
    }
    let at = Instant::now();
    watching().lock().unwrap_or_else(|e| e.into_inner()).insert(
        session.to_string(),
        Watched { provider, root: root.to_path_buf(), watch, at, running: false, exited: None, awaiting: false, account: None },
    );
    // Still running once `EARLY` is up: nothing it does from then on counts,
    // so it settles now rather than whenever it ends. One whose process has
    // gone is `session_ended`'s to judge, by when it went; one that never
    // came up (its spawn failed) gives its watch back.
    let id = session.to_string();
    let spawned = std::thread::Builder::new().name("luna-canary".into()).spawn(move || {
        std::thread::sleep(EARLY + REAP_SLACK);
        let mut w = watching().lock().unwrap_or_else(|e| e.into_inner());
        if w.get(&id).is_some_and(|s| s.at == at && s.exited.is_none() && !s.awaiting) {
            let s = w.remove(&id).expect("just looked up");
            drop(w);
            match s.running {
                true => settled(s.provider, &s.root, &s.watch),
                false => {
                    if let Err(e) = unwatch_in(&s.root, &s.watch) {
                        crate::log::warn("cli", &format!("canary: {e}"));
                    }
                }
            }
        }
    });
    if let Err(e) = spawned {
        crate::log::warn("cli", &format!("canary: {e}; {session} settles only as it ends"));
    }
}

/// `session`'s CLI process is up: its spawn went through.
pub fn session_running(session: &str) {
    if let Some(s) = watching().lock().unwrap_or_else(|e| e.into_inner()).get_mut(session) {
        s.running = true;
    }
}

/// `session`'s start goes on past its process being up, until
/// `session_start_through` (a Codex helper's server answering `turn/start`): until
/// then nothing settles its watch but its end, and an error then counts
/// however long the start took.
pub fn session_awaits_start(session: &str) {
    if let Some(s) = watching().lock().unwrap_or_else(|e| e.into_inner()).get_mut(session) {
        s.awaiting = true;
    }
}

/// `session_awaits_start`'s start is through: one past EARLY settles now.
pub fn session_start_through(session: &str) {
    let mut w = watching().lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = w.get_mut(session).filter(|s| s.awaiting) else { return };
    s.awaiting = false;
    if s.ran() >= EARLY && s.exited.is_none() {
        let s = w.remove(session).expect("just looked up");
        drop(w);
        settled(s.provider, &s.root, &s.watch);
    }
}

/// `session`'s CLI process has been reaped, before what it wrote is read to
/// the end: its run is timed from here, not from `session_ended`.
pub fn session_exited(session: &str) {
    if let Some(s) = watching().lock().unwrap_or_else(|e| e.into_inner()).get_mut(session) {
        s.exited.get_or_insert_with(Instant::now);
    }
}

/// What a session's CLI said as it ended: all of it that is kept, where a
/// cause that begins a line is looked for (`NOT_THE_VERSION`), and what it
/// gave as the failure it stopped on, where the words of a cause outside it
/// are (`OUTSIDE_ANYWHERE`).
pub struct LastWords {
    pub said: String,
    pub failure: Option<String>,
    /// For a helper with structured evidence, only stderr received after
    /// that evidence can explain a separate failure.
    pub account_diagnostics: Option<String>,
    /// The PTY's retained output includes Codex's namespace bootstrap error.
    pub namespace_bootstrap: bool,
}

impl LastWords {
    /// A pane's last screen: its failure is its last line that is not blank,
    /// what a CLI prints as it gives up.
    pub fn of_screen(screen: String) -> LastWords {
        let failure = screen.lines().map(without_escapes).rev().find(|l| !l.trim().is_empty());
        LastWords { said: screen, failure, account_diagnostics: None, namespace_bootstrap: false }
    }
}

/// `session`'s CLI has exited, with an error or not (a signal's end with no
/// exit code is one). `last_words`: what it said, read only for a watched
/// session's early error, for a cause outside the CLI.
pub fn session_ended(session: &str, error: bool, last_words: impl FnOnce() -> LastWords) {
    session_ended_in(session, error, crate::core_volume::root().is_some(), last_words);
}

fn session_ended_in(session: &str, error: bool, guest: bool, last_words: impl FnOnce() -> LastWords) {
    let Some(s) = watching().lock().unwrap_or_else(|e| e.into_inner()).remove(session) else { return };
    let ran = s.ran();
    let blocked = s.account.and_then(|o| o.blocked);
    if (!error && blocked.is_none()) || (ran >= EARLY && !s.awaiting) {
        settled(s.provider, &s.root, &s.watch);
        return;
    }
    let (after, version) = (ran.as_secs(), &s.watch.version);
    let words = last_words();
    let account = blocked.filter(|&reason| account_refusal_explains(&words, reason));
    let cause = account
        .map(|_| ACCOUNT_REFUSED)
        .or_else(|| error.then(|| guest_sandbox_refusal(s.provider, guest, &words)).flatten())
        .or_else(|| error.then(|| cause_outside(&words)).flatten().filter(|&cause| blocked.is_none() || cause != ACCOUNT_REFUSED));
    match cause {
        Some(cause) => {
            crate::log::info(
                "cli",
                &format!("canary: {} {version}: {session} exited {after}s after it started, for {cause}: not counted", s.provider.as_str()),
            );
            if let Err(e) = unwatch_in(&s.root, &s.watch) {
                crate::log::warn("cli", &format!("canary: {e}"));
            }
        }
        None if !error => settled(s.provider, &s.root, &s.watch),
        None => failed(s.provider, &s.root, &s.watch, &format!("{session}: exited with an error {after}s after it started")),
    }
}

/// Luna is stopping `session` itself — a chat deleted or restarted, a login
/// window closed, a helper's turn stopped, Luna quitting — so whatever its CLI
/// exits with is Luna's doing: not counted, and one stopped within `EARLY`
/// gives its watch to the next session. Called before the stop.
pub fn session_stopped(session: &str) {
    let Some(s) = watching().lock().unwrap_or_else(|e| e.into_inner()).remove(session) else { return };
    if s.ran() >= EARLY {
        settled(s.provider, &s.root, &s.watch);
    } else if let Err(e) = unwatch_in(&s.root, &s.watch) {
        crate::log::warn("cli", &format!("canary: {e}"));
    }
}

/// Keep the watch until exit or until its normal timer settles it.
pub(crate) fn session_account_observed(session: &str, health: crate::account_blocks::Observation) {
    if let Some(s) = watching().lock().unwrap_or_else(|e| e.into_inner()).get_mut(session) {
        if s.account.is_none_or(|old| health.at >= old.at) {
            s.account = Some(health);
        }
    }
}

/// At the core's start: the watches a core gone before kept in the record
/// for sessions it was tracking in memory, given back. What those sessions
/// came to was never counted, so the watch is as if they had not started.
pub(super) fn release_orphans(root: &Path) -> Result<(), String> {
    locked(root, |c| {
        if let Some(c) = c.as_mut() {
            c.watched = c.watched.min(c.settled + c.failures.len() as u32);
        }
    })
}

fn failed(provider: Provider, root: &Path, w: &Watch, why: &str) {
    crate::log::warn("cli", &format!("canary: {} {}: {why}", provider.as_str(), w.version));
    match fail_in(root, w, why) {
        // On a thread of its own: going back holds every file of the version
        // to its sha256 (half a gigabyte for Codex) and sweeps, which the
        // reaper or the helper's turn that saw the exit must not wait on.
        Ok(Some(canary)) => {
            // A test removes its folder as it ends, so nothing may still be
            // writing there.
            if cfg!(test) {
                return tripped(provider, root, &canary);
            }
            let (at, tripped_one) = (root.to_path_buf(), canary.clone());
            let spawned = std::thread::Builder::new().name("luna-cli-rollback".into()).spawn(move || tripped(provider, &at, &tripped_one));
            if let Err(e) = spawned {
                crate::log::warn("cli", &format!("canary: {e}; rolling back on this thread"));
                tripped(provider, root, &canary);
            }
        }
        Ok(None) => {}
        Err(e) => crate::log::warn("cli", &format!("canary: {e}")),
    }
}

/// The CLI's name, for what the person is told.
pub(super) fn name_of(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
    }
}

/// The canary of `canary.version` has tripped: back to the version kept
/// before (`cli.rs` `roll_back`), and the person told what came of it.
pub(super) fn tripped(provider: Provider, root: &Path, canary: &Canary) {
    let version = &canary.version;
    let seen = seen_of(provider, canary);
    let rolled = super::roll_back(provider, root, version, &format!("rolled back: {seen}"));
    settle_rollback(provider, root, version, &seen, rolled);
}

/// What a rollback from `version` came to, kept and told: one refused is
/// noted, so no core tries it again; one that failed (the record would not
/// be read or written) is not, and the next core's start tries again.
pub(super) fn settle_rollback(provider: Provider, root: &Path, version: &str, seen: &str, rolled: Result<String, super::NoRollback>) {
    // The person's own rollback (or a pass) got there first: nothing failed
    // that the person needs telling of.
    if let Err(super::NoRollback::Moved(why)) = &rolled {
        crate::log::info("cli", &format!("canary: {} {version}: no rollback to make: {why}", provider.as_str()));
        return;
    }
    if let Err(super::NoRollback::Refused(why)) = &rolled {
        note_outcome(root, version, why);
    }
    let rolled = rolled.map_err(|e| match e {
        super::NoRollback::Refused(why) => why,
        super::NoRollback::Failed(why) => format!("{why}; it is tried again as Luna next starts"),
        super::NoRollback::Moved(why) => why,
    });
    tell(provider, version, seen, &rolled);
}

/// What the canary saw, in words.
pub(super) fn seen_of(provider: Provider, canary: &Canary) -> String {
    format!(
        "{} of the {} sessions started on {} {} so far failed soon after starting.",
        canary.failures.len(),
        canary.watched,
        name_of(provider),
        canary.version
    )
}

/// A rollback from `version` could not be made, for `why`: not to be tried
/// again by the next core.
pub(super) fn note_outcome(root: &Path, version: &str, why: &str) {
    let noted = locked(root, |c| {
        if let Some(c) = c.as_mut().filter(|c| c.version == version) {
            c.outcome = Some(why.to_string());
        }
    });
    if let Err(e) = noted {
        crate::log::warn("cli", &format!("canary: {e}"));
    }
}

/// What a rollback from `version` came to, after `seen`: in the log, to the
/// window (`cli://canary`, which reads the versions again) and as a desktop
/// notice.
pub(super) fn tell(provider: Provider, version: &str, seen: &str, rolled: &Result<String, String>) {
    let name = name_of(provider);
    let (title, body) = match rolled {
        Ok(to) => (
            format!("{name} rolled back to {to}"),
            format!("{seen} Luna went back to {to} and takes no {version} again while it is the newest release. Running sessions keep their version."),
        ),
        Err(e) => (format!("{name} {version} may be broken"), format!("{seen} Luna could not roll back: {e}.")),
    };
    crate::log::warn("cli", &format!("canary: {body}"));
    crate::emit::to_ui("cli://canary", serde_json::json!({ "provider": provider, "version": version }));
    crate::power::notify(&title, &body);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("luna-cli-canary-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The cause a pane's last screen names.
    fn screen(said: &str) -> Option<&'static str> {
        cause_outside(&LastWords::of_screen(said.to_string()))
    }

    /// The watch a session started on `version` now would count for.
    fn watch(root: &Path, version: &str) -> Watch {
        Watch { version: version.into(), run: read_in(root).map(|c| c.run).unwrap_or_default() }
    }

    /// Makes `session`'s start half a minute older.
    fn age(session: &str) {
        let mut w = watching().lock().unwrap();
        let at = &mut w.get_mut(session).unwrap().at;
        *at = at.checked_sub(EARLY).expect("a clock half a minute old");
    }

    #[test]
    fn two_failures_among_the_first_sessions_trip_it_once() {
        let root = scratch("warn");
        reset_in(&root, "2.0.0").unwrap();
        // A session on another version is none of this canary's.
        assert!(watch_in(&root, "1.0.0").unwrap().is_none());
        for _ in 0..WATCH {
            assert_eq!(watch_in(&root, "2.0.0").unwrap(), Some(watch(&root, "2.0.0")));
        }
        assert!(watch_in(&root, "2.0.0").unwrap().is_none(), "only the first {WATCH}");
        let w = watch(&root, "2.0.0");
        assert_eq!(fail_in(&root, &w, "a").unwrap(), None);
        let raised = fail_in(&root, &w, "b").unwrap().expect("the second failure trips it");
        assert_eq!((raised.watched, raised.failures.len(), raised.warned), (WATCH, 2, true));
        assert_eq!(fail_in(&root, &w, "c").unwrap(), None, "once");
        assert_eq!(fail_in(&root, &watch(&root, "1.0.0"), "d").unwrap(), None);

        // The next version starts afresh.
        reset_in(&root, "3.0.0").unwrap();
        let fresh = read_in(&root).unwrap();
        assert_eq!(fresh, Canary { version: "3.0.0".into(), run: fresh.run.clone(), ..Default::default() });
        assert_eq!(fresh.run.len(), 16);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_an_early_exit_with_an_error_of_a_watched_session_counts() {
        let root = scratch("ended");
        reset_in(&root, "2.0.0").unwrap();
        session_started(Provider::Codex, &root, "2.0.0", "canary-a");
        session_started(Provider::Codex, &root, "2.0.0", "canary-b");
        session_started(Provider::Codex, &root, "2.0.0", "canary-c");
        session_started(Provider::Codex, &root, "2.0.0", "canary-d");
        session_ended("canary-a", false, || LastWords::of_screen(String::new()));
        session_ended("canary-b", true, || LastWords::of_screen(String::new()));
        session_ended("canary-d", true, || LastWords::of_screen(String::new()));
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len(), c.warned), (3, 1, false), "d was not watched, a ended well: {c:?}");
        assert!(c.failures[0].starts_with("canary-b: exited with an error"));
        // A late one: watched, failed after its first half minute.
        age("canary-c");
        session_ended("canary-c", true, || LastWords::of_screen(String::new()));
        let c = read_in(&root).unwrap();
        assert_eq!((c.failures.len(), c.settled), (1, 2), "a and c got past their start: {c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_guest_namespace_refusal_gives_back_its_watch_and_a_crash_counts() {
        const REFUSAL: &str =
            "the thread would not open: error creating thread: failed to load AGENTS.md instructions for environment local: \
                               fs sandbox helper failed: bwrap: No permissions to create a new namespace, likely because the kernel \
                               does not allow non-privileged user namespaces";
        let root = scratch("guest-namespace");
        reset_in(&root, "2.0.0").unwrap();
        let words = |failure: &str| LastWords {
            said: REFUSAL.into(),
            failure: Some(failure.into()),
            account_diagnostics: None,
            namespace_bootstrap: false,
        };
        let resumed = REFUSAL.replace("error creating thread", "error resuming thread");
        assert_eq!(guest_sandbox_refusal(Provider::Codex, true, &words(&resumed)), Some(GUEST_SANDBOX));
        assert_eq!(guest_sandbox_refusal(Provider::Codex, false, &words(REFUSAL)), None);
        assert_eq!(guest_sandbox_refusal(Provider::Claude, true, &words(REFUSAL)), None);
        session_started(Provider::Codex, &root, "2.0.0", "canary-guest-namespace");
        session_ended_in("canary-guest-namespace", true, true, || words(REFUSAL));
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len()), (0, 0), "{c:?}");
        session_started(Provider::Codex, &root, "2.0.0", "canary-guest-broken");
        session_ended_in("canary-guest-broken", true, true, || words("the app-server sent malformed startup JSON"));
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len()), (1, 1), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn guest_canary_matches_tui_bootstrap_and_requires_both_diagnostics() {
        let refusal = |method, open| {
            format!(
                "Error:\n  0: {method} failed during TUI bootstrap: request failed: {open}failed to load AGENTS.md instructions \
                     for environment local: fs sandbox helper failed\n     {NAMESPACE_ERROR}, likely because the kernel does not allow \
                     non-privileged user namespaces.\nLocation:\n    app_server_session.rs:1"
            )
        };
        for (method, open) in ["thread/start", "thread/resume"].into_iter().zip(OPEN_ERRORS) {
            let screen = refusal(method, open);
            let mut words = LastWords::of_screen(screen.clone());
            words.namespace_bootstrap = guest_sandbox_bootstrap(&screen);
            assert_eq!(words.failure.as_deref(), Some("    app_server_session.rs:1"));
            assert_eq!(guest_sandbox_refusal(Provider::Codex, true, &words), Some(GUEST_SANDBOX));
            assert_eq!(guest_sandbox_refusal(Provider::Claude, true, &words), None);
            assert_eq!(guest_sandbox_refusal(Provider::Codex, false, &words), None);
            assert!(!guest_sandbox_bootstrap(&screen.replace(NAMESPACE_ERROR, "bwrap: other failure")));
            assert!(!guest_sandbox_bootstrap(&format!("{screen}\nFatal: corrupted runtime state")));
        }
        assert!(!guest_sandbox_bootstrap(NAMESPACE_ERROR));
        assert!(!guest_sandbox_bootstrap(&refusal("thread/start", OPEN_ERRORS[1])));
    }

    /// A Codex helper's server that never starts its turn fails its version
    /// however late its end, and one whose start went through settles.
    #[test]
    fn a_start_that_outlasts_its_half_minute_still_counts_until_it_is_through() {
        let root = scratch("awaits");
        reset_in(&root, "2.0.0").unwrap();
        session_started(Provider::Codex, &root, "2.0.0", "await-a");
        session_started(Provider::Codex, &root, "2.0.0", "await-b");
        for s in ["await-a", "await-b"] {
            session_running(s);
            session_awaits_start(s);
            age(s);
        }
        session_ended("await-a", true, || LastWords::of_screen(String::new()));
        let c = read_in(&root).unwrap();
        assert_eq!(c.failures.len(), 1, "its turn never started: {c:?}");
        session_start_through("await-b");
        let c = read_in(&root).unwrap();
        assert_eq!((c.failures.len(), c.settled), (1, 1), "through, and past its half minute: settled {c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_version_gets_through_once_its_watched_sessions_settle_with_no_failure() {
        let root = scratch("settle");
        reset_in(&root, "2.0.0").unwrap();
        for _ in 0..WATCH {
            watch_in(&root, "2.0.0").unwrap().unwrap();
        }
        let w = watch(&root, "2.0.0");
        assert_eq!(settle_in(&root, &w).unwrap(), None);
        assert_eq!(settle_in(&root, &watch(&root, "1.0.0")).unwrap(), None, "another version's");
        assert_eq!(settle_in(&root, &w).unwrap(), None, "started is not settled: one is still to come");
        let through = settle_in(&root, &w).unwrap().expect("the last of them");
        assert_eq!((through.watched, through.settled), (WATCH, WATCH));
        assert_eq!(settle_in(&root, &w).unwrap(), None, "once");
        // One failure among them: no way through, though no rollback either.
        reset_in(&root, "3.0.0").unwrap();
        let w = watch(&root, "3.0.0");
        fail_in(&root, &w, "a").unwrap();
        assert!((0..WATCH).all(|_| settle_in(&root, &w).unwrap().is_none()));
        // A watch of the same version from before a reset counts for nothing.
        reset_in(&root, "3.0.0").unwrap();
        assert!(settle_in(&root, &w).unwrap().is_none() && fail_in(&root, &w, "b").unwrap().is_none());
        unwatch_in(&root, &w).unwrap();
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.settled, c.failures.len()), (0, 0, 0), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    /// A helper's process gone with an error inside its half minute, whose
    /// pipes take longer than that to read to the end, still fails it: the
    /// timer leaves it be, and its run is timed to when it was reaped.
    #[test]
    fn an_early_exit_read_out_late_still_counts() {
        let root = scratch("reaped");
        reset_in(&root, "2.0.0").unwrap();
        session_started(Provider::Codex, &root, "2.0.0", "canary-late");
        session_exited("canary-late");
        {
            let mut w = watching().lock().unwrap();
            let s = w.get_mut("canary-late").unwrap();
            // Started 10 s before it was reaped, and read out a minute later.
            let exited = s.exited.unwrap().checked_sub(Duration::from_secs(60)).expect("a clock a minute old");
            s.exited = Some(exited);
            s.at = exited.checked_sub(Duration::from_secs(10)).expect("a clock 70 s old");
        }
        session_ended("canary-late", true, || LastWords::of_screen(String::new()));
        let c = read_in(&root).unwrap();
        assert_eq!((c.failures.len(), c.settled), (1, 0), "{c:?}");
        assert!(c.failures[0].contains("10s after it started"), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    /// The exit that raised a false warning on the 0.11.0 test build: Claude
    /// Code asked for a worktree in a folder outside git (2.1.319), as a pane
    /// of 100 columns shows it, broken mid-word; and Codex's on stderr.
    #[test]
    fn a_worktree_error_in_a_folder_outside_git_does_not_raise_the_canary() {
        let root = scratch("cause");
        reset_in(&root, "2.0.0").unwrap();
        let claude = "Error: Can only use --worktree in a git repository, but E:\\Projects\\Personal\\luna;C is not a git rep\n\
                      ository. Configure a WorktreeCreate hook to use --worktree with other VCS systems.";
        let codex = "Error: git command failed: fatal: not a git repository (or any of the parent directories): .git";
        for (id, provider, said) in [("canary-wt-a", Provider::Claude, claude), ("canary-wt-b", Provider::Codex, codex)] {
            session_started(provider, &root, "2.0.0", id);
            session_ended(id, true, || LastWords::of_screen(said.to_string()));
        }
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len(), c.warned), (0, 0, false), "not counted, and their watches given back: {c:?}");
        // The next sessions are watched in their place, and still count: one
        // with the words on its screen, but not as the CLI's own line.
        let mixed = "> fix: git says not a git repository in C:\\work\\not a git repository\nTypeError: undefined is not a function";
        for id in ["canary-wt-c", "canary-wt-d"] {
            session_started(Provider::Claude, &root, "2.0.0", id);
            session_ended(id, true, || LastWords::of_screen(mixed.into()));
        }
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len(), c.warned), (2, 2, true), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_session_luna_stops_is_no_failure_and_an_early_one_gives_its_watch_back() {
        let root = scratch("stopped");
        reset_in(&root, "2.0.0").unwrap();
        session_started(Provider::Claude, &root, "2.0.0", "canary-stop-a");
        session_started(Provider::Claude, &root, "2.0.0", "canary-stop-b");
        // A login window closed at once: stopped, then its CLI exits killed.
        session_stopped("canary-stop-a");
        session_ended("canary-stop-a", true, || LastWords::of_screen(String::new()));
        // One that ran its half minute and more keeps its watch.
        age("canary-stop-b");
        session_stopped("canary-stop-b");
        session_ended("canary-stop-b", true, || LastWords::of_screen(String::new()));
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len()), (1, 0), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_cause_outside_the_cli_is_known_by_its_words() {
        const WORKTREE: Option<&str> = Some("a worktree asked for outside a git repository");
        // Claude Code's line, red under `-p` with colors forced, among others.
        let claude = "\u{1b}[31mError: Can only use --worktree in a git repository, but \u{1b}[1m/w/x\u{1b}[22m is not a git \
                      repository. Configure a WorktreeCreate hook to use --worktree with other VCS systems.\u{1b}[39m";
        assert_eq!(screen(&format!("starting\n{claude}\n")), WORKTREE);
        assert_eq!(screen("  Error: git command failed: fatal: not a git repository (or any of the parent directories): .git"), WORKTREE);
        // The words elsewhere than at the start of the CLI's own line name
        // nothing, and the version's own failure beside them counts.
        let mixed = [
            "> why does git say not a git repository here?\nTypeError: undefined is not a function",
            "Error: cannot open C:\\work\\not a git repository\\CLAUDE.md\nTypeError: x is not a function",
            "fatal: not a git repository (or any of the parent directories): .git\npanic: index out of range",
            "Managed worktrees require a local Git repository.",
        ];
        for said in mixed.into_iter().chain(["", "segmentation fault", "error: unexpected argument '--effort' found"]) {
            assert_eq!(screen(said), None, "{said}");
        }
    }

    /// The exits a version is not to blame for and that end a session fast:
    /// each as its CLI words it (Claude Code 2.1.325, Codex 0.169.0).
    #[test]
    fn a_sign_in_a_usage_limit_or_the_network_is_a_cause_outside_the_cli() {
        for (said, cause) in [
            ("Not logged in · Please run /login", SIGN_IN),
            ("Session expired. Please run /login to sign in again.", SIGN_IN),
            ("Invalid API key · Fix external API key", SIGN_IN),
            ("Authentication required · Sign in again", SIGN_IN),
            ("Failed to authenticate. API Error: 401 scripted", SIGN_IN),
            ("Error: Your access token could not be refreshed. Please log out and sign in again.", SIGN_IN),
            ("device code login is not enabled for this Codex server. Use the browser login or verify the server URL.", SIGN_IN),
            ("You've hit your session limit · resets 3pm", LIMIT),
            ("Opus weekly limit reached · usage limit reached · send a message after it resets", LIMIT),
            ("Your credit balance is too low to access the Anthropic API.", LIMIT),
            ("ERROR: You\u{2019}ve hit your usage limit. Upgrade to Plus to continue.", LIMIT),
            ("Quota exceeded. Check your plan and billing details.", LIMIT),
            ("API Error: Connection error.", SERVICE),
            ("API Error: Request timed out.", SERVICE),
            ("API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}", SERVICE),
            ("API Error: 500 Internal server error", SERVICE),
            ("API Error: Request rejected (429) · scripted", SERVICE),
            // Codex 0.180.0 on a 401 and a 429.
            ("ERROR: unexpected status 401 Unauthorized: scripted, url: http://127.0.0.1:1/v1/responses", SIGN_IN),
            ("ERROR: exceeded retry limit, last status: 429 Too Many Requests. Try again later.", SERVICE),
            ("Reconnecting... waiting for network", SERVICE),
            ("error: stream disconnected before completion: error sending request for url", SERVICE),
            ("ERROR: exceeded retry limit, last status: 503 Service Unavailable", SERVICE),
        ] {
            assert_eq!(screen(&format!("starting\n\u{1b}[31m{said}\u{1b}[39m\n")), Some(cause), "{said}");
        }
        // Codex's own retries run out on a refused token (background/events.rs).
        assert_eq!(screen("Reconnecting... 2/5\nunexpected status 401 Unauthorized"), Some(SIGN_IN));
        // An API refusal of what Luna sent is the version's to answer for.
        assert_eq!(screen("API Error: 400 due to tool use concurrency issues."), None);
        // So is a fault that only mentions a 401 or a 429.
        for fault in [
            "TypeError: Cannot read properties of undefined (reading '401')",
            "Error: unhandled status 429",
            "Failed to authenticate. TypeError: x is not a function",
            "API Error: 400 messages.401: unexpected field",
            "API Error: 400 max_tokens: 429 is not allowed",
            "Failed to authenticate. API Error: 401 scripted\nTypeError: x is not a function",
            "API Error: Request rejected (429) · scripted\nthread 'main' panicked at src/main.rs:1:1",
        ] {
            assert_eq!(screen(fault), None, "{fault}");
        }
        // Such words above the line the CLI ended on do not hide what it
        // died of: a retry it got past, a prompt that names them.
        let earlier = "API Error: Connection error.\nretrying\n> go on\n\nthread 'main' panicked at src/main.rs:1:1:\nindex out of range";
        assert_eq!(screen(earlier), None);
        assert_eq!(screen("> is the API overloaded today?\nthread 'main' panicked at src/main.rs:1:1"), None);
        // A helper: only what its stream gave as the turn's failure counts,
        // not what its stderr said on the way.
        let helper = |said: &str, failure: Option<&str>| {
            cause_outside(&LastWords {
                said: said.into(),
                failure: failure.map(str::to_string),
                account_diagnostics: None,
                namespace_bootstrap: false,
            })
        };
        assert_eq!(helper("Reconnecting... waiting for network\noverloaded, retrying", None), None);
        assert_eq!(helper("overloaded, retrying", Some("thread 'main' panicked")), None);
        assert_eq!(helper("", Some("Not logged in · Please run /login")), Some(SIGN_IN));
        assert_eq!(helper("", Some("Failed to authenticate. API Error: 401 scripted")), Some(SIGN_IN));
        assert_eq!(helper("", Some("API Error: Request rejected (429) · scripted")), Some(SERVICE));
        // Its stderr still names a worktree outside git, as `codex exec` says it.
        assert_eq!(
            helper("Error: git command failed: fatal: not a git repository", None),
            Some("a worktree asked for outside a git repository")
        );
    }

    /// A core that went away with watches it tracked in memory: the next
    /// start gives back those never judged.
    #[test]
    fn watches_a_dead_core_held_are_given_back() {
        let root = scratch("orphans");
        reset_in(&root, "2.0.0").unwrap();
        for _ in 0..WATCH {
            watch_in(&root, "2.0.0").unwrap().unwrap();
        }
        let w = watch(&root, "2.0.0");
        fail_in(&root, &w, "a").unwrap();
        settle_in(&root, &w).unwrap();
        release_orphans(&root).unwrap();
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.settled, c.failures.len()), (2, 1, 1), "the third, never judged, is free again: {c:?}");
        assert!(watch_in(&root, "2.0.0").unwrap().is_some());
        let _ = fs::remove_dir_all(&root);
    }

    /// A helper stopped by a usage limit, and a chat whose sign-in expired,
    /// each within half a minute: neither counted, both watches given back,
    /// no rollback.
    #[test]
    fn early_exits_for_causes_outside_the_cli_do_not_trip_it() {
        let root = scratch("outside");
        reset_in(&root, "2.0.0").unwrap();
        let causes = [
            ("canary-out-a", "You've hit your session limit · resets 3pm"),
            ("canary-out-b", "Not logged in · Please run /login"),
            ("canary-out-c", "stream disconnected before completion"),
        ];
        for (id, said) in causes {
            session_started(Provider::Claude, &root, "2.0.0", id);
            session_ended(id, true, || LastWords::of_screen(said.to_string()));
        }
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.failures.len(), c.warned), (0, 0, false), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_quick_exit_reads_its_bound_refusal_with_no_hook_and_a_multiline_screen() {
        let root = scratch("account-refused");
        reset_in(&root, "2.0.0").unwrap();
        let account = root.join("account");
        let project = account.join("projects").join("sample");
        fs::create_dir_all(&project).unwrap();
        let account = account.to_string_lossy();
        let dir = crate::accounts::folder_identity(&account).unwrap();
        let thread = "32dbb882-a72e-4d90-860c-1ede4f34ac29";
        fs::write(
            project.join(format!("{thread}.jsonl")),
            r#"{"type":"assistant","timestamp":"2025-01-01T00:00:00Z","message":{"model":"<synthetic>"},"error":"verification_required","isApiErrorMessage":true}"#,
        )
        .unwrap();
        let id = "canary-block-exit";
        session_started(Provider::Claude, &root, "2.0.0", id);
        crate::pty::observe_claude_exit(id, thread, &account, "sample", Some(&dir), 1);
        assert!(crate::account_blocks::check(Provider::Claude, &account).is_err());
        session_ended(id, true, || LastWords::of_screen(verification_screen()));
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.settled, c.failures.len(), c.warned), (0, 0, 0, false), "{c:?}");
        crate::settings::update(|s| {
            s.provider_account_health.remove(&dir);
        })
        .unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    fn verification_screen() -> String {
        format!(
            "API Error: {}\nYou can find the next step in the Anthropic Verification Portal:\nhttps://portal.anthropic.com/verify\n❯\n? for shortcuts",
            crate::account_blocks::CLAUDE_VERIFICATION
        )
    }

    #[test]
    fn a_refusal_is_known_in_a_helpers_redacted_stderr_too() {
        let refused = crate::account_blocks::Reason::VerificationRequired;
        let redacted = crate::background::redacted(&verification_screen());
        assert!(!redacted.contains("/verify"));
        let words = |said: String| LastWords { said, failure: None, account_diagnostics: None, namespace_bootstrap: false };
        assert!(account_refusal_explains(&words(redacted.clone()), refused));
        assert!(!account_refusal_explains(&words(format!("{redacted}\nFatal: corrupted runtime state")), refused));
    }

    #[test]
    fn a_distinct_crash_after_a_refusal_counts_against_the_version() {
        let root = scratch("crash-after-account-refusal");
        reset_in(&root, "2.0.0").unwrap();
        let id = "canary-block-then-crash";
        session_started(Provider::Claude, &root, "2.0.0", id);
        session_account_observed(
            id,
            crate::account_blocks::Observation { at: 1, blocked: Some(crate::account_blocks::Reason::VerificationRequired) },
        );
        assert_eq!(read_in(&root).unwrap().watched, 1);
        session_ended(id, true, || {
            LastWords::of_screen(format!("{}\nFatal: corrupted runtime state\n? for shortcuts", verification_screen()))
        });
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.settled, c.failures.len(), c.warned), (1, 0, 1, false), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_helper_warning_from_before_the_refusal_does_not_count_against_the_version() {
        let root = scratch("helper-warning-before-account-refusal");
        reset_in(&root, "2.0.0").unwrap();
        let id = "canary-helper-warning-then-block";
        session_started(Provider::Claude, &root, "2.0.0", id);
        session_account_observed(
            id,
            crate::account_blocks::Observation { at: 1, blocked: Some(crate::account_blocks::Reason::VerificationRequired) },
        );
        session_ended(id, true, || LastWords {
            said: "Earlier warning: optional cache missing".into(),
            failure: Some("verification_required".into()),
            account_diagnostics: Some(String::new()),
            namespace_bootstrap: false,
        });
        let c = read_in(&root).unwrap();
        assert_eq!((c.watched, c.settled, c.failures.len()), (0, 0, 0), "{c:?}");
        let _ = fs::remove_dir_all(&root);
    }

    /// A tripped canary whose rollback could not be made says why, and is
    /// then not taken up by the next core.
    #[test]
    fn a_rollback_that_could_not_be_made_is_noted_once() {
        let root = scratch("outcome");
        reset_in(&root, "2.0.0").unwrap();
        note_outcome(&root, "1.0.0", "another version's");
        assert_eq!(read_in(&root).unwrap().outcome, None);
        note_outcome(&root, "2.0.0", "no version before it is kept");
        assert_eq!(read_in(&root).unwrap().outcome.as_deref(), Some("no version before it is kept"));
        let _ = fs::remove_dir_all(&root);
    }
}
