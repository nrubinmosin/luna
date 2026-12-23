//! A subprocess smoke run of the real launch paths, with no window or account
//! credentials. The script gives it a new data directory for each run.

use super::*;
use crate::{agents, pty};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// Only fake-cli-check arms observations. Ordinary test-build sessions do not
// copy credentials or accumulate extra hub events.
type Tokens = BTreeMap<String, Option<String>>;
static TOKENS: OnceLock<Mutex<Tokens>> = OnceLock::new();
static HOOKS: OnceLock<mpsc::SyncSender<(String, HookReceipt)>> = OnceLock::new();
static EXITS: OnceLock<Mutex<BTreeMap<String, Option<u64>>>> = OnceLock::new();
#[cfg(target_os = "linux")]
static GUARD_ASKS: OnceLock<mpsc::SyncSender<Value>> = OnceLock::new();

#[derive(Debug, PartialEq, Eq)]
enum HookReceipt {
    Refused,
    Prompt(String),
}

pub(crate) fn capture_token(id: &str, envs: &[(&str, String)]) {
    if let Some(tokens) = TOKENS.get() {
        if let Some(slot) = tokens.lock().unwrap_or_else(|e| e.into_inner()).get_mut(id) {
            *slot = envs.iter().find(|(name, _)| *name == "LUNA_MCP_TOKEN").map(|(_, token)| token.clone());
        }
    }
}

pub(crate) fn hook_receipt(chat: &str, authenticated_body: Option<&str>) {
    let Some(sink) = HOOKS.get() else { return };
    let receipt = match authenticated_body {
        None => HookReceipt::Refused,
        Some(body) => {
            let Ok(body) = serde_json::from_str::<Value>(body) else { return };
            if body["hook_event_name"] != "UserPromptSubmit" {
                return;
            }
            match body["prompt"].as_str() {
                Some(prompt @ ("compose-fixture" | "compose-fixture-rejected")) => HookReceipt::Prompt(prompt.into()),
                _ => return,
            }
        }
    };
    let _ = sink.try_send((chat.into(), receipt));
}

fn hook_reaches_hub(chat: &str, receipts: &mpsc::Receiver<(String, HookReceipt)>) -> Result<()> {
    for (input, expected) in
        [("compose-fixture", HookReceipt::Prompt("compose-fixture".into())), ("compose-fixture-rejected", HookReceipt::Refused)]
    {
        // The configured status hook is fail-open. Both actions may continue
        // in the CLI, but only one may cross the hub's authentication check.
        // Clear the previous marker on screen by waiting for a distinct echo.
        let output = format!("LUNA-FAKE-HOOK continue {input}");
        action(chat, input, &output)?;
        let got = receipts.recv_timeout(Duration::from_secs(5))?;
        assert_eq!(got, (chat.into(), expected));
        assert!(receipts.try_recv().is_err(), "unexpected second hook receipt");
    }
    Ok(())
}

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = check() {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

struct Chat(String);

impl Drop for Chat {
    fn drop(&mut self) {
        if let Some(tokens) = TOKENS.get() {
            tokens.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
        }
        pty::manager().delete(&self.0);
        agents::forget(&self.0);
    }
}

fn chat(provider: Provider, account: &str, cwd: &str, resume: Option<String>) -> Result<Chat> {
    start_pane(provider, account, cwd, resume, false)
}

fn start_pane(provider: Provider, account: &str, cwd: &str, resume: Option<String>, login: bool) -> Result<Chat> {
    let prefix = if login { "login:claude:fake-" } else { "fake-" };
    let chat = Chat(format!("{prefix}{}", &uuid()[..8]));
    let id = chat.0.clone();
    TOKENS.get().ok_or("no smoke token capture")?.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), None);
    let args = (cwd.to_string(), account.to_string());
    match provider {
        Provider::Claude => crate::runtime::block_on(pty::ensure_claude_session(
            None,
            id,
            args.0,
            args.1,
            MODEL.into(),
            String::new(),
            "default".into(),
            false,
            None,
            resume,
            Some(!login),
            None,
            None,
            None,
            None,
            None,
        ))?,
        Provider::Codex => crate::runtime::block_on(pty::ensure_codex_session(
            None,
            id,
            args.0,
            args.1,
            Some(MODEL.into()),
            String::new(),
            "never".into(),
            "read-only".into(),
            None,
            resume,
            false,
            Some(true),
            None,
            None,
            None,
            None,
            crate::codex::trust::project_trust(cwd),
            None,
        ))?,
    };
    show(&chat.0, &format!("LUNA-FAKE-SCROLL {}", chat.0))?;
    until("Luna to recognize the visible composer", || pty::manager().composer(&chat.0))?;
    Ok(chat)
}

fn show(id: &str, needle: &str) -> Result<()> {
    let checked = until(needle, || {
        let screen = pty::manager().screen(id).unwrap_or_default();
        (screen.contains(needle) || !pty::manager().alive(id)).then_some(screen.contains(needle))
    });
    match checked {
        Ok(true) => Ok(()),
        _ => Err(format!("did not see {needle} from {id}; screen: {}", pty::manager().screen(id).unwrap_or_default()).into()),
    }
}

fn action(id: &str, input: &str, output: &str) -> Result<()> {
    pty::manager().write(id, format!("{input}\r").as_bytes())?;
    show(id, output)
}

/// In the disposable Docker environment of the acceptance run.
fn in_acceptance_guest() -> bool {
    cfg!(target_os = "linux") && crate::core_volume::root().is_some_and(|r| r.join(".luna/acceptance-fixture").is_file())
}

fn spawn_helper(parent: &str, provider: Provider, prompt: &str) -> Result<String> {
    // Docker blocks Codex's sandboxes, and Luna refuses one there up front.
    let sandbox = if in_acceptance_guest() { "danger-full-access" } else { "read-only" };
    let params = agents::SpawnParams {
        provider: Some(provider.as_str().into()),
        prompt: prompt.into(),
        permission_mode: (provider == Provider::Claude).then(|| "default".into()),
        approval: (provider == Provider::Codex).then(|| "never".into()),
        sandbox: (provider == Provider::Codex).then(|| sandbox.into()),
        ..Default::default()
    };
    Ok(agents::spawn(parent, params)?.id)
}

pub(crate) fn helper_turn_finishes_once(parent: &str, provider: Provider) -> Result<()> {
    if in_acceptance_guest() {
        helper_reply(parent, provider, "acceptance-tools-path", ANSWER)?;
        if provider == Provider::Codex {
            helper_reply(parent, provider, "acceptance-project-hook", "LUNA-FAKE-PROJECT-HOOK")?;
        }
    }
    helper_reply(parent, provider, "fake helper turn", ANSWER).map(|_| ())
}

fn helper_reply(parent: &str, provider: Provider, prompt: &str, expected: &str) -> Result<String> {
    let child = spawn_helper(parent, provider, prompt)?;
    let result = (|| {
        let waited = agents::wait(parent, &child, "turn_done", 20, Some(0), None, &crate::mcp::Call::new())?;
        if waited.outcome != "turn_done" || waited.turns_ended != 1 || waited.reply.as_deref() != Some(expected) {
            return Err(format!(
                "fake helper did not finish one turn: {} ({}), {:?}, {:?}",
                waited.outcome, waited.turns_ended, waited.reply, waited.failed
            )
            .into());
        }
        until("the helper process to exit", || (!crate::background::has_work(&child)).then_some(()))?;
        assert_eq!(crate::activity::turn_state(&child).map(|state| state.turns_ended), Some(1));
        Ok(())
    })();
    let _ = agents::kill(parent, &child);
    let _ = agents::delete(parent, &child);
    result.map(|()| child)
}

#[cfg(target_os = "linux")]
fn verify_guard(accounts: &Path, work: &str, asks: &mpsc::Receiver<Value>) -> Result<()> {
    let environment = std::env::var(crate::environments::GUEST_ENV)?;
    let ask = |id: &str| -> Result<Value> {
        let mut frame = asks.recv_timeout(Duration::from_secs(5))?;
        assert_eq!(frame["session"], id);
        assert_eq!(frame["environment"].as_str(), Some(environment.as_str()));
        assert_eq!(frame["command"], "docker guard-fixture");
        frame.as_object_mut().ok_or("guard ask is not an object")?.remove("reason");
        frame["allow"] = Value::Bool(true);
        Ok(frame)
    };
    let answer = |args| crate::corecmd::dispatch_as("docker_guard_answer", args, Some(agents::Window::of(std::process::id())), 0, None);
    for provider in Provider::ALL {
        let account = accounts.join(provider.accounts_dir()).join("smoke");
        let account = account.to_str().ok_or("fake guard account path is not UTF-8")?;
        let pane = chat(provider, account, work, None)?;
        let id = &pane.0;
        action(id, "guard-inventory", "LUNA-FAKE-GUARD inventory present")?;
        action(id, "guard-pass", "LUNA-FAKE-GUARD pass guard-pass")?;
        action(id, "guard-long-pass", "LUNA-FAKE-GUARD pass guard-long-pass")?;
        action(id, "guard-wrong-chat", "LUNA-FAKE-GUARD deny guard-wrong-chat")?;
        if provider == Provider::Claude {
            action(id, "guard-fixture", "LUNA-FAKE-GUARD ask guard-fixture")?;
            assert!(asks.try_recv().is_err(), "interactive Claude asks in its own CLI");
        } else {
            action(id, "guard-long-other", "LUNA-FAKE-GUARD deny guard-long-other")?;
            assert!(asks.try_recv().is_err(), "an oversized command cannot be recorded as an ask");
            action(id, "guard-fixture", "LUNA-FAKE-GUARD deny guard-fixture")?;
            let exact = ask(id)?;
            let mut other = exact.clone();
            other["session"] = "fake-wrong-chat".into();
            assert!(answer(other).is_err());
            answer(exact.clone())?;
            action(id, "guard-other", "LUNA-FAKE-GUARD deny guard-other")?;
            action(id, "guard-retry", "LUNA-FAKE-GUARD pass guard-retry")?;
            assert!(answer(exact).is_err(), "the used ask cannot be approved again");
            action(id, "guard-replay", "LUNA-FAKE-GUARD deny guard-replay")?;
            let _ = ask(id)?;
        }
        let helper = spawn_helper(id, provider, "guard-fixture")?;
        let result = (|| -> Result<()> {
            let finish = |baseline, expected| -> Result<()> {
                let waited = agents::wait(id, &helper, "turn_done", 20, Some(baseline), None, &crate::mcp::Call::new())?;
                assert_eq!(waited.outcome, "turn_done");
                assert_eq!(waited.turns_ended, baseline + 1);
                assert_eq!(waited.reply.as_deref(), Some(expected));
                until("the guarded helper process to exit", || (!crate::background::has_work(&helper)).then_some(()))?;
                Ok(())
            };
            finish(0, "LUNA-FAKE-GUARD deny guard-fixture")?;
            let exact = ask(&helper)?;
            answer(exact.clone())?;
            agents::send(id, &helper, "guard-retry", false, None, true)?;
            finish(1, "LUNA-FAKE-GUARD pass guard-retry")?;
            assert!(answer(exact).is_err());
            agents::send(id, &helper, "guard-replay", false, None, true)?;
            finish(2, "LUNA-FAKE-GUARD deny guard-replay")?;
            let _ = ask(&helper)?;
            Ok(())
        })();
        let _ = agents::kill(id, &helper);
        let _ = agents::delete(id, &helper);
        result?;
        close(&pane)?;
        if provider == Provider::Claude {
            let login = start_pane(provider, account, account, None, true)?;
            action(&login.0, "guard-inventory", "LUNA-FAKE-GUARD inventory present")?;
            action(&login.0, "guard-fixture", "LUNA-FAKE-GUARD ask guard-fixture")?;
            close(&login)?;
        }
        println!("{} fake PTY and helper Docker guard passed", provider.as_str());
    }
    Ok(())
}

fn interrupt_codex_helper(parent: &str, account: &str) -> Result<()> {
    let child = spawn_helper(parent, Provider::Codex, "wait-for-interrupt")?;
    let result = (|| {
        let turn = until("the app-server driver to receive turn/start", || crate::background::fake_smoke_active_turn(&child))?;
        let thread = crate::background::session_id(&child).ok_or("no interrupted helper thread ID")?;
        agents::kill(parent, &child)?;
        until("the interrupted helper process to exit", || (!crate::background::has_work(&child)).then_some(()))?;
        let path = crate::codex::session::rollout_of_thread(account, &thread).ok_or("no interrupted helper rollout")?;
        let events: Vec<Value> = fs::read_to_string(path)?.lines().map(serde_json::from_str).collect::<std::result::Result<_, _>>()?;
        let event = |name| events.iter().find(|v| v["type"] == "event_msg" && v["payload"]["type"] == name).map(|v| &v["payload"]);
        assert_eq!(event("task_started").and_then(|v| v["turn_id"].as_str()), Some(turn.as_str()));
        let aborted = event("turn_aborted").ok_or("Codex did not handle turn/interrupt")?;
        assert_eq!(aborted["turn_id"], turn);
        assert_eq!(aborted["reason"], "interrupted", "EOF or a forced kill is not an interrupt");
        assert!(event("task_complete").is_none());
        Ok(())
    })();
    let _ = agents::kill(parent, &child);
    let _ = agents::delete(parent, &child);
    result
}

fn exchanged_mcp_tokens_are_refused(url: &str, first: &str, second: &str) -> Result<()> {
    let (a, b) = {
        let mut tokens = TOKENS.get().ok_or("no smoke token capture")?.lock().unwrap_or_else(|e| e.into_inner());
        (
            tokens.remove(first).flatten().ok_or("no token for first live chat")?,
            tokens.remove(second).flatten().ok_or("no token for second live chat")?,
        )
    };
    assert!(a != b, "live chats must have distinct tokens");
    interactive::mcp_for_chat(url, &a, first)?;
    interactive::mcp_for_chat(url, &b, second)?;
    for (chat, token, peer) in [(first, &b, second), (second, &a, first)] {
        let result = interactive::mcp_list(url, token, chat)?;
        assert_eq!(result["me"], peer);
        assert!(result["sessions"].as_array().is_some_and(|rows| rows.iter().any(|row| row["id"] == chat)));
        match interactive::mcp_for_chat(url, token, chat) {
            Err(e) if e.to_string() == interactive::MCP_WRONG_CALLER => {}
            _ => return Err("MCP accepted the other live chat's token as its own".into()),
        }
    }
    Ok(())
}

fn codex_live(probe: &pty::ActivityProbe) -> crate::codex::session::Live<'_> {
    crate::codex::session::Live {
        chat_id: &probe.id,
        cwd: &probe.cwd,
        spawned_at_ms: probe.spawned_at_ms,
        resume: probe.resume.as_deref(),
        account_path: &probe.account_path,
    }
}

fn close(chat: &Chat) -> Result<()> {
    exit_after(chat, "exit")
}

fn exit_after(chat: &Chat, command: &str) -> Result<()> {
    pty::manager().write(&chat.0, format!("{command}\r").as_bytes())?;
    let code = until("the CLI exit event", || EXITS.get()?.lock().unwrap_or_else(|e| e.into_inner()).remove(&chat.0))?;
    if code != Some(0) {
        return Err(format!("fake CLI exit event had code {code:?}").into());
    }
    Ok(())
}

fn child_command() -> Result<std::process::Command> {
    let mut child = std::process::Command::new(std::env::current_exe()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        child.creation_flags(0x0800_0000);
    }
    // On Unix this binding is not otherwise mutated.
    child.stdin(std::process::Stdio::null());
    Ok(child)
}

fn child_refuses(provider: Provider, account: &str, reason: &str) -> Result<()> {
    let env = match provider {
        Provider::Claude => "CLAUDE_CONFIG_DIR",
        Provider::Codex => "CODEX_HOME",
    };
    let output = child_command()?.args(["fake-cli", provider.as_str(), "--version"]).env(env, account).output()?;
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains(reason), "expected fake child refusal: {reason}");
    Ok(())
}

fn parent_refuses(provider: Provider, account: &str, reason: &str) {
    let Err(why) = crate::cli::for_account(provider, account, None) else {
        panic!("fake CLI selected an executable despite {reason}");
    };
    assert!(why.contains(reason), "expected {reason}, got {why}");
    crate::cli::fake_smoke_assert_no_update(provider);
}

fn custom_root_refuses_explicit_offline(account: &str, data: &Path) -> Result<()> {
    let custom = data.join("custom-accounts");
    fs::create_dir(&custom)?;
    crate::settings::update(|settings| settings.accounts_root = Some(custom.to_string_lossy().into_owned()))?;
    let refused = (|| {
        let reason = "fake CLI mode does not accept a custom accounts root";
        assert!(select(Provider::Claude, account, false, accounts())?.is_none());
        parent_refuses(Provider::Claude, account, reason);
        child_refuses(Provider::Claude, account, reason)
    })();
    crate::settings::update(|settings| settings.accounts_root = None)?;
    refused
}

fn invalid_provision_refuses_managed(account: &str, data: &Path) -> Result<()> {
    let provider = Provider::Claude;
    let path = data.join(PROVISION);
    let saved = fs::read(&path)?;
    fs::write(&path, b"wrong provision")?;
    parent_refuses(provider, account, "invalid luna-test-fake-root");
    child_refuses(provider, account, "invalid luna-test-fake-root")?;
    fs::remove_file(&path)?;
    parent_refuses(provider, account, "missing luna-test-fake-root");
    fs::write(&path, saved)?;

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _held = fs::OpenOptions::new().read(true).share_mode(0).open(&path)?;
        parent_refuses(provider, account, "cannot read luna-test-fake-root");
        child_refuses(provider, account, "cannot read luna-test-fake-root")?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let original = fs::metadata(&path)?.permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
        parent_refuses(provider, account, "cannot read luna-test-fake-root");
        child_refuses(provider, account, "cannot read luna-test-fake-root")?;
        fs::set_permissions(&path, original)?;
    }
    let settings = data.join("settings.json");
    let saved = fs::read(&settings)?;
    fs::write(&settings, b"{bad settings")?;
    parent_refuses(provider, account, "settings.json");
    child_refuses(provider, account, "settings.json")?;
    fs::write(settings, saved)?;
    Ok(())
}

pub(super) fn run() -> Result<()> {
    crate::elevation::guard()?;
    let data = crate::paths::data_dir();
    let stage = data
        .parent()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|s| s.starts_with("fake-cli-")))
        .ok_or("fake-cli-check must run from its staged test-build directory")?;
    if !data.ends_with("test-build") || !offline_requested() {
        return Err("fake-cli-check requires a fresh test-build directory in offline mode".into());
    }
    real_dir(stage)?;
    real_dir(&data)?;
    let accounts = accounts()?.required()?;
    if fs::read_dir(&accounts)?.next().is_some() || Provider::ALL.iter().any(|&p| fs::symlink_metadata(crate::cli::root(p)).is_ok()) {
        return Err("fake-cli-check requires empty accounts and no managed CLIs".into());
    }
    let cwd = stage.join("work");
    fs::create_dir(&cwd)?;
    let cwd = cwd.to_str().ok_or("work path is not UTF-8")?;
    let _ = TOKENS.set(Mutex::new(BTreeMap::new()));
    let _ = EXITS.set(Mutex::new(BTreeMap::new()));
    let (receipts, heard) = mpsc::sync_channel(16);
    let _ = HOOKS.set(receipts);
    #[cfg(target_os = "linux")]
    let (guard_sink, guard_asks) = mpsc::sync_channel(16);
    #[cfg(target_os = "linux")]
    let _ = GUARD_ASKS.set(guard_sink);
    crate::emit::install_for(
        |event| event == "pty://exit" || (cfg!(target_os = "linux") && event == "docker-guard://ask"),
        |event, frame| {
            #[cfg(target_os = "linux")]
            if event == "docker-guard://ask" {
                let _ = GUARD_ASKS.get().unwrap().try_send(frame);
                return;
            }
            let _ = event;
            if let Some(id) = frame["id"].as_str().filter(|id| id.starts_with("fake-") || id.starts_with("login:claude:fake-")) {
                EXITS.get().unwrap().lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), frame["code"].as_u64());
            }
        },
    );
    crate::hub::start();
    let url = crate::hub::mcp_url().ok_or("hub did not start")?;
    wrong_mcp_token_is_refused(&url)?;
    for provider in Provider::ALL {
        let provision = child_command()?.args(["fake-cli-provision", provider.as_str(), "smoke"]).output()?;
        if !provision.status.success() {
            return Err(format!("could not provision fake account: {}", String::from_utf8_lossy(&provision.stderr)).into());
        }
        let account = accounts.join(provider.accounts_dir()).join("smoke");
        let account = account.to_str().ok_or("account path is not UTF-8")?;
        match provider {
            Provider::Claude => {
                crate::claude::trust::trust_folder(account, cwd)?;
                let models = crate::claude::models::from_cli(account).ok_or("fake Claude model probe failed")?;
                assert!(models.signed_in && models.models.iter().any(|m| m.slug == MODEL));
            }
            Provider::Codex => assert!(crate::codex::models::models_for(account).iter().any(|m| m.slug == MODEL)),
        }
        let main = chat(provider, account, cwd, None)?;
        let id = &main.0;
        let probe = pty::manager().probe(id).ok_or("fake CLI is not running")?;
        pty::resize_session(id.clone(), 103, 37, None, None, None)?;
        action(id, "size", "LUNA-FAKE-SIZE 37x103")?;
        action(id, "guard-inventory", "LUNA-FAKE-GUARD inventory absent")?;
        hook_reaches_hub(id, &heard)?;
        action(id, "mcp", &format!("LUNA-FAKE-MCP {id}"))?;
        helper_turn_finishes_once(id, provider)?;
        let thread = match provider {
            Provider::Claude => {
                let pid = probe.pid.ok_or("Claude has no PID")?;
                let registry = Path::new(account).join("sessions").join(format!("{pid}.json"));
                let meta = crate::claude::session::meta(Some(pid), None, cwd, probe.spawned_at_ms, account).ok_or("no Claude registry")?;
                let thread = meta.session_id.ok_or("no Claude session ID")?;
                assert_eq!(&*probe.claude_thread.as_ref().unwrap().lock().unwrap(), &thread);
                let saved = crate::claude::session::transcript_of(Some(pid), None, cwd, probe.spawned_at_ms, account)
                    .ok_or("Claude transcript did not resolve by PID")?;
                assert!(fs::read_to_string(saved)?.contains("LUNA-FAKE-MCP"));
                close(&main)?;
                assert!(!registry.exists(), "Claude removed its PID registry on clean exit");
                assert!(crate::claude::session::find_transcript(account, &thread).is_some());
                thread
            }
            Provider::Codex => {
                let other = chat(provider, account, cwd, None)?;
                exchanged_mcp_tokens_are_refused(&url, id, &other.0)?;
                interrupt_codex_helper(id, account)?;
                let other_probe = pty::manager().probe(&other.0).ok_or("second Codex chat is not running")?;
                let first = until("first Codex OSC thread ID", || pty::manager().codex_thread(id))?;
                let second = until("second Codex OSC thread ID", || pty::manager().codex_thread(&other.0))?;
                assert_ne!(first, second);
                let first_path = crate::codex::session::rollout_for(&codex_live(&probe)).ok_or("first Codex rollout not found")?;
                let second_path = crate::codex::session::rollout_for(&codex_live(&other_probe)).ok_or("second Codex rollout not found")?;
                assert_ne!(first_path, second_path);
                assert!(fs::read_to_string(&first_path)?.contains("LUNA-FAKE-MCP"));
                assert_eq!(agents::session_properties(id.clone())?.and_then(|p| p.conversation), Some(first.clone()));
                assert_eq!(agents::session_properties(other.0.clone())?.and_then(|p| p.conversation), Some(second.clone()));
                close(&other)?;
                close(&main)?;
                assert_eq!(crate::codex::session::rollout_of_thread(account, &first), Some(first_path));
                assert_eq!(crate::codex::session::rollout_of_thread(account, &second), Some(second_path));
                assert_eq!(agents::session_properties(id.clone())?.and_then(|p| p.conversation), Some(first.clone()));
                first
            }
        };
        let resumed = chat(provider, account, cwd, Some(thread.clone()))?;
        match provider {
            Provider::Claude => {
                let p = pty::manager().probe(&resumed.0).ok_or("no resumed Claude chat")?;
                assert_eq!(crate::claude::session::conversation_id(p.pid, None, cwd, p.spawned_at_ms, account), Some(thread));
            }
            Provider::Codex => assert_eq!(until("resumed Codex OSC ID", || pty::manager().codex_thread(&resumed.0))?, thread),
        }
        close(&resumed)?;
        if provider == Provider::Codex {
            let failed = chat(provider, account, cwd, None)?;
            match exit_after(&failed, "exit-error") {
                Err(e) if e.to_string() == "fake CLI exit event had code Some(1)" => {}
                _ => return Err("the smoke accepted a nonzero PTY exit as clean".into()),
            }
        }
        // Keep the PTY and helper checks on an empty install. Only the
        // explicit fallback regression needs a managed copy on disk.
        crate::cli::fake_smoke_seed_managed(provider)?;
        let unmarked = create_below(&accounts, &[provider.accounts_dir(), "unmarked"])?;
        let unmarked = unmarked.to_str().ok_or("account path is not UTF-8")?;
        let Err(why) = crate::cli::for_account(provider, unmarked, None) else {
            return Err("unmarked account selected an executable with offline mode requested".into());
        };
        assert_eq!(why, OFFLINE_REFUSAL);
        let credential = Path::new(account).join(if provider == Provider::Claude { ".credentials.json" } else { "auth.json" });
        fs::OpenOptions::new().write(true).create_new(true).open(&credential)?;
        parent_refuses(provider, account, "requires no credential file");
        child_refuses(provider, account, "requires no credential file")?;
        fs::remove_file(credential)?;
        if provider == Provider::Claude {
            custom_root_refuses_explicit_offline(account, &data)?;
            invalid_provision_refuses_managed(account, &data)?;
        }
        println!("{} fake PTY, resize, hook, MCP, transcript, resume and helper passed", provider.as_str());
    }
    #[cfg(target_os = "linux")]
    if let Some(work) = crate::environments::guard::configure_fake_volume(stage)? {
        verify_guard(&accounts, work.to_str().ok_or("guard work path is not UTF-8")?, &guard_asks)?;
    }
    Ok(())
}

pub(super) fn wrong_mcp_token_is_refused(url: &str) -> Result<()> {
    match interactive::mcp_list(url, "0000000000000000000000000000000000000000", "not-admitted") {
        Err(e) if e.to_string() == "Luna MCP HTTP 401" => Ok(()),
        _ => Err("the hub did not refuse the wrong MCP token".into()),
    }
}
