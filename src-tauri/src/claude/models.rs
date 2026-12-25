//! The models Claude Code offers an account, with the effort levels each
//! takes — what `/model` inside Claude Code shows, so a new model family or a
//! new effort level reaches the new-chat dialog without a Luna release.
//!
//! The list is the account's own: plan and organization decide what is on
//! it, so no other account's list ever stands in for it (unlike Codex's,
//! codex/models.rs). It comes from wherever it can be had soonest:
//! 1. `<CLAUDE_CONFIG_DIR>/cache/model-catalog/*-cc.json`, the catalog the
//!    CLI keeps for the account, while its `staleAt` has not passed;
//! 2. what the CLI said in answer to the SDK's `initialize` control request
//!    (`Query.supportedModels()`), asked on the account in the background
//!    and remembered by Luna in `claude-models.json` in its data folder; a
//!    stale catalog is returned at once meanwhile, and refreshed behind;
//! 3. Claude Code's four aliases, as Luna listed them before it asked.
//!
//! Both formats are the CLI's, and the catalog file is not documented: a
//! model in a form Luna does not know is left out of the list by itself, and
//! a file or an answer that is no list at all skips that source (each logged
//! once per account and source).
//!
//! What is offered, and passed to `--model` when picked, is a model's full id
//! (`ClaudeModel::id`): the model that was picked, whatever the family's alias
//! comes to mean. The alias (`slug`) is known beside it, for a name a person,
//! a file or a saved chat has. A catalog model gets it when it is in the
//! `main` section and the alias its `short_name` spells is one
//! `provider_alias_targets` points at it.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::boundary::{AccountPath, OrEmpty};
use crate::provider::Provider;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeModel {
    /// The family's alias where this is its main model, else the full id
    /// (module doc).
    pub slug: String,
    /// The full id the slug stands for, where the source says.
    pub model_id: Option<String>,
    pub display_name: String,
    pub default_effort: Option<String>,
    /// Empty for a model that takes no effort.
    pub efforts: Vec<String>,
    /// What the catalog says of a level, by level.
    pub effort_hints: BTreeMap<String, String>,
    /// Listed under "Older": an older version, not a family's main model.
    pub more: bool,
}

impl ClaudeModel {
    /// What `--model` is given: the full id, or the alias where the source
    /// does not say it.
    pub fn id(&self) -> &str {
        self.model_id.as_deref().unwrap_or(&self.slug)
    }
}

/// The aliases Luna listed before it asked the CLI, and lists still where it
/// cannot. Order as `/model` has them.
pub const ALIASES: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];

/// The levels the alias fallback offers: `--effort` of Claude Code 2.1.322.
const STOCK_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn aliases() -> Vec<ClaudeModel> {
    ALIASES
        .iter()
        .map(|a| ClaudeModel {
            slug: (*a).to_owned(),
            model_id: None,
            display_name: capitalized(a),
            default_effort: None,
            efforts: STOCK_EFFORTS.iter().map(|e| (*e).to_owned()).collect(),
            effort_hints: BTreeMap::new(),
            more: false,
        })
        .collect()
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Effort level ids as the CLI spells them: lower-case words, nothing else.
fn level(v: &serde_json::Value) -> Option<String> {
    let s = v.as_str()?;
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())).then(|| s.to_owned())
}

fn levels(v: &serde_json::Value) -> Option<Vec<String>> {
    v.as_array()?.iter().map(level).collect()
}

/// An alias as `--model` takes it: one lower-case word.
fn is_alias(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase())
}

// --------------------------------------------------------------- catalog --

/// The catalog file as Claude Code 2.1.322 writes it: `version` 2, `fetchedAt`
/// and `staleAt` in ms, `catalog.config.models[]`, and
/// `catalog.config.provider_alias_targets`. None when it is no such file; a
/// model or an alias in another form is left out and counted (`odd`).
fn parse_catalog(text: &str) -> Option<Catalog> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    if v["version"].as_u64() != Some(2) || v["catalog"]["surface"].as_str() != Some("cc") {
        return None;
    }
    let fetched_at = v["fetchedAt"].as_u64()?;
    let stale_at = v["staleAt"].as_u64()?;
    let config = &v["catalog"]["config"];
    // Each alias and the model it means where the account talks to Anthropic
    // itself; `per_provider` is for Bedrock, Vertex and the like, which Luna's
    // accounts do not run on.
    let targets: HashMap<&str, &str> = config["provider_alias_targets"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(alias, t)| Some((alias.as_str(), t["default"].as_str()?)))
        .collect();
    let entries = config["models"].as_array()?;
    if entries.is_empty() {
        return None;
    }
    let rows: Vec<Option<Option<ClaudeModel>>> = entries
        .iter()
        .map(|m| {
            let more = match m["section"].as_str()? {
                "main" => false,
                "overflow" | "deprecated" => true,
                _ => return None,
            };
            let disabled = match m.get("disabled") {
                Some(serde_json::Value::Bool(disabled)) => *disabled,
                None => false,
                _ => return None,
            };
            let id = m["id"].as_str().filter(|s| !s.is_empty())?;
            let name = m["name"].as_str().filter(|s| !s.is_empty())?;
            let thinking = &m["thinking"];
            let (efforts, hints, default_effort) = match thinking["type"].as_str() {
                Some("none") => (Vec::new(), BTreeMap::new(), None),
                Some(_) => {
                    let options = thinking["effort_options"].as_array();
                    let efforts = match &m["runtime"]["effort_levels"] {
                        serde_json::Value::Null => options?.iter().map(|o| level(&o["id"])).collect::<Option<Vec<_>>>()?,
                        l => levels(l)?,
                    };
                    let hints: BTreeMap<String, String> = options
                        .into_iter()
                        .flatten()
                        .filter_map(|o| {
                            let hint = o["tooltip"]["content"].as_str().or_else(|| o["badge"]["message"].as_str())?;
                            Some((o["id"].as_str()?.to_owned(), hint.to_owned()))
                        })
                        .collect();
                    let default = match &m["runtime"]["default_effort"] {
                        serde_json::Value::Null => None,
                        d => Some(level(d)?),
                    };
                    (efforts, hints, default)
                }
                None => return None,
            };
            let alias = m["short_name"].as_str().map(str::to_lowercase).filter(|a| is_alias(a));
            let slug = match alias {
                Some(a) if !more && targets.get(a.as_str()) == Some(&id) => a,
                _ => id.to_owned(),
            };
            Some((!disabled).then(|| ClaudeModel {
                slug,
                model_id: Some(id.to_owned()),
                display_name: name.to_owned(),
                default_effort,
                efforts,
                effort_hints: hints,
                more,
            }))
        })
        .collect();
    let odd = rows.iter().filter(|r| r.is_none()).count();
    // Not one of them reads: another format, not a list with odd rows.
    if odd == rows.len() {
        return None;
    }
    Some(Catalog { models: rows.into_iter().flatten().flatten().collect(), odd, fetched_at, stale_at })
}

struct Catalog {
    models: Vec<ClaudeModel>,
    /// The rows left out for their form.
    odd: usize,
    fetched_at: u64,
    stale_at: u64,
}

/// The account's catalog: the newest `*-cc.json` in its cache folder. None
/// when there is none; a file there that does not read is logged.
fn read_catalog(account_path: &str) -> Option<Catalog> {
    let dir = Path::new(account_path).join("cache").join("model-catalog");
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with("-cc.json"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let (_, newest) = files.into_iter().next()?;
    let parsed = std::fs::read_to_string(&newest).ok().and_then(|t| parse_catalog(&t));
    match &parsed {
        None => surprise(account_path, "catalog", &format!("{} is not in the format Luna knows; skipping it", newest.display())),
        Some(c) if c.odd > 0 => surprise(
            account_path,
            "catalog-row",
            &format!("{}: {} models are not in the format Luna knows; leaving them out", newest.display(), c.odd),
        ),
        Some(_) => {}
    }
    parsed
}

// ------------------------------------------------------------ initialize --

/// What an `initialize` answer says.
#[derive(Debug)]
struct Answer {
    models: Vec<ClaudeModel>,
    /// It is the account's own list, not what is offered to anyone.
    signed_in: bool,
    /// The full id of the model a session runs on when nothing names one
    /// (the `default` entry's `resolvedModel`).
    default_model: Option<String>,
}

/// The `initialize` control response as Claude Code 2.1.322 writes it on
/// stream-json stdout: `response.response.models[]` of the SDK's `ModelInfo`
/// (`value`, `displayName`, `resolvedModel`, `supportsEffort`,
/// `supportedEffortLevels`), with `account` saying whether it was the
/// account's list at all: signed out it is `{tokenSource: "none", …}`,
/// signed in `{email, subscriptionType, apiProvider}` with no `tokenSource`.
/// None when it is no such answer, or not one model in it reads; a model in
/// a form Luna does not know is left out.
fn parse_initialize(line: &str, request_id: &str) -> Option<Answer> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v["type"] != "control_response" || v["response"]["request_id"] != request_id || v["response"]["subtype"] != "success" {
        return None;
    }
    let r = &v["response"]["response"];
    let account = r["account"].as_object()?;
    let signed_in = account.get("tokenSource").and_then(|t| t.as_str()) != Some("none") && account.contains_key("subscriptionType");
    let listed = r["models"].as_array()?;
    let default_model = listed
        .iter()
        .find(|m| m["value"] == "default")
        .and_then(|m| m["resolvedModel"].as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let models = listed
        .iter()
        // The CLI's own "Default (recommended)" entry: the model it stands
        // for is listed under its own name too.
        .filter(|m| m["value"] != "default")
        .filter_map(|m| {
            let value = m["value"].as_str().filter(|s| !s.is_empty())?;
            let name = m["displayName"].as_str().filter(|s| !s.is_empty())?;
            let efforts = match (&m["supportsEffort"], &m["supportedEffortLevels"]) {
                (serde_json::Value::Bool(false), _) | (_, serde_json::Value::Null) => Vec::new(),
                (_, l) => levels(l)?,
            };
            Some(ClaudeModel {
                slug: value.to_owned(),
                model_id: m["resolvedModel"].as_str().map(str::to_owned),
                display_name: name.to_owned(),
                default_effort: None,
                efforts,
                effort_hints: BTreeMap::new(),
                more: !is_alias(value),
            })
        })
        .collect::<Vec<_>>();
    (!models.is_empty()).then_some(Answer { models, signed_in, default_model })
}

/// The line that asks: what the SDK sends first, before any prompt.
fn initialize_request(request_id: &str) -> String {
    serde_json::json!({ "type": "control_request", "request_id": request_id, "request": { "subtype": "initialize" } }).to_string()
}

/// How long the CLI gets to answer: it starts, reads the account and answers
/// before any turn.
const ASK_TIMEOUT: Duration = Duration::from_secs(20);

/// How long the CLI gets to leave by itself once it has answered and its
/// stdin is closed, before it is taken down. Its answer does not wait for
/// the token renewal it starts at startup when the token is within five
/// minutes of expiry: seen on 2.1.323 and 2.1.325, the renewed tokens were
/// saved 0.5–0.7 s after the answer and the CLI out 1.0–1.2 s after it, so
/// a kill at the answer could land after the server had rotated the refresh
/// token and before the new one was on disk, and leave the account signed
/// out (issue #75). On its way out the CLI itself waits for a renewal still
/// running, within a startup budget of about 8.5 s; this is past that.
const EXIT_GRACE: Duration = Duration::from_secs(10);

/// How long a write of the account's `.claude.json` waits out an ask
/// (account_settings `rewriting_claude_config`): longer than one can take,
/// its answer and its exit (`ASK_TIMEOUT` and `EXIT_GRACE`).
pub(crate) const ASK_WAIT: Duration = Duration::from_secs(35);

/// The longest an ask may take: its turn at the account's `.claude.json`,
/// which the one before holds until its CLI is gone, then the answer.
const ASK_LONGEST: Duration = ASK_WAIT.saturating_add(ASK_TIMEOUT);

/// The arguments of the ask. `--safe-mode` (Claude Code 2.1.322) starts with
/// the account's hooks, plugins, skills, CLAUDE.md, MCP servers, custom
/// commands and agents off, while sign-in, model selection and the model
/// restrictions of its settings work as ever: seen live, a SessionStart hook
/// that ran on a plain ask did not run under it, and `availableModels` still
/// narrowed the list. `--strict-mcp-config` with no config given keeps MCP
/// servers off whatever safe mode leaves; `--no-session-persistence` writes
/// no session. Machine-wide managed hooks are an administrator's and still
/// run, as they do for every session.
pub(crate) const ASK_ARGS: [&str; 9] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--safe-mode",
    "--strict-mcp-config",
    "--no-session-persistence",
];

/// The folder the ask runs in: an empty one of Luna's own, so no project's
/// settings, CLAUDE.md or `.mcp.json` is in reach (paths.rs `OWN_NAMES`).
const ASK_CWD: &str = "claude-models-cwd";

/// The ask's CLI and all it starts: a Job Object of its own on Windows, its
/// own process group on Unix, so what it leaves behind is found once it has
/// exited, when no parent links lead there any more. Unlike the probe's
/// (cli/probe.rs), the job is not ended by Luna's own exit: a CLI saving a
/// renewed token goes on (and Luna's exit waits for it, `wait_for_asks`).
struct Asked {
    child: Child,
    #[cfg(windows)]
    job: crate::procs::KillJob,
}

#[cfg(all(test, windows))]
thread_local! {
    /// For this test thread: the job cannot be had (`NO_JOB`), or the CLI
    /// will not resume in it (`NO_RESUME`), as when Windows refuses either.
    static NO_JOB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static NO_RESUME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// An untied job of the ask's own with `pid`, created suspended, in it and
/// let run there; or why not. Refused, the job is ended as it goes.
#[cfg(windows)]
fn contain(pid: u32) -> Result<crate::procs::KillJob, String> {
    #[cfg(test)]
    if NO_JOB.with(std::cell::Cell::get) {
        return Err("no job of its own to run in: refused for the test".into());
    }
    let job = crate::procs::KillJob::untied()
        .and_then(|job| job.assign(pid).map(|_| job))
        .map_err(|e| format!("no job of its own to run in: {e}"))?;
    #[cfg(test)]
    let resumed = !NO_RESUME.with(std::cell::Cell::get) && crate::procs::resume(pid);
    #[cfg(not(test))]
    let resumed = crate::procs::resume(pid);
    if !resumed {
        return Err("it would not resume in its job".into());
    }
    Ok(job)
}

impl Asked {
    fn spawn(mut cmd: Command) -> std::io::Result<Asked> {
        // Suspended until it is in its job: what it starts at once would
        // otherwise be born outside it.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000 | 0x0000_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut child = cmd.spawn()?;
        // Not let run outside its job: what it started there would have
        // nothing to end it once the CLI is gone. Still suspended, it has
        // started nothing; one that will not resume is taken down too, rather
        // than left suspended with the account's lock held for it.
        #[cfg(windows)]
        {
            match contain(child.id()) {
                Ok(job) => Ok(Asked { child, job }),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    Err(std::io::Error::other(e))
                }
            }
        }
        #[cfg(not(windows))]
        Ok(Asked { child })
    }

    /// Whether the CLI has exited. On Unix it is left unreaped, so its pid,
    /// which is its group's id, goes to no other process before `sweep`.
    fn exited(&mut self) -> std::io::Result<bool> {
        #[cfg(unix)]
        {
            // SAFETY: a zeroed siginfo_t is a valid one for waitid to fill,
            // asked of a child of this process; WNOWAIT leaves it a zombie.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
                if libc::waitid(libc::P_PID, self.child.id(), &mut info, flags) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // Not exited yet, it is left as it was: si_code 0. Only an
                // exit counts: macOS's waitid can report a stopped child
                // despite WEXITED (golang/go#19314), so CLD_STOPPED and the
                // like are polled past, as a CLI not out yet.
                Ok(matches!(info.si_code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED))
            }
        }
        #[cfg(not(unix))]
        self.child.try_wait().map(|status| status.is_some())
    }

    /// Ends whatever is left of the tree, the CLI too if it is still there,
    /// and reaps it. On Windows its stdout reaches its end then: nothing in
    /// the job may break away from it, so whatever held it is gone. On Unix,
    /// what the group and the walk from a live CLI reach: a descendant that
    /// made a session of its own and was orphaned before the sweep escapes
    /// both, and may hold the stdout on (`initialize`'s reader).
    fn sweep(mut self) {
        // Every member, what the CLI left behind as it exited among them.
        #[cfg(windows)]
        self.job.end();
        #[cfg(unix)]
        {
            // While the CLI runs, the walk finds what left its group (a
            // session of its own); the group, what outlived the CLI.
            crate::pty::kill_tree(Some(self.child.id()));
            // SAFETY: a plain signal to the group this CLI leads, whose id is
            // still its own: the CLI is not reaped yet.
            unsafe {
                libc::killpg(self.child.id() as i32, libc::SIGKILL);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Closes the CLI's stdin and gives it `grace` to exit by itself, then takes
/// down what is left of its tree (`Asked::sweep`), the CLI too if it is
/// still there. Whether it exited by itself.
fn let_go(mut asked: Asked, stdin: Option<ChildStdin>, grace: Duration) -> bool {
    drop(stdin);
    let deadline = Instant::now() + grace;
    let by_itself = loop {
        match asked.exited() {
            Ok(true) => break true,
            Ok(false) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => break false,
        }
    };
    asked.sweep();
    by_itself
}

/// The model asks whose CLI may still be running, for Luna's own exit to
/// wait on (`wait_for_asks`): one left running behind Luna would not be
/// taken down if it stayed, nor what it leaves, and the account's lock and
/// the CLI version would be let go under it.
struct Pending {
    state: Mutex<Asks>,
    done: Condvar,
}

struct Asks {
    running: usize,
    /// Luna is on its way out for good (`wait_for_asks`): no ask starts any
    /// more, and one still waiting for its answer stops waiting and goes
    /// into its grace at once.
    leaving: bool,
    /// Waits for an update's install under way (`wait_for_asks_before_install`):
    /// the same while they last, and over once they return, so a reload or
    /// an install that never comes back cannot leave the asks refused.
    installing: usize,
}

/// One wait for an update's install counted in its `Pending` while it lasts.
struct Installing<'a>(&'a Pending);

impl Drop for Installing<'_> {
    fn drop(&mut self) {
        self.0.lock().installing -= 1;
    }
}

/// One ask counted in its `Pending` while it lives.
struct Counted(&'static Pending);

/// How often an ask waiting for its answer looks whether Luna is leaving.
const LEAVING_POLL: Duration = Duration::from_millis(100);

/// The most Luna's exit waits for its asks: every one is in its grace within
/// `LEAVING_POLL` of the exit, and its sweep takes a moment after the grace.
const EXIT_WAIT: Duration = Duration::from_secs(12);

impl Pending {
    const fn new() -> Pending {
        Pending { state: Mutex::new(Asks { running: 0, leaving: false, installing: 0 }), done: Condvar::new() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Asks> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The ask counted, or None while Luna is leaving: it is not to start.
    fn count(&'static self) -> Option<Counted> {
        let mut asks = self.lock();
        if asks.leaving() {
            return None;
        }
        asks.running += 1;
        Some(Counted(self))
    }

    fn leaving(&self) -> bool {
        self.lock().leaving()
    }

    /// Waits up to `within` for every ask counted to be done; whether they are.
    fn wait(&self, within: Duration) -> bool {
        let asks = self.lock();
        let (asks, _) = self.done.wait_timeout_while(asks, within, |a| a.running > 0).unwrap_or_else(|e| e.into_inner());
        asks.running == 0
    }

    /// Luna leaves: no ask starts from here, those waiting for an answer go
    /// into their grace now, and this waits up to `within` for all to be done.
    fn leave(&self, within: Duration) -> bool {
        self.lock().leaving = true;
        self.wait(within)
    }

    /// An update's install is next: as `leave` while this waits, after
    /// which asks start again, whether the install then ends Luna or not.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn before_install(&self, within: Duration) -> bool {
        self.lock().installing += 1;
        let _installing = Installing(self);
        self.wait(within)
    }
}

impl Asks {
    fn leaving(&self) -> bool {
        self.leaving || self.installing > 0
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.lock().running -= 1;
        self.0.done.notify_all();
    }
}

static PENDING: Pending = Pending::new();

/// For the ways out that end Luna whatever happens (the end of the event
/// loop, Windows' Restart Manager): starts no more model asks, has those
/// waiting for an answer stop and take their grace now, and waits for all
/// to be done, so a few seconds past `EXIT_GRACE` at most (`EXIT_WAIT`).
/// Whether none is left.
pub fn wait_for_asks() -> bool {
    logged_wait(|| PENDING.leave(EXIT_WAIT))
}

/// `wait_for_asks` for an update's install, which the frontend starts once
/// this returns and which may not come: a page reloaded meanwhile (a DPI
/// correction, the watchdog's recovery) never installs, nor says it stays.
/// So the asks are refused only while this waits, never left refused. An
/// ask started in the moment between this and the install's end of the
/// process is not waited for, a residual taken as it is. Windows only: the
/// install ends the process there alone.
#[cfg(windows)]
pub fn wait_for_asks_before_install() -> bool {
    logged_wait(|| PENDING.before_install(EXIT_WAIT))
}

fn logged_wait(wait: impl FnOnce() -> bool) -> bool {
    let started = Instant::now();
    let done = wait();
    if !done {
        crate::log::warn("claude-models", "leaving with a model ask still running");
    } else if started.elapsed() > Duration::from_millis(100) {
        crate::log::warn("claude-models", &format!("waited {} ms for a model ask to be done", started.elapsed().as_millis()));
    }
    done
}

/// Asks the CLI `initialize` and waits up to `within` for its answer, or
/// until Luna is leaving: the answer as read, or None when it gave none.
/// Either way it is let go (`let_go`, given `grace`) on a thread of its own,
/// holding `held` and counted (`pending`) until it is gone.
fn initialize<H: Send + 'static>(mut asked: Asked, held: H, pending: Counted, within: Duration, grace: Duration) -> Option<Option<Answer>> {
    let request_id = format!("luna-models-{}", crate::throttle::now_ms());
    let mut stdin = asked.child.stdin.take();
    let sent = match stdin.as_mut() {
        Some(s) => writeln!(s, "{}", initialize_request(&request_id)).and_then(|_| s.flush()),
        None => Err(std::io::ErrorKind::BrokenPipe.into()),
    };
    let stdout = asked.child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    // Nothing waits for this thread, and it holds nothing but the pipe: on
    // Unix a descendant that escaped the sweep (`Asked::sweep`) may keep it
    // reading until Luna exits, which costs a thread, never the ask's end.
    std::thread::spawn(move || {
        let Some(out) = stdout else { return };
        let mut tx = Some(tx);
        // Read to the end, past the answer: a CLI still on its way out must
        // not meet a closed pipe. On Windows the end comes with the sweep at
        // the latest.
        for line in std::io::BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if line.contains("\"control_response\"") {
                if let Some(tx) = tx.take() {
                    let _ = tx.send(parse_initialize(&line, &request_id));
                }
            }
        }
    });
    let answer = sent.ok().and_then(|_| {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || pending.0.leaving() {
                return None;
            }
            match rx.recv_timeout(left.min(LEAVING_POLL)) {
                Ok(answer) => return Some(answer),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    });
    // Answered or not, it may be saving a renewed token (`EXIT_GRACE`): it
    // leaves by itself, behind, and the answer is used meanwhile. What the
    // ask holds is held until it is gone, and it is counted until then.
    std::thread::spawn(move || {
        if !let_go(asked, stdin, grace) {
            crate::log::warn("claude-models", "Claude Code did not exit after the initialize ask; taken down");
        }
        drop(held);
        drop(pending);
    });
    answer
}

/// What the CLI said to the ask.
pub(crate) struct Said {
    pub(crate) models: Vec<ClaudeModel>,
    /// Whether it is the account's own list (`parse_initialize`).
    pub(crate) signed_in: bool,
    /// What it runs on when nothing names a model (`Answer`).
    default_model: Option<String>,
    /// The version that ran, from the hold on the very directory it was
    /// started from; None for an exe that is no managed copy.
    pub(crate) version: Option<String>,
}

fn version_of(held: &Option<crate::cli::InUse>) -> Option<String> {
    held.as_ref().map(|h| h.version().to_owned())
}

/// The CLI an ask runs: `cli::for_account`'s exe, its hold and its prefix.
type AskExe = (PathBuf, Option<crate::cli::InUse>, &'static [&'static str]);

/// `ask_cli` on the CLI current now.
#[cfg(any(test, luna_test))]
pub(crate) fn from_cli(account_path: &str) -> Option<Said> {
    ask_cli(account_path, crate::cli::for_account(Provider::Claude, account_path, None).ok()?)
}

/// Claude Code started headless on the account (`ASK_ARGS`), asked
/// `initialize` and let go: no prompt is sent, so no turn runs and no
/// conversation is written. Answered or not, it gets `EXIT_GRACE` to leave
/// by itself once its stdin is closed, on a thread of its own; then what is
/// left of its tree is taken down. The version is held while it runs, so the
/// sweep does not take its directory meanwhile.
fn ask_cli(account_path: &str, (exe, on_version, prefix): AskExe) -> Option<Said> {
    // The window runs this too, and a window run as administrator runs no CLI.
    crate::elevation::guard().ok()?;
    // Started on the account, the CLI may renew its token.
    if !crate::token_use::allowed("asking Claude Code for its models", account_path) {
        return None;
    }
    let version = version_of(&on_version);
    let cwd = crate::paths::data_dir().join(ASK_CWD);
    if let Err(e) = crate::secret::private_dir(&cwd) {
        crate::log::warn("claude-models", &format!("not asking Claude Code for its models: {}: {e}", cwd.display()));
        return None;
    }
    // The CLI rewrites the account's `.claude.json` as it starts, from what
    // it read: a trust mark Luna wrote meanwhile would
    // be lost. Luna's own writes of that file take this account's lock, so
    // the ask holds it until the CLI is gone, and a write waits out its few
    // seconds. Per account, and not `editing`: settings.json and other
    // accounts' files are not the CLI's to touch here and never wait. The
    // narrow rewrite lock, not the table of interactive sessions, is the gate.
    let rewriting = match crate::account_settings::rewriting_claude_config(account_path, ASK_WAIT) {
        Ok(held) => held,
        Err(e) => {
            crate::log::warn("claude-models", &format!("not asking Claude Code for its models: {e}"));
            return None;
        }
    };
    let mut cmd = Command::new(exe);
    cmd.args(prefix)
        .args(ASK_ARGS)
        .current_dir(&cwd)
        .env("CLAUDE_CONFIG_DIR", account_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::pty::clean_env(&mut cmd);
    // Counted before it starts, so Luna's exit, from then on, waits for it.
    let Some(counted) = PENDING.count() else {
        crate::log::warn("claude-models", "not asking Claude Code for its models: Luna is leaving");
        return None;
    };
    let asked = match Asked::spawn(cmd) {
        Ok(asked) => asked,
        Err(e) => {
            crate::log::warn("claude-models", &format!("not asking Claude Code for its models: {e}"));
            return None;
        }
    };
    let answer = initialize(asked, (on_version, rewriting), counted, ASK_TIMEOUT, EXIT_GRACE);
    match answer {
        Some(Some(Answer { models, signed_in, default_model })) => Some(Said { models, signed_in, default_model, version }),
        Some(None) => {
            surprise(account_path, "initialize", "the CLI's initialize answer is not in the format Luna knows");
            None
        }
        None if PENDING.leaving() => {
            crate::log::warn("claude-models", "Claude Code had not answered initialize when Luna left");
            None
        }
        None => {
            crate::log::warn("claude-models", "Claude Code did not answer initialize in time");
            None
        }
    }
}

// ------------------------------------------------------------ remembered --

#[derive(Serialize, Deserialize, Clone)]
struct Remembered {
    /// When the CLI answered, in ms.
    at: u64,
    models: Vec<ClaudeModel>,
    /// The model restrictions the settings said when it answered
    /// (`restrictions_in`): an answer given under others is not this one.
    #[serde(default)]
    restrictions: String,
    /// The CLI that answered: an alias is the model that version runs under
    /// it (`opus` is Opus 5.5 to 2.1.353 and Opus 5.6 to 2.1.354), so
    /// another's answer is asked again. None from before it was kept.
    #[serde(default)]
    version: Option<String>,
    /// What the CLI runs on when nothing names a model. None from before it
    /// was kept, or where the answer did not say.
    #[serde(default)]
    default_model: Option<String>,
    /// Whose answer it is (`who`): the default goes by the plan, so another
    /// sign-in's is not this one's. None from before it was kept.
    #[serde(default)]
    who: Option<String>,
}

/// How long an answer stands before it is asked again, behind.
const REMEMBERED_FOR_MS: u64 = 6 * 3600 * 1000;

/// The same for the default alone, asked for as New chat opens: a folder
/// ticked as trusted there waits until the CLI asked is gone
/// (`rewriting_claude_config`), so it is asked no oftener than it has to be.
const DEFAULT_FOR_MS: u64 = 24 * 3600 * 1000;

/// What the CLI last said per account, in Luna's data folder: an account
/// that has never run since keeps its list across restarts.
fn store_file() -> PathBuf {
    crate::paths::data_dir().join("claude-models.json")
}

/// Larger than any list of a handful of accounts: a file past it is not Luna's.
const STORE_MAX: u64 = 1 << 20;

/// What the store holds, read only if it is this user's alone, a plain file
/// and of a sane size (`secret::read_private`); anything else is not taken.
fn read_store(file: &Path) -> HashMap<String, Remembered> {
    match crate::secret::read_private(file, STORE_MAX) {
        Ok(Some(bytes)) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Ok(None) => HashMap::new(),
        Err(e) => {
            crate::log::warn("claude-models", &e.to_string());
            HashMap::new()
        }
    }
}

fn remember_in(file: &Path, account_path: &str, answer: Remembered) {
    let mut all = read_store(file);
    all.insert(crate::paths::path_key(account_path), answer);
    match serde_json::to_vec_pretty(&all) {
        Ok(bytes) => {
            if let Err(e) = crate::secret::write_private(file, &bytes) {
                crate::log::warn("claude-models", &format!("could not keep the model list: {e}"));
            }
        }
        Err(e) => crate::log::warn("claude-models", &format!("could not keep the model list: {e}")),
    }
}

fn store_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

fn remembered(account_path: &str) -> Option<Remembered> {
    let _held = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    read_store(&store_file()).remove(&crate::paths::path_key(account_path))
}

fn remember(account_path: &str, answer: Remembered) {
    let _held = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    remember_in(&store_file(), account_path, answer);
}

// ------------------------------------------------------------- choosing --

/// What is known of an account's list without running anything, and whether
/// the CLI should be asked behind it.
#[derive(Debug, PartialEq)]
enum Known {
    Current(Vec<ClaudeModel>),
    Stale(Vec<ClaudeModel>),
    Nothing,
}

/// The order of the module doc: a current catalog; a current answer, unless
/// a catalog newer than it says otherwise; a stale catalog; a stale answer.
/// An answer is current only from `version`, the CLI sessions start on now,
/// and not where either's is not known.
fn choose(catalog: Option<Catalog>, remembered: Option<Remembered>, version: Option<&str>, now: u64) -> Known {
    let answer_current = version.is_some()
        && remembered.as_ref().is_some_and(|r| r.version.as_deref() == version && now.saturating_sub(r.at) < REMEMBERED_FOR_MS);
    match (catalog, remembered) {
        (Some(c), _) if now < c.stale_at => Known::Current(c.models),
        (c, Some(r)) if answer_current && c.as_ref().is_none_or(|c| r.at > c.fetched_at) => Known::Current(r.models),
        (Some(c), _) => Known::Stale(c.models),
        (None, Some(r)) => Known::Stale(r.models),
        (None, None) => Known::Nothing,
    }
}

/// The settings keys with which an account or the machine narrows or
/// reshapes the model list. Claude Code applies them to its picker and to
/// its `initialize` answer (seen live on 2.1.322: `availableModels` in the
/// account's settings.json narrowed the answer), but not to the catalog file,
/// whose matching rules (families, ids, `availableModelsMatch`, managed over
/// user) are its own and not Luna's to copy.
const RESTRICTING_KEYS: [&str; 3] = ["availableModels", "deniedModels", "modelPicker"];

/// What the account's settings.json and the machine's managed settings, the
/// layers the ask reads (it runs in an empty folder: no project's), say of
/// `RESTRICTING_KEYS`, as a hash; empty where none says any. Not empty: the
/// catalog is not offered as it is, and the list is the CLI's own answer,
/// which applies them, and only one given under the same restrictions.
fn restrictions_in(files: &[PathBuf]) -> String {
    let said: Vec<serde_json::Value> = files
        .iter()
        .map(|f| crate::claude::defaults::read_settings(f).unwrap_or_default())
        .flat_map(|v| RESTRICTING_KEYS.map(|k| v[k].clone()))
        .collect();
    if said.iter().all(serde_json::Value::is_null) {
        return String::new();
    }
    hashed(&serde_json::Value::Array(said).to_string())
}

fn hashed(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Who the account is signed in as, hashed, as the store has no need of the
/// identity itself; None signed out, or where the account does not say.
fn who(account_path: &str) -> Option<String> {
    crate::claude::limits::signed_in_now(account_path).map(|id| hashed(&id))
}

fn restrictions(account_path: &str) -> String {
    restrictions_in(&[Path::new(account_path).join("settings.json"), crate::claude::defaults::managed_dir().join("managed-settings.json")])
}

/// `choose`, with the catalog left out under restrictions and an answer given
/// under other restrictions than today's dropped, current or not: it would
/// list what the account may no longer pick, or leave out what it now may.
fn choose_under(catalog: Option<Catalog>, remembered: Option<Remembered>, restrictions: &str, version: Option<&str>, now: u64) -> Known {
    let catalog = catalog.filter(|_| restrictions.is_empty());
    choose(catalog, remembered.filter(|r| r.restrictions == restrictions), version, now)
}

fn known(account_path: &str) -> Known {
    let restrictions = restrictions(account_path);
    let catalog = if restrictions.is_empty() { read_catalog(account_path) } else { None };
    let version = crate::cli::current_version(Provider::Claude);
    choose_under(catalog, remembered(account_path), &restrictions, version.as_deref(), crate::throttle::now_ms())
}

/// The list as far as it can be had without running the CLI, the aliases
/// where nothing is known: for checking a spawn and for `luna_account_get`.
pub fn models_known(account_path: &str) -> Vec<ClaudeModel> {
    match known(account_path) {
        Known::Current(m) | Known::Stale(m) => m,
        Known::Nothing => aliases(),
    }
}

/// The models of the account's catalog, current or not: their default efforts
/// go by full id, which means one model to every version (claude/defaults.rs).
pub(crate) fn catalog_models(account_path: &str) -> Vec<ClaudeModel> {
    read_catalog(account_path).map(|c| c.models).unwrap_or_default()
}

/// The accounts whose list the CLI is being asked for now, and the version
/// last asked and when: one ask per account at a time, and not again of that
/// version for a few minutes after one that brought nothing.
#[derive(Default)]
struct Asking {
    now: HashSet<String>,
    last: HashMap<String, (Option<String>, Instant)>,
}

fn asking() -> &'static Mutex<Asking> {
    static A: OnceLock<Mutex<Asking>> = OnceLock::new();
    A.get_or_init(Default::default)
}

const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);

impl Asking {
    /// Whether `version` may be asked for the account `key` now; if so, it is
    /// counted as asked.
    fn begin(&mut self, key: &str, version: Option<String>) -> bool {
        let lately = self.last.get(key).is_some_and(|(asked, at)| *asked == version && at.elapsed() < ASK_AGAIN_AFTER);
        if lately || !self.now.insert(key.to_owned()) {
            return false;
        }
        self.last.insert(key.to_owned(), (version, Instant::now()));
        true
    }
}

/// An ask that may go ahead, counted from here (`Asking`) until it is dropped.
struct Ask {
    account_path: String,
    exe: AskExe,
}

impl Drop for Ask {
    fn drop(&mut self) {
        asking().lock().unwrap_or_else(|e| e.into_inner()).now.remove(&crate::paths::path_key(&self.account_path));
    }
}

/// The ask of the CLI current now, or None where it is not to be asked: the
/// very executable the ask would run is being asked for this account already,
/// or was lately.
fn begin_ask(account_path: &str) -> Option<Ask> {
    crate::elevation::guard().ok()?;
    let exe = crate::cli::for_account(Provider::Claude, account_path, None).ok()?;
    let begun = asking().lock().unwrap_or_else(|e| e.into_inner()).begin(&crate::paths::path_key(account_path), version_of(&exe.1));
    begun.then(|| Ask { account_path: account_path.to_owned(), exe })
}

/// Asks the CLI; what it says is remembered. None when it said nothing usable.
fn ask(mut ask: Ask) -> Option<Vec<ClaudeModel>> {
    let account_path = ask.account_path.clone();
    // As the settings and the sign-in are when it starts: an answer is kept
    // under them.
    let (restrictions, who) = (restrictions(&account_path), who(&account_path));
    // The hold goes with the CLI; `ask` still counts it until this returns.
    let exe = (std::mem::take(&mut ask.exe.0), ask.exe.1.take(), ask.exe.2);
    let said = ask_cli(&account_path, exe)?;
    let models = said.models.clone();
    if let Some(answer) = to_keep(said, restrictions, who, crate::throttle::now_ms()) {
        remember(&account_path, answer);
    }
    Some(models)
}

/// What is kept of an answer. Signed out, the CLI lists what it would offer
/// anyone, not this account: good for this once, not to keep.
fn to_keep(said: Said, restrictions: String, who: Option<String>, at: u64) -> Option<Remembered> {
    let Said { models, signed_in, default_model, version } = said;
    signed_in.then_some(Remembered { at, models, restrictions, version, default_model, who })
}

pub fn models_for(account_path: &str) -> Vec<ClaudeModel> {
    match known(account_path) {
        Known::Current(m) => m,
        Known::Stale(m) => {
            ask_behind(account_path);
            m
        }
        Known::Nothing => begin_ask(account_path).and_then(ask).unwrap_or_else(aliases),
    }
}

/// A thread only for an ask that goes ahead: every helper's launch comes here.
fn ask_behind(account_path: &str) {
    if let Some(begun) = begin_ask(account_path) {
        std::thread::spawn(move || ask(begun));
    }
}

/// Waits until the account `key` is not being asked for, `within` at most.
fn await_ask(key: &str, within: Duration) {
    let deadline = Instant::now() + within;
    while asking().lock().unwrap_or_else(|e| e.into_inner()).now.contains(key) && Instant::now() < deadline {
        std::thread::sleep(LEAVING_POLL);
    }
}

/// The default a kept answer gives, and whether to ask again behind it: one
/// given under other restrictions, to another sign-in or by another CLI
/// version is not this one's.
fn default_in(answer: Option<Remembered>, restrictions: &str, who: &str, version: Option<&str>, now: u64) -> Option<(String, bool)> {
    let answer = answer.filter(|r| version.is_some() && r.version.as_deref() == version && r.restrictions == restrictions)?;
    let answer = Some(answer).filter(|r| r.who.as_deref() == Some(who))?;
    Some((answer.default_model?, now.saturating_sub(answer.at) >= DEFAULT_FOR_MS))
}

fn default_kept(account_path: &str) -> Option<(String, bool)> {
    let version = crate::cli::current_version(Provider::Claude);
    let who = who(account_path)?;
    default_in(remembered(account_path), &restrictions(account_path), &who, version.as_deref(), crate::throttle::now_ms())
}

/// The model Claude Code runs a chat of the account on where no settings file
/// names one, by its full id, for New chat to show; None where the CLI does
/// not say. The catalog file does not have it, so an account with a current
/// catalog may be asked for this alone. An ask already under way is waited
/// for: it brings the same answer.
fn default_model_for(account_path: &str) -> Option<String> {
    // Signed out, no answer would be kept.
    who(account_path)?;
    if let Some((model, stale)) = default_kept(account_path) {
        if stale {
            ask_behind(account_path);
        }
        return Some(model);
    }
    match begin_ask(account_path) {
        Some(begun) => {
            ask(begun);
        }
        None => await_ask(&crate::paths::path_key(account_path), ASK_LONGEST),
    }
    default_kept(account_path).map(|(model, _)| model)
}

/// Whether the variable `name` has a say in the model a chat with none picked
/// runs on: `ANTHROPIC_MODEL`, `ANTHROPIC_DEFAULT_MODEL` or a family's
/// `ANTHROPIC_DEFAULT_OPUS_MODEL`. In any case, as Windows takes it.
fn names_a_model(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name == "ANTHROPIC_MODEL" || (name.starts_with("ANTHROPIC_DEFAULT_") && name.ends_with("MODEL"))
}

/// Whether the default the CLI gave the ask is what a chat in `folder` runs
/// on. Not where a variable names a model, in a settings file or among those
/// the chat inherits: the `initialize` answer leaves `ANTHROPIC_MODEL` out
/// (2.1.356), and the ask runs in an empty folder, without a project's
/// files. Nor where a settings file will not read, which may set one.
fn own_default_holds(account_path: &str, folder: &str, managed: &Path, inherited: impl Iterator<Item = String>) -> bool {
    let Some(files) = crate::claude::defaults::settings_of(account_path, folder, managed) else { return false };
    let in_files = files.iter().filter_map(|f| f["env"].as_object()).flatten().filter(|(_, v)| !v.is_null()).map(|(k, _)| k.clone());
    !in_files.chain(inherited).any(|name| names_a_model(&name))
}

/// Async and off to a blocking thread, as `claude_models` is and under the
/// same check of the path. None too where the CLI's own default may not be
/// what the chat runs on (`own_default_holds`).
pub async fn claude_default_model(account_path: OrEmpty<AccountPath>, folder: String) -> Option<String> {
    let account_path = account_path.into_string();
    if account_path.is_empty() {
        return None;
    }
    let own = move || {
        // The core's own variables are the chat's too (`pty::clean_env`).
        let inherited = std::env::vars_os().map(|(name, _)| name.to_string_lossy().into_owned());
        let managed = crate::claude::defaults::managed_dir();
        own_default_holds(&account_path, &folder, &managed, inherited).then(|| default_model_for(&account_path)).flatten()
    };
    crate::runtime::spawn_blocking(own).await.ok().flatten()
}

#[cfg(test)]
thread_local! {
    /// The accounts `refresh_for_launch` would have asked for, on this test
    /// thread: a unit test starts no CLI.
    pub(crate) static REFRESHED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// For a helper's launch, which does not wait for the list its model was
/// looked up in (`models_known`): a list not current is asked for behind it.
pub(crate) fn refresh_for_launch(account_path: &str) {
    if matches!(known(account_path), Known::Current(_)) {
        return;
    }
    #[cfg(test)]
    REFRESHED.with(|r| r.borrow_mut().push(account_path.to_owned()));
    #[cfg(not(test))]
    ask_behind(account_path);
}

/// Format surprises, logged once per account and source.
fn surprise(account_path: &str, source: &str, what: &str) {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let key = format!("{source}\n{}", crate::paths::path_key(account_path));
    if SEEN.get_or_init(Default::default).lock().map(|mut s| s.insert(key)).unwrap_or(false) {
        crate::log::warn("claude-models", &format!("{account_path}: {what}"));
    }
}

/// Async and off to a blocking thread: asking the CLI takes seconds.
///
/// A miss runs Claude Code with `CLAUDE_CONFIG_DIR` set to the account, which
/// reads its settings and credentials and may renew its token there: the
/// page's path is held to an account folder of Luna's (boundary.rs). An empty
/// one, no account chosen yet, lists nothing and runs nothing.
pub async fn claude_models(account_path: OrEmpty<AccountPath>) -> Vec<ClaudeModel> {
    let account_path = account_path.into_string();
    if account_path.is_empty() {
        return vec![];
    }
    crate::runtime::spawn_blocking(move || models_for(&account_path)).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = include_str!("testdata/model-catalog-2.1.322.json");
    const INITIALIZE: &str = include_str!("testdata/initialize-2.1.322.json");
    const INITIALIZE_SIGNED_IN: &str = include_str!("testdata/initialize-signed-in-2.1.322.json");
    /// Fetched on 2026-12-22, the day of 2.1.354: only what Luna reads is
    /// kept of each model, and nothing of the account's own (`state`).
    const CATALOG_2_1_354: &str = include_str!("testdata/model-catalog-2.1.354.json");
    const INITIALIZE_2_1_354: &str = include_str!("testdata/initialize-2.1.354.json");

    fn catalog() -> Catalog {
        parse_catalog(CATALOG).expect("the 2.1.322 catalog reads")
    }

    fn slugs(m: &[ClaudeModel]) -> Vec<&str> {
        m.iter().map(|m| m.slug.as_str()).collect()
    }

    #[test]
    fn the_catalog_lists_main_models_by_alias_and_the_rest_by_id() {
        let c = catalog();
        assert_eq!(
            slugs(&c.models),
            ["opus", "fable", "sonnet", "haiku", "claude-fable-5-1", "claude-haiku-4-5-20251001", "claude-opus-4-7"]
        );
        let opus = &c.models[0];
        assert_eq!(opus.model_id.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(opus.display_name, "Opus 5.5");
        assert!(!opus.more);
        assert_eq!(opus.efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(opus.default_effort.as_deref(), Some("medium"));
        assert_eq!(opus.effort_hints.get("medium").map(String::as_str), Some("Recommended"));
        assert!(opus.effort_hints.get("max").is_some_and(|h| h.contains("3.5")), "a tooltip wins over a badge");
        let older = &c.models[6];
        assert!(older.more);
        assert_eq!(older.display_name, "Opus 4.7");
        assert_eq!(older.default_effort.as_deref(), Some("xhigh"));
    }

    /// Two of a family in the main section: the alias is the one it targets,
    /// the other goes by its id.
    #[test]
    fn the_2_1_354_sources_have_opus_and_sonnet_as_5_6() {
        let c = parse_catalog(CATALOG_2_1_354).expect("the 2.1.354 catalog reads");
        assert_eq!(slugs(&c.models)[..6], ["opus", "claude-opus-5-5", "fable", "sonnet", "claude-sonnet-5-5", "haiku"]);
        assert!(c.models[..6].iter().all(|m| !m.more && m.default_effort.as_deref() == Some("medium")));
        assert!(!slugs(&c.models).contains(&"claude-sonnet-4-6"), "deprecated and disabled");
        let line = serde_json::from_str::<serde_json::Value>(INITIALIZE_2_1_354).unwrap().to_string();
        let Answer { models: m, signed_in, .. } = parse_initialize(&line, "r1").unwrap();
        assert!(!signed_in, "recorded on a signed-out throwaway account");
        assert_eq!(slugs(&m), ["opus", "fable", "sonnet", "haiku"]);
        for models in [&c.models, &m] {
            let id = |slug: &str| models.iter().find(|m| m.slug == slug).and_then(|m| m.model_id.clone());
            assert_eq!(id("opus").as_deref(), Some("claude-opus-5-6"));
            assert_eq!(id("sonnet").as_deref(), Some("claude-sonnet-5-6"));
        }
    }

    #[test]
    fn a_model_without_thinking_takes_no_effort() {
        let haiku = catalog().models.into_iter().find(|m| m.slug == "claude-haiku-4-5-20251001").unwrap();
        assert!(haiku.efforts.is_empty());
        assert_eq!(haiku.default_effort, None);
    }

    #[test]
    fn the_alias_goes_only_to_the_model_it_targets_in_the_main_section() {
        let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
        // The alias moves to an older Opus: the main one is named by id now,
        // and the older one, overflow, still by its id.
        v["catalog"]["config"]["provider_alias_targets"]["opus"]["default"] = "claude-opus-4-7".into();
        let c = parse_catalog(&v.to_string()).unwrap();
        assert!(slugs(&c.models).contains(&"claude-opus-5-5"));
        assert!(slugs(&c.models).contains(&"claude-opus-4-7"));
        assert!(!slugs(&c.models).contains(&"opus"));
        // A family Luna has never heard of comes in by its alias all the same.
        let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
        v["catalog"]["config"]["models"][0]["short_name"] = "Mythos".into();
        v["catalog"]["config"]["provider_alias_targets"]["mythos"] = serde_json::json!({ "default": "claude-opus-5-5" });
        assert_eq!(parse_catalog(&v.to_string()).unwrap().models[0].slug, "mythos");
    }

    #[test]
    fn a_disabled_model_leaves_the_other_models_and_their_efforts_intact() {
        let expected = catalog().models;
        for section in ["main", "overflow", "deprecated"] {
            let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
            let models = v["catalog"]["config"]["models"].as_array_mut().unwrap();
            let mut disabled = models[0].clone();
            disabled["section"] = section.into();
            disabled["disabled"] = true.into();
            models.insert(0, disabled);
            assert_eq!(parse_catalog(&v.to_string()).unwrap().models, expected);
        }
    }

    #[test]
    fn an_all_disabled_catalog_is_valid_and_lists_no_models() {
        let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
        for model in v["catalog"]["config"]["models"].as_array_mut().unwrap() {
            model["disabled"] = true.into();
        }
        assert!(parse_catalog(&v.to_string()).unwrap().models.is_empty());
    }

    #[test]
    fn an_enabled_deprecated_model_is_listed_by_id_among_older_models() {
        let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
        let model = &mut v["catalog"]["config"]["models"][0];
        model["section"] = "deprecated".into();
        model["disabled"] = false.into();
        let mut expected = catalog().models;
        expected[0].slug = expected[0].model_id.clone().unwrap();
        expected[0].more = true;
        assert_eq!(parse_catalog(&v.to_string()).unwrap().models, expected);
    }

    #[test]
    fn a_catalog_that_is_no_such_file_is_skipped() {
        let bad = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
            f(&mut v);
            parse_catalog(&v.to_string()).is_none()
        };
        assert!(bad(&|v| v["version"] = 3.into()));
        assert!(bad(&|v| v["staleAt"] = "soon".into()));
        assert!(bad(&|v| v["catalog"]["config"]["models"] = serde_json::json!([])));
        assert!(bad(&|v| {
            for m in v["catalog"]["config"]["models"].as_array_mut().unwrap() {
                m["id"] = serde_json::Value::Null;
            }
        }));
        assert!(parse_catalog("{not json").is_none());
    }

    /// One odd row says nothing of the others.
    #[test]
    fn a_model_in_an_unknown_form_is_left_out_alone() {
        let whole = catalog().models;
        let without = |index: usize, f: &dyn Fn(&mut serde_json::Value)| {
            let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
            let model = &mut v["catalog"]["config"]["models"][index];
            let id = model["id"].as_str().unwrap().to_owned();
            f(model);
            let c = parse_catalog(&v.to_string()).unwrap();
            assert_eq!(c.odd, 1, "{id}");
            let left: Vec<_> = whole.iter().filter(|m| m.model_id.as_deref() != Some(&id)).cloned().collect();
            assert!(c.models == left && left.len() + 1 == whole.len(), "{id}: {:?}", slugs(&c.models));
        };
        without(2, &|m| m["section"] = "featured".into());
        without(0, &|m| m["disabled"] = "true".into());
        without(1, &|m| m["id"] = serde_json::Value::Null);
        without(0, &|m| m["runtime"]["effort_levels"] = serde_json::json!(["low", 5]));
        without(0, &|m| m["thinking"] = serde_json::json!({}));
        // An alias that points nowhere Luna can read leaves its model by id.
        let mut v: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
        v["catalog"]["config"]["provider_alias_targets"]["opus"] = 5.into();
        let c = parse_catalog(&v.to_string()).unwrap();
        assert_eq!((c.odd, slugs(&c.models)[..2].to_vec()), (0, vec!["claude-opus-5-5", "fable"]));
        v["catalog"]["config"]["provider_alias_targets"] = serde_json::Value::Null;
        assert!(parse_catalog(&v.to_string()).unwrap().models.iter().all(|m| m.slug == m.id()));
    }

    #[test]
    fn the_initialize_answer_lists_the_aliases_with_their_levels() {
        // The fixture is pretty-printed; the CLI writes it as one line.
        let line = serde_json::from_str::<serde_json::Value>(INITIALIZE).unwrap().to_string();
        let Answer { models: m, signed_in, .. } = parse_initialize(&line, "r1").unwrap();
        assert!(!signed_in, "recorded on a signed-out throwaway account");
        assert_eq!(slugs(&m), ["opus", "fable", "sonnet", "haiku"], "no `default` entry");
        assert_eq!(m[0].model_id.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(m[0].display_name, "Opus");
        assert_eq!(m[0].efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert!(m.iter().all(|m| !m.more));
    }

    #[test]
    fn a_signed_in_answer_is_the_accounts_and_lists_the_same_aliases() {
        // Recorded on a signed-in clone (its email taken out): the same four
        // aliases, no older models, and an account with no `tokenSource`.
        let line = serde_json::from_str::<serde_json::Value>(INITIALIZE_SIGNED_IN).unwrap().to_string();
        let Answer { models: m, signed_in, .. } = parse_initialize(&line, "r1").unwrap();
        assert!(signed_in);
        assert_eq!(slugs(&m), ["opus", "fable", "sonnet", "haiku"]);
        assert_eq!(m[3].model_id.as_deref(), Some("claude-haiku-5-5"));
    }

    #[test]
    fn an_initialize_answer_out_of_shape_is_not_taken() {
        let line = |models: serde_json::Value| {
            serde_json::json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "r1",
                "response": { "models": models, "account": { "subscriptionType": "Claude Max", "apiProvider": "firstParty" } } } })
            .to_string()
        };
        let ok = line(serde_json::json!([
            { "value": "opus", "displayName": "Opus", "supportsEffort": true, "supportedEffortLevels": ["low", "high"] },
            { "value": "claude-haiku-4-5-20251001", "displayName": "Haiku 4.5", "supportsEffort": false }
        ]));
        let Answer { models: m, signed_in, .. } = parse_initialize(&ok, "r1").unwrap();
        assert!(signed_in);
        assert!(m[1].more && m[1].efforts.is_empty());
        assert!(parse_initialize(&ok, "r2").is_none(), "another request's answer");
        let odd = serde_json::json!([
            { "value": "opus" },
            { "value": "sonnet", "displayName": "Sonnet", "supportedEffortLevels": "high" },
            { "value": "haiku", "displayName": "Haiku" }
        ]);
        assert_eq!(slugs(&parse_initialize(&line(odd), "r1").unwrap().models), ["haiku"], "each by itself");
        assert!(parse_initialize(&line(serde_json::json!([{ "value": "opus" }])), "r1").is_none());
        assert!(parse_initialize(&line(serde_json::json!({ "opus": {} })), "r1").is_none());
        assert!(parse_initialize(
            &line(serde_json::json!([{ "value": "opus", "displayName": "Opus", "supportedEffortLevels": "high" }])),
            "r1"
        )
        .is_none());
        assert!(parse_initialize(&line(serde_json::json!([])), "r1").is_none());
    }

    /// The `default` entry is no row of the list, but names the model a
    /// session runs on when nothing else does.
    #[test]
    fn an_initialize_answer_names_the_clis_own_default() {
        for (fixture, id) in
            [(INITIALIZE, "claude-opus-5-5"), (INITIALIZE_SIGNED_IN, "claude-opus-5-5"), (INITIALIZE_2_1_354, "claude-opus-5-6")]
        {
            let mut v: serde_json::Value = serde_json::from_str(fixture).unwrap();
            let said = |v: &serde_json::Value| parse_initialize(&v.to_string(), "r1").unwrap().default_model;
            assert_eq!(said(&v).as_deref(), Some(id));
            let models = &mut v["response"]["response"]["models"];
            models[0]["resolvedModel"] = 5.into();
            assert_eq!(said(&v), None, "a form Luna does not know");
            v["response"]["response"]["models"].as_array_mut().unwrap().remove(0);
            assert_eq!(said(&v), None);
        }
    }

    #[test]
    fn a_kept_default_is_this_versions_and_sign_ins_under_these_restrictions() {
        let kept = |default: Option<&str>| {
            Some(Remembered {
                at: 1000,
                models: aliases(),
                restrictions: "r".into(),
                version: Some("2.1.354".into()),
                default_model: default.map(str::to_owned),
                who: Some("me".into()),
            })
        };
        let default_in = |answer, restrictions, version, now| default_in(answer, restrictions, "me", version, now);
        let opus = Some("claude-opus-5-6");
        let fresh = 1000 + DEFAULT_FOR_MS - 1;
        assert_eq!(default_in(kept(opus), "r", Some("2.1.354"), fresh), Some(("claude-opus-5-6".into(), false)));
        assert_eq!(default_in(kept(opus), "r", Some("2.1.354"), fresh + 1), Some(("claude-opus-5-6".into(), true)), "asked again behind");
        assert_eq!(default_in(kept(opus), "r", Some("2.1.355"), fresh), None);
        assert_eq!(default_in(kept(opus), "r", None, fresh), None);
        assert_eq!(default_in(kept(opus), "", Some("2.1.354"), fresh), None);
        assert_eq!(default_in(kept(None), "r", Some("2.1.354"), fresh), None, "kept before Luna took the default");
        assert_eq!(default_in(None, "r", Some("2.1.354"), fresh), None);
        for who in [Some("someone else".to_owned()), None] {
            let other = kept(opus).map(|r| Remembered { who, ..r });
            assert_eq!(default_in(other, "r", Some("2.1.354"), fresh), None, "another sign-in's");
        }
    }

    /// An answer is kept with its default, for the one it was given to; a
    /// signed-out one not at all.
    #[test]
    fn an_answer_is_kept_with_its_default_and_whose_it_is() {
        let said = |fixture: &str| {
            let line = serde_json::from_str::<serde_json::Value>(fixture).unwrap().to_string();
            let Answer { models, signed_in, default_model } = parse_initialize(&line, "r1").unwrap();
            Said { models, signed_in, default_model, version: Some("2.1.322".into()) }
        };
        let kept = to_keep(said(INITIALIZE_SIGNED_IN), "r".into(), Some("me".into()), 5);
        assert_eq!(default_in(kept, "r", "me", Some("2.1.322"), 6), Some(("claude-opus-5-5".into(), false)));
        assert!(to_keep(said(INITIALIZE), "r".into(), Some("me".into()), 5).is_none());
    }

    #[test]
    fn who_is_signed_in_is_no_one_once_signed_out() {
        let root = std::env::temp_dir().join(format!("luna-claude-models-who-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let account = root.to_string_lossy().into_owned();
        let config =
            |id: &str| std::fs::write(root.join(".claude.json"), format!(r#"{{"oauthAccount":{{"accountUuid":"{id}"}}}}"#)).unwrap();
        let token = |t: &str| {
            std::fs::write(root.join(".credentials.json"), format!(r#"{{"claudeAiOauth":{{"accessToken":"a","refreshToken":"{t}"}}}}"#))
                .unwrap()
        };
        config("one");
        assert_eq!(who(&account), None, "no credentials");
        token("r");
        let one = who(&account).expect("signed in");
        assert!(!one.contains("one"), "not the identity itself");
        config("two");
        assert!(who(&account).is_some_and(|two| two != one));
        token("");
        assert_eq!(who(&account), None, "the CLI blanks a refused token");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Whether the CLI's own default holds with `said` in each settings file
    /// in turn (the account's, a project's, the machine's), then with none
    /// and `inherited` in the environment.
    fn holds(tag: &str, said: &str, inherited: &[&str]) -> [bool; 4] {
        let root = std::env::temp_dir().join(format!("luna-claude-models-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (account, folder, managed) = (root.join("account"), root.join("folder"), root.join("managed"));
        for dir in [&account, &folder.join(".claude"), &managed] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let holds = |inherited: &[&str]| {
            let inherited = inherited.iter().map(|s| (*s).to_owned());
            own_default_holds(&account.to_string_lossy(), &folder.to_string_lossy(), &managed, inherited)
        };
        let files = [account.join("settings.json"), folder.join(".claude").join("settings.json"), managed.join("managed-settings.json")];
        let [a, b, c] = files.map(|file| {
            std::fs::write(&file, said).unwrap();
            let held = holds(&[]);
            std::fs::remove_file(&file).unwrap();
            held
        });
        let all = [a, b, c, holds(inherited)];
        let _ = std::fs::remove_dir_all(&root);
        all
    }

    #[test]
    fn the_clis_own_default_gives_way_to_a_variable_that_names_a_model() {
        let of = |name: &str| holds("variable", &format!(r#"{{"env":{{"{name}":"sonnet"}}}}"#), &["PATH", name]);
        for name in ["ANTHROPIC_MODEL", "Anthropic_Model", "ANTHROPIC_DEFAULT_MODEL", "ANTHROPIC_DEFAULT_OPUS_MODEL"] {
            assert_eq!(of(name), [false; 4], "{name}");
        }
        for name in ["ANTHROPIC_BASE_URL", "ANTHROPIC_SMALL_FAST_MODEL"] {
            assert_eq!(of(name), [true; 4], "{name}");
        }
        assert_eq!(holds("variable", r#"{"env":{"ANTHROPIC_MODEL":null}}"#, &[]), [true; 4]);
    }

    /// A settings file that will not read may name a model.
    #[test]
    fn the_clis_own_default_is_not_said_past_an_unread_file() {
        assert_eq!(holds("unread", "{ not JSON", &[]), [false, false, false, true]);
    }

    #[test]
    fn the_request_is_the_sdks_first_line() {
        let v: serde_json::Value = serde_json::from_str(&initialize_request("x")).unwrap();
        assert_eq!(v, serde_json::json!({ "type": "control_request", "request_id": "x", "request": { "subtype": "initialize" } }));
    }

    #[test]
    fn a_stale_catalog_still_answers_and_a_newer_answer_wins_over_it() {
        let stale_at = catalog().stale_at;
        let fetched = catalog().fetched_at;
        let answer = |at| Remembered {
            at,
            models: aliases(),
            restrictions: String::new(),
            version: Some("2.1.354".into()),
            default_model: None,
            who: None,
        };
        let choose = |catalog, answer, now| choose(catalog, answer, Some("2.1.354"), now);
        assert!(matches!(choose(Some(catalog()), Some(answer(5)), stale_at - 1), Known::Current(m) if m[0].model_id.is_some()));
        assert!(matches!(choose(Some(catalog()), None, stale_at - 1), Known::Current(_)));
        assert!(matches!(choose(Some(catalog()), None, stale_at), Known::Stale(m) if m[0].model_id.is_some()));
        // Asked after the catalog was written, and lately: the answer.
        assert_eq!(choose(Some(catalog()), Some(answer(stale_at + 10)), stale_at + 20), Known::Current(aliases()));
        // Asked before it: the catalog, stale as it is.
        assert!(matches!(choose(Some(catalog()), Some(answer(fetched - 10)), stale_at + 20), Known::Stale(m) if m[0].model_id.is_some()));
        // No catalog: the answer, current for a while, then stale.
        assert_eq!(choose(None, Some(answer(1000)), 1000 + REMEMBERED_FOR_MS - 1), Known::Current(aliases()));
        assert_eq!(choose(None, Some(answer(1000)), 1000 + REMEMBERED_FOR_MS), Known::Stale(aliases()));
        assert_eq!(choose(None, None, 0), Known::Nothing);
    }

    /// What 2.1.353 said of `opus` is not 2.1.354's, however lately it said
    /// it; nor is an answer from before Luna kept the version.
    #[test]
    fn an_answer_from_another_cli_version_is_asked_again() {
        let answer = |version: Option<&str>| Remembered {
            at: 1000,
            models: aliases(),
            restrictions: String::new(),
            version: version.map(str::to_owned),
            default_model: None,
            who: None,
        };
        let chosen = |from, now_on| choose(None, Some(answer(from)), now_on, 1001);
        assert_eq!(chosen(Some("2.1.354"), Some("2.1.354")), Known::Current(aliases()));
        for other in [Some("2.1.353"), None] {
            assert_eq!(chosen(other, Some("2.1.354")), Known::Stale(aliases()), "{other:?}");
        }
        assert_eq!(chosen(None, None), Known::Stale(aliases()), "no known version is no match");
        // A stale catalog goes before it, as before any answer not current.
        let late = catalog().stale_at + 20;
        let newer = Remembered { at: late - 10, ..answer(Some("2.1.353")) };
        assert!(matches!(choose(Some(catalog()), Some(newer), Some("2.1.354"), late), Known::Stale(m) if m[0].model_id.is_some()));
        let old: Remembered = serde_json::from_str(r#"{"at":5,"models":[]}"#).unwrap();
        assert_eq!(old.version, None, "a store from before it still reads");
    }

    #[test]
    fn a_new_cli_version_is_asked_without_waiting_out_the_last_ask() {
        let mut a = Asking::default();
        let v = |s: &str| Some(s.to_owned());
        assert!(a.begin("one", v("2.1.353")));
        assert!(!a.begin("one", v("2.1.354")), "one ask at a time");
        a.now.remove("one");
        assert!(!a.begin("one", v("2.1.353")), "asked lately");
        assert!(a.begin("one", v("2.1.354")), "another version was not");
        a.now.remove("one");
        assert!(!a.begin("one", v("2.1.354")));
        assert!(a.begin("two", v("2.1.354")), "nor on another account");
    }

    #[test]
    fn the_catalog_is_read_from_the_accounts_cache_and_a_bad_one_is_skipped() {
        let root = std::env::temp_dir().join(format!("luna-claude-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("cache").join("model-catalog");
        std::fs::create_dir_all(&dir).unwrap();
        let account = root.to_string_lossy().into_owned();
        assert!(read_catalog(&account).is_none());
        std::fs::write(dir.join("org-user-cc.json"), CATALOG).unwrap();
        assert_eq!(read_catalog(&account).unwrap().models.len(), 7);
        std::fs::write(dir.join("org-user-cc.json"), r#"{"version":9}"#).unwrap();
        assert!(read_catalog(&account).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn answers_are_kept_per_account() {
        let root = std::env::temp_dir().join(format!("luna-claude-models-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("claude-models.json");
        let answer = |models: &[ClaudeModel], at, restrictions: &str| Remembered {
            at,
            models: models.to_vec(),
            restrictions: restrictions.to_owned(),
            version: Some("2.1.354".into()),
            default_model: None,
            who: None,
        };
        remember_in(&file, "/a/one", answer(&aliases()[..1], 5, ""));
        remember_in(&file, "/a/two", answer(&aliases(), 6, "abc"));
        let all = read_store(&file);
        assert_eq!(all[&crate::paths::path_key("/a/one")].models.len(), 1);
        assert_eq!(all[&crate::paths::path_key("/a/two")].at, 6);
        assert_eq!(all[&crate::paths::path_key("/a/two")].restrictions, "abc");
        assert_eq!(all[&crate::paths::path_key("/a/two")].version.as_deref(), Some("2.1.354"));
        // A file past any real store's size is not taken, private or not.
        let mut big = serde_json::to_vec(&all).unwrap();
        big.resize(STORE_MAX as usize + 10, b' ');
        crate::secret::write_private(&file, &big).unwrap();
        assert!(read_store(&file).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_ask_loads_nothing_of_the_account_and_its_flags_are_probed() {
        let args: Vec<String> = ASK_ARGS.iter().map(|a| (*a).to_owned()).collect();
        for off in ["--safe-mode", "--strict-mcp-config", "--no-session-persistence"] {
            assert!(args.iter().any(|a| a == off), "{off}");
        }
        assert!(!args.iter().any(|a| a == "--mcp-config" || a == "--plugin-dir" || a == "--settings"), "{args:?}");
        // A new CLI version's help is asked for each (cli/probe.rs).
        crate::cli::probe_covers(Provider::Claude, &args).unwrap();
    }

    #[test]
    fn a_restricted_account_is_not_offered_the_raw_catalog() {
        let root = std::env::temp_dir().join(format!("luna-claude-models-restricted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (user, managed) = (root.join("settings.json"), root.join("managed-settings.json"));
        let files = [user.clone(), managed.clone()];
        assert_eq!(restrictions_in(&files), "", "no files: nothing restricted");
        std::fs::write(&user, r#"{"model":"opus","effortLevel":"high"}"#).unwrap();
        assert_eq!(restrictions_in(&files), "");
        let mut seen = HashSet::new();
        for key in RESTRICTING_KEYS {
            std::fs::write(&user, format!(r#"{{"{key}":["sonnet"]}}"#)).unwrap();
            let r = restrictions_in(&files);
            assert!(!r.is_empty(), "{key}");
            assert!(seen.insert(r), "{key} says something of its own");
        }
        std::fs::write(&user, r#"{"availableModels":["sonnet","haiku"]}"#).unwrap();
        assert!(seen.insert(restrictions_in(&files)), "another list is another restriction");
        std::fs::write(&user, "{}").unwrap();
        std::fs::write(&managed, r#"{"availableModels":["haiku"],"availableModelsMatch":"exact"}"#).unwrap();
        assert!(seen.insert(restrictions_in(&files)), "the machine's managed settings count too");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_answer_given_under_other_restrictions_is_dropped_current_or_not() {
        let now = 10 * REMEMBERED_FOR_MS;
        let version = Some("2.1.354");
        let answer = |at, restrictions: &str| Remembered {
            at,
            models: aliases(),
            restrictions: restrictions.to_owned(),
            version: version.map(str::to_owned),
            default_model: None,
            who: None,
        };
        // Kept under none, then `availableModels` is added: not shown, so asked for.
        assert_eq!(choose_under(None, Some(answer(now - 10, "")), "r1", version, now), Known::Nothing);
        // Nor as a stale fallback, when a refresh brings nothing.
        assert_eq!(choose_under(None, Some(answer(now - 2 * REMEMBERED_FOR_MS, "")), "r1", version, now), Known::Nothing);
        // Under the same ones it stands, current or stale.
        assert_eq!(choose_under(None, Some(answer(now - 10, "r1")), "r1", version, now), Known::Current(aliases()));
        assert_eq!(choose_under(None, Some(answer(now - 2 * REMEMBERED_FOR_MS, "r1")), "r1", version, now), Known::Stale(aliases()));
        // Restrictions taken away: the catalog again, never the narrowed answer.
        let fresh = catalog().stale_at - 1;
        assert!(
            matches!(choose_under(Some(catalog()), Some(answer(fresh - 10, "r1")), "", version, fresh), Known::Current(m) if m.len() == 7)
        );
        // Under restrictions the raw catalog is not offered.
        assert_eq!(choose_under(Some(catalog()), None, "r1", version, fresh), Known::Nothing);
    }

    /// `exe` started as the ask starts the CLI (`Asked::spawn`), its stdin
    /// piped and its stdout piped too where `out`.
    fn started(exe: &str, args: &[&str], out: bool) -> (Asked, Option<ChildStdin>) {
        let mut cmd = Command::new(exe);
        cmd.args(args).stdin(Stdio::piped()).stdout(if out { Stdio::piped() } else { Stdio::null() }).stderr(Stdio::null());
        let mut asked = Asked::spawn(cmd).unwrap();
        let stdin = asked.child.stdin.take();
        (asked, stdin)
    }

    /// A process with its stdin piped: `reads` one that reads it to the end
    /// and exits, otherwise one that ignores it and sits there for a minute
    /// (`sitter`).
    fn stand_in(reads: bool) -> (Asked, Option<ChildStdin>) {
        #[cfg(windows)]
        let (exe, args): (&str, &[&str]) = if reads { ("sort", &[]) } else { sitter() };
        #[cfg(not(windows))]
        let (exe, args): (&str, &[&str]) = if reads { ("cat", &[]) } else { sitter() };
        started(exe, args, false)
    }

    /// A process that ignores its stdin, never answers and sits there for a
    /// minute.
    fn sitter() -> (&'static str, &'static [&'static str]) {
        if cfg!(windows) {
            ("ping", &["-n", "60", "127.0.0.1"])
        } else {
            ("sleep", &["60"])
        }
    }

    /// Whether `pid` is gone within a few seconds.
    fn gone_soon(pid: u32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !crate::procs::alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn a_cli_let_go_leaves_by_itself_once_its_stdin_closes() {
        let (asked, stdin) = stand_in(true);
        let started = Instant::now();
        assert!(let_go(asked, stdin, Duration::from_secs(10)), "it exits on its own");
        assert!(started.elapsed() < Duration::from_secs(5), "not held for the whole grace");
    }

    #[test]
    fn a_cli_let_go_that_stays_is_taken_down_after_the_grace() {
        let (asked, stdin) = stand_in(false);
        let pid = asked.child.id();
        let started = Instant::now();
        let grace = Duration::from_millis(500);
        assert!(!let_go(asked, stdin, grace), "it had to be taken down");
        // Reaped on return, so down already, and not long after the grace.
        assert!(started.elapsed() >= grace && started.elapsed() < Duration::from_secs(15));
        assert!(gone_soon(pid));
    }

    /// What it left behind as it exited is taken down with it: a CLI's
    /// hooks may start processes of their own, and one holding its stdout
    /// would keep the ask's reader waiting for the end.
    #[test]
    fn what_a_cli_left_running_as_it_exited_is_taken_down() {
        let (asked, stdin, child, check_eof) = parent_and_child();
        assert!(crate::procs::alive(child), "its child runs");
        assert!(let_go(asked, stdin, Duration::from_secs(30)), "the parent exits on its own");
        assert!(gone_soon(child), "what it left running is taken down");
        check_eof();
    }

    // A parent that starts a child sitting there for a minute, on the
    // parent's stdout, says its pid and exits.
    #[cfg(not(windows))]
    fn parent_and_child() -> (Asked, Option<ChildStdin>, u32, impl FnOnce()) {
        let (exe, args): (&str, &[&str]) = ("sh", &["-c", "sleep 60 & echo \"pid $!\""]);
        let (mut asked, stdin) = started(exe, args, true);
        let out = asked.child.stdout.take().unwrap();
        let (said, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(pid) = line.trim().strip_prefix("pid ").and_then(|p| p.parse::<u32>().ok()) {
                    let _ = said.send(Some(pid));
                }
            }
            // The end: nothing holds its stdout any more.
            let _ = said.send(None);
        });
        let child = heard.recv_timeout(Duration::from_secs(60)).unwrap().expect("the parent says its child's pid");
        let check_eof = move || assert_eq!(heard.recv_timeout(Duration::from_secs(5)), Ok(None), "its stdout reaches its end");
        (asked, stdin, child, check_eof)
    }

    #[cfg(windows)]
    fn parent_and_child() -> (Asked, Option<ChildStdin>, u32, impl FnOnce()) {
        use std::io::Read;
        use std::sync::{mpsc, Arc};

        struct Pipe {
            log: Arc<Mutex<Vec<u8>>>,
            end: mpsc::Receiver<std::io::Result<()>>,
        }

        // Keep a bounded sample even if the pipe never closes. Continue to
        // drain it past the limit so only a real EOF counts as the end.
        fn read_pipe(mut pipe: impl Read + Send + 'static, name: &'static str, said: mpsc::Sender<Result<u32, String>>) -> Pipe {
            const LIMIT: usize = 4096;
            let log = Arc::new(Mutex::new(Vec::new()));
            let output = log.clone();
            let (done, end) = mpsc::channel();
            std::thread::spawn(move || {
                let mut wants_pid = name == "stderr";
                let mut line = Vec::new();
                let mut buf = [0; 1024];
                let result = loop {
                    let n = match pipe.read(&mut buf) {
                        Ok(0) => break Ok(()),
                        Ok(n) => n,
                        Err(e) => break Err(e),
                    };
                    {
                        let mut bytes = output.lock().unwrap();
                        let keep = n.min(LIMIT - bytes.len());
                        bytes.extend_from_slice(&buf[..keep]);
                    }
                    // PowerShell can say something before the pid, even
                    // enough to fill the diagnostic sample.
                    if !wants_pid {
                        continue;
                    }
                    for part in buf[..n].split_inclusive(|&b| b == b'\n') {
                        if line.len() <= LIMIT {
                            line.extend_from_slice(part);
                        }
                        if !part.ends_with(b"\n") {
                            continue;
                        }
                        if line.len() <= LIMIT {
                            let text = String::from_utf8_lossy(&line);
                            if let Some(pid) = text.trim().strip_prefix("pid ").and_then(|p| p.parse::<u32>().ok()) {
                                let _ = said.send(Ok(pid));
                                wants_pid = false;
                                break;
                            }
                        }
                        line.clear();
                    }
                };
                if let Err(e) = &result {
                    let _ = said.send(Err(format!("{name}: {e}")));
                } else if wants_pid {
                    let _ = said.send(Err("stderr ended without a pid".to_owned()));
                }
                let _ = done.send(result);
            });
            Pipe { log, end }
        }

        // Ping must inherit stdout, but it can write a line in pieces with
        // the pid in the middle. Give PowerShell stderr for the pid alone.
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$ErrorActionPreference = 'Stop'; \
             $p = Start-Process -FilePath ping -ArgumentList '-n','60','127.0.0.1' -NoNewWindow -PassThru; \
             [Console]::Error.WriteLine('pid ' + $p.Id)",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut asked = Asked::spawn(cmd).unwrap();
        let stdin = asked.child.stdin.take();
        let (said, heard) = mpsc::channel();
        let stdout = read_pipe(asked.child.stdout.take().unwrap(), "stdout", said.clone());
        let stderr = read_pipe(asked.child.stderr.take().unwrap(), "stderr", said);

        // Ping can hold both pipes open. Only wait for their ends after
        // the sweep, even when PowerShell failed to report the pid.
        let pid = heard.recv_timeout(Duration::from_secs(60)).map_err(|e| e.to_string()).and_then(|p| p);
        let deadline = Instant::now() + Duration::from_secs(1);
        let status = loop {
            match asked.child.try_wait() {
                Ok(None) if pid.is_err() && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                status => break status,
            }
        };
        let finish = move |result: Result<u32, String>| {
            let when = if result.is_ok() { "when the pid was read" } else { "before sweep" };
            let deadline = Instant::now() + Duration::from_secs(5);
            let out = stdout.end.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            let err = stderr.end.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            assert!(
                result.is_ok() && matches!(out, Ok(Ok(()))) && matches!(err, Ok(Ok(()))),
                "pid: {result:?}; PowerShell status {when}: {status:?}\nstdout ({out:?}): {}\nstderr ({err:?}): {}",
                String::from_utf8_lossy(&stdout.log.lock().unwrap()),
                String::from_utf8_lossy(&stderr.log.lock().unwrap())
            );
        };
        let Ok(child) = pid else {
            asked.sweep();
            finish(pid);
            unreachable!()
        };
        (asked, stdin, child, move || finish(pid))
    }

    /// An ask the CLI did not answer in time is let go as an answered one
    /// is: it may be saving a renewed token all the same. Still running when
    /// the ask gives up, it leaves by itself behind, counted until then.
    #[test]
    fn an_unanswered_ask_gets_the_grace_too() {
        static P: Pending = Pending::new();
        // Never answers, and leaves by itself in about two seconds.
        #[cfg(windows)]
        let (exe, args): (&str, &[&str]) = ("ping", &["-n", "3", "127.0.0.1"]);
        #[cfg(not(windows))]
        let (exe, args): (&str, &[&str]) = ("sleep", &["2"]);
        // Before it starts, so its run of about two seconds lies after this.
        let begun = Instant::now();
        let (mut asked, stdin) = started(exe, args, true);
        asked.child.stdin = stdin;
        let pid = asked.child.id();
        let answer = initialize(asked, (), P.count().unwrap(), Duration::from_millis(300), Duration::from_secs(20));
        assert!(answer.is_none(), "no answer");
        // Gone already only if this thread was held up past its own exit.
        let alive = crate::procs::alive(pid);
        assert!(alive || begun.elapsed() >= Duration::from_secs(1), "not taken down when the ask gave up");
        assert!(P.wait(Duration::from_secs(15)), "done within the grace");
        assert!(begun.elapsed() >= Duration::from_secs(1), "it left by itself, not at the give-up");
        assert!(gone_soon(pid));
    }

    /// One that stays past the grace, unanswered, is taken down then, and
    /// not before: its stdout held open all along, as a CLI's is.
    #[test]
    fn an_unanswered_ask_that_stays_is_taken_down_after_the_grace() {
        static P: Pending = Pending::new();
        let (exe, args) = sitter();
        let (mut asked, stdin) = started(exe, args, true);
        asked.child.stdin = stdin;
        let pid = asked.child.id();
        let (within, grace) = (Duration::from_millis(200), Duration::from_millis(800));
        // Taken before the call: the ask waits `within` from a moment after
        // this, and the grace starts after that wait, so the sweep cannot
        // come sooner than both from here, however the threads are run.
        let begun = Instant::now();
        assert!(initialize(asked, (), P.count().unwrap(), within, grace).is_none());
        // Gone already only if this thread was held up past the grace.
        let alive = crate::procs::alive(pid);
        assert!(alive || begun.elapsed() >= within + grace, "not taken down when the ask gave up");
        assert!(P.wait(Duration::from_secs(30)), "done past the grace");
        assert!(begun.elapsed() >= within + grace, "not taken down before the grace was out");
        assert!(gone_soon(pid));
    }

    #[test]
    fn an_ask_under_way_is_waited_for_but_not_for_ever() {
        let key = "an_ask_under_way_is_waited_for";
        let waited = |within| {
            let begun = Instant::now();
            await_ask(key, within);
            begun.elapsed()
        };
        assert!(waited(ANSWER_WAIT) < ANSWER_WAIT / 10, "none is under way");
        super::asking().lock().unwrap().now.insert(key.into());
        let short = Duration::from_millis(300);
        assert!(waited(short) >= short, "still under way when the wait is over");
        let ends = std::thread::spawn(move || {
            std::thread::sleep(short);
            super::asking().lock().unwrap().now.remove(key);
        });
        assert!(waited(ANSWER_WAIT) < ANSWER_WAIT / 10, "over once the ask is");
        ends.join().unwrap();
    }

    /// The wait for an ask's answer: far longer than any bound below, so
    /// an ask that did not stop at Luna's exit fails them, slow runner or not.
    const ANSWER_WAIT: Duration = Duration::from_secs(600);

    /// An unanswered ask's sitter started and its `initialize` run on a
    /// thread of its own, counted in `p`: its CLI's pid, and what the ask
    /// says once it stops waiting (no answer, and when).
    fn asking(p: &'static Pending, grace: Duration) -> (u32, std::sync::mpsc::Receiver<(bool, Instant)>) {
        let (exe, args) = sitter();
        let (mut asked, stdin) = started(exe, args, true);
        asked.child.stdin = stdin;
        let pid = asked.child.id();
        let counted = p.count().unwrap();
        let (gave_up, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let answer = initialize(asked, (), counted, ANSWER_WAIT, grace);
            let _ = gave_up.send((answer.is_none(), Instant::now()));
        });
        (pid, heard)
    }

    /// Waits for `p`'s install wait, run on another thread, to have begun.
    fn installing(p: &Pending) {
        while p.lock().installing == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Luna's exit does not wait out an ask's wait for its answer: the ask
    /// stops waiting and takes its grace at once, its CLI is swept at the
    /// end of that grace, and the exit's wait returns only then. No ask
    /// starts after.
    #[test]
    fn luna_s_exit_has_an_unanswered_ask_take_its_grace_now_and_waits_for_its_sweep() {
        static P: Pending = Pending::new();
        assert!(P.wait(Duration::ZERO), "none counted: nothing to wait for");
        let grace = Duration::from_millis(800);
        let (pid, heard) = asking(&P, grace);
        assert!(!P.wait(Duration::from_millis(300)), "the ask waiting for its answer holds the exit");
        // The ask sees Luna leave only after this, so its grace, which starts
        // then, ends no sooner than `grace` from here.
        let left = Instant::now();
        assert!(P.leave(Duration::from_secs(60)), "done within the exit's wait");
        let waited = left.elapsed();
        assert!(!crate::procs::alive(pid), "swept before the wait returned");
        let (none, at) = heard.recv_timeout(Duration::from_secs(30)).expect("the ask stopped waiting");
        assert!(none, "no answer");
        assert!(at.duration_since(left) < ANSWER_WAIT / 10, "it stopped waiting at the exit, not at its own end");
        assert!(waited >= grace && waited < ANSWER_WAIT / 10, "swept at the end of the grace: {waited:?}");
        assert!(P.count().is_none(), "no ask starts once Luna leaves");
    }

    /// Before an update's install the same wait is had, and asks start again
    /// once it returns: an install that never comes (a page reloaded
    /// meanwhile) must not leave every model ask refused until a restart.
    #[test]
    fn the_wait_before_an_install_lets_asks_start_again_once_it_returns() {
        static P: Pending = Pending::new();
        let grace = Duration::from_millis(800);
        let (pid, heard) = asking(&P, grace);
        assert!(!P.wait(Duration::from_millis(300)), "the ask waiting for its answer holds the install");
        let began = Instant::now();
        let waiting = std::thread::spawn(|| P.before_install(Duration::from_secs(60)));
        installing(&P);
        assert!(P.count().is_none(), "no ask starts while the install waits");
        assert!(waiting.join().unwrap(), "done within the wait");
        let waited = began.elapsed();
        assert!(!crate::procs::alive(pid), "swept before the wait returned");
        let (none, _) = heard.recv_timeout(Duration::from_secs(30)).expect("the ask stopped waiting");
        assert!(none, "no answer");
        assert!(waited >= grace && waited < ANSWER_WAIT / 10, "swept at the end of the grace: {waited:?}");
        assert!(P.count().is_some(), "asks start again once the wait is over");
    }

    /// A way out for good during that wait stays one: the install's wait
    /// ending does not let asks start under an exit.
    #[test]
    fn an_exit_during_the_wait_before_an_install_stays() {
        static P: Pending = Pending::new();
        let _ask = asking(&P, Duration::from_millis(800));
        let waiting = std::thread::spawn(|| P.before_install(Duration::from_secs(60)));
        installing(&P);
        assert!(P.leave(Duration::from_secs(60)), "done within the exit's wait");
        assert!(waiting.join().unwrap(), "and within the install's");
        assert_eq!(P.lock().installing, 0, "the install's wait is over");
        assert!(P.count().is_none(), "no ask starts once Luna leaves");
    }

    /// A CLI that cannot be had in a job of its own, or will not resume in
    /// it, is taken down before it runs, and the ask refused.
    #[cfg(windows)]
    #[test]
    fn a_cli_not_held_in_its_job_never_runs() {
        for (refusal, what) in [(&NO_JOB, "no job of its own"), (&NO_RESUME, "would not resume")] {
            let marker = std::env::temp_dir().join(format!("luna-models-nojob-{}", std::process::id()));
            let _ = std::fs::remove_file(&marker);
            let mut cmd = Command::new("cmd");
            cmd.args(["/d", "/c"]).arg(format!("echo ran> \"{}\"", marker.display()));
            refusal.with(|f| f.set(true));
            let refused = Asked::spawn(cmd);
            refusal.with(|f| f.set(false));
            assert!(refused.err().is_some_and(|e| e.to_string().contains(what)), "refused: {what}");
            std::thread::sleep(Duration::from_millis(300));
            assert!(!marker.exists(), "it was ended before it ran ({what})");
        }
    }

    #[test]
    fn the_fallback_is_the_four_aliases() {
        assert_eq!(slugs(&aliases()), ALIASES);
        assert!(aliases().iter().all(|m| m.efforts.len() == STOCK_EFFORTS.len() && !m.more));
    }
}
