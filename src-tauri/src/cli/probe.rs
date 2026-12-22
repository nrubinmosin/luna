//! The offline probe: what a staged CLI must show before it may become
//! current. It runs the new binary a few times with nothing of an account
//! (a scratch home of its own, no network asked for, no prompt):
//!
//! - `--version` names the version that was fetched;
//! - `--help` of each command Luna launches still lists every flag Luna
//!   passes it (`COMMANDS`, which the golden launch tests hold to every
//!   argument list they pin: `covers`);
//! - Codex takes the `-c` overrides as Luna writes them (its update check
//!   and TUI settings, its MCP server): it loads its configuration with them
//!   (`features list`) without refusing it.
//!
//! A flag gone from the help is the commonest way a CLI update breaks the
//! sessions Luna starts, and the cheapest to see before anyone's chat does.
//! What only a real turn shows is the canary's (`canary`).

use crate::provider::Provider;
use std::io::Read;
use std::path::Path;
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

/// One command Luna launches, as the words after the exe, and the flags it
/// passes there.
pub(crate) struct Command {
    pub(crate) path: &'static [&'static str],
    pub(crate) flags: &'static [&'static str],
}

/// Claude Code: chats, helpers and the model list's ask alike are the bare
/// command (claude/launch.rs, pty/start.rs, background/command.rs,
/// claude/models.rs). 2.1.318 lists
/// `--permission-prompt-tool` only in another flag's text, which the probe
/// takes as listed (`listed`), and `--append-system-prompt-file` only there,
/// as `--append-system-prompt[-file]`.
const CLAUDE: &[Command] = &[Command {
    path: &[],
    flags: &[
        "--model",
        "--effort",
        "--permission-mode",
        "--settings",
        "--resume",
        "--worktree",
        "--mcp-config",
        "--strict-mcp-config",
        "--allowedTools",
        "--disallowedTools",
        "--agent",
        "--add-dir",
        "--plugin-dir",
        "--append-system-prompt-file",
        "--system-prompt-snapshot",
        "--permission-prompt-tool",
        "--dangerously-skip-permissions",
        "-p",
        "--input-format",
        "--output-format",
        "--verbose",
        "--replay-user-messages",
        "--safe-mode",
        "--no-session-persistence",
    ],
}];

/// Codex: a chat (codex/launch.rs), its resume, a helper's `app-server`
/// (background/command.rs: its folder, model, approval and sandbox go as
/// `-c` and in its requests, not as flags), `login`, and the model list
/// (codex/models.rs).
const CODEX: &[Command] = &[
    Command {
        path: &[],
        flags: &[
            "-C",
            "--no-daemon",
            "--worktree",
            "--model",
            "-c",
            "--ask-for-approval",
            "--sandbox",
            "--approve-for-me",
            "--dangerously-bypass-approvals-and-sandbox",
        ],
    },
    Command {
        path: &["resume"],
        flags: &[
            "-C",
            "--no-daemon",
            "--model",
            "-c",
            "--ask-for-approval",
            "--sandbox",
            "--approve-for-me",
            "--dangerously-bypass-approvals-and-sandbox",
        ],
    },
    Command { path: &["app-server"], flags: &["-c", "--listen"] },
    Command { path: &["login"], flags: &["--device-auth"] },
    Command { path: &["debug", "models"], flags: &["--bundled"] },
];

pub(crate) fn commands(provider: Provider) -> &'static [Command] {
    match provider {
        Provider::Claude => CLAUDE,
        Provider::Codex => CODEX,
    }
}

/// Whether `help` lists `flag`: the flag as a word of its own, not the head
/// of a longer one (`--model` in `--model-list` is not it), or a `-file` flag
/// beside its text form, as `--append-system-prompt[-file]`.
fn listed(help: &str, flag: &str) -> bool {
    if let Some(stem) = flag.strip_suffix("-file") {
        if as_word(help, &format!("{stem}[-file]")) {
            return true;
        }
    }
    as_word(help, flag)
}

/// Whether `help` has `word` with no letter, digit, `-` or `_` either side.
fn as_word(help: &str, word: &str) -> bool {
    help.match_indices(word).any(|(at, _)| {
        let before = help[..at].chars().next_back();
        let after = help[at + word.len()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        edge(before) && edge(after)
    })
}

/// The flags of `command` its help does not list.
pub(crate) fn missing(help: &str, command: &Command) -> Vec<&'static str> {
    command.flags.iter().copied().filter(|f| !listed(help, f)).collect()
}

/// The `-c` overrides Luna gives a Codex chat, in their shapes: the update
/// check and the TUI's settings (codex/launch.rs `no_update_check`,
/// `TUI_NOTIFICATIONS`, `copy_on_select_override` with `copy`) and its MCP
/// server (`mcp_args`), aimed at nothing that answers.
fn codex_overrides(copy: crate::settings::CopyOnSelect) -> Vec<String> {
    use crate::codex::launch::{copy_on_select_override, TUI_NOTIFICATIONS};
    let mut args = crate::codex::launch::no_update_check().to_vec();
    args.extend(["-c".to_string(), TUI_NOTIFICATIONS.to_string()]);
    args.extend(copy_on_select_override(copy).map(|c| ["-c".to_string(), c.to_string()]).into_iter().flatten());
    args.extend(crate::codex::launch::mcp_args("http://127.0.0.1:9/mcp", true));
    args
}

/// How long one run of the binary may take, its output read to the end: a
/// CLI that hangs on `--help`, or leaves something running that holds its
/// output open, fails the probe rather than the update pass.
const RUN_FOR: Duration = Duration::from_secs(30);
/// The most of each stream that is read: a help is some 20 KB. A run that
/// reaches it was not read whole and asks nothing (`Failed::Unasked`); one
/// that will not stop writing fails by the clock.
const OUTPUT_CAP: u64 = 1 << 20;

/// Runs `exe` with `args` in `home`, nothing on stdin, and returns its exit
/// code and what it printed, both streams together.
fn run(provider: Provider, exe: &Path, home: &Path, args: &[String]) -> Result<(Option<i32>, String), String> {
    let mut cmd = Process::new(exe);
    cmd.args(args).current_dir(home);
    crate::pty::clean_env(&mut cmd);
    match provider {
        Provider::Claude => {
            cmd.env("CLAUDE_CONFIG_DIR", home).env("DISABLE_AUTOUPDATER", "1");
        }
        Provider::Codex => {
            cmd.env("CODEX_HOME", home);
        }
    }
    let shown = format!("{} {}", exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), args.join(" "));
    run_within(cmd, &shown, RUN_FOR)
}

/// What the probe started, all of it: a Job Object of its own on Windows,
/// the process's own group on Unix. Whatever the CLI starts is born inside,
/// and goes with it when the run ends, however it ends.
pub(crate) struct Tree {
    pub(crate) child: std::process::Child,
    #[cfg(windows)]
    job: crate::procs::KillJob,
}

#[cfg(all(test, windows))]
thread_local! {
    /// For this test thread: the job cannot be had, as when Windows refuses
    /// one (a parent's job that forbids nesting, say).
    static NO_JOB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A job of the probe's own with `pid` in it, or why not.
#[cfg(windows)]
fn job_for(pid: u32) -> windows::core::Result<crate::procs::KillJob> {
    #[cfg(test)]
    if NO_JOB.with(std::cell::Cell::get) {
        return Err(windows::core::Error::from(windows::core::HRESULT(0x8007_0005_u32 as i32)));
    }
    let job = crate::procs::KillJob::new()?;
    job.assign(pid)?;
    Ok(job)
}

impl Tree {
    pub(crate) fn spawn(mut cmd: Process) -> std::io::Result<Tree> {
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
        // Not let run outside its job: what it started there could outlive
        // the run with nothing to end it. Still suspended, it has started
        // nothing; one that will not resume would only run out the deadline.
        #[cfg(windows)]
        {
            let why = match job_for(child.id()) {
                Ok(job) if crate::procs::resume(child.id()) => return Ok(Tree { child, job }),
                Ok(_) => "it would not resume in its job".to_string(),
                Err(e) => format!("no job of its own to run in: {e}"),
            };
            let _ = child.kill();
            let _ = child.wait();
            Err(std::io::Error::other(why))
        }
        #[cfg(not(windows))]
        Ok(Tree { child })
    }

    fn kill_tree(&self) {
        // Every member, a process with a window of its own among them.
        #[cfg(windows)]
        self.job.end();
        // The group outlives its leader while any member is left.
        #[cfg(unix)]
        // SAFETY: a plain signal to the group this run's process leads.
        unsafe {
            libc::killpg(self.child.id() as i32, libc::SIGKILL);
        }
    }

    /// Ends every process of the run and reaps the leader.
    pub(crate) fn end(&mut self) {
        self.kill_tree();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Finishes a completed probe, including any descendants it left behind.
    pub(crate) fn try_finish(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        #[cfg(unix)]
        {
            // Leave the leader unreaped until after signaling its group so
            // its PID cannot be reused as an unrelated process group ID.
            // SAFETY: zeroed siginfo is valid and waitid writes into it.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // SAFETY: this child is ours and info is writable for the call.
            let result = unsafe { libc::waitid(libc::P_PID, self.child.id(), &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                return if error.kind() == std::io::ErrorKind::Interrupted { Ok(None) } else { Err(error) };
            }
            // SAFETY: waitid supplies si_pid when it returns an exit event.
            if unsafe { info.si_pid() } == 0 {
                return Ok(None);
            }
            self.kill_tree();
            self.child.wait().map(Some)
        }
        #[cfg(not(unix))]
        {
            let status = self.child.try_wait()?;
            if status.is_some() {
                self.kill_tree();
            }
            Ok(status)
        }
    }
}

/// Runs `cmd` with its output piped, `within` for the whole of it: the run
/// and its output read to the end, at most `OUTPUT_CAP` of each stream. What
/// it started is ended either way.
pub(crate) fn run_within(mut cmd: Process, shown: &str, within: Duration) -> Result<(Option<i32>, String), String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut tree = Tree::spawn(cmd).map_err(|e| format!("could not run {shown}: {e}"))?;
    // Each stream whole, or why not: a read that failed, or one cut at the
    // cap, would be judged as if the CLI had said only that much.
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Result<Vec<u8>, String>)>();
    let read = |at: usize, pipe: Option<Box<dyn Read + Send>>| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let read = match pipe {
                Some(p) => Read::take(p, OUTPUT_CAP).read_to_end(&mut out).map_err(|e| e.to_string()),
                None => Ok(0),
            };
            let whole = match read {
                Ok(_) if out.len() as u64 >= OUTPUT_CAP => Err(format!("wrote more than {OUTPUT_CAP} bytes")),
                Ok(_) => Ok(out),
                Err(e) => Err(format!("its output could not be read: {e}")),
            };
            let _ = tx.send((at, whole));
        });
    };
    read(0, tree.child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    read(1, tree.child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    drop(tx);
    let deadline = Instant::now() + within;
    let late = |tree: &mut Tree, what: &str| {
        tree.end();
        Err(format!("{shown} {what} within {}s", within.as_secs()))
    };
    let status = loop {
        match tree.child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => return late(&mut tree, "did not finish"),
        }
    };
    // Both streams to their end, by the same clock: a process the CLI left
    // running holds them open.
    let mut streams = [Vec::new(), Vec::new()];
    for _ in 0..2 {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((at, Ok(out))) => streams[at] = out,
            Ok((_, Err(why))) => {
                tree.end();
                return Err(format!("{shown}: {why}"));
            }
            Err(_) => return late(&mut tree, "left its output open"),
        }
    }
    tree.end();
    let mut text = String::from_utf8_lossy(&streams[0]).into_owned();
    text.push_str(&String::from_utf8_lossy(&streams[1]));
    Ok((status.code(), text))
}

/// Why a version did not pass.
#[derive(Debug, PartialEq)]
pub(crate) enum Failed {
    /// It ran and answered wrong: another version, a flag gone, Luna's
    /// configuration refused. A verdict on the version, which turns it away.
    Wrong(String),
    /// It could not be asked: not run, not done within `RUN_FOR` (a scanner
    /// holding a fresh exe), elevated, or Luna's own scratch folder not to
    /// be had. Nothing said of the version: the next pass asks again.
    Unasked(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::Wrong(why) | Failed::Unasked(why) => f.write_str(why),
        }
    }
}

/// The probe of `exe`, staged as `version`, run in `home`, a scratch folder
/// it may write into.
pub(crate) fn probe(provider: Provider, exe: &Path, version: &str, home: &Path) -> Result<(), Failed> {
    // The update pass runs in the window, which stays elevated when a core
    // is started de-elevated from it (elevation.rs): a CLI run from here
    // would run as administrator, which no session of Luna's ever does (F11).
    crate::elevation::guard().map_err(Failed::Unasked)?;
    probe_with(provider, version, &|args: &[String]| run(provider, exe, home, args))
}

/// What a run of the CLI with these arguments gave: its exit code and output.
/// Err where it could not be run to its end.
type Runner<'a> = &'a dyn Fn(&[String]) -> Result<(Option<i32>, String), String>;

/// The probe's checks, on what `run` says the CLI answers.
fn probe_with(provider: Provider, version: &str, run: Runner) -> Result<(), Failed> {
    let run = |args: &[String]| run(args).map_err(Failed::Unasked);
    let (code, text) = run(&["--version".into()])?;
    if code != Some(0) || !listed(&text, version) {
        return Err(Failed::Wrong(format!("`--version` said {:?}, not {version}", text.trim().chars().take(80).collect::<String>())));
    }
    for command in commands(provider) {
        let mut args: Vec<String> = command.path.iter().map(|s| s.to_string()).collect();
        args.push("--help".into());
        let (code, help) = run(&args)?;
        let words = if command.path.is_empty() { "the command".to_string() } else { format!("`{}`", command.path.join(" ")) };
        if code != Some(0) {
            return Err(Failed::Wrong(format!("{words} --help failed: {}", help.trim().chars().take(200).collect::<String>())));
        }
        let gone = missing(&help, command);
        if !gone.is_empty() {
            return Err(Failed::Wrong(format!("{words} no longer lists {}, which Luna passes it", gone.join(", "))));
        }
    }
    // Once per value of copy on select that passes one: a later `-c` of the
    // same key replaces the earlier before Codex checks it.
    if provider == Provider::Codex {
        for copy in [crate::settings::CopyOnSelect::Off, crate::settings::CopyOnSelect::On] {
            let mut args = codex_overrides(copy);
            args.extend(["features".to_string(), "list".to_string()]);
            let (code, text) = run(&args)?;
            if code != Some(0) || text.contains("failed to load") {
                return Err(Failed::Wrong(format!(
                    "it refuses the hooks and MCP overrides Luna gives it: {}",
                    text.trim().lines().take(3).collect::<Vec<_>>().join(" ")
                )));
            }
        }
    }
    Ok(())
}

/// For the golden launch tests: every flag in a start's `args` is in
/// `COMMANDS` for the command it starts, so the probe asks a new version's
/// help for each flag Luna passes.
#[cfg(test)]
pub(crate) fn covers(provider: Provider, args: &[String]) -> Result<(), String> {
    let commands = commands(provider);
    // The longest path the arguments open with: `debug models` before the bare command.
    let command = commands
        .iter()
        .filter(|c| c.path.len() <= args.len() && c.path.iter().zip(args).all(|(p, a)| p == a))
        .max_by_key(|c| c.path.len())
        .ok_or_else(|| format!("no command of {provider:?} opens {args:?}"))?;
    // What follows `--` is a prompt, not flags.
    let unlisted: Vec<&str> = args[command.path.len()..]
        .iter()
        .take_while(|a| *a != "--")
        .filter(|a| a.starts_with('-') && a.len() > 1)
        .map(|a| a.split('=').next().unwrap_or(a))
        .filter(|f| !command.flags.contains(f))
        .collect();
    match unlisted.is_empty() {
        true => Ok(()),
        false => Err(format!("{provider:?} {:?} is passed {unlisted:?}, which cli/probe.rs does not ask its help for", command.path)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--help` of every command, as the versions checked print it: Claude
    /// Code 2.1.319 and 2.1.322 print 2.1.318's line for line, 2.1.323 its
    /// own (only `claude rm`'s text differs) and 2.1.325, the floor,
    /// 2.1.323's; 2.1.354 prints 2.1.353's, reworded since. Codex 0.169.0,
    /// the floor, prints 0.167.0's for the commands a chat, a login and the
    /// model list use.
    const CLAUDE_HELP: &[(&str, &str)] = &[("", include_str!("testdata/claude-2.1.318-help.txt"))];
    const CLAUDE_2_1_323_HELP: &[(&str, &str)] = &[("", include_str!("testdata/claude-2.1.323-help.txt"))];
    const CLAUDE_2_1_354_HELP: &[(&str, &str)] = &[("", include_str!("testdata/claude-2.1.354-help.txt"))];
    const CODEX_HELP: &[(&str, &str)] = &[
        ("", include_str!("testdata/codex-0.167.0-help.txt")),
        ("resume", include_str!("testdata/codex-0.167.0-resume-help.txt")),
        ("app-server", include_str!("testdata/codex-0.169.0-app-server-help.txt")),
        ("login", include_str!("testdata/codex-0.167.0-login-help.txt")),
        ("debug models", include_str!("testdata/codex-0.167.0-debug-models-help.txt")),
    ];
    // 0.177.4 and 0.178.0 both mark -c deprecated but still accept it.
    const CODEX_0_178_0_HELP: &[(&str, &str)] = &[
        ("", include_str!("testdata/codex-0.178.0-help.txt")),
        ("resume", include_str!("testdata/codex-0.178.0-resume-help.txt")),
        ("app-server", include_str!("testdata/codex-0.178.0-app-server-help.txt")),
        ("login", include_str!("testdata/codex-0.178.0-login-help.txt")),
        ("debug models", include_str!("testdata/codex-0.178.0-debug-models-help.txt")),
    ];

    #[test]
    fn a_file_flag_is_listed_beside_its_text_form() {
        let help = "  --bare   only via: --system-prompt[-file],
  --append-system-prompt[-file], --add-dir
";
        assert!(listed(help, "--append-system-prompt-file"));
        assert!(listed(help, "--system-prompt-file"));
        assert!(!listed(help, "--add-dir-file"), "no text form of it");
        assert!(!listed("--append-system-prompt <prompt>", "--append-system-prompt-file"));
    }

    #[test]
    fn the_checked_versions_list_every_flag_luna_passes() {
        for (provider, helps) in [
            (Provider::Claude, CLAUDE_HELP),
            (Provider::Claude, CLAUDE_2_1_323_HELP),
            (Provider::Claude, CLAUDE_2_1_354_HELP),
            (Provider::Codex, CODEX_HELP),
            (Provider::Codex, CODEX_0_178_0_HELP),
        ] {
            for command in commands(provider) {
                let help = helps.iter().find(|(p, _)| *p == command.path.join(" ")).map(|(_, h)| *h).expect("a fixture per command");
                assert_eq!(missing(help, command), Vec::<&str>::new(), "{provider:?} {:?}", command.path);
            }
        }
    }

    /// The update pass runs in the window, elevated when Luna was started
    /// so: the probe runs nothing there, not even a CLI that is not there
    /// (which would fail as "could not run").
    #[test]
    fn an_elevated_process_runs_no_probe() {
        crate::elevation::refuse_here(Some("runs as administrator"));
        let why = crate::elevation::refusal().unwrap();
        let refused = probe(Provider::Codex, Path::new("no-such-codex-exe"), "0.167.0", &std::env::temp_dir());
        crate::elevation::refuse_here(None);
        assert_eq!(refused, Err(Failed::Unasked(why.to_string())), "refused before anything was started");
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Process {
        let mut cmd = Process::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    /// A run that leaves a process holding its output open: once the CLI
    /// has exited, reading to the end waited on that process for ever.
    #[cfg(unix)]
    #[test]
    fn a_process_left_holding_the_output_fails_the_run_and_is_ended() {
        let marker = format!("luna-probe-grandchild-{}", std::process::id());
        let started = Instant::now();
        let refused = run_within(sh(&format!("sleep 617 & echo {marker}; exit 0")), "stand-in", Duration::from_secs(2));
        assert!(refused.unwrap_err().contains("left its output open"));
        assert!(started.elapsed() < Duration::from_secs(10), "the deadline held through the draining");
        std::thread::sleep(Duration::from_millis(300));
        let left = Process::new("sh").args(["-c", "ps -eo args | grep -c '^sleep 617$' || true"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&left.stdout).trim(), "0", "the grandchild went with the run");
    }

    /// The same on Windows, where the run's job is what takes the grandchild.
    #[cfg(windows)]
    #[test]
    fn a_process_left_holding_the_output_fails_the_run_and_is_ended() {
        let mut cmd = Process::new("cmd");
        cmd.args(["/d", "/c", "start /b ping -n 617 127.0.0.1 & echo started"]);
        let started = Instant::now();
        let refused = run_within(cmd, "stand-in", Duration::from_secs(3));
        assert!(refused.unwrap_err().contains("left its output open"));
        assert!(started.elapsed() < Duration::from_secs(15), "the deadline held through the draining");
        std::thread::sleep(Duration::from_millis(500));
        let left = Process::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object { $_.CommandLine -like '*-n 617 *' }).Count",
            ])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&left.stdout).trim(), "0", "the grandchild went with the run");
    }

    /// A job that cannot be had: the CLI, created suspended, never runs.
    #[cfg(windows)]
    #[test]
    fn without_a_job_of_its_own_the_cli_never_runs() {
        let marker = std::env::temp_dir().join(format!("luna-probe-nojob-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let mut cmd = Process::new("cmd");
        cmd.args(["/d", "/c"]).arg(format!("echo ran> \"{}\"", marker.display()));
        NO_JOB.with(|f| f.set(true));
        let refused = run_within(cmd, "stand-in", Duration::from_secs(5));
        NO_JOB.with(|f| f.set(false));
        assert!(refused.unwrap_err().contains("no job of its own"));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!marker.exists(), "it was ended before it ran");
    }

    /// What has a window of its own is ended with the rest: the session
    /// cleanup spares such a process, the probe's job does not. The window is
    /// shown without being activated, off screen and off the taskbar.
    #[cfg(windows)]
    #[test]
    fn a_descendant_with_a_window_is_ended_with_the_run() {
        let seen = std::env::temp_dir().join(format!("luna-probe-windowed-{}", std::process::id()));
        let _ = std::fs::remove_file(&seen);
        let script = format!(
            r#"Add-Type -AssemblyName System.Windows.Forms
Add-Type -Name W -Namespace L -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr h, int c); [DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);'
$f = New-Object System.Windows.Forms.Form
$f.ShowInTaskbar = $false
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(-32000, -32000)
$f.Size = New-Object System.Drawing.Size(10, 10)
[void][L.W]::ShowWindow($f.Handle, 4)
Set-Content -LiteralPath '{}' -Value "$PID $([L.W]::IsWindowVisible($f.Handle))"
[System.Windows.Forms.Application]::Run()"#,
            seen.display()
        );
        let encoded: String = {
            use base64::Engine;
            let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            base64::engine::general_purpose::STANDARD.encode(utf16)
        };
        let mut cmd = Process::new("cmd");
        cmd.args(["/d", "/c"]).arg(format!("start /b powershell -NoProfile -NonInteractive -EncodedCommand {encoded} & echo started"));
        // Long enough for the window to be up before the run is ended: the
        // run always lasts this long (the descendant holds its output open),
        // and a cold PowerShell loading Windows Forms on a busy CI runner has
        // taken more than 20 s.
        let refused = run_within(cmd, "stand-in", Duration::from_secs(60));
        assert!(refused.unwrap_err().contains("left its output open"));
        let said = std::fs::read_to_string(&seen).expect("the windowed process came up");
        let (pid, visible) = said.trim().split_once(' ').unwrap();
        assert_eq!(visible, "True", "its window was visible");
        std::thread::sleep(Duration::from_millis(500));
        let pid: u32 = pid.parse().unwrap();
        assert!(!crate::procs::alive(pid), "the windowed descendant went with the run");
        let _ = std::fs::remove_file(&seen);
    }

    #[cfg(unix)]
    #[test]
    fn output_is_kept_to_its_cap_and_a_plain_run_comes_back_whole() {
        let (code, text) = run_within(sh("echo hello; echo there >&2; exit 3"), "stand-in", Duration::from_secs(10)).unwrap();
        assert_eq!((code, text.as_str()), (Some(3), "hello\nthere\n"));
        // Four times the cap of output: a run that could not be read whole,
        // never one judged on its first megabyte.
        let big = run_within(sh("head -c 4194304 /dev/zero"), "stand-in", Duration::from_secs(10));
        let refused = big.expect_err("not read whole");
        assert!(refused.contains("wrote more than") || refused.contains("within 10s"), "{refused}");
    }

    #[test]
    fn a_flag_is_listed_only_as_a_word_of_its_own() {
        let help = "  -m, --model <MODEL>   the model\n  --modelx  other\n  --json\n";
        assert!(listed(help, "--model") && listed(help, "-m") && listed(help, "--json"));
        assert!(!listed(help, "--mod") && !listed(help, "--sandbox") && !listed("  --json-schema", "--json"));
        let gone = Command { path: &[], flags: &["--model", "--effort"] };
        assert_eq!(missing(help, &gone), ["--effort"]);
    }

    #[test]
    fn covers_takes_the_longest_command_and_flags_with_their_values() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        covers(Provider::Codex, &s(&["app-server", "-c", "x=1"])).unwrap();
        let refused = covers(Provider::Codex, &s(&["app-server", "--worktree"])).unwrap_err();
        assert!(refused.contains("--worktree"), "{refused}");
        covers(Provider::Codex, &s(&["resume", "t-1", "--model", "m"])).unwrap();
        covers(Provider::Claude, &s(&["--worktree=wt-1", "--model", "opus"])).unwrap();
        assert!(covers(Provider::Claude, &s(&["--no-such-flag"])).is_err());
    }

    /// The probe's checks on a stand-in for the CLI that answers `--version`
    /// and `--help` as a fixture says, and Codex's config load as given.
    #[test]
    fn a_stand_in_without_a_flag_or_at_another_version_fails_the_probe() {
        let claude = |help: String| {
            move |args: &[String]| -> Result<(Option<i32>, String), String> {
                Ok((Some(0), if args == ["--version"] { "2.1.318 (Claude Code)".into() } else { help.clone() }))
            }
        };
        let wrong = |r: Result<(), Failed>| match r {
            Err(Failed::Wrong(why)) => why,
            other => panic!("not a verdict on the version: {other:?}"),
        };
        let fine = claude(CLAUDE_HELP[0].1.to_string());
        probe_with(Provider::Claude, "2.1.318", &fine).unwrap();
        assert!(wrong(probe_with(Provider::Claude, "2.1.319", &fine)).contains("--version"));
        let dropped = claude(CLAUDE_HELP[0].1.replace("--effort", "--effortless"));
        assert!(wrong(probe_with(Provider::Claude, "2.1.318", &dropped)).contains("no longer lists --effort"));
        // Not run to its end (out of time, gone from under it): nothing said
        // of the version.
        let late = |_: &[String]| -> Result<(Option<i32>, String), String> { Err("claude --version did not finish within 30s".into()) };
        assert_eq!(
            probe_with(Provider::Claude, "2.1.318", &late),
            Err(Failed::Unasked("claude --version did not finish within 30s".into()))
        );
        let gone = probe(Provider::Claude, Path::new("no-such-claude-exe"), "2.1.318", &std::env::temp_dir());
        // "could not run", or refused as elevated where the tests run as root.
        assert!(matches!(gone, Err(Failed::Unasked(_))), "{gone:?}");

        let codex = |config: (Option<i32>, &'static str)| {
            move |args: &[String]| -> Result<(Option<i32>, String), String> {
                if args == ["--version"] {
                    return Ok((Some(0), "codex-cli 0.167.0".into()));
                }
                if args.ends_with(&["features".to_string(), "list".to_string()]) {
                    return Ok((config.0, config.1.into()));
                }
                let path = args[..args.len() - 1].join(" ");
                Ok((Some(0), CODEX_HELP.iter().find(|(p, _)| *p == path).map(|(_, h)| h.to_string()).unwrap()))
            }
        };
        probe_with(Provider::Codex, "0.167.0", &codex((Some(0), "apps  stable  true"))).unwrap();
        let refused = probe_with(Provider::Codex, "0.167.0", &codex((Some(1), "Error: failed to load bootstrap configuration")));
        assert!(wrong(refused).contains("refuses the hooks and MCP overrides"));
        // Each copy-on-select value Luna may pass is loaded: one that takes
        // `never` and refuses `always` fails the probe as well.
        let picky = |args: &[String]| -> Result<(Option<i32>, String), String> {
            if args.iter().any(|a| a == "tui.copy_on_select=\"always\"") {
                return Ok((Some(1), "Error: failed to load bootstrap configuration".into()));
            }
            codex((Some(0), "apps  stable  true"))(args)
        };
        assert!(wrong(probe_with(Provider::Codex, "0.167.0", &picky)).contains("refuses the hooks and MCP overrides"));
    }
}
