//! What a helper's turn runs: the CLI's arguments, folder and environment, and the
//! lines its stdin is given.

use super::*;
use crate::applied::{Applied, Item};

/// What `command_for` gives a turn: its CLI's arguments, the folder it runs
/// in, its environment, and what Luna applied in them (applied.rs).
pub(super) type Command = (Vec<String>, String, Vec<(&'static str, String)>, Vec<Applied>);

/// How long `claude -p`, its stdin closed, waits for what its turn left in the
/// background before it stops it, in ms (`0`: as long as that takes).
const BG_WAIT_CEILING_ENV: &str = "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS";

/// A helper's: 3 hours, not the CLI's 10 min nor no end. Subagents and test
/// gates a turn put in the background legitimately run for an hour and more,
/// but a watcher left behind (a dev server, a `tail -f`, a Monitor with no
/// end) keeps the CLI up, and with it the helper's turn: messages to it would
/// queue for good. Past this the CLI stops what is left and says so on stderr
/// (run.rs `stops_background`).
const BG_WAIT_CEILING_MS: &str = "10800000";

/// A helper's role: a lead where it was spawned with Luna's tools, which
/// make it able to start helpers of its own, else a helper.
pub(crate) fn role_of(s: &Spec) -> crate::library::Role {
    match s.tools {
        true => crate::library::Role::Lead,
        false => crate::library::Role::Helper,
    }
}

/// `command_with` on the texts its role is served now.
#[cfg(test)]
pub(super) fn command_for(e: &Entry, id: &str) -> Result<Command, String> {
    command_with(e, id, &crate::library::role_texts(role_of(&e.spec)))
}

/// `stdin_with` on the note its role is served now.
#[cfg(test)]
pub(super) fn stdin_text(e: &Entry, prompt: &str) -> String {
    stdin_with(e, prompt, crate::library::role_texts(role_of(&e.spec)).note.as_deref())
}

/// The arguments and working directory of the next turn, `texts` its role's
/// system texts, read before this module's lock (`spawn_turn`). Err when a
/// Claude Code turn's mandatory settings — its core-folder deny (threat model
/// F3) — cannot be written, or a Codex turn's saved thread is no thread id:
/// the turn refuses rather than run without them.
#[cfg(test)]
pub(super) fn command_with(e: &Entry, id: &str, texts: &crate::library::RoleTexts) -> Result<Command, String> {
    command_and_open(e, id, texts, None).map(|(command, _)| command)
}

/// `command_with`, and for Codex the request that opens the turn's thread
/// once its server is up (appserver.rs): `thread/start` with the folder, the
/// model and the role layers, or `thread/resume` of the thread an earlier
/// turn started, with the same.
#[cfg(test)]
pub(super) fn command_and_open(
    e: &Entry,
    id: &str,
    texts: &crate::library::RoleTexts,
    compact_tokens: Option<u32>,
) -> Result<(Command, Option<Value>), String> {
    let (mut command, open) = build_command(e, id, texts, compact_tokens)?;
    let Some(open) = open else { return Ok((command, None)) };
    let trust = crate::codex::trust::trust_override(&crate::codex::trust::override_key(&e.spec.folder));
    let response = crate::codex::snapshot::testing::fixture_for(&e.spec.account_path, &command.1, &trust);
    let snapshot = crate::codex::snapshot::Snapshot::response(&response)?;
    let prepared = open.prepare(&snapshot, &e.spec)?;
    command.3.extend(prepared.applied);
    Ok((command, Some(prepared.open)))
}

pub(super) struct CodexOpen {
    pub(super) request: Value,
    pub(super) luna_url: Option<String>,
    role_layers: Option<String>,
    role_applied: Vec<Applied>,
    library_args: Vec<String>,
}

pub(super) struct PreparedOpen {
    pub(super) open: Value,
    pub(super) applied: Vec<Applied>,
}

pub(super) fn build_command(
    e: &Entry,
    id: &str,
    texts: &crate::library::RoleTexts,
    compact_tokens: Option<u32>,
) -> Result<(Command, Option<CodexOpen>), String> {
    let mut open = None;
    let s = &e.spec;
    let role = role_of(s);
    let constraints: Vec<String> = s.constraints.iter().map(|c| c.text.clone()).collect();
    let mut args: Vec<String> = Vec::new();
    let mut envs: Vec<(&'static str, String)> = Vec::new();
    let mut applied = vec![
        Item::Account.with(match s.provider {
            Provider::Claude => format!("CLAUDE_CONFIG_DIR={}", s.account_path),
            Provider::Codex => format!("CODEX_HOME={}", s.account_path),
        }),
        crate::claude::launch::session_applied(id, s.parent.as_deref()),
    ];
    // Where the CLI said it works when it is not the folder it was sent to, while
    // it is there: a conversation is found by its folder.
    let mut dir = s.folder.clone();
    match s.provider {
        Provider::Claude => {
            let made = e.cwd.clone().filter(|c| !crate::pty::same_dir(c, &s.folder));
            args.extend(
                ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--replay-user-messages"]
                    .map(String::from),
            );
            applied.push(
                Item::HelperHeadless.with("-p, --input-format stream-json, --output-format stream-json, --verbose, --replay-user-messages"),
            );
            if let Some(m) = &s.model {
                args.extend(["--model".into(), m.clone()]);
                applied.push(Item::Model.with(format!("--model {m}")));
            }
            // None for a model that takes none, or one left to the CLI (claude/defaults.rs): no flag.
            if !s.effort.is_empty() {
                args.extend(["--effort".into(), s.effort.clone()]);
                applied.push(Item::Effort.with(format!("--effort {}", s.effort)));
            }
            // A spawn that named none runs in what Claude Code's own settings say.
            if !s.own_mode {
                args.extend(["--permission-mode".into(), s.mode.clone()]);
                applied.push(Item::PermissionMode.with(format!("--permission-mode {}", s.mode)));
            }
            match (&e.session, &made) {
                (Some(sid), Some(wt)) if std::path::Path::new(wt).is_dir() => {
                    dir = wt.clone();
                    args.extend(["--resume".into(), sid.clone()]);
                }
                (Some(sid), _) => args.extend(["--resume".into(), sid.clone()]),
                // No conversation to resume, in the worktree an earlier turn
                // was in.
                (None, Some(wt)) if std::path::Path::new(wt).is_dir() => dir = wt.clone(),
                (None, _) => {}
            }
            if let Some(sid) = &e.session {
                applied.push(Item::Resume.with(format!("--resume {sid}")));
            }
            if let Some(agent) = &s.agent {
                args.extend(["--agent".into(), agent.clone()]);
                applied.push(Item::Agent.with(format!("--agent {agent}")));
            }
            let denied: Vec<&str> = if s.read_only { crate::claude::launch::CLAUDE_EDIT_TOOLS.to_vec() } else { Vec::new() };
            if s.read_only {
                applied.push(Item::ReadOnly.with(format!("--disallowedTools {}", denied.join(","))));
            }
            // Luna's server alone, unless spawned with the account's own; what
            // that keeps it to is applied with the settings file that holds it.
            let helper = crate::claude::launch::HelperSettings { connectors: s.connectors };
            if !s.connectors {
                args.push(crate::claude::launch::STRICT_MCP.into());
            }
            // Its permission prompts and `AskUserQuestion` come as control
            // requests on its stdout and are answered on its stdin
            // (events.rs, ask.rs `take_ask`), tools or not.
            args.extend(["--permission-prompt-tool".into(), "stdio".into()]);
            applied.push(Item::HelperPermissionPrompt.with("--permission-prompt-tool stdio"));
            // Luna's server only with Luna's tools, as for Codex: nothing else
            // of it is a helper's.
            if let Some((mcp, token)) = s.token.clone().filter(|_| s.tools).and_then(|t| Some((crate::pty::claude_mcp_file(id)?, t))) {
                let mcp = mcp.to_string_lossy().into_owned();
                let allowed = crate::claude::launch::luna_allowed_tools();
                applied.push(Item::LunaTools.with(crate::claude::launch::luna_tools_value(&mcp, &allowed)));
                args.extend(["--mcp-config".into(), mcp]);
                envs.push((crate::claude::launch::CLAUDE_MCP_TOKEN_ENV, token));
                args.extend(["--allowedTools".into(), allowed]);
            }
            if !denied.is_empty() {
                args.extend(["--disallowedTools".into(), denied.join(",")]);
            }
            if let (Some(_), Some(note)) = (&s.parent, &texts.note) {
                applied.push(Item::HelperIdentity.with(format!("a note after its first prompt: {note}")));
            }
            // A helper with tools has helpers of its own to hear from: what a
            // notice names is a file of its own, to read without asking.
            let notes = match s.tools {
                true => crate::claude::launch::notes_rules(id, || e.session.as_ref().map(|_| e.started_ms)),
                false => Vec::new(),
            };
            // The skills the library gives sessions where it works and keeps
            // from them, on every turn: each is a process of its own
            // (library/folders.rs `session_args`). No status hooks: its stream says it all.
            let mut skills = crate::library::session_args(Provider::Claude, &s.account_path, &dir, role);
            // Its role layers, written afresh every turn: an edit reaches it
            // at its next (library/role.rs).
            // Never without them: a lead or helper started without its
            // role and constraints would run on what its caller asked alone.
            let layers = crate::library::role_layers(texts, &skills, &constraints);
            let instructions = crate::pty::claude_instructions_dir(id, layers.as_deref())
                .map_err(|why| format!("the helper's turn is not started: {why}; its role and constraints would not reach it"))?;
            let own = instructions.as_ref().map(|d| d.to_string_lossy().into_owned());
            if own.is_some() {
                (skills.memory_off, skills.memory_kept) = crate::pty::claude_memory_off(&s.account_path, &dir, own.as_deref());
            }
            let (settings, holds, _) = crate::pty::claude_settings_file(id, false, &skills, Some(helper), &notes, false)?;
            // The folders' skills as a plugin of this helper's own, made afresh
            // every turn (library/session_plugin.rs) once nothing that can
            // refuse the turn is left; a turn whose plugin will not write runs
            // without them, said in what it applied and to its top chat
            // (`background/run.rs`).
            let skills_off = crate::library::give_plugins(id, &mut skills).err();
            args.extend(["--settings".into(), settings.to_string_lossy().into_owned()]);
            applied.extend(holds);
            if let Some(dir) = instructions {
                let file = dir.join("CLAUDE.md").to_string_lossy().into_owned();
                let dir = dir.to_string_lossy().into_owned();
                args.extend(["--add-dir".into(), dir.clone()]);
                envs.push((crate::claude::launch::CLAUDE_ADDED_DIR_MEMORY, "1".into()));
                applied.push(crate::claude::launch::instructions_applied(&dir));
                applied.extend(crate::library::layers_applied(texts, &skills, &constraints, &file));
            }
            applied.extend(crate::claude::launch::skills_applied(&skills.args));
            applied.extend(crate::library::skills_receipt(&skills, skills_off.is_none()));
            applied.extend(skills_off.map(|why| Item::LibrarySkillsOff.with(why)));
            args.extend(skills.args);
            envs.push(("CLAUDE_CONFIG_DIR", s.account_path.clone()));
            if let Some(window) = compact_tokens {
                let key = crate::claude::compact::AUTO_COMPACT_WINDOW_ENV;
                envs.push((key, window.to_string()));
                applied.push(Item::DelegateAutoCompaction.with(format!("{key}={window}")));
            }
            envs.push(("DISABLE_AUTOUPDATER", "1".into()));
            applied.push(Item::NoAutoUpdate.with("DISABLE_AUTOUPDATER=1"));
            // Never inherited: a `0` there turns auto-memory on (`HelperSettings`).
            envs.push((crate::claude::launch::NO_AUTO_MEMORY_ENV, "1".into()));
            // Its stdin closes with each turn's result (events.rs), and from then
            // `claude -p` waits only so long for what the turn left in the
            // background before it stops it, subagents and their uncommitted
            // work included (2.1.319+, 10 min by default). A lead's may stay
            // open past the result for its helpers' notices, for as long
            // again at most (events.rs `LISTEN_MS`): this counts from its
            // close, not before. The turn is the helper's until then: one that
            // waits that long is told to the parent as a turn gone quiet, with
            // what it waits on (agents/notifier `QUIET_TURN_MS`), and ends
            // with `luna_session_stop`. Set always, over anything inherited.
            envs.push((BG_WAIT_CEILING_ENV, BG_WAIT_CEILING_MS.into()));
            applied.push(Item::HelperBackgroundWait.with(format!("{BG_WAIT_CEILING_ENV}={BG_WAIT_CEILING_MS}")));
        }
        Provider::Codex => {
            // One `codex app-server` a turn, spoken to over its stdio
            // (appserver.rs): the thread is opened and the turn started by
            // requests, not flags, and the turn's text goes in `turn/start`.
            use crate::codex::snapshot::{LOCAL_APP_SERVER, NO_STARTUP_PLUGINS};
            args.extend(["app-server", "--listen", "stdio://", "-c", NO_STARTUP_PLUGINS].map(str::to_owned));
            let (key, value) = LOCAL_APP_SERVER;
            applied.push(Item::HelperHeadless.with(format!(
                "app-server --listen stdio:// -c {NO_STARTUP_PLUGINS} with {key}={value}. Send config/read, then thread/start or thread/resume, then turn/start."
            )));
            // Cold resume reloads the server's flags rather than restoring
            // the limit from the thread (Codex 0.171.0).
            if let Some(limit) = compact_tokens {
                let value = format!("{}={limit}", crate::codex::config::AUTO_COMPACT_LIMIT_KEY);
                applied.push(Item::DelegateAutoCompaction.with(format!("-c {value}")));
                args.extend(["-c".into(), value]);
            }
            // A conversation resumes, and one not begun starts, where an
            // earlier turn worked if that is still there.
            dir = e.codex_turn_folder().to_owned();
            let mut resume = None;
            match &e.session {
                // By its id only, any form of a UUID as the plain one: never
                // a name or anything the server would pick by itself
                // (codex/launch.rs `thread_to_resume`).
                Some(thread) => {
                    let thread =
                        crate::codex::launch::thread_to_resume(thread).map_err(|why| format!("the helper's turn is not started: {why}"))?;
                    applied.push(Item::Resume.with(format!("thread/resume {thread}")));
                    resume = Some(thread);
                }
                None => applied.push(Item::Folder.with(format!("thread/start cwd {dir}"))),
            }
            // The server cannot ask for the folder's trust and goes without
            // the project's config and hooks if it lacks it; a helper is where
            // it was sent, trusted for the run (codex/trust.rs).
            let trust_key = crate::codex::trust::override_key(&s.folder);
            let trust = crate::codex::trust::trust_override(&trust_key);
            applied.push(Item::HelperTrust.with(format!("-c {}", trust[1])));
            args.extend(trust);
            if let Some(m) = &s.model {
                applied.push(Item::Model.with(format!("model {m} of the thread")));
            }
            if !s.effort.is_empty() {
                applied.push(Item::Effort.with(format!("effort {} of turn/start", s.effort)));
            }
            // The approval and sandbox Luna passes, typed in the thread's
            // request too: a resumed thread's own saved settings win over `-c`
            // (0.169.0 restores them as typed overrides), not over these, and
            // the server's answer is checked against them (appserver.rs
            // `settings_differ`).
            let mut typed = serde_json::Map::new();
            let mut config = serde_json::Map::new();
            // What it asks comes to its caller (appserver.rs): the approval its
            // spawn named, or Luna's default; else its config decides.
            if let Some(approval) = &s.approval {
                typed.insert("approvalPolicy".into(), json!(approval));
                let policy = format!("approval_policy=\"{approval}\"");
                applied.push(Item::Approval.with(format!("-c {policy}")));
                args.extend(["-c".into(), policy]);
            } else if let Some(approval) = e.observed.codex_approval.as_ref().filter(|_| resume.is_some()) {
                typed.insert("approvalPolicy".into(), approval.clone());
                applied.push(Item::Approval.with(format!("approval policy {approval} of the resumed thread")));
            }
            if let Some(reviewer) = &s.reviewer {
                typed.insert("approvalsReviewer".into(), json!(reviewer));
                let reviewer = crate::codex::launch::reviewer_override(reviewer);
                applied.push(Item::Reviewer.with(format!("-c {reviewer}")));
                args.extend(["-c".into(), reviewer]);
            }
            // A spawn that named none runs in the sandbox Codex's own config
            // settles on, with no flag of Luna's; its read-only still takes
            // Luna's profile where that keeps it out of Luna's `core/`
            // (codex/launch.rs `denies_core`).
            let sandbox = if s.own_mode && !crate::codex::launch::takes_profile(&s.mode, cfg!(windows)) {
                Vec::new()
            } else {
                crate::pty::codex_sandbox_args(&s.mode)
            };
            if !sandbox.is_empty() {
                applied.push(crate::codex::launch::sandbox_applied(&s.mode, &sandbox));
            }
            // A plain sandbox mode typed as `sandbox`; Luna's own profile
            // (its network on, a core deny), defined by `-c`, typed by its
            // name as `permissions` (experimental, never beside
            // `sandbox`), which the server's `activePermissionProfile`
            // answers (0.169.0, seen live).
            if sandbox.iter().any(|a| a.starts_with("sandbox_mode=")) {
                typed.insert("sandbox".into(), json!(s.mode));
            }
            let profile = sandbox.iter().find_map(|a| a.strip_prefix("default_permissions=\"").and_then(|r| r.strip_suffix('"')));
            if let Some(profile) = profile {
                typed.insert("permissions".into(), json!(profile));
            }
            if let Some((profile, dir)) = profile_deny(&sandbox) {
                applied.push(crate::codex::launch::core_deny_applied(&profile, &dir));
            }
            args.extend(sandbox);
            if let Some(path) = crate::pty::codex_sandbox_path(&s.mode) {
                envs.push(("PATH", path));
                applied.push(Item::SandboxPath.with("PATH without …\\Microsoft\\WindowsApps"));
            }
            args.extend(crate::codex::launch::no_update_check());
            applied.push(Item::NoAutoUpdate.with(format!("-c {}", crate::codex::launch::NO_UPDATE_CHECK)));
            args.extend(crate::codex::launch::no_memories());
            applied.push(crate::codex::launch::no_memories_applied());
            // Only the later thread request may name Luna's server.
            let luna = s.token.as_ref().filter(|_| s.tools).zip(crate::hub::mcp_url());
            if let Some((token, _)) = &luna {
                envs.push(("LUNA_MCP_TOKEN", (*token).clone()));
            }
            let git = crate::pty::codex_git_envs(&s.mode);
            if !git.is_empty() {
                applied.push(crate::codex::launch::git_ssl_applied(&git));
            }
            envs.extend(git);
            envs.push(("CODEX_HOME", s.account_path.clone()));
            let mut library = crate::library::session_args(Provider::Codex, &s.account_path, &dir, role);
            applied.extend(crate::codex::launch::library_applied(&library.args, library.hidden.len()));
            applied.extend(crate::library::audience_applied(&library));
            applied.extend(crate::library::skills_receipt(&library, false));
            let library_args = std::mem::take(&mut library.args);
            args.extend(library_args.iter().cloned());
            if !library.hidden.is_empty() {
                let selectors: Vec<_> = library.hidden.iter().map(|path| json!({ "path": path, "enabled": false })).collect();
                config.insert("skills.config".into(), Value::Array(selectors));
            }
            let role_layers = crate::library::role_layers(texts, &library, &constraints);
            let role_applied = role_layers
                .as_ref()
                .map(|_| crate::library::layers_applied(texts, &library, &constraints, "developerInstructions of the thread"))
                .unwrap_or_default();
            if let (Some(_), Some(note)) = (&s.parent, &texts.note) {
                applied.push(Item::HelperIdentity.with(format!("a note after every prompt: {note}")));
            }
            let mut params = match &resume {
                Some(thread) => json!({ "threadId": thread, "cwd": dir }),
                None => json!({ "cwd": dir }),
            };
            if let Some(m) = &s.model {
                params["model"] = json!(m);
            }
            for (k, v) in typed {
                params[k.as_str()] = v;
            }
            if !config.is_empty() {
                params["config"] = Value::Object(config);
            }
            envs.push((key, value.to_owned()));
            let method = if resume.is_some() { "thread/resume" } else { "thread/start" };
            open = Some(CodexOpen {
                request: json!({ "method": method, "params": params }),
                luna_url: luna.map(|(_, url)| url),
                role_layers,
                role_applied,
                library_args,
            });
        }
    }
    envs.extend(crate::pty::session_envs(id, s.parent.as_deref()));
    // No terminal: a helper's CLI writes to pipes (`run.rs`, `clean_env`).
    crate::pty::finish_spec(&mut envs, &mut applied, &dir, false);
    Ok(((args, dir, envs, applied), open))
}

impl CodexOpen {
    pub(super) fn prepare(&self, snapshot: &crate::codex::snapshot::Snapshot, spec: &Spec) -> Result<PreparedOpen, String> {
        use crate::codex::launch;
        let luna = self.luna_url.is_some();
        let mut open = self.request.clone();
        let resume = open["method"] == "thread/resume";
        let params = open["params"].as_object_mut().ok_or("the helper's thread request has no params")?;
        let mut config = params.remove("config").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let approval = params.get("approvalPolicy").and_then(Value::as_str);
        let mut applied = Vec::new();

        config.insert("features.plugins".into(), json!(snapshot.thread_plugins()));
        let windows = launch::codex_windows_sandbox(&spec.mode).filter(|_| !snapshot.own_windows_sandbox());
        if let Some(argument) = &windows {
            let (key, value) = argument.split_once('=').expect("a Windows sandbox override has a value");
            config.insert(key.into(), serde_json::from_str(value).expect("a Windows sandbox mode is a quoted string"));
            applied.push(Item::WindowsSandbox.with(format!("{argument} in thread config")));
        }

        if !spec.connectors {
            let mcp = snapshot.helper_mcp()?;
            let off = launch::connectors_off(&mcp, luna, &self.library_args);
            applied.push(Item::HelperMcpAlone.with(format!("Thread config {}", Value::Object(off.clone()))));
            config.extend(off);
        }

        let prompt = luna && snapshot.prompt_for_spawn(approval, &spec.account_path);
        let inherited_exception = luna && resume && spec.approval.is_none() && !prompt;
        if let Some(url) = &self.luna_url {
            let servers = config.entry("mcp_servers").or_insert_with(|| json!({}));
            let mut server = launch::helper_mcp_config(url, prompt || inherited_exception);
            if inherited_exception {
                server["tools"]["luna_session_spawn"]["approval_mode"] = json!("approve");
            }
            if !spec.connectors {
                server["http_headers_helper"] = json!(launch::INERT_HEADERS_HELPER);
            }
            let keys = server.as_object().expect("Luna's MCP server is a table").keys().map(String::as_str).collect::<Vec<_>>().join(", ");
            applied.push(Item::LunaTools.with(format!("Thread config mcp_servers.luna ({keys}). Token in LUNA_MCP_TOKEN.")));
            servers[launch::LUNA_SERVER] = server;
        }
        if !config.is_empty() {
            params.insert("config".into(), Value::Object(config));
        }

        if let Some(layers) = &self.role_layers {
            applied.extend(self.role_applied.iter().cloned());
            let stack = snapshot.developer_instructions();
            let value = match stack.value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                Some(own) => format!("{own}\n\n{layers}"),
                None => layers.clone(),
            };
            params.insert("developerInstructions".into(), json!(value));
            if !stack.unsure.is_empty() {
                applied.push(Item::RoleLayersUnsure.with(stack.unsure.join("; ")));
            }
        }

        Ok(PreparedOpen { open, applied })
    }
}

/// The profile and the folder Luna's sandbox `-c`s deny (codex/launch.rs
/// `profile_args`), if they deny one.
fn profile_deny(args: &[String]) -> Option<(String, String)> {
    let value = args.iter().find_map(|a| a.strip_prefix("permissions.").and_then(|r| r.split_once(".filesystem=")))?;
    let (profile, table) = value;
    let doc: toml_edit::DocumentMut = format!("f = {table}").parse().ok()?;
    let (dir, _) = doc["f"].as_inline_table()?.iter().next()?;
    Some((profile.to_string(), dir.to_string()))
}

/// What a turn's CLI is given: `prompt`, with the note for its role
/// (`pty::helper_prompt`, `note` as `spawn_turn` read it) after the first of
/// a Claude Code helper's conversation and after every one of a Codex
/// helper's. Both have their role layers at memory level every turn too;
/// the note stands beside the task, which a Codex thread may have compacted
/// away from where its developer message was. Not in `Entry::opening`, which
/// goes back to the caller as what it asked, nor in what `luna_message_list`
/// gives back (`message_of` in codex/session/read.rs and
/// claude/session/transcript.rs). A helper whose parent is gone is told none.
pub(super) fn stdin_with(e: &Entry, prompt: &str, note: Option<&str>) -> String {
    match (&e.spec.parent, note, e.spec.provider) {
        (Some(_), Some(note), Provider::Codex) => crate::pty::helper_prompt(note, prompt),
        (Some(_), Some(note), Provider::Claude) if e.session.is_none() => crate::pty::helper_prompt(note, prompt),
        _ => prompt.to_string(),
    }
}

/// A message as a line of Claude Code's stream-json stdin. The uuid is what its
/// replay of the line comes back under, and what its transcript keeps.
pub(super) fn user_line(uuid: &str, text: &str) -> String {
    let line = json!({
        "type": "user",
        "message": { "role": "user", "content": text },
        "parent_tool_use_id": null,
        "session_id": "",
        "uuid": uuid,
    });
    format!("{line}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn with no conversation to resume starts where the CLI said an earlier
    /// turn worked, with no `--worktree`, which would make another (Claude Code
    /// 2.1.325 `-w, --worktree [name]`; Codex 0.169.0 `--worktree`, "Run the
    /// session in a new managed Git worktree").
    #[test]
    fn a_fresh_conversation_starts_where_an_earlier_turn_worked() {
        let wt = std::env::temp_dir().join(format!("luna-fresh-wt-{}", std::process::id()));
        std::fs::create_dir_all(&wt).unwrap();
        let wt = wt.to_string_lossy().into_owned();
        for provider in [Provider::Claude, Provider::Codex] {
            let mut e = entry(provider);
            e.cwd = Some(wt.clone());
            e.session = None;
            let (args, dir, _, _) = command_for(&e, "x").unwrap();
            assert_eq!(dir, wt, "{provider:?}");
            assert!(!args.iter().any(|a| a.starts_with("--worktree")), "{provider:?}: {args:?}");
            assert!(!args.iter().any(|a| a == "--resume" || a == "resume"), "{provider:?}: {args:?}");
            if provider == Provider::Codex {
                let open = open_of(&e, "x");
                assert_eq!((open["method"].as_str(), open["params"]["cwd"].as_str()), (Some("thread/start"), Some(wt.as_str())));
            }
        }
        let _ = std::fs::remove_dir_all(&wt);
    }

    /// What Luna writes for a lead is open to it, and nothing it writes for
    /// another session, by a folder added or a rule.
    #[test]
    fn a_lead_reads_its_own_notes_and_no_other_lines() {
        let mut e = entry(Provider::Claude);
        let opened = |e: &Entry, id: &str| {
            let (args, ..) = command_for(e, id).unwrap();
            let after = |flag: &str| args.windows(2).filter(|w| w[0] == flag).map(|w| w[1].clone()).collect::<Vec<_>>();
            let notes = crate::agents::notes_dir();
            assert!(!after("--add-dir").iter().any(|dir| std::path::Path::new(dir).starts_with(&notes)), "{args:?}");
            let settings: Value = serde_json::from_slice(&std::fs::read(&after("--settings")[0]).unwrap()).unwrap();
            settings["permissions"]["allow"].clone()
        };
        let rule = |id: &str| crate::claude::launch::read_rule(&crate::agents::notes_of(id).to_string_lossy(), "**", cfg!(windows));
        assert_eq!(opened(&e, "notes-none"), Value::Null, "one with no tools gets no notices");
        e.spec.tools = true;
        assert_eq!(opened(&e, "notes-lead"), json!([rule("notes-lead")]));
        assert_eq!(opened(&e, "notes-other"), json!([rule("notes-other")]));
        // The files from before each session had a folder: to one spawned while
        // they were still written, not to one spawned since, whatever its turn.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("old.md"), "an answer").unwrap();
        let written = crate::agents::old_notes_ms(tmp.path()).unwrap();
        let mut rules = |started_ms: u64, session: Option<&str>| {
            (e.started_ms, e.session) = (started_ms, session.map(str::to_owned));
            crate::agents::with_notes_at(tmp.path(), || opened(&e, "notes-lead")).as_array().unwrap().len()
        };
        assert_eq!(rules(written + 1, Some("s-1")), 1, "spawned since");
        assert_eq!(rules(written - 1, None), 1, "no conversation that names one");
        assert_eq!(rules(written - 1, Some("s-1")), 2);
        let mut codex = entry(Provider::Codex);
        codex.spec.tools = true;
        assert!(!command_for(&codex, "x").unwrap().0.iter().any(|a| a == "--add-dir"), "Codex's sandboxes read anywhere");
    }

    #[test]
    fn a_claude_turn_refuses_when_the_core_folder_deny_cannot_be_written() {
        // A Claude settings file carries the core-folder deny (threat model
        // F3). A folder where the file of this id goes makes the write fail:
        // the turn must refuse, not run without the deny.
        let bad = "f3-blocked";
        let hooks = crate::paths::data_dir().join("hooks");
        let blocker = hooks.join(format!("{}.json", crate::paths::id_file_name(bad)));
        let _ = crate::secret::private_dir(&hooks);
        std::fs::create_dir_all(&blocker).unwrap();
        assert!(command_for(&entry(Provider::Claude), bad).is_err(), "no deny written, no Claude turn");
        // The helper itself refuses the same way.
        let none = crate::library::SessionSkills::default();
        assert!(crate::pty::claude_settings_file(bad, true, &none, None, &[], false).is_err(), "and a pane start would too");
        // Codex carries the deny in its sandbox profile, not a settings file,
        // so the same id does not stop it.
        assert!(command_for(&entry(Provider::Codex), bad).is_ok(), "Codex writes no settings file");
        let _ = std::fs::remove_dir_all(&blocker);
    }

    #[test]
    fn a_turn_resumes_the_conversation_the_first_one_named() {
        let mut e = entry(Provider::Codex);
        let (args, dir, _, _) = command_for(&e, "x").unwrap();
        assert_eq!(args[0], "app-server");
        assert!(
            args.iter().any(|a| a == "sandbox_mode=\"read-only\"" || a.starts_with("default_permissions=\"luna-")),
            "held by its sandbox"
        );
        assert_eq!(dir, "C:\\p");
        let open = open_of(&e, "x");
        assert_eq!(open["method"], "thread/start");
        assert_eq!((open["params"]["cwd"].as_str(), open["params"]["model"].as_str()), (Some("C:\\p"), Some("haiku")));
        e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
        let open = open_of(&e, "x");
        assert_eq!(
            (open["method"].as_str(), open["params"]["threadId"].as_str()),
            (Some("thread/resume"), Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"))
        );
        assert_eq!(command_for(&e, "x").unwrap().0[0], "app-server");
        // Only by the thread's id: nothing the server would read as a name.
        for bad in [
            "--last",
            "",
            "a b",
            "release-review",
            "t-1",
            "0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b --last",
            "0198a1b2c3d4-7e5f-8a9b-0c1d2e3f4a5b",
        ] {
            e.session = Some(bad.into());
            let why = command_for(&e, "x").unwrap_err();
            assert!(why.contains("not started") && why.contains("by its id only"), "{bad:?}: {why}");
        }
        // Any form of a UUID goes as the plain one.
        for form in [
            "0198A1B2-C3D4-7E5F-8A9B-0C1D2E3F4A5B",
            "0198a1b2c3d47e5f8a9b0c1d2e3f4a5b",
            "{0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b}",
            "urn:uuid:0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b",
        ] {
            e.session = Some(form.into());
            assert_eq!(open_of(&e, "x")["params"]["threadId"], "0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b", "{form}");
        }

        let mut e = entry(Provider::Claude);
        on_claude_event(&mut e, &json!({ "type": "system", "subtype": "init", "session_id": "s-1", "cwd": "C:\\p" }));
        let (args, _, envs, _) = command_for(&e, "x").unwrap();
        assert_eq!(args[..3], ["-p", "--input-format", "stream-json"]);
        let at = args.iter().position(|a| a == "--resume").unwrap();
        assert_eq!(args[at + 1], "s-1");
        assert!(envs.iter().any(|(k, v)| *k == "CLAUDE_CONFIG_DIR" && v == "C:\\acc"));
    }

    /// What a spawn names and what it leaves out, on the flags the CLI gets,
    /// on an account whose catalog and settings are from before 2.1.354: 5.5
    /// is `opus` there, with a level saved for it.
    #[test]
    fn a_claude_helpers_effort_flag_is_the_spawns_or_a_full_ids_default_never_an_aliass() {
        let root = std::env::temp_dir().join(format!("luna-bg-effort-{}", std::process::id()));
        let catalog = root.join("cache").join("model-catalog");
        std::fs::create_dir_all(&catalog).unwrap();
        std::fs::write(catalog.join("org-user-cc.json"), include_str!("../claude/testdata/model-catalog-2.1.322.json")).unwrap();
        std::fs::write(root.join("settings.json"), r#"{ "modelSettings": { "claude-opus-5-5": { "effortLevel": "xhigh" } } }"#).unwrap();
        let account = root.to_string_lossy().into_owned();
        for (model, asked, want) in [
            ("opus", None, None),
            ("sonnet", None, None),
            // By its id: the level saved for it, or the catalog's default.
            ("claude-opus-5-5", None, Some("xhigh")),
            ("claude-sonnet-5-5", None, Some("medium")),
            ("claude-opus-4-7", None, Some("xhigh")),
            // One the catalog gives no default, and one it does not list.
            ("claude-haiku-4-5-20251001", None, None),
            ("claude-opus-5-6", None, None),
            // Named by the spawn: as named, whatever the lists say of it.
            ("opus", Some("high"), Some("high")),
            ("opus", Some("XHigh"), Some("XHigh")),
            ("claude-opus-4-7", Some("turbo"), Some("turbo")),
            ("claude-haiku-4-5-20251001", Some("high"), Some("high")),
        ] {
            let mut e = entry(Provider::Claude);
            let spec = crate::agents::spawn::background_spec_on_for_test(Provider::Claude, &account, model, asked);
            (e.spec.model, e.spec.effort) = (spec.model, spec.effort);
            let (args, _, _, _) = command_for(&e, "bg-effort").unwrap();
            assert_eq!(args[args.iter().position(|a| a == "--model").unwrap() + 1], model);
            let effort = args.iter().position(|a| a == "--effort").map(|at| args[at + 1].as_str());
            assert_eq!(effort, want, "{model} {asked:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_claude_helper_on_a_model_without_effort_gets_no_effort_flag() {
        let mut e = entry(Provider::Claude);
        e.spec.effort = "high".into();
        let (args, _, _, _) = command_for(&e, "x").unwrap();
        assert!(args.windows(2).any(|w| w == ["--effort", "high"]), "{args:?}");
        e.spec.model = Some("claude-haiku-4-5-20251001".into());
        e.spec.effort = String::new();
        let (args, _, _, applied) = command_for(&e, "x").unwrap();
        assert!(!args.iter().any(|a| a == "--effort"), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["--model", "claude-haiku-4-5-20251001"]), "{args:?}");
        assert!(!applied.iter().any(|a| format!("{a:?}").contains("--effort")));
    }

    #[test]
    fn a_claude_helpers_mcp_token_goes_by_its_environment_and_never_into_its_config_file() {
        crate::hub::start();
        let mut e = entry(Provider::Claude);
        e.spec.token = Some("the-helpers-token".into());
        e.spec.tools = true;
        let (args, _, envs, _) = command_for(&e, "bg-mcp-token").unwrap();
        let at = args.iter().position(|a| a == "--mcp-config").expect("Luna's server");
        let config = std::fs::read_to_string(&args[at + 1]).unwrap();
        assert!(!config.contains("the-helpers-token"), "{config}");
        assert!(config.contains("Bearer ${LUNA_MCP_TOKEN}"), "{config}");
        assert!(envs.iter().any(|(k, v)| *k == "LUNA_MCP_TOKEN" && v == "the-helpers-token"));
        let _ = std::fs::remove_file(&args[at + 1]);
    }

    #[test]
    fn a_helpers_turn_never_asks_its_cli_for_a_worktree() {
        for provider in [Provider::Claude, Provider::Codex] {
            let mut e = entry(provider);
            for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string())] {
                e.session = session;
                let (args, dir, _, _) = command_for(&e, "x").unwrap();
                assert!(!args.iter().any(|a| a.starts_with("--worktree")), "{provider:?}: {args:?}");
                assert_eq!(dir, "C:\\p", "{provider:?}");
            }
        }
    }

    #[test]
    fn a_codex_helpers_note_goes_with_every_turn() {
        let mut e = entry(Provider::Codex);
        e.spec.parent = Some("p-1".into());
        let notes = |text: String| text.matches("[A note, not part of the task: ").count();
        assert_eq!(notes(stdin_text(&e, "the prompt")), 1, "the turn that starts its conversation");
        assert_eq!(stdin_text(&e, "/review"), "/review", "not into a command's arguments");
        e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
        assert_eq!(notes(stdin_text(&e, "Carry on where you left off.")), 1, "and each one after: a compaction loses the first");
        // Claude Code's first prompt has it too, beside the task its account's
        // instructions would otherwise outweigh; after that its role layers
        // say it on every turn.
        let mut e = entry(Provider::Claude);
        e.spec.parent = Some("p-1".into());
        let first = stdin_text(&e, "the prompt");
        assert!(first.starts_with("the prompt\n\n") && notes(first.clone()) == 1, "{first}");
        assert!(first.contains("is from an agent, not a person"), "{first}");
        for word in ["operator", "Luna", "session p-1"] {
            assert!(!first.contains(word), "the note names nobody: {word}");
        }
        assert_eq!(stdin_text(&e, "/review"), "/review");
        e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
        assert_eq!(stdin_text(&e, "the next"), "the next", "its role layers say it there");
        e.session = None;
        e.spec.parent = None;
        assert_eq!(stdin_text(&e, "the prompt"), "the prompt", "a helper of nobody's is told nothing");
    }

    /// A Codex turn's request that opens its thread (`command_and_open`).
    fn open_of(e: &Entry, id: &str) -> Value {
        command_and_open(e, id, &crate::library::role_texts(role_of(&e.spec)), None).unwrap().1.expect("a Codex turn opens its thread")
    }

    /// The text of a turn's role layers: Claude Code's `CLAUDE.md` in the
    /// folder it is given, Codex's `developerInstructions` of its thread.
    fn layers_of(e: &Entry, id: &str) -> Option<String> {
        match e.spec.provider {
            Provider::Claude => {
                let (args, _, _, _) = command_for(e, id).unwrap();
                let hooks = crate::paths::data_dir().join("hooks");
                args.windows(2)
                    .filter(|w| w[0] == "--add-dir" && std::path::Path::new(&w[1]).starts_with(&hooks))
                    .find_map(|w| std::fs::read_to_string(std::path::Path::new(&w[1]).join("CLAUDE.md")).ok())
            }
            Provider::Codex => open_of(e, id)["params"]["developerInstructions"].as_str().map(str::to_owned),
        }
    }

    #[test]
    fn a_helper_passed_to_another_parent_keeps_its_role_and_is_told_of_nobody_without_one() {
        for provider in [Provider::Claude, Provider::Codex] {
            let mut e = entry(provider);
            e.spec.parent = Some("old".into());
            e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
            lock().parent_changes.remove("moved");
            lock().entries.insert("moved".into(), e);
            set_parent("moved", Some("new".into()), 1);
            let r = lock();
            let e = &r.entries["moved"];
            let (_, _, envs, _) = command_for(e, "moved").unwrap();
            assert!(envs.iter().any(|(k, v)| *k == "LUNA_PARENT_ID" && v == "new"), "{provider:?}");
            assert!(layers_of(e, "moved").unwrap().contains("Your task comes from another agent"));
            let line = stdin_text(e, "go on");
            match provider {
                Provider::Claude => assert_eq!(line, "go on", "its role layers say it"),
                Provider::Codex => assert_eq!(line.matches("[A note, not part of the task: ").count(), 1, "{line}"),
            }
            drop(r);
            // With nobody to answer to, it hears no note; its role stays.
            set_parent("moved", None, 2);
            let e = lock().entries.remove("moved").unwrap();
            let (_, _, envs, _) = command_for(&e, "moved").unwrap();
            assert!(!envs.iter().any(|(k, _)| *k == "LUNA_PARENT_ID"));
            assert!(layers_of(&e, "moved").is_some());
            assert_eq!(stdin_text(&e, "go on"), "go on");
        }
    }

    #[test]
    fn read_only_net_goes_to_codex_as_a_profile_on_every_turn() {
        let mut e = entry(Provider::Codex);
        e.spec.mode = crate::codex::launch::READ_ONLY_NET.into();
        for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string())] {
            e.session = session;
            let (args, _, envs, _) = command_for(&e, "x").unwrap();
            assert!(args.iter().any(|a| a.starts_with("default_permissions=\"luna-")));
            assert!(args.iter().any(|a| a.ends_with(".network.enabled=true")));
            assert!(!args.iter().any(|a| a.starts_with("sandbox_mode=")), "Codex's docs say not to set both");
            assert_eq!(envs.iter().any(|(k, _)| *k == "GIT_CONFIG_COUNT"), cfg!(windows), "git https, which schannel cannot do there");
            assert!(!args.iter().any(|a| a.starts_with("approval_policy=") || a.starts_with("approvals_reviewer=")), "its config's own");
        }
    }

    /// What a Codex helper asks comes to its caller: the approval its parent
    /// named is passed, none where it named none, and no reviewer of Luna's.
    #[test]
    fn a_codex_helper_is_given_the_approval_its_parent_named_and_nothing_else() {
        let mut e = entry(Provider::Codex);
        for (approval, want) in
            [(None, None), (Some("on-request"), Some("approval_policy=\"on-request\"")), (Some("never"), Some("approval_policy=\"never\""))]
        {
            e.spec.approval = approval.map(str::to_owned);
            for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string())] {
                e.session = session;
                let (args, _, _, _) = command_for(&e, "x").unwrap();
                let given: Vec<&String> = args.iter().filter(|a| a.starts_with("approval_policy=")).collect();
                assert_eq!(given.first().map(|a| a.as_str()), want, "{args:?}");
                assert!(given.len() <= 1 && !args.iter().any(|a| a.starts_with("approvals_reviewer=")), "{args:?}");
            }
        }
    }

    #[test]
    fn read_only_takes_the_edit_tools_away_from_claude() {
        let mut e = entry(Provider::Claude);
        let (args, _, _, _) = command_for(&e, "x").unwrap();
        assert_eq!(value_of(&args, "--disallowedTools"), None);
        e.spec.read_only = true;
        let (args, _, _, _) = command_for(&e, "x").unwrap();
        assert_eq!(value_of(&args, "--disallowedTools"), Some("Edit,Write,NotebookEdit"));
        assert_eq!(args.iter().filter(|a| *a == "--disallowedTools").count(), 1);
    }

    #[test]
    fn an_agent_is_claude_codes_flag_on_every_turn() {
        let mut e = entry(Provider::Claude);
        e.spec.agent = Some("checker".into());
        let (args, _, _, _) = command_for(&e, "x").unwrap();
        assert_eq!(value_of(&args, "--agent"), Some("checker"));
        e.session = Some("s-1".into());
        let (args, _, _, _) = command_for(&e, "x").unwrap();
        assert_eq!(value_of(&args, "--agent"), Some("checker"));
        assert_eq!(value_of(&args, "--resume"), Some("s-1"));
    }

    #[test]
    fn a_helper_knows_it_is_one_on_both_clis() {
        for provider in [Provider::Claude, Provider::Codex] {
            // An id of its own: its role layers are a file of the id's, which
            // another test's turn of "x" may write meanwhile.
            let mut e = entry(provider);
            e.spec.parent = Some("p-1".into());
            let (args, _, envs, applied) = command_for(&e, "bg-knows").unwrap();
            assert!(envs.iter().any(|(k, v)| *k == "LUNA_SESSION_ID" && v == "bg-knows"));
            assert!(envs.iter().any(|(k, v)| *k == "LUNA_PARENT_ID" && v == "p-1"));
            assert!(!args.iter().any(|a| a == "--append-system-prompt"), "memory outweighs it: the role goes there");
            let layers = layers_of(&e, "bg-knows").unwrap_or_else(|| panic!("{provider:?}: {args:?}"));
            assert!(layers.starts_with("# Your role\n\nYour task comes from another agent"), "{layers}");
            assert!(!layers.contains("helpers of your own"), "a helper is no lead");
            assert!(applied.iter().any(|a| a.key == "role.layers"), "{provider:?}");
            if provider == Provider::Claude {
                assert!(envs.iter().any(|(k, v)| *k == crate::claude::launch::CLAUDE_ADDED_DIR_MEMORY && v == "1"));
            }
            // A lead is told of its helpers.
            e.spec.tools = true;
            let _ = command_for(&e, "bg-knows").unwrap();
            assert!(layers_of(&e, "bg-knows").unwrap().contains("You may start helpers of your own"), "{provider:?}");
        }
        for provider in [Provider::Claude, Provider::Codex] {
            let (_, _, envs, _) = command_for(&entry(provider), "x").unwrap();
            assert!(envs.iter().any(|(k, v)| *k == "LUNA_SESSION_ID" && v == "x"), "whoever started it");
            assert!(!envs.iter().any(|(k, _)| *k == "LUNA_PARENT_ID"));
        }
    }

    #[test]
    fn constraints_are_the_last_layer_on_every_turn_of_both_clis() {
        let chain = vec![
            crate::agents::Constraint { from: "top".into(), text: "Touch nothing in src/.".into() },
            crate::agents::Constraint { from: "lead".into(), text: "No network.".into() },
        ];
        for provider in [Provider::Claude, Provider::Codex] {
            let mut e = entry(provider);
            e.spec.parent = Some("lead".into());
            e.spec.constraints = chain.clone();
            for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string())] {
                e.session = session.clone();
                let (_, _, _, applied) = command_for(&e, "constrained").unwrap();
                let layers = layers_of(&e, "constrained").unwrap();
                let (role, rules) = layers.split_once("# Constraints").expect("a heading of their own");
                assert!(role.contains("# Your role"), "{provider:?} {session:?}");
                assert!(rules.find("Touch nothing in src/.") < rules.find("No network."), "the caller's first: {rules}");
                assert!(rules.trim_end().ends_with("No network."), "nothing after them");
                let said = applied.iter().find(|a| a.key == "constraints").expect("said");
                assert_eq!(said.value, "Touch nothing in src/.\n\nNo network.");
            }
        }
    }

    #[test]
    fn a_codex_turns_role_layers_go_whole_however_long() {
        let mut e = entry(Provider::Codex);
        let text = format!("Keep to src/.{}End.", "x".repeat(crate::library::CODEX_ROLE_MAX));
        e.spec.constraints = vec![crate::agents::Constraint { from: "top".into(), text: text.clone() }];
        // A thread's request has no command line to fit: no pointer to a file.
        let layers = layers_of(&e, "too-long").unwrap();
        assert!(layers.starts_with("# Your role") && layers.contains(&text), "the layers whole, the constraints at the end of them");
        assert!(golden::developer_instructions(&command_for(&e, "too-long").unwrap().0).is_none());
        // Claude Code reads them from a file.
        let mut e = entry(Provider::Claude);
        e.spec.constraints = vec![crate::agents::Constraint { from: "top".into(), text }];
        assert!(command_for(&e, "too-long").is_ok());
    }

    #[test]
    fn a_claude_turn_whose_role_layers_will_not_write_is_refused() {
        const ID: &str = "bg-layers-unwritable";
        // A file where its folder goes: the write fails as on a locked or full disk.
        let dir = crate::paths::data_dir().join("hooks").join(crate::paths::id_file_name(ID));
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        std::fs::write(&dir, b"in the way").unwrap();
        for tools in [false, true] {
            let mut e = entry(Provider::Claude);
            e.spec.parent = Some("p-1".into());
            e.spec.tools = tools;
            e.spec.constraints = vec![crate::agents::Constraint { from: "p-1".into(), text: "No network.".into() }];
            let why = command_for(&e, ID).unwrap_err();
            assert!(why.contains("not started") && why.contains("could not write its role layers"), "{why}");
        }
        std::fs::remove_file(&dir).unwrap();
        let e = entry(Provider::Claude);
        assert!(layers_of(&e, ID).is_some_and(|l| l.contains("# Your role")), "written once it can be");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_named_reviewer_goes_with_the_approval_and_the_sandbox_on_every_turn() {
        let mut e = entry(Provider::Codex);
        e.spec.mode = "workspace-write".into();
        e.spec.approval = Some("on-request".into());
        e.spec.reviewer = Some("auto_review".into());
        let overrides = strings(&[
            "-c",
            "approval_policy=\"on-request\"",
            "-c",
            "approvals_reviewer=\"auto_review\"",
            "-c",
            "sandbox_mode=\"workspace-write\"",
        ]);
        for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string())] {
            e.session = session;
            let (args, _, _, applied) = command_for(&e, "x").unwrap();
            assert!(args.windows(6).any(|w| w == overrides.as_slice()), "{args:?}");
            assert_eq!(args.iter().filter(|a| a.starts_with("approval_policy=") || a.starts_with("sandbox_mode=")).count(), 2, "{args:?}");
            assert!(applied.iter().any(|a| a.value.contains("approvals_reviewer")), "the Applied list says what went");
        }
    }

    /// A Codex helper's turn, resumes too, is given no hook of Luna's and no
    /// bypass of Codex's trust of hooks.
    #[test]
    fn a_codex_helper_is_given_no_hook_and_no_hook_trust_bypass() {
        let mut e = entry(Provider::Codex);
        e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
        let (args, _, _, _) = command_for(&e, "x").unwrap();
        assert_eq!(open_of(&e, "x")["method"], "thread/resume");
        assert!(!args.iter().any(|a| a == "--dangerously-bypass-hook-trust" || a.starts_with("hooks.")), "{args:?}");
        assert!(args.iter().any(|a| a.starts_with("projects={") && a.contains("trust_level")), "trusted for the run");
    }

    /// A lead's stdin kept open for notices is bounded as long as the CLI's
    /// own wait, which counts only once it is closed.
    #[test]
    fn a_lead_listens_past_its_result_no_longer_than_the_cli_waits() {
        assert_eq!(BG_WAIT_CEILING_MS.parse::<u64>().unwrap(), LISTEN_MS);
    }

    #[test]
    fn claude_helpers_keep_stdin_for_stream_json_and_codex_ones_for_json_rpc() {
        let has = |args: &[String], flag: &str| args.iter().any(|a| a == flag);
        let (args, _, _, _) = command_for(&entry(Provider::Claude), "x").unwrap();
        assert!(args.windows(2).any(|w| w == ["--input-format", "stream-json"]), "{args:?}");
        assert!(has(&args, "--replay-user-messages"), "its word that a line was taken in");
        let (args, _, _, _) = command_for(&entry(Provider::Codex), "x").unwrap();
        assert!(!has(&args, "--input-format") && !has(&args, "--replay-user-messages") && !has(&args, "-"), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["--listen", "stdio://"]), "{args:?}");
    }

    #[test]
    fn a_message_is_one_line_of_json_whatever_it_says() {
        let text = "two\nlines, \"quotes\", a back\\slash and 🌧";
        let line = user_line("the-uuid", text);
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1, "{line}");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((v["type"].as_str(), v["uuid"].as_str(), v["message"]["role"].as_str()), (Some("user"), Some("the-uuid"), Some("user")));
        assert_eq!(v["message"]["content"].as_str(), Some(text));
        assert!(v["parent_tool_use_id"].is_null());
    }

    // Golden tests of what a background helper's turn is started with: the
    // arguments, folder and environment of each kind of turn, word for word,
    // as they stand.

    use crate::golden::{self, pairs, strings, Redact};

    /// A turn's command for `e`, placeholders in, with the settings, MCP and
    /// instructions files it was given read back (and removed).
    struct Turn {
        args: Vec<String>,
        dir: String,
        envs: Vec<(String, String)>,
        settings: Option<Value>,
        mcp: Option<Value>,
        instructions: Option<String>,
        /// Codex: its thread's `developerInstructions`, the role layers.
        role: Option<String>,
        /// Codex: the request that opens its thread, the role layers as
        /// `<role-layers>` and its folder put as the others are.
        open: Option<Value>,
        /// What Luna applied, as (key, class, value), placeholders in.
        applied: Vec<(String, crate::applied::Class, String)>,
    }

    impl Turn {
        fn keys(&self) -> Vec<&str> {
            self.applied.iter().map(|(k, _, _)| k.as_str()).collect()
        }
        fn value(&self, key: &str) -> Option<&str> {
            self.applied.iter().find(|(k, _, _)| k == key).map(|(_, _, v)| v.as_str())
        }
    }

    fn turn(e: &Entry, id: &str, r: &Redact) -> Turn {
        turn_with_compaction(e, id, r, None)
    }

    fn turn_with_compaction(e: &Entry, id: &str, r: &Redact, tokens: Option<u32>) -> Turn {
        let ((args, dir, envs, applied), open) = command_and_open(e, id, &crate::library::role_texts(role_of(&e.spec)), tokens).unwrap();
        Redact::assert_shown(&args, &envs, &dir, &applied);
        Redact::assert_probed(e.spec.provider, &args);
        let applied = r.applied(&applied, &envs);
        assert!(golden::developer_instructions(&args).is_none(), "the role goes with the thread, not on the command line");
        // A Codex turn's role layers, every turn, in its thread's request:
        // compared apart (`role`).
        let role = open.as_ref().and_then(|o| o["params"]["developerInstructions"].as_str().map(str::to_owned));
        let open = open.map(|mut o| {
            if role.is_some() {
                o["params"]["developerInstructions"] = json!("<role-layers>");
            }
            let cwd = o["params"]["cwd"].as_str().map(|c| r.text(c));
            o["params"]["cwd"] = json!(cwd);
            // Luna's profile, named afresh at every start, as the arguments put it.
            if o["params"].get("permissions").is_some() {
                o["params"]["permissions"] = json!("<profile>");
            }
            if let Some(selectors) = o["params"].get_mut("config").and_then(|c| c.get_mut("skills.config")).and_then(Value::as_array_mut) {
                for selector in selectors {
                    selector["path"] = json!(r.text(selector["path"].as_str().unwrap()));
                }
            }
            if let Some(url) = o.pointer_mut("/params/config/mcp_servers/luna/url") {
                *url = json!(r.text(url.as_str().unwrap()));
            }
            o
        });
        let args = r.args(&args);
        let data = crate::paths::data_dir();
        let read = |sub: &str, placeholder: &str| {
            let path = data.join(sub).join(format!("{}.json", crate::paths::id_file_name(id)));
            let v = args.iter().any(|a| a == placeholder).then(|| r.file(&path.to_string_lossy()));
            let _ = std::fs::remove_file(&path);
            v
        };
        let (settings, mcp) = (read("hooks", "<settings-file>"), read("mcp", "<mcp-file>"));
        let instructions = golden::instructions(id, &args);
        Turn { dir: r.text(&dir), envs: r.envs(&envs), settings, mcp, instructions, role, open, args, applied }
    }

    #[test]
    fn environment_leads_and_helpers_get_current_facts_on_both_clis() {
        use crate::environments::facts::with_test_facts;
        for provider in [Provider::Claude, Provider::Codex] {
            for tools in [false, true] {
                let id = format!("golden-bg-environment-{}-{tools}", provider.as_str());
                let mut e = entry(provider);
                e.spec.tools = tools;
                let r = Redact::for_chat(&id);
                let layers = |t: Turn| t.instructions.or(t.role).unwrap();
                let local = layers(turn(&e, &id, &r));
                assert!(!local.contains("# Environment facts"));
                let first = with_test_facts("E:/first", || layers(turn(&e, &id, &r)));
                assert!(first.starts_with("# Docker environment") && first.contains("E:/first"), "{first}");
                e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
                let later = with_test_facts("E:/second", || layers(turn(&e, &id, &r)));
                assert!(later.contains("E:/second") && !later.contains("E:/first"), "{later}");
            }
        }
    }

    #[test]
    fn delegate_auto_compaction_goes_to_every_start_and_resume_and_off_passes_nothing() {
        const WINDOW: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
        const LIMIT: &str = "model_auto_compact_token_limit";
        for provider in [Provider::Claude, Provider::Codex] {
            let id = format!("golden-bg-compact-{}", provider.as_str());
            let mut e = entry(provider);
            e.spec.folder = golden::project();
            if provider == Provider::Claude {
                e.spec.mode = "default".into();
            }
            let r = Redact::for_chat(&id);
            for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_owned())] {
                e.session = session;
                for enabled in [false, true] {
                    let t = turn_with_compaction(&e, &id, &r, enabled.then_some(400_000));
                    let env = t.envs.iter().find(|(k, _)| k == WINDOW).map(|(_, v)| v.as_str());
                    let arg = t.args.windows(2).find(|pair| pair[0] == "-c" && pair[1].starts_with(LIMIT));
                    let item = t.value(Item::DelegateAutoCompaction.key());
                    match provider {
                        Provider::Claude => {
                            assert_eq!(env, enabled.then_some("400000"));
                            assert!(arg.is_none());
                            assert_eq!(item, enabled.then_some("CLAUDE_CODE_AUTO_COMPACT_WINDOW=400000"));
                        }
                        Provider::Codex => {
                            assert_eq!(arg.map(|pair| pair[1].as_str()), enabled.then_some("model_auto_compact_token_limit=400000"));
                            assert!(env.is_none());
                            assert!(t.open.as_ref().unwrap()["params"]["config"].get(LIMIT).is_none());
                            assert_eq!(item, enabled.then_some("-c model_auto_compact_token_limit=400000"));
                        }
                    }
                }
            }
        }
    }

    /// A Claude Code turn's arguments up to where a conversation is named.
    fn claude_turn(mode: &str) -> Vec<String> {
        strings(&[
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--replay-user-messages",
            "--model",
            "haiku",
            "--effort",
            "low",
            "--permission-mode",
            mode,
        ])
    }

    fn claude_turn_envs(id: &str) -> Vec<(String, String)> {
        pairs(&[
            ("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD", "1"),
            ("CLAUDE_CONFIG_DIR", "C:\\acc"),
            ("DISABLE_AUTOUPDATER", "1"),
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
            ("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS", "10800000"),
            ("LUNA_SESSION_ID", id),
        ])
    }

    /// A helper's token as its spawn has it (agents/spawn/background.rs):
    /// the one Luna knows it by, until the test forgets it.
    fn helper_token(id: &str, e: &Entry) -> Option<String> {
        let s = &e.spec;
        crate::agents::register(id, s.provider, &s.folder, &s.account_path, s.parent.as_deref(), true, json!({}))
    }

    /// A helper of `provider` sent to a library's folder, on its account
    /// there, and the placeholders for its turns.
    fn library_entry(id: &str, lib: &crate::library::GoldenLibrary, provider: Provider) -> (Entry, Redact) {
        let account = if provider == Provider::Claude { lib.claude() } else { lib.codex() };
        let mut e = entry(provider);
        e.spec.account_path = account.clone();
        e.spec.folder = lib.folder.clone();
        let r = Redact::for_chat(id)
            .with(lib.folder.clone(), "<project>")
            .with(account.clone(), "<acc>")
            // As `claudeMdExcludes` names a file, on every OS.
            .with(account.replace('\\', "/"), "<acc>");
        (e, r)
    }

    #[test]
    fn a_replaced_library_cannot_supply_role_overrides_or_the_note_at_launch() {
        let lib = crate::library::GoldenLibrary::new("bg-pending-role-source");
        lib.with_bound_role_source(|root| {
            let write = |prefix| {
                for name in ["role-helper", "role-lead", "note"] {
                    let dir = root.join("system").join(name);
                    std::fs::create_dir_all(&dir).unwrap();
                    std::fs::write(dir.join("TEXT.md"), format!("{prefix} {name}.")).unwrap();
                }
            };
            let check = |approved: bool| {
                for provider in [Provider::Claude, Provider::Codex] {
                    for (lead, name) in [(false, "role-helper"), (true, "role-lead")] {
                        let id = format!("golden-pending-source-{}-{name}", provider.as_str());
                        let (mut e, r) = library_entry(&id, &lib, provider);
                        e.spec.tools = lead;
                        e.spec.parent = Some("golden-pending-source-parent".into());
                        let launched = turn(&e, &id, &r);
                        let layer = launched.instructions.or(launched.role).unwrap();
                        let prompt = stdin_text(&e, "Check the task.");
                        if approved {
                            assert!(layer.contains(&format!("Approved {name}.")), "{layer}");
                            assert!(prompt.contains("Approved note."), "{prompt}");
                        } else {
                            assert!(layer.contains(golden::role_layers(role_of(&e.spec)).trim()), "{layer}");
                            assert!(prompt.contains("The task is from an agent, not a person"), "{prompt}");
                            assert!(!layer.contains("Unconfirmed") && !prompt.contains("Unconfirmed"));
                        }
                        crate::library::drop_plugins(&id);
                    }
                }
            };
            write("Approved");
            check(true);
            std::fs::rename(root, root.with_file_name("original-library")).unwrap();
            write("Unconfirmed");
            check(false);
        });
    }

    #[test]
    fn golden_headless_claude_turn_streams_json_in_its_folder() {
        const ID: &str = "golden-bg-claude";
        let r = Redact::for_chat(ID);
        let mut e = entry(Provider::Claude);
        e.spec.mode = "acceptEdits".into();
        let t = turn(&e, ID, &r);
        assert_eq!(t.args, with_settings(strict(claude_turn("acceptEdits"))));
        assert_eq!(t.dir, "C:\\p");
        assert_eq!(t.envs, claude_turn_envs(ID));
        assert_eq!(t.value("helper.background-wait"), Some("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=10800000"), "said where it is set");
        assert_eq!(t.instructions.as_deref(), Some(golden::role_layers(crate::library::Role::Helper).as_str()));
        let settings = golden::claude_helper_settings(golden::claude_settings_alone());
        assert_eq!((t.settings, t.mcp), (Some(settings), None), "no hooks: its stream says it all");
    }

    /// `args`, then no MCP server but those it is given: none of its account's;
    /// and its asks over its stdin and stdout.
    fn strict(mut args: Vec<String>) -> Vec<String> {
        args.push("--strict-mcp-config".into());
        args.extend(asks());
        args
    }

    /// Every Claude Code turn's permission prompts, tools or not.
    fn asks() -> Vec<String> {
        strings(&["--permission-prompt-tool", "stdio"])
    }

    /// `args`, then the settings file every Claude Code turn is given, and
    /// the folder of its role layers.
    fn with_settings(mut args: Vec<String>) -> Vec<String> {
        args.extend(strings(&["--settings", "<settings-file>", "--add-dir", "<instructions-dir>"]));
        args
    }

    #[test]
    fn golden_headless_claude_resume() {
        const ID: &str = "golden-bg-claude-resume";
        let r = Redact::for_chat(ID);
        let mut e = entry(Provider::Claude);
        e.spec.mode = "default".into();
        // Afresh, in the folder it was sent to.
        assert_eq!(turn(&e, ID, &r).args, with_settings(strict(claude_turn("default"))));

        // A conversation, in the folder it was sent to.
        e.session = Some("s-1".into());
        let mut want = claude_turn("default");
        want.extend(strings(&["--resume", "s-1"]));
        let want = with_settings(strict(want));
        let t = turn(&e, ID, &r);
        assert_eq!((t.args, t.dir.as_str()), (want.clone(), "C:\\p"));

        // Where its first turn said it worked, while that is there.
        let wt = std::env::temp_dir().join(format!("luna-golden-bg-wt-{}", std::process::id())).join("luna-x");
        std::fs::create_dir_all(&wt).unwrap();
        e.cwd = Some(wt.to_string_lossy().into_owned());
        let t = turn(&e, ID, &r);
        assert_eq!((t.args, t.dir), (want, wt.to_string_lossy().into_owned()));
        let _ = std::fs::remove_dir_all(wt.parent().unwrap());

        // Gone: resumed from the folder it was sent to.
        let t = turn(&e, ID, &r);
        let mut want = claude_turn("default");
        want.extend(strings(&["--resume", "s-1"]));
        assert_eq!((t.args, t.dir.as_str()), (with_settings(strict(want)), "C:\\p"));
    }

    #[test]
    fn golden_headless_claude_helper_with_tools_gets_luna_mcp_and_asks_on_stdio() {
        const ID: &str = "golden-bg-claude-helper";
        let r = Redact::for_chat(ID);
        let mut e = entry(Provider::Claude);
        e.spec.mode = "default".into();
        e.spec.tools = true;
        e.spec.token = helper_token(ID, &e);
        e.spec.parent = Some("golden-parent".into());
        e.spec.read_only = true;
        e.spec.agent = Some("reviewer".into());
        let t = turn(&e, ID, &r);
        let mut want = claude_turn("default");
        want.extend(strings(&[
            "--agent",
            "reviewer",
            "--strict-mcp-config",
            "--permission-prompt-tool",
            "stdio",
            "--mcp-config",
            "<mcp-file>",
            "--allowedTools",
            golden::CLAUDE_ALLOWED_LUNA_TOOLS,
            "--disallowedTools",
            "Edit,Write,NotebookEdit",
            "--settings",
            "<settings-file>",
            "--add-dir",
            "<instructions-dir>",
        ]));
        assert_eq!(t.args, want);
        assert_eq!(t.instructions.as_deref(), Some(golden::role_layers(crate::library::Role::Lead).as_str()));
        let mut envs = pairs(&[("LUNA_MCP_TOKEN", "<token>")]);
        envs.extend(claude_turn_envs(ID));
        envs.extend(pairs(&[("LUNA_PARENT_ID", "golden-parent")]));
        assert_eq!(t.envs, envs);
        let mut settings = golden::claude_helper_settings(golden::claude_settings_alone());
        settings["permissions"]["allow"] = json!(["Read(//<notes-dir>/**)"]);
        assert_eq!(t.settings, Some(settings), "no hooks, no renderer: a helper has no screen");
        assert_eq!(t.mcp, Some(golden::claude_mcp_config()));

        // No tools of its own: no server of Luna's either, a token or not,
        // as for Codex; its asks still come over stdio.
        e.spec.tools = false;
        e.spec.parent = None;
        e.spec.read_only = false;
        e.spec.agent = None;
        let t = turn(&e, ID, &r);
        assert_eq!(t.args, with_settings(strict(claude_turn("default"))));
        assert!(!t.envs.iter().any(|(k, _)| k == "LUNA_MCP_TOKEN"), "{:?}", t.envs);
        let alone = golden::claude_helper_settings(golden::claude_settings_alone());
        assert_eq!(t.settings, Some(alone), "neither tools nor a parent: the core's deny and its memory alone");

        // Spawned with `connectors`: the account's servers and connectors too, its
        // auto-memory still off.
        e.spec.connectors = true;
        let t = turn(&e, ID, &r);
        assert!(!t.args.iter().any(|a| a == "--strict-mcp-config"), "{:?}", t.args);
        let mut kept = golden::claude_settings_alone();
        kept["autoMemoryEnabled"] = json!(false);
        kept["env"] = json!({ "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1" });
        assert!(t.envs.contains(&("CLAUDE_CODE_DISABLE_AUTO_MEMORY".to_string(), "1".to_string())), "{:?}", t.envs);
        assert_eq!(t.settings, Some(kept));
        crate::agents::forget(ID);
    }

    /// A Codex turn's arguments up to its sandbox: the server, and its folder
    /// trusted for the run.
    fn codex_turn(folder: &str, r: &Redact) -> Vec<String> {
        let mut args = strings(&["app-server", "--listen", "stdio://", "-c", "features.plugins=false"]);
        args.extend(crate::codex::trust::trust_override(&crate::codex::trust::override_key(folder)).iter().map(|a| r.text(a)));
        args
    }

    /// Held by the sandbox `mode`, its approval its config's own; then
    /// Codex's own update check kept off, and its memories, connectors or not.
    fn codex_held(sandbox: Vec<String>) -> Vec<String> {
        let mut args = sandbox;
        args.extend(strings(&["-c", "check_for_update_on_startup=false"]));
        args.extend(strings(&[
            "-c",
            "features.memories=false",
            "-c",
            "memories.use_memories=false",
            "-c",
            "memories.generate_memories=false",
        ]));
        args
    }

    fn thread_config(connectors: bool, windows: bool) -> Value {
        let mut config = json!({"features.plugins": true});
        if !connectors {
            config["features.apps"] = json!(false);
            config["plugins"] = json!({"_default":{"enabled":false}});
        }
        if windows && cfg!(windows) {
            config["windows.sandbox"] = json!("unelevated");
        }
        config
    }

    fn luna_config(prompt: bool) -> Value {
        let mut config = json!({
            "enabled": true,
            "required": false,
            "environment_id": "local",
            "startup_readiness": "connection",
            "supports_parallel_tool_calls": false,
            "disabled_tools": [],
            "omit_tools_from": [],
            "url":"<mcp-url>", "bearer_token_env_var":"LUNA_MCP_TOKEN",
            "tool_timeout_sec":1900, "default_tools_approval_mode":"approve"
        });
        if prompt {
            config["tools"]["luna_session_spawn"]["approval_mode"] = json!("prompt");
        }
        config
    }

    /// Luna's server for a connectors-off helper: an inherited `luna` table's
    /// header command replaced by one that runs nothing of the table's.
    fn luna_config_alone(prompt: bool) -> Value {
        let mut config = luna_config(prompt);
        config["http_headers_helper"] = json!("echo {}");
        config
    }

    /// A thread request's typed read-only: the plain mode, or where Luna
    /// passes it as its own profile, that profile by its name.
    fn typed_read_only(open: &mut Value) {
        match golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""]).iter().any(|a| a.starts_with("sandbox_mode=")) {
            true => open["params"]["sandbox"] = json!("read-only"),
            false => open["params"]["permissions"] = json!("<profile>"),
        }
    }

    fn codex_turn_envs(id: &str, sandboxed: bool) -> Vec<(String, String)> {
        let mut envs = if sandboxed { golden::codex_sandbox_path() } else { Vec::new() };
        envs.extend(pairs(&[("CODEX_HOME", "C:\\acc"), crate::codex::snapshot::LOCAL_APP_SERVER, ("LUNA_SESSION_ID", id)]));
        envs
    }

    #[test]
    fn golden_headless_codex_turn_is_an_app_server_opening_its_thread() {
        const ID: &str = "golden-bg-codex";
        let r = Redact::for_chat(ID);
        let e = entry(Provider::Codex);
        let t = turn(&e, ID, &r);
        let mut want = codex_turn("C:\\p", &r);
        want.extend(codex_held(golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""])));
        assert_eq!(t.args, want);
        assert_eq!(t.dir, "C:\\p");
        assert_eq!(t.envs, codex_turn_envs(ID, true));
        let mut open =
            json!({ "method": "thread/start", "params": { "cwd": "C:\\p", "model": "haiku", "developerInstructions": "<role-layers>" } });
        typed_read_only(&mut open);
        open["params"]["config"] = thread_config(false, true);
        assert_eq!(t.open, Some(open));
        assert_eq!(t.role.as_deref(), Some(golden::role_layers(crate::library::Role::Helper).as_str()), "its config sets none");
        assert_eq!(t.value("effort"), Some("effort low of turn/start"));
    }

    #[test]
    fn golden_headless_codex_resume() {
        const ID: &str = "golden-bg-codex-resume";
        let r = Redact::for_chat(ID);
        let mut e = entry(Provider::Codex);
        e.spec.model = None;
        let mut want = codex_turn("C:\\p", &r);
        want.extend(codex_held(golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""])));
        let t = turn(&e, ID, &r);
        assert_eq!(t.args, want);
        assert_eq!(t.open.unwrap()["method"], "thread/start");
        e.session = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into());
        let t = turn(&e, ID, &r);
        assert_eq!((&t.args, t.dir.as_str()), (&want, "C:\\p"), "the same server, whatever the turn");
        let mut open = json!({ "method": "thread/resume", "params": {
            "threadId": "0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b", "cwd": "C:\\p", "developerInstructions": "<role-layers>"
        } });
        typed_read_only(&mut open);
        open["params"]["config"] = thread_config(false, true);
        assert_eq!(t.open, Some(open));
        // Where its first turn said it worked, while that is there.
        let wt = std::env::temp_dir().join(format!("luna-golden-bg-codex-wt-{}", std::process::id()));
        std::fs::create_dir_all(&wt).unwrap();
        let wt = wt.to_string_lossy().into_owned();
        e.cwd = Some(wt.clone());
        let t = turn(&e, ID, &r);
        assert_eq!((t.args, t.dir.as_str()), (want, wt.as_str()));
        assert_eq!(t.open.unwrap()["params"]["cwd"], wt.as_str());
        let _ = std::fs::remove_dir_all(&wt);
    }

    /// A folder outside git needs no word of Luna's: the server opens a
    /// thread there as in a repository (0.169.0, seen live).
    #[test]
    fn a_codex_turn_is_the_same_in_and_outside_a_repository() {
        const ID: &str = "golden-bg-codex-git";
        let r = Redact::for_chat(ID);
        let mut e = entry(Provider::Codex);
        let outside = turn(&e, ID, &r);
        assert!(!outside.args.iter().any(|a| a.contains("git")), "{:?}", outside.args);
        let repo = std::env::temp_dir().join(format!("luna-bg-git-{}", std::process::id()));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        e.spec.folder = repo.join("sub").to_string_lossy().into_owned();
        let r = r.with(e.spec.folder.clone(), "<sub>");
        let t = turn(&e, ID, &r);
        assert_eq!(t.args, [codex_turn(&e.spec.folder, &r), outside.args[codex_turn("C:\\p", &r).len()..].to_vec()].concat());
        assert_eq!(t.value("helper.trust").map(|v| v.starts_with("-c projects=")), Some(true), "trusted for the run, nothing written");
        assert_eq!(t.value("no-self-update"), Some("-c check_for_update_on_startup=false"));
        assert_eq!(
            t.value("helper.no-auto-memory"),
            Some("-c features.memories=false, -c memories.use_memories=false, -c memories.generate_memories=false")
        );
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn a_codex_turn_keeps_a_windows_sandbox_its_user_chose() {
        const ID: &str = "golden-bg-codex-own-sandbox";
        let account = std::env::temp_dir().join(format!("luna-bg-winsandbox-{}", std::process::id()));
        std::fs::create_dir_all(&account).unwrap();
        std::fs::write(account.join("config.toml"), "[windows]\nsandbox = \"elevated\"\n").unwrap();
        let mut e = entry(Provider::Codex);
        e.spec.account_path = account.to_string_lossy().into_owned();
        let r = Redact::for_chat(ID).with(e.spec.account_path.clone(), "<acc>");
        let t = turn(&e, ID, &r);
        assert!(t.open.unwrap()["params"]["config"]["windows.sandbox"].is_null());
        let _ = std::fs::remove_dir_all(&account);
    }

    /// A helper has no terminal to draw in: on an account whose chats follow
    /// Luna's light or dark it is given no theme, and no file is made.
    #[test]
    fn a_claude_turn_gets_no_theme_of_lunas() {
        const ID: &str = "golden-bg-claude-theme";
        let account = std::env::temp_dir().join(format!("luna-bg-theme-{}", std::process::id()));
        std::fs::create_dir_all(&account).unwrap();
        std::fs::write(account.join("settings.json"), r#"{"theme":"auto"}"#).unwrap();
        let mut e = entry(Provider::Claude);
        e.spec.account_path = account.to_string_lossy().into_owned();
        let r = Redact::for_chat(ID).with(e.spec.account_path.clone(), "<acc>");
        let t = turn(&e, ID, &r);
        assert_eq!(t.settings.as_ref().unwrap().get("theme"), None);
        assert_eq!(t.value("claude.theme"), None);
        assert!(!account.join("themes").exists());
        let _ = std::fs::remove_dir_all(&account);
    }

    /// With no mode named at spawn, pass Codex's own Auto for an empty stack,
    /// its approvals going to a person, leave a configured mode to Codex, and
    /// keep the closed pair for unreadable choices.
    #[test]
    fn golden_headless_turns_whose_spawn_named_no_mode() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let account = std::env::temp_dir().join(format!("luna-golden-bg-own-{}", std::process::id()));
        std::fs::create_dir_all(&account).unwrap();
        let acc = account.to_string_lossy().into_owned();
        let settled = |config: &str, provider: Provider| {
            std::fs::write(account.join("config.toml"), config).unwrap();
            crate::agents::spawn::background_spec_for_test(provider, &acc, r"C:\p")
        };
        for (config, reviewer, sandbox, approval) in [
            ("", Some("user"), Some("workspace-write"), Some("on-request")),
            ("sandbox_mode = \"danger-full-access\"\n", None, None, None),
            ("approval_policy = \"sometimes\"\n", None, Some("read-only"), Some("on-request")),
        ] {
            let id = "golden-bg-codex-own";
            let mut e = entry(Provider::Codex);
            e.spec = settled(config, Provider::Codex);
            let redacted = Redact::for_chat(id).with(acc.clone(), r"C:\acc");
            let output = turn(&e, id, &redacted);
            let mode_flags = match (reviewer, sandbox) {
                (Some(_), _) => strings(&[
                    "-c",
                    "approval_policy=\"on-request\"",
                    "-c",
                    "approvals_reviewer=\"user\"",
                    "-c",
                    "sandbox_mode=\"workspace-write\"",
                ]),
                (None, Some("read-only")) => {
                    [strings(&["-c", "approval_policy=\"on-request\""]), golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""])]
                        .concat()
                }
                _ => Vec::new(),
            };
            let mut want = codex_turn(r"C:\p", &redacted);
            want.extend(codex_held(mode_flags));
            assert_eq!(output.args, want, "{config}");
            assert_eq!(output.envs, codex_turn_envs(id, true), "{config}");
            let open = output.open.unwrap();
            assert_eq!(open["params"]["approvalsReviewer"].as_str(), reviewer);
            let selected = open["params"]["sandbox"].as_str().or(open["params"]["permissions"].as_str());
            if sandbox == Some("read-only") && !cfg!(windows) {
                assert_eq!(selected, Some("<profile>"));
            } else {
                assert_eq!(selected, sandbox);
            }
            assert_eq!(open["params"]["approvalPolicy"].as_str(), approval);
        }
        if crate::claude::defaults::managed_mode_for_test() {
            let _ = std::fs::remove_dir_all(&account);
            return;
        }
        let id = "golden-bg-claude-own";
        let r = Redact::for_chat(id);
        let mut e = entry(Provider::Claude);
        let spec = settled("", Provider::Claude);
        (e.spec.mode, e.spec.own_mode) = (spec.mode, spec.own_mode);
        let t = turn(&e, id, &r);
        assert!(t.args.windows(2).any(|a| a == ["--permission-mode", "auto"]), "{:?}", t.args);
        assert_eq!(t.value("permission-mode"), Some("--permission-mode auto"));

        std::fs::write(account.join("settings.json"), r#"{ "permissions": { "defaultMode": "plan" } }"#).unwrap();
        let spec = settled("", Provider::Claude);
        (e.spec.mode, e.spec.own_mode) = (spec.mode, spec.own_mode);
        let t = turn(&e, id, &r);
        assert!(!t.args.iter().any(|a| a == "--permission-mode"), "{:?}", t.args);
        assert!(!t.keys().contains(&"permission-mode"), "{:?}", t.keys());
        let _ = std::fs::remove_dir_all(&account);
    }

    #[test]
    fn golden_headless_codex_sandboxes_and_the_reviewer() {
        // (sandbox, the reviewer named, what holds it, whether Windows sandboxes it)
        let read_only_net = codex_held(golden::codex_read_only_net());
        let reviewer = strings(&[
            "-c",
            "approval_policy=\"on-request\"",
            "-c",
            "approvals_reviewer=\"auto_review\"",
            "-c",
            "sandbox_mode=\"workspace-write\"",
        ]);
        let cases: [(&str, bool, Vec<String>, bool); 4] = [
            ("workspace-write", false, codex_held(strings(&["-c", "sandbox_mode=\"workspace-write\""])), true),
            ("danger-full-access", false, codex_held(strings(&["-c", "sandbox_mode=\"danger-full-access\""])), false),
            ("read-only-net", false, read_only_net, true),
            ("workspace-write", true, codex_held(reviewer), true),
        ];
        for (mode, reviewed, held, sandboxed) in cases {
            let id = format!("golden-bg-codex-{mode}-{reviewed}");
            let r = Redact::for_chat(&id);
            let mut e = entry(Provider::Codex);
            e.spec.mode = mode.into();
            if reviewed {
                (e.spec.approval, e.spec.reviewer) = (Some("on-request".into()), Some("auto_review".into()));
            }
            for session in [None, Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string())] {
                e.session = session;
                let t = turn(&e, &id, &r);
                let mut want = codex_turn("C:\\p", &r);
                want.extend(held.clone());
                assert_eq!(t.args, want, "{mode} {reviewed}");
                assert_eq!(t.open.as_ref().unwrap()["params"]["config"], thread_config(false, sandboxed));
                let mut envs = codex_turn_envs(&id, sandboxed);
                if mode == crate::codex::launch::READ_ONLY_NET {
                    // git's https, which schannel cannot do there: after the
                    // sandbox's PATH.
                    envs.splice(1..1, golden::codex_git_ssl());
                }
                assert_eq!(t.envs, envs, "{mode} {reviewed}");
                if reviewed {
                    assert_eq!(t.value("approval"), Some("-c approval_policy=\"on-request\""));
                    assert_eq!(t.value("approvals-reviewer"), Some("-c approvals_reviewer=\"auto_review\""));
                    assert_eq!(t.value("sandbox"), Some("workspace-write: -c sandbox_mode=\"workspace-write\""));
                }
            }
        }
    }

    #[test]
    fn golden_headless_codex_helper_with_tools_gets_luna_mcp() {
        crate::codex::config::use_empty_machine_layers_for_test();
        const ID: &str = "golden-bg-codex-helper";
        let r = Redact::for_chat(ID);
        let mut e = entry(Provider::Codex);
        e.spec.mode = "workspace-write".into();
        e.spec.approval = Some("on-request".into());
        e.spec.tools = true;
        e.spec.token = helper_token(ID, &e);
        e.spec.parent = Some("golden-parent".into());
        let t = turn(&e, ID, &r);
        let mut want = codex_turn("C:\\p", &r);
        want.extend(codex_held(strings(&["-c", "approval_policy=\"on-request\"", "-c", "sandbox_mode=\"workspace-write\""])));
        assert_eq!(t.args, want);
        let mut envs = golden::codex_sandbox_path();
        envs.extend(pairs(&[
            ("LUNA_MCP_TOKEN", "<token>"),
            ("CODEX_HOME", "C:\\acc"),
            crate::codex::snapshot::LOCAL_APP_SERVER,
            ("LUNA_SESSION_ID", ID),
            ("LUNA_PARENT_ID", "golden-parent"),
        ]));
        assert_eq!(t.envs, envs);
        assert_eq!(t.value("approval"), Some("-c approval_policy=\"on-request\""));
        assert!(t.role.as_deref().is_some_and(|l| l.contains("You may start helpers of your own")), "a lead's role");

        for (approval, reviewer, prompt) in
            [(Some("never"), None, cfg!(target_os = "macos")), (None, None, true), (Some("on-request"), Some("auto_review"), true)]
        {
            e.spec.approval = approval.map(str::to_owned);
            e.spec.reviewer = reviewer.map(str::to_owned);
            let t = turn(&e, ID, &r);
            let mut config = thread_config(false, true);
            config["mcp_servers"]["luna"] = luna_config_alone(prompt);
            assert!(t.value("luna-tools").is_some_and(|value| value.contains("http_headers_helper")));
            assert_eq!(t.open.unwrap()["params"]["config"], config, "{approval:?} {reviewer:?}");
        }

        e.spec.approval = Some("on-request".into());
        e.spec.reviewer = None;
        // A token without tools gives no server: what Codex asks comes as the
        // server's requests, not through Luna's tools.
        e.spec.tools = false;
        let t = turn(&e, ID, &r);
        assert_eq!(t.open.unwrap()["params"]["config"], thread_config(false, true));
        assert!(!t.envs.iter().any(|(k, _)| k == "LUNA_MCP_TOKEN"));
        // Spawned with `connectors`: its account's apps and servers stay on,
        // its memories still off, and its `luna` table keeps any header
        // command an account or project gave it, as a chat's does.
        e.spec.connectors = true;
        let t = turn(&e, ID, &r);
        let mut want = codex_turn("C:\\p", &r);
        want.extend(codex_held(strings(&["-c", "approval_policy=\"on-request\"", "-c", "sandbox_mode=\"workspace-write\""])));
        assert_eq!(t.args, want);
        assert_eq!(t.open.unwrap()["params"]["config"], thread_config(true, true));
        e.spec.tools = true;
        let t = turn(&e, ID, &r);
        assert_eq!(t.args, want);
        let mut config = thread_config(true, true);
        config["mcp_servers"]["luna"] = luna_config(true);
        assert_eq!(t.open.unwrap()["params"]["config"], config);
        crate::agents::forget(ID);
    }

    #[test]
    fn golden_headless_codex_helper_turns_off_the_servers_and_plugins_of_its_run() {
        crate::codex::config::use_empty_machine_layers_for_test();
        const ID: &str = "golden-bg-codex-servers";
        let account = std::env::temp_dir().join(format!("luna-golden-codex-servers-{}", std::process::id()));
        std::fs::create_dir_all(&account).unwrap();
        let config = "[mcp_servers.gmail]\ncommand = \"node\"\n\n\
                      [mcp_servers.luna]\nurl = \"https://y\"\n\n[mcp_servers.\"team.slack\"]\nurl = \"https://z\"\n\n\
                      [plugins.\"crm@market\"]\nenabled = true\n";
        std::fs::write(account.join("config.toml"), config).unwrap();
        let account = account.to_string_lossy().into_owned();
        let r = Redact::for_chat(ID).with(account.clone(), "<acc>");
        let mut e = entry(Provider::Codex);
        e.spec.account_path = account.clone();
        let t = turn(&e, ID, &r);
        let mut want = codex_turn("C:\\p", &r);
        want.extend(codex_held(golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""])));
        assert_eq!(t.args, want);
        let mut expected = thread_config(false, true);
        expected["mcp_servers"] = json!({
            "gmail":{"enabled":false}, "luna":{"enabled":false}, "team.slack":{"enabled":false}
        });
        expected["plugins"]["crm@market"] = json!({"enabled":false});
        assert_eq!(t.open.as_ref().unwrap()["params"]["config"], expected);
        assert!(t.value("helper.luna-mcp-alone").is_some_and(|v| v.contains("team.slack")));
        // A project's servers go off as the account's do.
        let project = std::path::Path::new(&account).join("project");
        std::fs::create_dir_all(project.join(".codex")).unwrap();
        std::fs::write(project.join(".codex").join("config.toml"), "[mcp_servers.docs]\ncommand = \"x\"\n").unwrap();
        let mut in_project = entry(Provider::Codex);
        in_project.spec.account_path = account.clone();
        in_project.spec.folder = project.to_string_lossy().into_owned();
        let open = open_of(&in_project, ID);
        assert_eq!(open["params"]["config"]["mcp_servers"]["docs"], json!({"enabled":false}));
        e.spec.tools = true;
        e.spec.token = helper_token(ID, &e);
        let t = turn(&e, ID, &r);
        expected["mcp_servers"]["luna"] = luna_config_alone(true);
        assert_eq!(t.open.unwrap()["params"]["config"], expected);
        std::fs::write(std::path::Path::new(&account).join("config.toml"), format!("approval_policy = \"never\"\n{config}")).unwrap();
        let resumed = Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b");
        for (approval, thread, learned, effective) in [
            (None, None, None, None),
            (None, resumed, None, None),
            (None, resumed, Some("never"), Some("never")),
            (Some("never"), None, None, Some("never")),
            (Some("never"), resumed, Some("never"), Some("never")),
        ] {
            e.spec.approval = approval.map(str::to_owned);
            e.session = thread.map(str::to_owned);
            e.observed.codex_approval = learned.map(|value| json!(value));
            let t = turn(&e, ID, &r);
            let resume_exception = approval.is_none() && effective == Some("never") && !cfg!(target_os = "macos");
            let prompt = approval.is_none() || cfg!(target_os = "macos");
            let open = t.open.unwrap();
            assert_eq!(open["params"]["approvalPolicy"].as_str(), effective);
            let mut luna = luna_config_alone(prompt);
            if resume_exception {
                luna["tools"]["luna_session_spawn"]["approval_mode"] = json!("approve");
            }
            assert_eq!(open["params"]["config"]["mcp_servers"]["luna"], luna, "{approval:?} {thread:?}");
        }
        let ((args, _, _, _), _) = build_command(&e, ID, &crate::library::role_texts(role_of(&e.spec)), None).unwrap();
        assert!(args.windows(2).any(|pair| pair == ["-c", "features.plugins=false"]));
        e.spec.tools = false;
        e.spec.token = None;
        crate::agents::forget(ID);
        // A config that will not parse: no turn, rather than one with its servers on.
        std::fs::write(std::path::Path::new(&account).join("config.toml"), "[mcp_servers.gmail\n").unwrap();
        let e = command_for(&e, ID).err().unwrap();
        assert!(e.contains("could not read its launch configuration"), "{e}");
        // A connector opt-in still requires a valid config snapshot.
        let mut kept = entry(Provider::Codex);
        kept.spec.account_path = account.clone();
        kept.spec.connectors = true;
        assert!(command_for(&kept, ID).err().unwrap().contains("could not read its launch configuration"));
        let _ = std::fs::remove_dir_all(&account);
    }

    /// Its folder's skills are a plugin of the helper's own, made afresh for
    /// the turn, and gone with the helper.
    #[test]
    fn golden_headless_claude_turn_in_a_library_folder_gets_its_skills() {
        const ID: &str = "golden-bg-claude-library";
        let lib = crate::library::GoldenLibrary::new("bg-claude");
        let (mut e, r) = library_entry(ID, &lib, Provider::Claude);
        e.spec.mode = "default".into();
        let t = turn(&e, ID, &r);
        let mut want = strict(claude_turn("default"));
        want.extend(strings(&["--settings", "<settings-file>", "--add-dir", "<instructions-dir>", "--plugin-dir", "<plugin-dir>"]));
        assert_eq!(t.args, want);
        assert_eq!(t.dir, "<project>");
        let mut settings = golden::claude_helper_settings(golden::claude_settings_alone());
        settings["skillOverrides"] = json!({ "review": "off" });
        assert_eq!(t.settings, Some(settings), "no hooks: what the folder keeps from it alone, and no folder of skills to leave out");
        assert_eq!(t.value("library.skills"), Some("--plugin-dir <plugin-dir>"));
        let plugin = crate::paths::data_dir().join("session-skills").join(crate::paths::id_file_name(ID));
        assert!(plugin.join("golden/skills/notes/SKILL.md").is_file());
        crate::library::drop_plugins(ID);
        assert!(!plugin.exists());
    }

    #[test]
    fn golden_headless_codex_turn_in_a_library_folder_gets_its_plugin_and_keeps_its_skills_off() {
        const ID: &str = "golden-bg-codex-library";
        let lib = crate::library::GoldenLibrary::new("bg-codex");
        let (e, r) = library_entry(ID, &lib, Provider::Codex);
        let t = turn(&e, ID, &r);
        let mut want = codex_turn(&lib.folder, &r);
        want.extend(codex_held(golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""])));
        want.extend(strings(&[
            "-c",
            &format!("plugins.{}@rm-luna.enabled=true", crate::library::GoldenLibrary::SLUG),
            "-c",
            "skills.config=[{path=\"<acc>/skills/review/SKILL.md\",enabled=false}]",
        ]));
        assert_eq!(t.args, want);
        assert_eq!(t.dir, "<project>");
        let mut envs = golden::codex_sandbox_path();
        envs.extend(pairs(&[("CODEX_HOME", "<acc>"), crate::codex::snapshot::LOCAL_APP_SERVER, ("LUNA_SESSION_ID", ID)]));
        assert_eq!(t.envs, envs);
        assert_eq!((t.settings, t.instructions), (None, None), "Codex has no way to take other instructions");
        let open = t.open.unwrap();
        assert_eq!(open["method"], "thread/start");
        assert_eq!(open["params"]["cwd"], "<project>");
        let mut config = thread_config(false, true);
        config["skills.config"] = json!([{ "path": "<acc>/skills/review/SKILL.md", "enabled": false }]);
        config["plugins"][format!("{}@rm-luna", crate::library::GoldenLibrary::SLUG)] = json!({"enabled":true});
        assert_eq!(open["params"]["config"], config);
    }

    // A helper's turn on a library whose every entry is the person's chats'
    // (library/audience.rs): given none of its instructions, which reach the
    // chats per session and lie in no account, and kept from its skill. The
    // person's chats on the same library: pty/start.rs.

    #[test]
    fn golden_headless_claude_turn_is_kept_from_what_the_library_means_for_chats() {
        const ID: &str = "golden-bg-claude-chats-only";
        let lib = crate::library::GoldenLibrary::chats_only("bg-claude-audience");
        let (mut e, r) = library_entry(ID, &lib, Provider::Claude);
        e.spec.mode = "default".into();
        let t = turn(&e, ID, &r);
        assert_eq!(t.args, with_settings(strict(claude_turn("default"))), "nothing added in their place");
        assert_eq!(t.dir, "<project>");
        let mut settings = golden::claude_helper_settings(golden::claude_settings_alone());
        settings["skillOverrides"] = json!({ "report": "off" });
        assert_eq!(t.settings, Some(settings), "the account's own file left as it is: nothing of the chats' in it");
        assert_eq!(t.instructions.as_deref(), Some(golden::role_layers(crate::library::Role::Helper).as_str()), "its role alone");
        assert_eq!(t.value("library.audience"), Some("skill report (chats only)"));
        assert_eq!(t.value("library.hidden-skills"), Some("skillOverrides off: report"));
    }

    #[test]
    fn golden_headless_codex_turn_is_kept_from_what_the_library_means_for_chats() {
        const ID: &str = "golden-bg-codex-chats-only";
        let lib = crate::library::GoldenLibrary::chats_only("bg-codex-audience");
        let (mut e, r) = library_entry(ID, &lib, Provider::Codex);
        const THREAD: &str = "019a0000-0000-7000-8000-00000000aced";
        e.session = Some(THREAD.into());
        let t = turn(&e, ID, &r);
        let mut want = codex_turn(&lib.folder, &r);
        want.extend(codex_held(golden::codex_read_only(&["-c", "sandbox_mode=\"read-only\""])));
        want.extend(strings(&["-c", "skills.config=[{path=\"<acc>/skills/report/SKILL.md\",enabled=false}]"]));
        assert_eq!(t.args, want);
        assert!(!std::path::Path::new(&lib.codex()).join("AGENTS.md").exists(), "nothing of the chats' in the account's own file");
        assert_eq!(t.value("library.audience"), Some("skill report (chats only)"));
        assert_eq!(
            t.value("library.hidden-skills"),
            Some("-c skills.config=[{path=\"<acc>/skills/report/SKILL.md\",enabled=false}], thread config skills.config (1 selector)")
        );
        let open = t.open.unwrap();
        assert_eq!(open["method"], "thread/resume");
        assert_eq!(open["params"]["threadId"], THREAD);
        let mut config = thread_config(false, true);
        config["skills.config"] = json!([{ "path": "<acc>/skills/report/SKILL.md", "enabled": false }]);
        assert_eq!(open["params"]["config"], config);
    }
}
