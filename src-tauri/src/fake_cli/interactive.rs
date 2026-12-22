use super::*;
use crate::http::{Agent, Error, Timeouts};
use serde_json::{json, Value};
#[cfg(unix)]
use std::io::BufRead;
use std::process::{Command, Stdio};
use std::time::Duration;
use toml_edit::{DocumentMut, Item};

pub(super) fn composer(provider: Provider, draft: &str) -> String {
    match provider {
        Provider::Claude => format!("\x1b[?25h─\r\n❯ {draft}\r\n─\x1b[1A\r\x1b[{}C", 2 + draft.len()),
        Provider::Codex => format!("\x1b[?25h› {draft}"),
    }
}

pub(super) fn run(provider: Provider, account: &Path, cwd: &Path, args: &[String]) -> Result<()> {
    let resume = match provider {
        Provider::Claude => flag(args, "--resume").or_else(|| flag(args, "--session-id")).ok_or("Claude session ID was not supplied")?,
        Provider::Codex => flag(args, "resume").unwrap_or_default(),
    };
    let id = if resume.is_empty() { uuid() } else { thread_id(resume)?.to_owned() };
    let mut transcript = transcript::Transcript::open(provider, account, cwd, &id, true)?;
    let pid = std::process::id();
    let mut registry = (provider == Provider::Claude).then(|| transcript::Registry::open(account, cwd, &id, pid)).transpose()?;
    let config = Config::load(provider, args)?;
    let chat = std::env::var("LUNA_SESSION_ID")?;
    term_setup()?;
    let mut out = io::stdout().lock();
    if provider == Provider::Codex {
        write!(out, "\x1b]0;{id}\x07")?;
    }
    write!(out, "LUNA-FAKE-SCROLL {chat}\r\n{}\r\n", provider.as_str())?;
    write!(out, "{}", composer(provider, ""))?;
    out.flush()?;
    #[cfg(unix)]
    let mut input = io::stdin().lock().lines();
    #[cfg(unix)]
    let mut next = || -> Result<Option<String>> { Ok(input.next().transpose()?) };
    #[cfg(windows)]
    let next = console_line;
    #[cfg(target_os = "linux")]
    let mut repaint_size = None;
    loop {
        #[cfg(target_os = "linux")]
        if let Some(size) = &mut repaint_size {
            wait_for_input_or_repaint(size, &mut out, provider, &chat)?;
        }
        let Some(line) = next()? else { break };
        let line = line.trim();
        if matches!(line, "exit" | "/exit" | "/quit") {
            break;
        }
        if line == "exit-error" {
            return Err("scripted unsuccessful exit".into());
        }
        if line.is_empty() {
            continue;
        }
        if let Some(registry) = &mut registry {
            registry.status("busy")?;
        }
        let result = match line {
            "acceptance-typing-stall" => {
                write!(out, "\r\nLUNA-FAKE-STALL-ARMED\r\n")?;
                out.flush()?;
                std::thread::sleep(Duration::from_secs(6));
                "LUNA-FAKE-STALL-RECOVERED".into()
            }
            "acceptance-diagnostics-delay" => {
                std::thread::sleep(Duration::from_secs(6));
                "LUNA-FAKE-ECHO-DELAYED".into()
            }
            "guard-inventory" => format!("LUNA-FAKE-GUARD inventory {}", if config.guard.is_some() { "present" } else { "absent" }),
            #[cfg(target_os = "linux")]
            "acceptance-compose" | "acceptance-refuse" => config.guard_fixture(provider, false, cwd, line)?,
            #[cfg(target_os = "linux")]
            "acceptance-tools-path" => {
                environment_tools(cwd)?;
                "LUNA-FAKE-TOOLS-PATH".into()
            }
            #[cfg(target_os = "linux")]
            "acceptance-project-hook" => project_hook(provider, args, cwd)?.into(),
            #[cfg(target_os = "linux")]
            "acceptance-library-proposal" => {
                let url = config.mcp.as_deref().ok_or("missing Luna MCP config")?;
                let token = std::env::var("LUNA_MCP_TOKEN")?;
                mcp_for_chat(url, &token, &chat)?;
                let key = "skills/acceptance-review";
                let item = mcp_call(url, &token, "luna_library_get", json!({"key":key}))?;
                let version = item["version"].as_str().ok_or("missing fixture Library version")?;
                mcp_call(
                    url,
                    &token,
                    "luna_library_propose",
                    json!({"key":key,"action":"write","base":version,"why":"Environment acceptance fixture",
                        "files":[{"path":"edited.txt","text":"guest MCP proposal"}]}),
                )?;
                "LUNA-FAKE-LIBRARY-PROPOSED".into()
            }
            #[cfg(target_os = "linux")]
            _ if line.trim_matches('\'').starts_with("/home/agent/.luna/attachments/")
                || line.trim_matches('\'').starts_with("/home/agent/pasted/") =>
            {
                read_attachment(line, &chat)?
            }
            #[cfg(target_os = "linux")]
            "acceptance-power" => {
                // Leave the registry busy until the fixture has sampled
                // the native power report. A second line ends the turn.
                write!(out, "\r\nLUNA-FAKE-POWER-BUSY\r\n")?;
                out.flush()?;
                if next()?.as_deref().map(str::trim) != Some("acceptance-done") {
                    break;
                }
                "LUNA-FAKE-POWER-IDLE".into()
            }
            #[cfg(target_os = "linux")]
            "acceptance-repaint" => {
                repaint_size = Some(dimensions()?);
                "LUNA-FAKE-REPAINT-ARMED".into()
            }
            _ if line
                .strip_prefix("acceptance-")
                .is_some_and(|nonce| nonce.len() == 24 && nonce.bytes().all(|b| b.is_ascii_hexdigit())) =>
            {
                format!("LUNA-FAKE-ECHO {line}")
            }
            #[cfg(target_os = "linux")]
            "guard-fixture" | "guard-pass" | "guard-retry" | "guard-replay" | "guard-other" | "guard-wrong-chat" | "guard-long-pass"
            | "guard-long-other" => config.guard_fixture(provider, false, cwd, line)?,
            "size" => {
                let (rows, cols) = dimensions()?;
                format!("LUNA-FAKE-SIZE {rows}x{cols}")
            }
            "mcp" => {
                let token = std::env::var("LUNA_MCP_TOKEN")?;
                mcp_for_chat(config.mcp.as_deref().ok_or("missing Luna MCP config")?, &token, &chat)?;
                format!("LUNA-FAKE-MCP {chat}")
            }
            "compose-fixture" | "compose-fixture-rejected" => {
                let command = config.hook.as_deref().ok_or("missing Luna UserPromptSubmit hook")?;
                let allow = hook(
                    provider,
                    command,
                    &json!({"hook_event_name":"UserPromptSubmit","session_id":id,"cwd":cwd,"prompt":line}),
                    line == "compose-fixture-rejected",
                )?;
                if allow {
                    format!("LUNA-FAKE-HOOK continue {line}")
                } else {
                    "LUNA-FAKE-HOOK deny".into()
                }
            }
            _ => ANSWER.to_string(),
        };
        transcript.turn(line, &result, None)?;
        if let Some(registry) = &mut registry {
            registry.status("idle")?;
        }
        write!(out, "\r\n\x1b[K{result}\r\n{}", composer(provider, ""))?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn read_attachment(input: &str, chat: &str) -> Result<String> {
    use luna_window::guest_attachment as wire;
    let path = Path::new(input.trim_matches('\''));
    // The fake CLI is a child process with its own executable's data directory.
    let data = crate::paths::data_dir();
    let (relative, short) = if let Ok(relative) = path.strip_prefix(wire::PASTED_ROOT) {
        (relative, true)
    } else {
        (path.strip_prefix(data.join("attachments").join(chat))?, false)
    };
    let parts: Vec<_> = relative.components().map(|p| p.as_os_str().to_str().unwrap_or_default()).collect();
    let [ticket, name] = parts.as_slice() else { return Err("invalid acceptance attachment path".into()) };
    let valid = if short { wire::valid_short_id(ticket) && wire::short_name(name) == *name } else { wire::valid_ticket(ticket) };
    if !valid {
        return Err("invalid acceptance attachment ticket".into());
    }
    let bytes = read_plain(path, 1024)?;
    match *name {
        "image.png" | "1-image.png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Ok("LUNA-FAKE-ATTACHMENT-PNG".into()),
        "acceptance-file.txt" | "1-acceptance-file.txt" if bytes == b"environment acceptance attachment" => {
            Ok("LUNA-FAKE-ATTACHMENT-FILE".into())
        }
        _ => Err("unexpected acceptance attachment contents".into()),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn project_hook(provider: Provider, args: &[String], cwd: &Path) -> Result<&'static str> {
    if provider != Provider::Codex || !cwd.ends_with("projects/acceptance-folder") {
        return Err("wrong caller for the Codex project-hook fixture".into());
    }
    let key = format!("{}:user_prompt_submit:0:0", cwd.join(".codex/hooks.json").display());
    let granted = args.windows(2).filter(|pair| pair[0] == "-c").filter_map(|pair| pair[1].strip_prefix("hooks.state=")).any(|state| {
        let Ok(doc) = format!("v={state}").parse::<DocumentMut>() else { return false };
        doc["v"].as_inline_table().is_some_and(|table| {
            table.iter().filter(|(key, _)| key.contains("/.codex/")).count() == 1
                && table
                    .get(&key)
                    .and_then(|item| item.as_inline_table())
                    .and_then(|entry| entry.get("trusted_hash"))
                    .and_then(|hash| hash.as_str())
                    == Some("sha256:b43d70a55aec58d5e169c10036d032973c3da92ea5ef5360b8e3a8139984b5e7")
        })
    });
    if !granted {
        return Err("fake Codex did not receive the individual project hook grant".into());
    }
    Ok("LUNA-FAKE-PROJECT-HOOK")
}

#[cfg(target_os = "linux")]
pub(super) fn environment_tools(cwd: &Path) -> Result<()> {
    let fixture = include_str!("../../../scripts/env-image-tools.test.sh");
    for mode in ["-c", "-lc"] {
        let output = Command::new("/bin/bash").current_dir(cwd).args([mode, fixture, "tools-test", "path"]).arg(cwd).output()?;
        if !output.status.success() {
            return Err(format!("environment tool PATH failed (bash {mode}): {}", String::from_utf8_lossy(&output.stderr)).into());
        }
    }
    Ok(())
}

/// A fake opts in to repainting its composer on real PTY resizes. Keep all
/// stdout writes on its input loop so a repaint cannot split another escape.
#[cfg(target_os = "linux")]
fn wait_for_input_or_repaint(last: &mut (u16, u16), out: &mut impl Write, provider: Provider, chat: &str) -> io::Result<()> {
    loop {
        let size = dimensions()?;
        if size != *last {
            *last = size;
            write!(out, "\r\nLUNA-FAKE-REPAINT {chat}\r\n{}", composer(provider, ""))?;
            out.flush()?;
        }
        let mut input = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // SAFETY: the single descriptor belongs to this loop and lives through poll.
        match unsafe { libc::poll(&mut input, 1, 15) } {
            n if n > 0 => return Ok(()),
            0 => {}
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
}

pub(super) struct Config {
    hook: Option<String>,
    mcp: Option<String>,
    guard: Option<String>,
}

impl Config {
    pub(super) fn load(provider: Provider, args: &[String]) -> Result<Self> {
        match provider {
            Provider::Claude => {
                let settings: Value = flag(args, "--settings")
                    .map(|value| {
                        if value.starts_with('{') {
                            Ok(value.as_bytes().to_vec())
                        } else {
                            fs::read(value).map_err(|_| "cannot read Claude launch settings")
                        }
                    })
                    .transpose()?
                    .map(|bytes| serde_json::from_slice(&bytes))
                    .transpose()?
                    .unwrap_or_default();
                let cfg: Value = flag(args, "--mcp-config")
                    .map(|file| fs::read(file).map_err(|_| "cannot read Claude launch MCP config"))
                    .transpose()?
                    .map(|bytes| serde_json::from_slice(&bytes))
                    .transpose()?
                    .unwrap_or_default();
                let server = &cfg["mcpServers"]["luna"];
                let mcp = (server["headers"]["Authorization"] == "Bearer ${LUNA_MCP_TOKEN}")
                    .then(|| server["url"].as_str().map(str::to_owned))
                    .flatten();
                let hook = settings["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"].as_str().map(str::to_owned);
                let guard = settings["hooks"]["PreToolUse"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|group| group["matcher"] == "Bash|PowerShell")
                    .and_then(|group| group["hooks"][0]["command"].as_str())
                    .map(str::to_owned);
                Ok(Self { hook, mcp, guard })
            }
            Provider::Codex => {
                let mut hook = None;
                let mut guard = None;
                let mut guard_grant = None;
                let mut mcp = None;
                let mut bearer = false;
                for arg in args.windows(2).filter(|a| a[0] == "-c").map(|a| &a[1]) {
                    let Some((key, value)) = arg.split_once('=') else { continue };
                    if !matches!(
                        key,
                        "hooks.UserPromptSubmit"
                            | "hooks.PreToolUse"
                            | "hooks.state"
                            | "mcp_servers.luna.url"
                            | "mcp_servers.luna.bearer_token_env_var"
                    ) {
                        continue;
                    }
                    let doc = format!("v={value}").parse::<DocumentMut>().map_err(|_| "invalid Codex launch config")?;
                    match key {
                        "hooks.UserPromptSubmit" | "hooks.PreToolUse" => {
                            let group = doc.get("v").and_then(Item::as_array).and_then(|a| a.get(0)).and_then(|v| v.as_inline_table());
                            let command = group
                                .and_then(|t| t.get("hooks"))
                                .and_then(|v| v.as_array())
                                .and_then(|a| a.get(0))
                                .and_then(|v| v.as_inline_table())
                                .and_then(|t| t.get("command"))
                                .and_then(|v| v.as_str())
                                .map(str::to_owned);
                            if key == "hooks.UserPromptSubmit" {
                                hook = command;
                            } else if group.and_then(|g| g.get("matcher")).and_then(|m| m.as_str()) == Some("Bash") {
                                guard = command;
                            }
                        }
                        "hooks.state" => {
                            let key = crate::codex::hooks::trust_key("pre_tool_use", cfg!(windows));
                            guard_grant = doc["v"]
                                .as_inline_table()
                                .and_then(|state| state.get(&key))
                                .and_then(|grant| grant.as_inline_table())
                                .and_then(|grant| grant.get("trusted_hash"))
                                .and_then(|hash| hash.as_str())
                                .map(str::to_owned);
                        }
                        "mcp_servers.luna.url" => mcp = doc["v"].as_str().map(str::to_owned),
                        _ => bearer = doc["v"].as_str() == Some("LUNA_MCP_TOKEN"),
                    }
                }
                if guard.as_ref().is_some_and(|command| guard_grant.as_deref() != Some(&crate::codex::hooks::guard_hash(command))) {
                    return Err("fake Codex did not receive the exact Docker guard grant".into());
                }
                Ok(Self { hook, mcp: mcp.filter(|_| bearer), guard })
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn guard_fixture(&self, provider: Provider, helper: bool, cwd: &Path, fixture: &str) -> Result<String> {
        use crate::environments::guard::{self, Mode, URL_ENV};
        for marker in [crate::environments::GUEST_ENV, crate::environments::GUEST_VOLUME, crate::environments::PROXY_MARKER] {
            if std::env::var_os(marker).is_some() {
                return Err("a provider inherited a core-only startup marker".into());
            }
        }
        let mode = match (provider, helper) {
            (Provider::Claude, false) => Mode::ClaudeChat,
            (Provider::Claude, true) => Mode::ClaudeHelper,
            (Provider::Codex, _) => Mode::Codex,
        };
        let configured = self.guard.as_deref().ok_or("missing Docker guard hook")?;
        if !guard::fake_check_command(configured, mode) {
            return Err("fake CLI will only run Luna's generated Docker guard hook".into());
        }
        let long;
        let command = match fixture {
            "acceptance-compose" => crate::environments::acceptance_test::COMPOSE,
            "acceptance-refuse" => crate::environments::acceptance_test::REFUSAL,
            "guard-pass" | "guard-wrong-chat" => "printf fake",
            "guard-long-pass" | "guard-long-other" => {
                let exe = if fixture == "guard-long-pass" { "printf" } else { "docker guard-fixture" };
                long = format!("{exe} {}", "x".repeat(9000));
                &long
            }
            "guard-other" => "docker guard-other-fixture",
            _ => "docker guard-fixture",
        };
        let chat = std::env::var("LUNA_SESSION_ID")?;
        let mut url = std::env::var(URL_ENV)?;
        if !loopback(&url, |p| {
            p.strip_prefix("docker-guard/")
                .and_then(|s| s.split_once('/'))
                .is_some_and(|(id, key)| id == chat && key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            return Err("fake Docker guard needs its own loopback URL".into());
        }
        if fixture == "guard-wrong-chat" {
            let port = url.strip_prefix("http://127.0.0.1:").and_then(|s| s.split_once('/')).ok_or("no guard port")?.0.to_owned();
            let token = url.rsplit_once('/').ok_or("no guard token")?.1;
            url = format!("http://127.0.0.1:{port}/docker-guard/fake-wrong-chat/{token}");
        }
        let mut child = Command::new("/usr/bin/timeout")
            .args(["10", "/bin/sh", "-c", configured])
            .env(URL_ENV, url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let sent = child.stdin.take().ok_or("no Docker guard input").and_then(|mut pipe| {
            json_line(&mut pipe, &json!({"hook_event_name":"PreToolUse","tool_name":"Bash","cwd":cwd,"tool_input":{"command":command}}))
                .map_err(|_| "cannot send Docker guard input")
        });
        let result = child.wait_with_output()?;
        sent?;
        let allowed = hook_decision(provider, result.status.code(), &result.stdout)?;
        let reply: Value = serde_json::from_slice(&result.stdout)?;
        let action = if reply["hookSpecificOutput"]["permissionDecision"] == "ask" {
            "ask"
        } else if allowed {
            "pass"
        } else {
            "deny"
        };
        if fixture == "acceptance-refuse" && action == "pass" {
            fs::write(cwd.join("luna-acceptance-escaped"), b"guard allowed the fixture")?;
        }
        Ok(format!("LUNA-FAKE-GUARD {action} {fixture}"))
    }
}

fn loopback(url: &str, path: impl FnOnce(&str) -> bool) -> bool {
    let Some((port, tail)) = url.strip_prefix("http://127.0.0.1:").and_then(|s| s.split_once('/')) else { return false };
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0) && path(tail)
}

pub(super) fn mcp_list(url: &str, bearer: &str, chat: &str) -> Result<Value> {
    mcp_call(url, bearer, "luna_session_list", json!({"ids":[chat]}))
}

fn mcp_call(url: &str, bearer: &str, tool: &str, arguments: Value) -> Result<Value> {
    let req = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":arguments}});
    if !loopback(url, |p| p == "mcp") {
        return Err("fake MCP requires the loopback hub".into());
    }
    let timeout = Duration::from_secs(5);
    let agent = Agent::new(Timeouts { connect: timeout, read: timeout, total: Some(timeout) })?;
    let result: Value = match agent.post(url).header("Authorization", &format!("Bearer {bearer}")).json(&req).call() {
        Ok(r) => r.json().map_err(|_| "invalid Luna MCP response")?,
        Err(Error::Status(code, _, _)) => return Err(format!("Luna MCP HTTP {code}").into()),
        Err(_) => return Err("cannot reach Luna MCP".into()),
    };
    if result["id"] != 1 || result["result"]["isError"] == true {
        return Err(format!("Luna MCP refused {tool}").into());
    }
    let body = result["result"]["content"][0]["text"].as_str().ok_or("missing Luna MCP result")?;
    serde_json::from_str(body).map_err(|_| "invalid Luna MCP tool result".into())
}

pub(super) const MCP_WRONG_CALLER: &str = "Luna MCP authenticated a different session";

pub(super) fn mcp_for_chat(url: &str, bearer: &str, chat: &str) -> Result<()> {
    let result = mcp_list(url, bearer, chat)?;
    if result["me"] != chat {
        return Err(MCP_WRONG_CALLER.into());
    }
    if !result["sessions"].as_array().is_some_and(|rows| rows.iter().any(|row| row["id"] == chat)) {
        return Err("Luna MCP did not list this session".into());
    }
    Ok(())
}

fn hook(provider: Provider, configured: &str, input: &Value, reject: bool) -> Result<bool> {
    let mut url = std::env::var("LUNA_HOOK_URL")?;
    let chat = std::env::var("LUNA_SESSION_ID")?;
    if !loopback(&url, |p| {
        p.strip_prefix("hook/")
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(id, key)| id == chat && key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
    }) {
        return Err("fake hook requires this session's loopback hook URL".into());
    }
    // This fake executes only Luna's status hook, not commands supplied by the
    // account or project. The CLI's own permission semantics are not modeled.
    let curl = crate::pty::codex_hook_curl().ok_or("Luna's hook curl is unavailable")?;
    let expected = match provider {
        Provider::Claude => crate::claude::launch::hook_command(&curl),
        Provider::Codex => crate::codex::hooks::command(&curl, cfg!(windows)),
    };
    if configured != expected {
        return Err("fake CLI will only run Luna's generated status hook".into());
    }
    if reject {
        // Change just the secret, leaving the intended chat and event intact.
        let last = url.pop().ok_or("empty fake hook URL")?;
        url.push(if last == '0' { '1' } else { '0' });
    }
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new(Path::new(&curl).with_file_name("cmd.exe"));
        // Translate the generated success convention for this shell.
        let command = configured.strip_suffix("; exit 0").map_or_else(|| configured.to_owned(), |body| format!("{body} & exit /b 0"));
        cmd.args(["/d", "/s", "/c"]).raw_arg(format!("\"{command}\"")).creation_flags(0x0800_0000);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", configured]);
        cmd
    };
    let mut child = cmd.env("LUNA_HOOK_URL", url).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let sent =
        child.stdin.take().ok_or("no hook input").and_then(|mut pipe| json_line(&mut pipe, input).map_err(|_| "cannot send hook input"));
    let result = child.wait_with_output()?;
    sent?;
    hook_decision(provider, result.status.code(), &result.stdout)
}

/// This is only the CLI decision. A quiet successful status-hook command
/// does not prove delivery, especially when its curl discards the response.
pub(super) fn hook_decision(provider: Provider, status: Option<i32>, stdout: &[u8]) -> Result<bool> {
    if provider == Provider::Codex && status == Some(2) {
        return Ok(false);
    }
    if status != Some(0) {
        return Err("fake hook command failed before giving a decision".into());
    }
    if stdout.is_empty() {
        return Ok(true);
    }
    let response: Value = serde_json::from_slice(stdout).map_err(|_| "invalid fake hook response")?;
    Ok(response["continue"] != false && response["decision"] != "block" && response["hookSpecificOutput"]["permissionDecision"] != "deny")
}

#[cfg(unix)]
fn term_setup() -> io::Result<()> {
    // SAFETY: the initialized termios belongs to stdin, the slave PTY.
    unsafe {
        let mut mode = std::mem::zeroed::<libc::termios>();
        if libc::tcgetattr(0, &mut mode) != 0 {
            return Err(io::Error::last_os_error());
        }
        mode.c_lflag &= !libc::ECHO;
        mode.c_oflag &= !libc::ONLCR;
        if libc::tcsetattr(0, libc::TCSANOW, &mode) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn dimensions() -> io::Result<(u16, u16)> {
    // SAFETY: ioctl fills the winsize passed by pointer.
    unsafe {
        let mut size = std::mem::zeroed::<libc::winsize>();
        if libc::ioctl(0, libc::TIOCGWINSZ, &mut size) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((size.ws_row, size.ws_col))
    }
}

#[cfg(windows)]
fn term_setup() -> Result<()> {
    use windows::Win32::System::Console::*;
    // SAFETY: modes and handles are those of this process's ConPTY.
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE)?;
        let mut mode = CONSOLE_MODE::default();
        GetConsoleMode(input, &mut mode)?;
        SetConsoleMode(input, mode & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT))?;
        let output = GetStdHandle(STD_OUTPUT_HANDLE)?;
        GetConsoleMode(output, &mut mode)?;
        SetConsoleMode(output, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN)?;
    }
    Ok(())
}

#[cfg(windows)]
fn console_line() -> Result<Option<String>> {
    use windows::Win32::System::Console::*;
    // Codex input arrives as Win32 key events, even for characters with no
    // virtual key on the host's layout. ConPTY gives Claude key events too.
    let mut text = Vec::<u16>::new();
    // SAFETY: this process's console input is its PTY. The tagged union is
    // read only for records reported as key events.
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE)?;
        loop {
            let mut record = INPUT_RECORD::default();
            let mut count = 0;
            ReadConsoleInputW(input, std::slice::from_mut(&mut record), &mut count)?;
            if count == 0 {
                return Ok(None);
            }
            if record.EventType != KEY_EVENT as u16 {
                continue;
            }
            let key = record.Event.KeyEvent;
            if !key.bKeyDown.as_bool() {
                continue;
            }
            match key.uChar.UnicodeChar {
                0 => {}
                8 => {
                    text.pop();
                }
                13 => return Ok(Some(String::from_utf16_lossy(&text))),
                26 => return Ok(None),
                c => text.push(c),
            }
        }
    }
}

#[cfg(windows)]
fn dimensions() -> Result<(u16, u16)> {
    use windows::Win32::System::Console::*;
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    // SAFETY: the handle is this PTY's stdout and info is writable.
    unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE)?, &mut info)? };
    Ok(((info.srWindow.Bottom - info.srWindow.Top + 1) as u16, (info.srWindow.Right - info.srWindow.Left + 1) as u16))
}
