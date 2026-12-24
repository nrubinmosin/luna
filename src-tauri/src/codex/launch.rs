//! How a Codex session in a pane is started, and what a helper's `codex
//! app-server` shares with it (background/): arguments and environment, laid out from
//! what the start has already settled. Pure: nothing here reads the
//! environment, the disk or Luna's state, logs, writes, registers or mints.
//! The start does that under the chat's spawn gate (pty/start.rs) and hands
//! the results in; a helper's turn, in background/command.rs.

use crate::applied::{Applied, Item};
use crate::codex::defaults::OWN;
use crate::pty::MCP_TOOL_TIMEOUT_MS;
use crate::settings::CopyOnSelect;

/// A Codex chat's start as `chat_args` lays it out: what the window asked
/// for, and what the start settled for it under the spawn gate — the trust
/// override, the sandbox's profile, PATH and git entries, Luna's
/// server and the token — which this only passes on.
pub(crate) struct ChatStart<'a> {
    pub(crate) id: &'a str,
    pub(crate) folder: &'a str,
    pub(crate) account_path: &'a str,
    pub(crate) resume: Option<&'a str>,
    /// A `-c` trusting the folder for this run, and what it comes of: a
    /// trusted root or the person's choice for this chat.
    pub(crate) trust: Option<([String; 2], Item)>,
    /// Hooks approved for this process: the Library's and the project's.
    pub(crate) hooks_state: toml_edit::InlineTable,
    /// Some of them are the project's, planned for `folder`.
    pub(crate) project_hooks: bool,
    /// The account's config names a `windows.sandbox` of its own
    /// (codex/config.rs `windows_sandbox_set`): Luna gives it none.
    pub(crate) own_windows_sandbox: bool,
    pub(crate) worktree: bool,
    pub(crate) model: Option<&'a str>,
    pub(crate) effort: &'a str,
    /// The modes as Luna passes them (codex/defaults.rs `ChatModes`): `OWN`,
    /// or no reviewer, is left to Codex's config and gets no flag.
    pub(crate) approval: &'a str,
    pub(crate) reviewer: Option<&'a str>,
    pub(crate) sandbox: &'a str,
    /// The name of Luna's profile for that sandbox, new on every start
    /// (`profile_args`); None where Codex's own mode serves (`takes_profile`).
    pub(crate) profile: Option<&'a str>,
    /// Luna's `core/`, for the profile to keep the session from reading
    /// (`denies_core`), or None.
    pub(crate) deny: Option<&'a str>,
    /// PATH for the sandbox (pty/start.rs `codex_sandbox_path`), where it
    /// takes one.
    pub(crate) sandbox_path: Option<&'a str>,
    /// What the sandbox needs of git's config (pty/start.rs `codex_git_envs`).
    pub(crate) git_envs: &'a [(&'static str, String)],
    /// Luna's MCP server's URL and the session's token, while the server is
    /// up to take it.
    pub(crate) mcp: Option<(&'a str, &'a str)>,
    pub(crate) prompt_for_spawn: bool,
    /// The URL its status hooks post to (hub.rs `hook_url`), with its secret,
    /// while the listener is up, and the curl they post with, an absolute path
    /// (pty/start.rs `codex_hook_curl`): Luna's hooks go only with both.
    pub(crate) hooks: Option<(&'a str, &'a str)>,
    pub(crate) skill_args: &'a [String],
    /// Settings → New chats → Copy text as you select it (`copy_on_select_override`).
    pub(crate) copy_on_select: CopyOnSelect,
}

/// A thread id that may follow `resume` on a command line: the exact thread,
/// never a flag, a name, `--last` or anything the CLI would pick by itself
/// (0.169.0 tries a UUID first, then a thread's name, so `release-review` would
/// resume whichever thread is called that). Codex ids are UUIDs: any form of
/// one is taken and given back as the plain lowercase one. Resuming is bound
/// to the account too: Luna's `CODEX_HOME`
/// is the session's own, and `resume <id>` there fails with "no rollout found
/// for thread id" for a thread that account does not hold, starting no other
/// (0.169.0, seen on a throwaway account), so it is not looked for in another.
pub(crate) fn thread_to_resume(id: &str) -> Result<String, String> {
    let bare = id.trim();
    // The forms `Uuid::parse_str` takes, which Codex resolves a resume argument
    // with before it tries it as a thread's name: plain, simple (no dashes),
    // braced and URN.
    let bare = bare.get(..9).filter(|p| p.eq_ignore_ascii_case("urn:uuid:")).map_or(bare, |_| &bare[9..]);
    let bare = bare.strip_prefix('{').and_then(|b| b.strip_suffix('}')).unwrap_or(bare);
    let hex: String = bare.chars().filter(|c| *c != '-').collect();
    let dashes_ok =
        bare.len() == 32 && !bare.contains('-') || bare.len() == 36 && [8, 13, 18, 23].iter().all(|&i| bare.as_bytes()[i] == b'-');
    if hex.len() != 32 || !dashes_ok || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("{id:?} is not a Codex thread id (a UUID): Luna resumes a thread by its id only, never by a name or `--last`"));
    }
    let hex = hex.to_ascii_lowercase();
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

/// The arguments and environment of a Codex chat's start, and what Luna
/// applied in them (applied.rs); `codex login` takes none of them.
#[cfg(test)]
pub(crate) fn chat_args(s: &ChatStart) -> (Vec<String>, Vec<(&'static str, String)>, Vec<Applied>) {
    chat_args_with_guard(s, None)
}

pub(crate) fn chat_args_with_guard(
    s: &ChatStart,
    guard: Option<&crate::environments::guard::Launch>,
) -> (Vec<String>, Vec<(&'static str, String)>, Vec<Applied>) {
    let mut args: Vec<String> = vec![];
    let mut envs = vec![("CODEX_HOME", s.account_path.to_string())];
    let mut applied = vec![
        Item::Account.with(format!("CODEX_HOME={}", s.account_path)),
        crate::claude::launch::session_applied(s.id, None),
        Item::Folder.with(format!("-C {}", s.folder)),
    ];
    if let Some(session_id) = s.resume {
        args.push("resume".into());
        args.push(session_id.to_string());
        applied.push(Item::Resume.with(format!("resume {session_id}")));
    }
    args.push("-C".into());
    args.push(s.folder.to_string());
    // The session runs in this process, in Luna's pty, never in Codex's
    // shared background server: Luna stops, deletes and counts it as a
    // process of its own. The `-c` overrides below need that anyway;
    // saying so keeps Codex from warning about it on every start.
    args.push("--no-daemon".into());
    applied.push(Item::NoDaemon.with("--no-daemon"));
    if let Some((trust, item)) = &s.trust {
        args.extend(trust.iter().cloned());
        applied.push(item.with(format!("-c {}", trust[1])));
    }
    // A resumed thread already has its worktree; Codex refuses the
    // flag on `resume`.
    if s.worktree && s.resume.is_none() {
        args.push("--worktree".into());
        applied.push(Item::Worktree.with("--worktree"));
    }
    if let Some(m) = s.model {
        args.push("--model".into());
        args.push(m.to_string());
        applied.push(Item::Model.with(format!("--model {m}")));
    }
    // None chosen, none in its config or catalog: Codex's to pick, no flag.
    if !s.effort.is_empty() {
        args.push("-c".into());
        args.push(format!("model_reasoning_effort=\"{}\"", s.effort));
        applied.push(Item::Effort.with(format!("-c model_reasoning_effort=\"{}\"", s.effort)));
    }
    let (approval, sandbox) = (s.approval, s.sandbox);
    // The pair Codex itself spells as one flag.
    if approval == "never" && sandbox == "danger-full-access" {
        args.push("--dangerously-bypass-approvals-and-sandbox".into());
        applied.push(Item::Approval.with("--dangerously-bypass-approvals-and-sandbox"));
        applied.push(Item::Sandbox.with("danger-full-access, in --dangerously-bypass-approvals-and-sandbox"));
    } else {
        // `--ask-for-approval` takes `on-request` and `never` alone (0.169.0).
        if approval != OWN {
            args.push("--ask-for-approval".into());
            args.push(approval.to_string());
            applied.push(Item::Approval.with(format!("--ask-for-approval {approval}")));
        }
        // Without its profile, `--sandbox read-only-net`, which Codex
        // refuses: never a sandbox looser than the one asked for.
        match s.profile.filter(|_| takes_profile(sandbox, cfg!(windows))) {
            Some(profile) => {
                let held = profile_args(profile, sandbox == READ_ONLY_NET, s.deny);
                applied.push(sandbox_applied(sandbox, &held));
                args.extend(held);
                if let Some(dir) = s.deny {
                    applied.push(core_deny_applied(profile, dir));
                }
            }
            None if sandbox == OWN => {}
            None => {
                args.push("--sandbox".into());
                args.push(sandbox.to_string());
                applied.push(Item::Sandbox.with(format!("--sandbox {sandbox}")));
            }
        }
        if let Some(sb) = codex_windows_sandbox(sandbox).filter(|_| !s.own_windows_sandbox) {
            args.push("-c".into());
            args.push(sb.clone());
            applied.push(Item::WindowsSandbox.with(format!("-c {sb}")));
        }
        if let Some(path) = s.sandbox_path {
            envs.push(("PATH", path.to_string()));
            applied.push(Item::SandboxPath.with("PATH without …\\Microsoft\\WindowsApps"));
        }
        envs.extend(s.git_envs.iter().cloned());
        if !s.git_envs.is_empty() {
            applied.push(git_ssl_applied(s.git_envs));
        }
    }
    // Codex has no flag for it but `--approve-for-me`, which brings an approval
    // and a sandbox of its own.
    if let Some(reviewer) = s.reviewer {
        let reviewer = reviewer_override(reviewer);
        args.extend(["-c".to_string(), reviewer.clone()]);
        applied.push(Item::Reviewer.with(format!("-c {reviewer}")));
    }
    args.extend(no_update_check());
    applied.push(Item::NoAutoUpdate.with(format!("-c {NO_UPDATE_CHECK}")));
    // What its TUI does on its own, said at every start and never written
    // into the account (a helper's `exec` has no TUI).
    args.extend(["-c".to_string(), TUI_NOTIFICATIONS.to_string()]);
    applied.push(Item::TuiSettings.with(format!("-c {TUI_NOTIFICATIONS}")));
    if let Some(copy) = copy_on_select_override(s.copy_on_select) {
        args.extend(["-c".to_string(), copy.to_string()]);
        applied.push(Item::CopyOnSelect.with(format!("-c {copy}")));
    }
    args.push("-c".into());
    args.push(CODEX_TITLE.into());
    applied.push(Item::ThreadTitle.with(format!("-c {CODEX_TITLE}")));
    envs.extend(crate::pty::session_envs(s.id, None));
    if s.resume.is_some() && s.project_hooks {
        // The grant was planned for -C and the saved folder matched it.
        // Keep Codex from picking a different directory at startup.
        args.extend(["-c".into(), "tui.resume_cwd=\"current\"".into()]);
    }
    // Its status hooks, trusted for this run alone (codex/hooks.rs); the URL
    // in the environment, out of the command line.
    args.extend(crate::codex::hooks::args_with_guard(
        s.hooks.map(|(_, curl)| curl),
        cfg!(windows),
        s.hooks_state.clone(),
        guard.map(|g| g.command.as_str()),
    ));
    if let Some((url, _)) = s.hooks {
        envs.push((crate::codex::hooks::HOOK_URL_ENV, url.to_string()));
        applied.push(Item::ActivityHooks.with(HOOKS_VALUE));
    }
    if let Some(guard) = guard {
        envs.push((crate::environments::guard::URL_ENV, guard.url.clone()));
    }
    if let Some((url, token)) = s.mcp {
        args.extend(mcp_args(url, s.prompt_for_spawn));
        envs.push(("LUNA_MCP_TOKEN", token.to_string()));
        applied.push(Item::LunaTools.with(luna_tools_value(s.prompt_for_spawn)));
    }
    args.extend(s.skill_args.iter().cloned());
    applied.extend(library_applied(s.skill_args, 0));
    (args, envs, applied)
}

/// Luna's MCP server for Codex as applied: no URL, the token by the variable
/// it travels in.
pub(crate) fn luna_tools_value(prompt: bool) -> String {
    let args = mcp_args("", prompt);
    let keys = args.as_chunks::<2>().0.iter().filter_map(|pair| pair[1].split_once('=').map(|(key, _)| key)).collect::<Vec<_>>();
    format!("-c {}; its token in LUNA_MCP_TOKEN, not shown", keys.join(", -c "))
}

/// Luna's status hooks for Codex as applied: the overrides by key, the URL by
/// the variable it travels in.
pub(crate) const HOOKS_VALUE: &str = "-c hooks.UserPromptSubmit, -c hooks.PostToolUse, -c hooks.PermissionRequest, \
     -c hooks.Stop, -c hooks.SubagentStart, -c hooks.SubagentStop, -c hooks.Interrupt, -c hooks.SessionEnd (Luna's status \
     hooks), -c hooks.state (each trusted by its hash, for this run alone); their URL in LUNA_HOOK_URL, not shown";

/// A sandbox held by the `-c` overrides `held` (`profile_args`,
/// `sandbox_args`), as applied: the overrides themselves, none secret.
pub(crate) fn sandbox_applied(sandbox: &str, held: &[String]) -> Applied {
    let mode = if sandbox == READ_ONLY_NET { "read-only" } else { sandbox };
    Item::Sandbox.with(format!("{mode}: {}", held.join(" ")))
}

/// Luna's profile keeping `dir`, its `core/`, from the session, as applied.
pub(crate) fn core_deny_applied(profile: &str, dir: &str) -> Applied {
    Item::CoreReadDeny.with(format!("-c permissions.{profile}.filesystem={{{dir}=\"deny\"}}"))
}

/// git's TLS backend for the sandbox (`git_ssl_backend_envs`), as applied.
pub(crate) fn git_ssl_applied(envs: &[(&'static str, String)]) -> Applied {
    Item::GitSslBackend.with(envs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "))
}

/// The library's `-c`s for Codex (library/folders.rs `session_args`): its
/// folders' plugins turned on, and the skills they keep from the session.
pub(crate) fn library_applied(skill_args: &[String], thread_selectors: usize) -> Vec<Applied> {
    let values = skill_args.iter().filter(|a| *a != "-c");
    let (hidden, plugins): (Vec<&String>, Vec<&String>) = values.partition(|v| v.starts_with("skills.config="));
    let mut hidden: Vec<String> = hidden.iter().map(|v| format!("-c {v}")).collect();
    if thread_selectors != 0 {
        let noun = if thread_selectors == 1 { "selector" } else { "selectors" };
        hidden.push(format!("thread config skills.config ({thread_selectors} {noun})"));
    }
    let mut applied = Vec::new();
    if !plugins.is_empty() {
        applied.push(Item::LibrarySkills.with(plugins.iter().map(|p| format!("-c {p}")).collect::<Vec<_>>().join(", ")));
    }
    if !hidden.is_empty() {
        applied.push(Item::LibraryHidden.with(hidden.join(", ")));
    }
    applied
}

/// Codex's own check for a newer version at its start: Luna updates the CLI
/// itself, and the check would only announce a version Luna is about to
/// install. Passed with every start, never written to the account's
/// config.toml.
pub(crate) const NO_UPDATE_CHECK: &str = "check_for_update_on_startup=false";

/// `NO_UPDATE_CHECK` as a `-c` override.
pub(crate) fn no_update_check() -> [String; 2] {
    ["-c".into(), NO_UPDATE_CHECK.into()]
}

/// Codex's memories, off for a helper's run as a Claude Code helper's
/// auto-memory is (claude/launch.rs `NO_AUTO_MEMORY_ENV`): what it saved
/// would reach every later session of the account, and what the account
/// saved would reach it, unseen by the agent that briefed it. In 0.171.0
/// `memories.generate_memories` and `memories.use_memories` are true by
/// default, gated by `features.memories`, false by default: all three go,
/// so an account that turns the feature on keeps it from its helpers too.
/// Passed with every turn, connectors or not, never written to the
/// account's config.toml.
pub(crate) const NO_MEMORIES: [&str; 3] = ["features.memories=false", "memories.use_memories=false", "memories.generate_memories=false"];

/// `NO_MEMORIES` as `-c` overrides.
pub(crate) fn no_memories() -> Vec<String> {
    NO_MEMORIES.iter().flat_map(|o| ["-c".to_string(), o.to_string()]).collect()
}

/// `no_memories` as applied.
pub(crate) fn no_memories_applied() -> Applied {
    Item::HelperNoMemory.with(NO_MEMORIES.iter().map(|o| format!("-c {o}")).collect::<Vec<_>>().join(", "))
}

/// What a Codex chat's TUI is told at every start, as a `-c` override (seen
/// in 0.169.0, docs/cli-compatibility.md): no desktop notification, as Luna
/// says when a chat is waiting.
pub(crate) const TUI_NOTIFICATIONS: &str = "tui.notifications=false";

/// Settings → New chats → Copy text as you select it as a Codex chat's `-c` override, never
/// written into the account: `never` for off, so the clipboard keeps what the
/// person put there until they copy, `always` for on, and none where it is
/// left to the account's config. 0.171.0 takes `auto`, `always` or `never`,
/// strings only (docs/cli-compatibility.md).
pub(crate) fn copy_on_select_override(copy: CopyOnSelect) -> Option<&'static str> {
    match copy {
        CopyOnSelect::Off => Some("tui.copy_on_select=\"never\""),
        CopyOnSelect::On => Some("tui.copy_on_select=\"always\""),
        CopyOnSelect::Account => None,
    }
}

/// The setting a Codex chat starts with: as Luna's settings.json has it, or
/// off where that file does not read, whose `never` is what every Codex
/// chat had before the setting and goes with this start alone.
pub(crate) fn copy_on_select_as_read(read: Result<CopyOnSelect, String>) -> CopyOnSelect {
    read.unwrap_or(CopyOnSelect::Off)
}

/// Who answers what Codex would ask, `user` or `auto_review`, as a `-c`.
pub(crate) fn reviewer_override(reviewer: &str) -> String {
    format!("approvals_reviewer=\"{reviewer}\"")
}

/// The thread overrides that keep a helper to Luna's MCP server. Build each
/// table as one object so a name containing a dot stays a single key, and
/// the library's plugins and Luna's own server can share those tables.
pub(crate) fn connectors_off(
    mcp: &crate::codex::snapshot::HelperMcp,
    luna_supplied: bool,
    library_args: &[String],
) -> serde_json::Map<String, serde_json::Value> {
    use serde_json::{json, Map, Value};
    let plug = |name: &str, enabled| (name.to_owned(), json!({"enabled": enabled}));
    let mut plugins: Map<_, _> = mcp.plugins.iter().map(|name| plug(name, false)).collect();
    plugins.extend(
        library_args.iter().filter_map(|arg| arg.strip_prefix("plugins.")?.strip_suffix(".enabled=true")).map(|name| plug(name, true)),
    );
    plugins.insert("_default".into(), json!({"enabled": false}));
    let mut config = Map::new();
    config.insert("features.apps".into(), json!(false));
    config.insert("plugins".into(), Value::Object(plugins));
    if !mcp.servers.is_empty() {
        let servers = mcp.servers.iter().map(|name| (name.clone(), json!({"enabled": name == LUNA_SERVER && luna_supplied}))).collect();
        config.insert("mcp_servers".into(), Value::Object(servers));
    }
    config
}

/// The name Luna's own MCP server goes by in a Codex session (`mcp_args`).
pub(crate) const LUNA_SERVER: &str = "luna";

/// The `http_headers_helper` a connectors-off helper's thread gives Luna's
/// server. An account's or trusted project's own `luna` table may carry one,
/// which Codex runs as a command at MCP setup and which the thread's table
/// would otherwise keep (tables merge); a string replaces it. Codex runs this
/// one through `COMSPEC` (`cmd /C`) or the `sh` on PATH, and its `{}` is no
/// extra headers. If that shell cannot start, the helper continues without
/// Luna's tools (Codex 0.171.0, docs/cli-compatibility.md).
/// Chats and connectors-on helpers go without: there a project's servers
/// may start commands anyway.
pub(crate) const INERT_HEADERS_HELPER: &str = "echo {}";

/// What Luna called Codex's `--approve-for-me` before it used Codex's own
/// settings alone: `approval_policy` `on-request`, `approvals_reviewer`
/// `auto_review` and `sandbox_mode` `workspace-write`, which Codex turns the
/// flag into (0.179.0, utils/cli/src/shared_options.rs). Read in what was
/// saved then (codex/defaults.rs `chat_modes`, `carry_mode_settings`) and
/// refused in a spawn, never passed or shown.
pub(crate) const AUTO_REVIEW: &str = "auto-review";

/// Codex puts the id of the thread it is on in the window title, which no pane
/// shows (`PtyManager::codex_thread`): what follows it through a `/new`, a
/// `/resume` or a `/fork` in its TUI, and tells two chats in one folder apart
/// before either has a rollout (codex/session/rollouts.rs `rollout_for`).
const CODEX_TITLE: &str = "tui.terminal_title=[\"thread-id\"]";

/// Inside Luna, Codex's read-only sandbox with `network.enabled` on, which
/// `sandbox_mode` cannot say (see `profile_args`): the two settings as one
/// word, in the spelling saved helpers have. Shown and asked for as the two
/// (codex/defaults.rs `mode_settings`).
pub(crate) const READ_ONLY_NET: &str = "read-only-net";

/// Whether a session in `sandbox` is kept from Luna's `core/`, where the
/// core's socket is off Windows (`profile_args`): a second wall, as the core
/// refuses a sandboxed client itself (peer.rs) and nothing in the folder lets
/// anyone in (ADR-0021); `windows`, whether it runs there. The read-only
/// sandboxes only: Codex's `:workspace`
/// profile drops what an account's `[sandbox_workspace_write]` adds, its roots
/// and its network, so `workspace-write` stays Codex's own mode, without the
/// deny. And not on Windows, where Codex's unelevated sandbox refuses every
/// command under a profile with a deny (0.167.0: "requires the elevated
/// Windows sandbox backend"); its write-restricted token reads whatever the
/// user can, `core/` under its private DACL included (threat model F3).
pub(crate) fn denies_core(sandbox: &str, windows: bool) -> bool {
    !windows && matches!(sandbox, "read-only" | READ_ONLY_NET)
}

/// Whether a session in `sandbox` runs under a profile of Luna's
/// (`profile_args`) rather than under Codex's own mode.
pub(crate) fn takes_profile(sandbox: &str, windows: bool) -> bool {
    sandbox == READ_ONLY_NET || denies_core(sandbox, windows)
}

/// A read-only sandbox as `-c` overrides: a permission profile of Luna's that
/// extends Codex's `:read-only`, with direct network for `read-only-net`
/// (which `sandbox_mode` cannot say) and with `deny`, Luna's `core/`, out of
/// reach, nothing written to the account's config.toml. Codex's docs say not
/// to set `sandbox_mode` beside `default_permissions`; this override beats one
/// in the account's or the project's config, so the disk stays read-only
/// either way. The name, `profile`, is new on every start (pty/start.rs
/// `codex_profile`): Codex lays the rules any config has for a profile's name
/// over the ones given here, so a project's `.codex/config.toml` saying
/// `":root" = "write"` for a name it could know would make this writable. It
/// need not last: a resume takes a new one. On Windows TLS through schannel
/// still fails under the sandbox's restricted token, as it does in
/// `workspace-write` with its network on (see `git_ssl_backend_envs`,
/// luna_guide.md).
pub(crate) fn profile_args(profile: &str, network: bool, deny: Option<&str>) -> Vec<String> {
    let mut values = vec![format!("default_permissions=\"{profile}\""), format!("permissions.{profile}.extends=\":read-only\"")];
    if network {
        values.push(format!("permissions.{profile}.network.enabled=true"));
    }
    if let Some(dir) = deny {
        // The path in the value, as a TOML string: Codex splits a `-c` key at
        // every dot, and a path may hold one.
        values.push(format!("permissions.{profile}.filesystem={{{}=\"deny\"}}", toml_edit::Value::from(dir)));
    }
    values.into_iter().flat_map(|value| ["-c".to_string(), value]).collect()
}

/// What `read-only-net` needs for git on Windows, whose https goes through
/// schannel by default and fails under the sandbox's token: entries for
/// `GIT_CONFIG_*`, after any it was started with. Nothing if those already
/// choose a backend, or if their count is one git itself would refuse.
pub(crate) fn git_ssl_backend_envs(count: Option<&str>, key: impl Fn(usize) -> Option<String>) -> Vec<(String, String)> {
    let n: usize = match count {
        None => 0,
        Some(c) => match c.trim().parse() {
            Ok(n) => n,
            Err(_) => return Vec::new(),
        },
    };
    if (0..n).any(|i| key(i).is_some_and(|k| k.eq_ignore_ascii_case("http.sslBackend"))) {
        return Vec::new();
    }
    vec![
        ("GIT_CONFIG_COUNT".to_string(), (n + 1).to_string()),
        (format!("GIT_CONFIG_KEY_{n}"), "http.sslBackend".to_string()),
        (format!("GIT_CONFIG_VALUE_{n}"), "openssl".to_string()),
    ]
}

/// A sandbox as `-c` overrides, for a helper's `codex app-server`; one that
/// takes Luna's profile by its name, `profile`, `deny` kept from it.
pub(crate) fn sandbox_args(sandbox: &str, profile: Option<&str>, deny: Option<&str>) -> Vec<String> {
    match profile.filter(|_| takes_profile(sandbox, cfg!(windows))) {
        Some(profile) => profile_args(profile, sandbox == READ_ONLY_NET, deny),
        None => vec!["-c".into(), format!("sandbox_mode=\"{sandbox}\"")],
    }
}

/// The override that gives Codex its Windows sandbox, for the modes that
/// need one. Without it Codex refuses every command under `read-only` and
/// `workspace-write`, a `Get-Content` included. The unelevated kind runs each
/// command with a restricted token: no administrator, no extra users; under
/// `workspace-write` Codex grants its sandbox write access to the folder
/// once, in the folder's ACL.
/// Codex's own sandbox (`OWN`) may be any, so it gets one too: unused where
/// that turns the sandbox off. Luna's choice where the account names none,
/// for Codex to run its commands at all: what the sandbox holds is Codex's
/// own, not Luna's.
pub(crate) fn codex_windows_sandbox(sandbox: &str) -> Option<String> {
    (cfg!(windows) && matches!(sandbox, "read-only" | READ_ONLY_NET | "workspace-write" | OWN))
        .then(|| "windows.sandbox=\"unelevated\"".to_string())
}

/// PATH for a Codex session in a Windows sandbox: `path` without
/// `…\Microsoft\WindowsApps`. Codex takes the first `pwsh.exe` on PATH for its
/// shell, and the Store PowerShell's there is an app alias the restricted
/// token cannot start — `CreateProcessAsUserW failed: 5` on every command,
/// whatever it was. Without it Codex falls back to a PowerShell installed the
/// ordinary way, or to Windows PowerShell; Store apps' aliases are out of the
/// sandbox's reach either way.
pub(crate) fn without_windows_apps(path: &str) -> String {
    path.split(';').filter(|p| !p.to_lowercase().replace('/', "\\").contains("\\microsoft\\windowsapps")).collect::<Vec<_>>().join(";")
}

pub(crate) fn helper_mcp_config(url: &str, prompt_for_spawn: bool) -> serde_json::Value {
    // Codex recursively merges tables. Reset fields supported since 0.169.0;
    // optional transport fields have no TOML spelling for removal.
    let mut server = serde_json::json!({
        "bearer_token_env_var": "LUNA_MCP_TOKEN",
        "default_tools_approval_mode": "approve",
        "disabled_tools": [],
        "enabled": true,
        "environment_id": "local",
        "omit_tools_from": [],
        "required": false,
        "startup_readiness": "connection",
        "supports_parallel_tool_calls": false,
        "tool_timeout_sec": MCP_TOOL_TIMEOUT_MS / 1000,
        "url": url,
    });
    if prompt_for_spawn {
        server["tools"]["luna_session_spawn"]["approval_mode"] = serde_json::json!("prompt");
    }
    server
}

/// Luna's MCP server at `url` as `-c` overrides for Codex, with its token
/// through `LUNA_MCP_TOKEN`.
pub(crate) fn mcp_args(url: &str, prompt_for_spawn: bool) -> Vec<String> {
    let mut args = Vec::new();
    for value in [
        format!("mcp_servers.luna.url=\"{url}\""),
        "mcp_servers.luna.bearer_token_env_var=\"LUNA_MCP_TOKEN\"".into(),
        // Codex gives an MCP call 60 s by default.
        format!("mcp_servers.luna.tool_timeout_sec={}", MCP_TOOL_TIMEOUT_MS / 1000),
        // Pre-approve Luna's other tools as Claude Code's allow list does.
        "mcp_servers.luna.default_tools_approval_mode=\"approve\"".into(),
    ] {
        args.push("-c".into());
        args.push(value);
    }
    if prompt_for_spawn {
        args.extend(["-c".into(), "mcp_servers.luna.tools.luna_session_spawn.approval_mode=\"prompt\"".into()]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::launch::claude_settings;

    #[test]
    fn a_helper_has_every_server_and_plugin_of_its_run_off() {
        use crate::codex::snapshot::HelperMcp;
        use serde_json::json;
        let off = connectors_off(&HelperMcp::default(), false, &[]);
        assert_eq!(off["features.apps"], false);
        assert_eq!(off["plugins"], json!({"_default": {"enabled": false}}));
        assert!(!off.contains_key("mcp_servers"));
        let names = ["gmail", "team.slack", "café", "", "a=b", "luna"];
        let mcp = HelperMcp { servers: names.map(str::to_owned).to_vec(), plugins: vec!["crm@market".into(), "files.v2@corp".into()] };
        for supplied in [false, true] {
            let off = connectors_off(&mcp, supplied, &[]);
            for name in names {
                assert_eq!(off["mcp_servers"][name], json!({"enabled": supplied && name == "luna"}));
            }
            assert_eq!(
                off["plugins"],
                json!({
                    "_default":{"enabled":false}, "crm@market":{"enabled":false}, "files.v2@corp":{"enabled":false}
                })
            );
        }
    }

    /// Claude Code's launch settings carry the core's deny.
    /// Chats also get hooks and the fullscreen renderer.
    #[test]
    fn a_chats_settings_carry_its_hooks_and_the_renderer_a_helpers_do_not() {
        let library = crate::library::SessionSkills {
            hidden: vec!["deploy".to_string()],
            memory_off: vec!["E:/project/CLAUDE.md".to_string()],
            ..Default::default()
        };
        let chat = claude_settings(Some("/usr/bin/curl"), &library, "/d/core", None);
        let pre = chat["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 1);
        assert_eq!(pre[0]["matcher"], "AskUserQuestion");
        assert!(chat["hooks"]["Stop"].is_array() && chat["hooks"]["SubagentStop"].is_array());
        assert_eq!(chat["tui"], "fullscreen");
        assert_eq!(chat["skillOverrides"]["deploy"], "off");
        assert_eq!(chat["claudeMdExcludes"], serde_json::json!(["E:/project/CLAUDE.md"]));
        let none = crate::library::SessionSkills::default();
        let helper = claude_settings(None, &none, "/d/core", Some(crate::claude::launch::HelperSettings { connectors: false }));
        assert!(helper.get("hooks").is_none(), "no hooks of its own: its stream says it all");
        assert!(helper.get("tui").is_none(), "headless: nothing to draw");
        let login = claude_settings(None, &none, "/d/core", None);
        assert_eq!(login.keys().collect::<Vec<_>>(), ["permissions", "tui"]);
    }

    /// Settings → New chats → Copy text as you select it, at every start and never into the
    /// account: off is `never`, the argv as before the setting; on is
    /// `always`; as the account has it passes no key at all. Notifications
    /// stay off whichever it is.
    #[test]
    fn a_chats_copy_on_select_follows_the_setting() {
        let argv = |copy| {
            let start = ChatStart {
                id: "c1",
                folder: "C:/p",
                account_path: "C:/acc",
                resume: None,
                trust: None,
                hooks_state: Default::default(),
                project_hooks: false,
                own_windows_sandbox: false,
                worktree: false,
                model: None,
                effort: "low",
                approval: OWN,
                reviewer: None,
                sandbox: OWN,
                profile: None,
                deny: None,
                sandbox_path: None,
                git_envs: &[],
                mcp: None,
                prompt_for_spawn: false,
                hooks: None,
                skill_args: &[],
                copy_on_select: copy,
            };
            let (args, _, applied) = chat_args(&start);
            let shown = applied.iter().find(|a| a.key == "copy-on-select").map(|a| a.value.clone());
            let copies: Vec<String> = args.iter().filter(|a| a.starts_with("tui.copy_on_select=")).cloned().collect();
            assert!(args.windows(2).any(|w| w == ["-c", TUI_NOTIFICATIONS]), "{args:?}");
            (copies, shown)
        };
        let off = argv(CopyOnSelect::Off);
        assert_eq!(off, (vec!["tui.copy_on_select=\"never\"".to_string()], Some("-c tui.copy_on_select=\"never\"".to_string())));
        let on = argv(CopyOnSelect::On);
        assert_eq!(on, (vec!["tui.copy_on_select=\"always\"".to_string()], Some("-c tui.copy_on_select=\"always\"".to_string())));
        assert_eq!(argv(CopyOnSelect::Account), (vec![], None));
        // A settings.json that does not read: today's `never`.
        assert_eq!(copy_on_select_as_read(Err("settings.json: expected value".into())), CopyOnSelect::Off);
        assert_eq!(copy_on_select_as_read(Ok(CopyOnSelect::Account)), CopyOnSelect::Account);
    }

    /// A chat with the hub's listener up gets Luna's status hooks, trusted by
    /// their `hooks.state`, and their URL only in its environment.
    #[test]
    fn a_chat_gets_its_status_hooks_and_their_url_out_of_its_command_line() {
        let start = |hooks| ChatStart {
            id: "c1",
            folder: "C:/p",
            account_path: "C:/acc",
            resume: None,
            trust: None,
            hooks_state: Default::default(),
            project_hooks: false,
            own_windows_sandbox: false,
            worktree: false,
            model: None,
            effort: "low",
            approval: OWN,
            reviewer: None,
            sandbox: OWN,
            profile: None,
            deny: None,
            sandbox_path: None,
            git_envs: &[],
            mcp: None,
            prompt_for_spawn: false,
            hooks,
            skill_args: &[],
            copy_on_select: CopyOnSelect::Off,
        };
        let url = "http://127.0.0.1:9/hook/c1/0123456789abcdef0123456789abcdef";
        let (args, envs, applied) = chat_args(&start(Some((url, "/usr/bin/curl"))));
        assert!(args.windows(2).any(|w| w[0] == "-c" && w[1].starts_with("hooks.state=")));
        assert!(args.iter().any(|a| a.starts_with("hooks.PermissionRequest=")));
        assert!(!args.iter().any(|a| a.contains("0123456789abcdef")), "the secret is in no argument");
        assert!(envs.contains(&(crate::codex::hooks::HOOK_URL_ENV, url.to_string())));
        assert!(!applied.iter().any(|a| format!("{a:?}").contains("0123456789abcdef")), "nor in what Luna says it applied");
        for (event, _, _) in crate::codex::hooks::EVENTS {
            assert!(HOOKS_VALUE.contains(&format!("-c hooks.{event},")) || HOOKS_VALUE.contains(&format!("-c hooks.{event} ")), "{event}");
        }
        let (args, envs, _) = chat_args(&start(None));
        assert!(!args.iter().any(|a| a.starts_with("hooks.")), "no listener, no hooks");
        assert!(!envs.iter().any(|(k, _)| *k == crate::codex::hooks::HOOK_URL_ENV));

        let mut resumed = start(None);
        resumed.resume = Some("thread");
        resumed.worktree = true;
        assert!(!chat_args(&resumed).0.iter().any(|a| a.starts_with("tui.resume_cwd=")));
        crate::codex::hooks::trust(&mut resumed.hooks_state, "account:session_start:0:0", "sha256:example".into());
        assert!(!chat_args(&resumed).0.iter().any(|a| a.starts_with("tui.resume_cwd=")), "an account's hook ties no folder");
        resumed.project_hooks = true;
        let (args, _, _) = chat_args(&resumed);
        assert!(args.windows(2).any(|w| w[0] == "-c" && w[1] == "tui.resume_cwd=\"current\""));
        assert!(!args.iter().any(|a| a == "--worktree"));
    }

    /// The modes a chat keeps, as the window saves them, to the flags Codex
    /// is started with, through the start's own reading of them (pty/start.rs
    /// `codex_modes`, which `ensure_codex_session` builds its `ChatStart`
    /// from): Codex's own gets none, the closed pair goes as itself (a profile
    /// of Luna's keeping `core/` out where Codex can, off Windows), and the
    /// full bypass only for exactly never + danger-full-access. A start and a
    /// resume of the same chat, as after a core replaced, pass the same.
    #[test]
    fn a_chats_modes_are_flags_only_where_it_names_them() {
        let argv = |approval: &str, sandbox: &str, resume: Option<&str>| {
            let m = crate::pty::codex_modes(crate::codex::defaults::chat_modes(approval, None, sandbox, false));
            let start = ChatStart {
                id: "c1",
                folder: "C:/p",
                account_path: "C:/acc",
                resume,
                trust: None,
                hooks_state: Default::default(),
                project_hooks: false,
                own_windows_sandbox: false,
                worktree: false,
                model: None,
                effort: "low",
                approval: &m.approval,
                reviewer: m.reviewer.as_deref(),
                sandbox: &m.sandbox,
                profile: m.profile.as_deref(),
                deny: m.deny.as_deref(),
                sandbox_path: m.sandbox_path.as_deref(),
                git_envs: &m.git_envs,
                mcp: None,
                prompt_for_spawn: false,
                hooks: None,
                skill_args: &[],
                copy_on_select: CopyOnSelect::Off,
            };
            let args = chat_args(&start).0;
            let flag = |f: &str| args.iter().position(|a| a == f).map(|i| args.get(i + 1).cloned().unwrap_or_default());
            // A sandbox held by Luna's profile reads as the profile and what it denies.
            let profile = args.iter().any(|a| a.starts_with("default_permissions=\"luna-"));
            let denies = args.iter().any(|a| a.contains(".filesystem={") && a.contains("\"deny\""));
            let sandbox = match (flag("--sandbox"), profile) {
                (Some(s), false) => Some(s),
                (None, true) => Some(format!("profile{}", if denies { ", core denied" } else { "" })),
                (None, false) => None,
                (Some(s), true) => panic!("--sandbox {s} beside a profile"),
            };
            (
                flag("--ask-for-approval"),
                sandbox,
                args.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox"),
                args.iter().any(|a| a == "approvals_reviewer=\"auto_review\""),
            )
        };
        let s = |v: &str| Some(v.to_string());
        let read_only = if cfg!(windows) { s("read-only") } else { s("profile, core denied") };
        let read_only_net = if cfg!(windows) { s("profile") } else { s("profile, core denied") };
        for (asked, want) in [
            ((OWN, OWN), (None, None, false, false)),
            (("on-request", "read-only"), (s("on-request"), read_only.clone(), false, false)),
            (("never", "danger-full-access"), (None, None, true, false)),
            (("never", OWN), (s("never"), None, false, false)),
            ((OWN, "danger-full-access"), (None, s("danger-full-access"), false, false)),
            (("on-request", "danger-full-access"), (s("on-request"), s("danger-full-access"), false, false)),
            (("on-request", READ_ONLY_NET), (s("on-request"), read_only_net, false, false)),
            ((OWN, "workspace-write"), (None, s("workspace-write"), false, false)),
            (("", ""), (None, None, false, false)),
            // What an older window called auto-review brings its sandbox,
            // whatever the chat saved.
            (("auto-review", OWN), (s("on-request"), s("workspace-write"), false, true)),
            (("auto-review", "danger-full-access"), (s("on-request"), s("workspace-write"), false, true)),
            // A word Luna does not know is the closed pair, never the bypass.
            (("untrusted", "danger-full-access"), (s("on-request"), read_only.clone(), false, false)),
        ] {
            assert_eq!(argv(asked.0, asked.1, None), want, "{asked:?}");
            assert_eq!(argv(asked.0, asked.1, Some("019a0000-0000-7000-8000-000000000000")), want, "{asked:?}, resumed");
        }
    }

    #[test]
    fn read_only_net_is_a_profile_and_never_a_sandbox_mode() {
        let args = crate::pty::codex_sandbox_args(READ_ONLY_NET);
        assert!(!args.iter().any(|a| a.starts_with("sandbox_mode")), "Codex's docs say not to set both");
        let profile = args[1].strip_prefix("default_permissions=\"").and_then(|p| p.strip_suffix('"')).expect("the profile is named first");
        assert!(args.contains(&format!("permissions.{profile}.extends=\":read-only\"")));
        assert!(args.contains(&format!("permissions.{profile}.network.enabled=true")));
        assert_eq!(args.iter().filter(|a| *a == "-c").count(), if cfg!(windows) { 3 } else { 4 }, "and the core's deny off Windows");
        assert_ne!(crate::pty::codex_sandbox_args(READ_ONLY_NET)[1], args[1], "no config can have rules ready for the next one's name");
        if cfg!(windows) {
            assert_eq!(crate::pty::codex_sandbox_args("read-only"), ["-c", "sandbox_mode=\"read-only\""]);
        }
        assert_eq!(codex_windows_sandbox(READ_ONLY_NET), codex_windows_sandbox("read-only"), "it runs in the same sandbox");
    }

    /// The folder a profile's `-c` overrides deny, read back as Codex parses
    /// the value; None without one.
    fn denied(args: &[String]) -> Option<String> {
        let value = args.iter().find_map(|a| a.split_once(".filesystem=").map(|(_, v)| v))?;
        let doc: toml_edit::DocumentMut = format!("filesystem = {value}").parse().unwrap();
        let entries: Vec<_> =
            doc["filesystem"].as_inline_table().unwrap().iter().map(|(k, v)| (k.to_string(), v.as_str().map(str::to_owned))).collect();
        match entries.as_slice() {
            [(dir, Some(access))] if access == "deny" => Some(dir.clone()),
            other => panic!("one folder denied, not {other:?}"),
        }
    }

    #[test]
    fn the_read_only_sandboxes_are_kept_out_of_the_core_folder_but_on_windows() {
        for windows in [false, true] {
            for sandbox in ["read-only", READ_ONLY_NET] {
                assert_eq!(denies_core(sandbox, windows), !windows, "{sandbox}, windows {windows}");
                assert_eq!(takes_profile(sandbox, windows), !windows || sandbox == READ_ONLY_NET, "{sandbox}, windows {windows}");
            }
            for sandbox in ["workspace-write", "danger-full-access"] {
                assert!(!denies_core(sandbox, windows) && !takes_profile(sandbox, windows), "{sandbox}: Codex's own mode");
            }
        }
        // A path with what a `-c` key or TOML would split on comes back whole.
        for dir in ["/home/u/.local/share/lu.na/core", r"C:\Users\a.b\Lu na\core", "/x/\"q\"/core"] {
            let args = profile_args("luna-p", false, Some(dir));
            assert!(args.iter().any(|a| a.starts_with("permissions.luna-p.filesystem={")), "{args:?}");
            assert_eq!(denied(&args).as_deref(), Some(dir));
        }
        assert_eq!(denied(&profile_args("luna-p", true, None)), None);
        // This machine's own: Luna's `core/`, wherever Codex can keep it out.
        let core = crate::ipc::core_dir().to_string_lossy().into_owned();
        for sandbox in ["read-only", READ_ONLY_NET, "workspace-write", "danger-full-access"] {
            let want = denies_core(sandbox, cfg!(windows)).then(|| core.clone());
            assert_eq!(denied(&crate::pty::codex_sandbox_args(sandbox)), want, "{sandbox}");
        }
    }

    #[test]
    fn git_takes_its_backend_after_entries_it_already_has() {
        let none = |_: usize| None;
        let added = git_ssl_backend_envs(None, none);
        assert_eq!(
            added,
            [
                ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
                ("GIT_CONFIG_KEY_0".to_string(), "http.sslBackend".to_string()),
                ("GIT_CONFIG_VALUE_0".to_string(), "openssl".to_string()),
            ]
        );
        let own = |i: usize| (i == 0).then(|| "user.name".to_string());
        let added = git_ssl_backend_envs(Some("1"), own);
        assert_eq!(added[0].1, "2");
        assert_eq!(added[1].0, "GIT_CONFIG_KEY_1", "the one it has stays as it is");
        let chosen = |i: usize| (i == 1).then(|| "HTTP.sslbackend".to_string());
        assert!(git_ssl_backend_envs(Some("2"), chosen).is_empty(), "a backend chosen already stays chosen");
        assert!(git_ssl_backend_envs(Some("many"), none).is_empty(), "a count git refuses is not made worse");
        assert!(crate::pty::codex_git_envs("read-only").is_empty(), "only where the network is on");
    }

    #[test]
    fn the_sandbox_path_has_no_store_aliases() {
        let path = r"C:\Users\n\AppData\Local\Microsoft\WindowsApps\Microsoft.PowerShell_8wekyb3d8bbwe;C:\WINDOWS\system32;C:\Users\n\AppData\Local\Microsoft\WindowsApps;C:\Program Files\PowerShell\7";
        assert_eq!(without_windows_apps(path), r"C:\WINDOWS\system32;C:\Program Files\PowerShell\7");
        assert_eq!(crate::pty::codex_sandbox_path("danger-full-access"), None, "full access keeps the PATH it had");
    }
}
