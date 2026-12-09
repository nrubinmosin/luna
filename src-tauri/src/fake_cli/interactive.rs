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
    while let Some(line) = next()? {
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

struct Config {
    hook: Option<String>,
    mcp: Option<String>,
}

impl Config {
    fn load(provider: Provider, args: &[String]) -> Result<Self> {
        match provider {
            Provider::Claude => {
                let settings: Value = flag(args, "--settings")
                    .map(|file| fs::read(file).map_err(|_| "cannot read Claude launch settings"))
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
                Ok(Self { hook, mcp })
            }
            Provider::Codex => {
                let mut hook = None;
                let mut mcp = None;
                let mut bearer = false;
                for arg in args.windows(2).filter(|a| a[0] == "-c").map(|a| &a[1]) {
                    let Some((key, value)) = arg.split_once('=') else { continue };
                    if !matches!(key, "hooks.UserPromptSubmit" | "mcp_servers.luna.url" | "mcp_servers.luna.bearer_token_env_var") {
                        continue;
                    }
                    let doc = format!("v={value}").parse::<DocumentMut>().map_err(|_| "invalid Codex launch config")?;
                    match key {
                        "hooks.UserPromptSubmit" => {
                            hook = doc
                                .get("v")
                                .and_then(Item::as_array)
                                .and_then(|a| a.get(0))
                                .and_then(|v| v.as_inline_table())
                                .and_then(|t| t.get("hooks"))
                                .and_then(|v| v.as_array())
                                .and_then(|a| a.get(0))
                                .and_then(|v| v.as_inline_table())
                                .and_then(|t| t.get("command"))
                                .and_then(|v| v.as_str())
                                .map(str::to_owned);
                        }
                        "mcp_servers.luna.url" => mcp = doc["v"].as_str().map(str::to_owned),
                        _ => bearer = doc["v"].as_str() == Some("LUNA_MCP_TOKEN"),
                    }
                }
                Ok(Self { hook, mcp: mcp.filter(|_| bearer) })
            }
        }
    }
}

fn loopback(url: &str, path: impl FnOnce(&str) -> bool) -> bool {
    let Some((port, tail)) = url.strip_prefix("http://127.0.0.1:").and_then(|s| s.split_once('/')) else { return false };
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0) && path(tail)
}

pub(super) fn mcp_list(url: &str, bearer: &str, chat: &str) -> Result<Value> {
    let req = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"luna_session_list","arguments":{"ids":[chat]}}});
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
        return Err("Luna MCP refused session_list".into());
    }
    let body = result["result"]["content"][0]["text"].as_str().ok_or("missing Luna MCP result")?;
    serde_json::from_str(body).map_err(|_| "invalid Luna MCP session list".into())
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
