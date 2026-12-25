//! The live suite: helpers run on the real CLIs, signed in to real accounts,
//! through the path `luna_session_spawn` takes — `agents::spawn`,
//! `background::start` and `command_for`, the CLI's headless mode, Luna's
//! MCP server on the hub — and read back as `luna_session_wait` reads them. What the
//! deterministic tests stand in for with fixtures (a CLI's stream, the flags
//! it accepts, its MCP client) is the CLI's own here, so a CLI release that
//! changes any of it shows.
//!
//! Every test is ignored, and does anything only when run with `--ignored` and
//! `LUNA_LIVE=1` (scripts/live-tests.ps1 does both): a turn spends the
//! account's quota, needs the network and a login, and its words are a
//! model's, so this never runs in CI (docs/testing.md). The accounts are
//! named by LUNA_LIVE_CLAUDE_ACCOUNT and LUNA_LIVE_CODEX_ACCOUNT, and must be
//! throwaway copies in a checkout's test-build/accounts (scripts/test-accounts.ps1)
//! reached through no link: the CLI writes into its account folder, and a
//! refresh of its login there can sign out the account it was copied from.
//!
//! Each test's ignore reason says what it needs, and the script picks by it:
//! `live: signed in` runs only on a signed-in account, `live: no sign-in` also
//! without one.
//!
//! Run from its own folder (test-build/live-tests), the test executable's data
//! dir is that folder: its hub, settings and helper records share nothing with
//! a test build running beside it. No managed CLI is there, so the CLI is the
//! one the script resolved and names by its full path (cli.rs `live_cli`): the
//! test build's managed copy, or else the one on PATH.

use crate::provider::Provider;
use serde_json::{json, Value};
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};

/// The Codex the live suite runs by hand (`codex sandbox`), as its sessions
/// start it (cli.rs `launch`).
fn live_codex() -> PathBuf {
    crate::cli::binary(Provider::Codex)
        .or_else(|| crate::cli::live_cli(Provider::Codex))
        .expect("no Codex: run the live suite through scripts/live-tests.ps1, which sets LUNA_LIVE_CODEX_CLI")
}
use std::time::{Duration, Instant};

/// How long one test waits on its helper's turn, unless LUNA_LIVE_TIMEOUT_S
/// says otherwise: a one-line answer takes seconds, and a CLI that has not
/// answered in this has a problem worth failing on.
const TIME_BOX: Duration = Duration::from_secs(240);

/// A test account as the environment names it, checked.
struct Live {
    provider: Provider,
    /// Its folder: `<test-build>/accounts/<anthropic|openai>/<name>`.
    account: PathBuf,
    name: String,
    test_build: PathBuf,
}

/// The account for `provider`, or None when LUNA_LIVE is not 1: the test then
/// does nothing, so `--include-ignored` alone never spends a token. Set, a
/// missing or wrong account is a failure, not a skip.
fn live(provider: Provider) -> Option<Live> {
    if std::env::var("LUNA_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: LUNA_LIVE is not 1");
        return None;
    }
    let var = match provider {
        Provider::Claude => "LUNA_LIVE_CLAUDE_ACCOUNT",
        Provider::Codex => "LUNA_LIVE_CODEX_ACCOUNT",
    };
    // Said before any CLI is reached, though every start would refuse anyway
    // (elevation.rs): a terminal run as administrator runs the suite so too.
    if let Some(why) = crate::elevation::refusal() {
        panic!("the live suite runs no CLI from here: {why}");
    }
    let path = std::env::var(var)
        .unwrap_or_else(|_| panic!("LUNA_LIVE=1 needs {var}: an account folder in test-build/accounts/{}", provider.accounts_dir()));
    Some(test_account(provider, Path::new(&path)).unwrap_or_else(|e| panic!("{var}: {e}")))
}

/// `path` as a test account of `provider`: absolute, with no `..`, laid out as
/// `.../test-build/accounts/<provider's folder>/<name>`, and no link on the way
/// from test-build down, which could lead the CLI's writes to a real account.
fn test_account(provider: Provider, path: &Path) -> Result<Live, String> {
    let shown = path.display();
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err(format!("{shown} is not an absolute path without . or .."));
    }
    let named = |p: &Path, want: &str| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(want));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| format!("{shown} names no account"))?;
    let provider_dir = path.parent().filter(|p| named(p, provider.accounts_dir()));
    let accounts = provider_dir.and_then(Path::parent).filter(|p| named(p, "accounts"));
    let test_build = accounts.and_then(Path::parent).filter(|p| named(p, "test-build"));
    let (Some(provider_dir), Some(accounts), Some(test_build)) = (provider_dir, accounts, test_build) else {
        return Err(format!("{shown} is not in test-build/accounts/{}: only a throwaway test account is used", provider.accounts_dir()));
    };
    for p in [test_build, accounts, provider_dir, path] {
        let meta = std::fs::symlink_metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
        if is_link(&meta) {
            return Err(format!("{} is a junction or symlink: a test account is a folder of its own", p.display()));
        }
        if !meta.is_dir() {
            return Err(format!("{} is not a folder", p.display()));
        }
    }
    Ok(Live { provider, account: path.to_path_buf(), name, test_build: test_build.to_path_buf() })
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // A junction is a reparse point too, whatever std calls it.
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn time_box() -> Duration {
    std::env::var("LUNA_LIVE_TIMEOUT_S").ok().and_then(|s| s.parse().ok()).map_or(TIME_BOX, Duration::from_secs)
}

impl Live {
    /// Luna set up as a core would be for a spawn: the hub listening, and the
    /// accounts read from this account's test-build/accounts.
    fn luna(&self) {
        crate::hub::start();
        let root = self.account.parent().and_then(Path::parent).expect("checked in test_account");
        crate::settings::update(|s| {
            s.accounts_root = Some(root.to_string_lossy().into_owned());
        })
        .expect("the live data dir's settings");
        let listed = crate::accounts::list_accounts().unwrap_or_default();
        assert!(
            listed.iter().any(|a| a.provider == self.provider && a.name == self.name),
            "Luna does not list {} among its accounts",
            self.account.display()
        );
    }

    /// A project folder of its own for one test, outside the data dir (a
    /// helper is refused there): test-build/live-work/<id>.
    fn work_folder(&self, id: &str) -> String {
        let dir = self.test_build.join("live-work").join(id);
        std::fs::create_dir_all(&dir).expect("the work folder");
        dir.to_string_lossy().into_owned()
    }

    /// A project folder with no git anywhere up its tree, for the tests of a folder
    /// outside a repository: in the system's temp folder, as this checkout's
    /// test-build/ is itself inside one (a test's own scratch, never Luna's
    /// data). A temp folder under a repository would make the test prove
    /// nothing, so it fails rather than runs.
    fn plain_folder(&self, id: &str) -> String {
        let dir = std::env::temp_dir().join(format!("luna-live-plain-{id}"));
        std::fs::create_dir_all(&dir).expect("the plain folder");
        let repo = dir.ancestors().find(|d| d.join(".git").exists());
        assert!(repo.is_none(), "{} is in a git repository ({}): set TEMP to a folder outside any", dir.display(), repo.unwrap().display());
        assert!(!crate::pty::folder::in_git_repository(&dir));
        dir.to_string_lossy().into_owned()
    }

    /// A registered session to spawn from, in `settings`' mode, with tools,
    /// and in a turn as far as the agent layer can tell: a `wait` lets go once
    /// its caller is no live session (agents/ask.rs `live`). A helper with no
    /// process stands in, as in the agent layer's own tests. It counts as
    /// unrestricted, so that what a test allows waits for no operator.
    fn caller(&self, folder: &str, mut settings: Value) -> String {
        settings[crate::agents::authority::UNRESTRICTED] = json!(true);
        let id = format!("live-caller-{}", crate::background::mint_id());
        let account = self.account.to_string_lossy();
        crate::agents::register(&id, self.provider, folder, &account, None, true, settings);
        crate::background::test_helper(&id, &account, None, true);
        id
    }

    /// A spawn as `luna_session_spawn` would take it, on this account, at low effort,
    /// kept until the test deletes it. The model is the account's default
    /// unless LUNA_LIVE_CLAUDE_MODEL / LUNA_LIVE_CODEX_MODEL names one.
    fn arguments(&self, folder: &str, prompt: &str, extra: Value) -> Value {
        let model_var = match self.provider {
            Provider::Claude => "LUNA_LIVE_CLAUDE_MODEL",
            Provider::Codex => "LUNA_LIVE_CODEX_MODEL",
        };
        let mut v = json!({
            "provider": self.provider.as_str(),
            "account": self.name,
            "folder": folder,
            "prompt": prompt,
            "name": "live test",
            "effort": "low",
            "autoDelete": false,
        });
        if let Ok(model) = std::env::var(model_var) {
            v["model"] = json!(model);
        }
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        v
    }
}

/// A caller in its provider's lowest asking mode, and that mode for the
/// helper, named rather than left to the account's settings.
fn modest(provider: Provider) -> (Value, Value) {
    match provider {
        Provider::Claude => (json!({ "permissionMode": "default" }), json!({ "permissionMode": "default" })),
        Provider::Codex => (json!({ "sandbox": "read-only", "approval": "never" }), json!({ "sandbox": "read-only" })),
    }
}

/// A word the model can only have from this test's prompt.
fn nonce() -> String {
    format!("LUNA-LIVE-{}", crate::agents::mint()[..8].to_uppercase())
}

/// The helper and its caller go when the test does, passed or not.
struct Spawned {
    caller: String,
    id: String,
    folder: String,
    result: Value,
}

impl Drop for Spawned {
    fn drop(&mut self) {
        // Its own helpers too (a lead's): removed before it, which would pass
        // them up to its caller rather than take them along.
        let mut ids: Vec<String> =
            crate::agents::session_list(&self.caller, &crate::agents::SessionQuery { limit: Some(200), ..Default::default() })
                .expect("live helpers")
                .sessions
                .into_iter()
                .map(|s| s.id)
                .collect();
        ids.retain(|id| *id != self.id);
        ids.push(self.id.clone());
        for id in ids {
            let _ = crate::agents::kill(&self.caller, &id);
            if let Err(e) = crate::agents::delete(&self.caller, &id) {
                eprintln!("could not delete live helper {id}: {e}");
            }
        }
        crate::background::gone_for_test(&self.caller);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// What the turn showed while it ran, sampled as the power rules and
/// `luna_session_list` sample it, and what `luna_session_wait` then gave back.
struct Turn {
    states: Vec<crate::activity::Turn>,
    outcome: &'static str,
    turns_ended: u32,
    reply: Option<String>,
    failed: Option<String>,
    screen: Option<String>,
}

/// Waits out the first turn of `s` within the time box, noting each change
/// of its turn state on the way.
fn first_turn(s: &Spawned) -> Turn {
    let deadline = Instant::now() + time_box();
    let mut states = Vec::new();
    loop {
        let t = crate::activity::turn_state(&s.id).expect("the helper is known");
        if states.last() != Some(&t.turn) {
            states.push(t.turn);
        }
        if t.turns_ended >= 1 {
            break;
        }
        assert!(Instant::now() < deadline, "no turn ended within {:?}; went through {states:?}", time_box());
        std::thread::sleep(Duration::from_millis(100));
    }
    let call = crate::mcp::Call::new();
    let w = crate::agents::wait(&s.caller, &s.id, "turn_done", 30, Some(0), None, &call).expect("luna_session_wait on the helper");
    Turn { states, outcome: w.outcome, turns_ended: w.turns_ended, reply: w.reply, failed: w.failed, screen: w.screen }
}

fn spawn(live: &Live, extra: Value, prompt: &str) -> Spawned {
    live.luna();
    let id = crate::background::mint_id();
    let folder = live.work_folder(&id);
    spawn_in(live, folder, extra, prompt)
}

/// `spawn` in a folder with no git (`Live::plain_folder`).
fn spawn_plain(live: &Live, extra: Value, prompt: &str) -> Spawned {
    live.luna();
    let id = crate::background::mint_id();
    let folder = live.plain_folder(&id);
    spawn_in(live, folder, extra, prompt)
}

fn spawn_in(live: &Live, folder: String, extra: Value, prompt: &str) -> Spawned {
    let (caller_mode, helper_mode) = modest(live.provider);
    let caller = live.caller(&folder, caller_mode);
    let mut extra = extra;
    for (k, v) in helper_mode.as_object().into_iter().flatten() {
        extra[k] = v.clone();
    }
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "luna_session_spawn", "arguments": live.arguments(&folder, prompt, extra) }
    });
    let response = crate::mcp::handle(&caller, &req.to_string()).expect("spawn response");
    let result = &response["result"];
    assert_ne!(result["isError"], true, "{response}");
    let spawned: Value = serde_json::from_str(result["content"][0]["text"].as_str().expect("spawn result")).unwrap();
    let id = spawned["id"].as_str().expect("helper id").to_string();
    assert!(crate::background::has(&id), "a helper runs in the background");
    assert!(spawned["settings"].get("budgetPct").is_none() && spawned["settings"].get("budgetTokens").is_none());
    Spawned { caller, id, folder, result: spawned }
}

/// A turn on the real CLI ends with the answer asked for, and on the way its
/// stream says what Luna reads off it: the conversation's id, the model, the
/// turn busy and then over.
fn a_turn_completes_with_an_answer(provider: Provider, plain: bool) {
    let Some(live) = live(provider) else { return };
    let word = nonce();
    let prompt = format!("Reply with exactly this word and nothing else, using no tools: {word}");
    let s = if plain { spawn_plain(&live, json!({}), &prompt) } else { spawn(&live, json!({}), &prompt) };
    let w = first_turn(&s);
    assert_eq!(w.outcome, "turn_done", "{:?} {:?}", w.failed, w.screen);
    assert!(w.failed.is_none(), "the turn failed: {:?}; screen: {:?}", w.failed, w.screen);
    assert_eq!(w.turns_ended, 1);
    let reply = w.reply.as_deref().unwrap_or_default();
    assert!(reply.contains(&word), "the reply does not carry {word}: {reply:?}");

    use crate::activity::Turn::{Busy, Idle};
    assert_eq!(w.states.first(), Some(&Busy), "a spawn is a turn under way: {:?}", w.states);
    assert_eq!(w.states.last(), Some(&Idle), "and over once it has ended: {:?}", w.states);
    assert!(crate::background::session_id(&s.id).is_some(), "the stream named the conversation");
    let signs = crate::background::signs(&s.id).expect("the helper's signs");
    assert!(signs.resolved_model.is_some(), "the stream named the model it ran on");
    assert!(crate::background::transcript(&s.id).is_some_and(|p| p.is_file()), "the CLI's transcript is on disk");
    if plain {
        assert!(!Path::new(&s.folder).join(".git").exists(), "nothing made a repository of the folder");
    }
}

/// A helper with tools reaches Luna's MCP server on the token in its
/// environment: the hub took the call as this helper's, and the answer came
/// back to the model, which then said the word.
fn an_mcp_call_authenticates(provider: Provider) {
    let Some(live) = live(provider) else { return };
    let word = nonce();
    let s = spawn(
        &live,
        json!({ "tools": true }),
        &format!(
            "Call the luna_session_list tool from the luna MCP server once, with no arguments. Then reply with exactly this word \
             and nothing else: {word}"
        ),
    );
    let w = first_turn(&s);
    assert!(w.failed.is_none(), "the turn failed: {:?}; screen: {:?}", w.failed, w.screen);
    assert!(w.reply.as_deref().unwrap_or_default().contains(&word), "reply: {:?}", w.reply);
    // mcp.rs logs every call under the session its token named, after the
    // hub has taken the token: a call refused at the door logs nothing.
    let log = std::fs::read_to_string(crate::log::path()).unwrap_or_default();
    let call = log.lines().find(|l| l.contains("[mcp]") && l.contains(&s.id) && l.contains(" luna_session_list "));
    let call = call.unwrap_or_else(|| panic!("no luna_session_list call from {} in {}", s.id, crate::log::path().display()));
    assert!(!call.contains(" failed in "), "{call}");
}

#[test]
#[ignore = "live: signed in"]
fn claude_a_turn_completes_with_an_answer() {
    a_turn_completes_with_an_answer(Provider::Claude, false);
}

#[test]
#[ignore = "live: signed in"]
fn codex_a_turn_completes_with_an_answer() {
    a_turn_completes_with_an_answer(Provider::Codex, false);
}

#[test]
#[ignore = "live: signed in"]
fn claude_a_helper_answers_in_a_folder_without_git() {
    a_turn_completes_with_an_answer(Provider::Claude, true);
}

#[test]
#[ignore = "live: signed in"]
fn codex_a_helper_answers_in_a_folder_without_git() {
    a_turn_completes_with_an_answer(Provider::Codex, true);
}

fn a_spawn_accepts_retired_context_options(provider: Provider) {
    let Some(live) = live(provider) else { return };
    let _helper = spawn(&live, json!({ "budgetPct": 101, "budgetTokens": 0 }), "Reply with OK.");
}

#[test]
#[ignore = "live: signed in"]
fn claude_a_spawn_accepts_retired_context_options() {
    a_spawn_accepts_retired_context_options(Provider::Claude);
}

#[test]
#[ignore = "live: signed in"]
fn codex_a_spawn_accepts_retired_context_options() {
    a_spawn_accepts_retired_context_options(Provider::Codex);
}

/// A lead (a helper with Luna's tools) in a folder with no git spawns a
/// helper of its own through the MCP server, waits for its answer and reports
/// it: the helper starts in the lead's folder, as a spawn with none named
/// does, and neither CLI asks for a repository. The spawn follows the lead's
/// approval policy, which asks here (Claude Code's `default`, Codex's
/// `on-request`): the ask is held for the lead's caller, whose `allow` lets
/// the helper start.
fn a_lead_gets_its_helpers_answer_in_a_folder_without_git(provider: Provider) {
    let Some(live) = live(provider) else { return };
    let (mine, theirs) = (nonce(), nonce());
    let (model_var, extra) = match provider {
        Provider::Claude => ("LUNA_LIVE_CLAUDE_MODEL", json!({ "tools": true })),
        Provider::Codex => ("LUNA_LIVE_CODEX_MODEL", json!({ "tools": true, "approval": "on-request" })),
    };
    let model = std::env::var(model_var).map(|m| format!(" and model \"{m}\"")).unwrap_or_default();
    let lead = spawn_plain(
        &live,
        extra,
        &format!(
            "Use the luna MCP server's tools, in this order. First call luna_session_spawn once, with prompt \"Reply with exactly \
             this word and nothing else, using no tools: {theirs}\", effort \"low\"{model}. Then call luna_session_wait on the id \
             it returns, until turn_done, so that you have its reply. Then reply with exactly these two words and nothing else: \
             {mine} followed by the word your helper replied."
        ),
    );
    wait_for("the lead's ask to start its helper", || crate::background::ask(&lead.id).is_some());
    let ask = crate::background::ask(&lead.id).unwrap();
    assert_eq!(ask.kind, "permission", "{ask:?}");
    assert!(ask.tool.as_deref().is_some_and(|t| t.ends_with("luna_session_spawn")), "{ask:?}");
    crate::agents::answer(&lead.caller, &lead.id, ask.id.as_deref(), &[], Some(true), None, false).expect("luna_session_answer");
    let w = first_turn(&lead);
    assert!(w.failed.is_none(), "the lead's turn failed: {:?}; screen: {:?}", w.failed, w.screen);
    let reply = w.reply.as_deref().unwrap_or_default();
    assert!(reply.contains(&mine) && reply.contains(&theirs), "the lead's reply lacks {mine} or its helper's {theirs}: {reply:?}");

    // The helper is the lead's, was in its folder, and had its own turn.
    let children = crate::agents::session_list(&lead.id, &Default::default()).expect("live helpers");
    let child = children.sessions.first().expect("the lead's own helper");
    assert!(child.turns_ended >= 1, "the lead's helper ended no turn");
    let log = std::fs::read_to_string(crate::log::path()).unwrap_or_default();
    for tool in ["luna_session_spawn", "luna_session_wait"] {
        let call = log.lines().find(|l| l.contains("[mcp]") && l.contains(&lead.id) && l.contains(&format!(" {tool} ")));
        let call = call.unwrap_or_else(|| panic!("no {tool} call from the lead {} in {}", lead.id, crate::log::path().display()));
        assert!(!call.contains(" failed in "), "{call}");
    }
    assert!(!Path::new(&lead.folder).join(".git").exists(), "nothing made a repository of the folder");
}

#[test]
#[ignore = "live: signed in"]
fn claude_a_lead_gets_its_helpers_answer_in_a_folder_without_git() {
    a_lead_gets_its_helpers_answer_in_a_folder_without_git(Provider::Claude);
}

#[test]
#[ignore = "live: signed in"]
fn codex_a_lead_gets_its_helpers_answer_in_a_folder_without_git() {
    a_lead_gets_its_helpers_answer_in_a_folder_without_git(Provider::Codex);
}

/// The letters and digits of `text` alone, in one case.
fn bare(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase).collect()
}

/// The words on a CLI's screen, which is ready once they have stood for a few
/// seconds. Not its other characters: in December Claude Code has snow fall
/// over an empty chat for a minute and a half (2.1.358, seen).
#[derive(Default)]
struct Words(Option<(String, Instant)>);

impl Words {
    fn settled(&mut self, screen: &str) -> bool {
        let now = bare(screen);
        match &self.0 {
            Some((words, since)) if *words == now => !now.is_empty() && since.elapsed() > Duration::from_secs(4),
            _ => {
                self.0 = Some((now, Instant::now()));
                false
            }
        }
    }
}

#[test]
fn a_screen_is_settled_once_its_words_are() {
    let mut words = Words::default();
    let age = |words: &mut Words| words.0.as_mut().unwrap().1 -= Duration::from_secs(5);
    assert!(!words.settled(""));
    age(&mut words);
    assert!(!words.settled(" * "), "nothing on it yet");
    assert!(!words.settled("\u{2801}  Claude Code *\n> "));
    assert!(!words.settled("Claude Code\n> "), "not for long");
    age(&mut words);
    assert!(words.settled("  Claude \u{2804} Code\n>   \u{273b}"), "snow is no word");
    assert!(!words.settled("Claude Code\n1 notice\n>"));
}

/// A fresh chat has just one turn. Either CLI can mark its final answer in
/// the transcript before the hub hears Stop, or flush the text after Stop.
#[derive(Default)]
struct ChatTurn {
    submitted: bool,
    ended: Option<Instant>,
    failed: bool,
    reply: Option<String>,
    last_text: Option<String>,
}

impl ChatTurn {
    fn hook(&mut self, event: &str) {
        match event {
            "UserPromptSubmit" => self.submitted = true,
            "Stop" | "StopFailure" | "Interrupt" => {
                self.submitted = true;
                self.failed |= event == "StopFailure";
                self.ended.get_or_insert_with(Instant::now);
            }
            _ => {}
        }
    }

    fn observe(&mut self, id: &str, provider: Provider) {
        {
            let heard = crate::hub::HEARD.lock().unwrap_or_else(|e| e.into_inner());
            for (_, event) in heard.iter().filter(|(chat, _)| chat == id) {
                self.hook(event);
            }
        }
        let Some(path) = crate::agents::chat_transcript(id) else { return };
        let messages = match provider {
            Provider::Claude => crate::claude::session::messages_from(&path, 0, false).0,
            Provider::Codex => crate::codex::session::messages_from(&path, 0).0,
        };
        self.read(&messages);
        // Claude's transcript reader leaves synthetic API errors out of the conversation.
        if self.failed && provider == Provider::Claude {
            if let Some(error) = crate::claude::session::api_error_of(&path) {
                self.reply = Some(error);
            }
        }
    }

    fn read(&mut self, messages: &[crate::agents::Message]) {
        self.submitted |= messages.iter().any(|m| m.role == "user");
        for message in messages.iter().filter(|m| m.role == "assistant" && !m.text.trim().is_empty()) {
            self.submitted = true;
            self.last_text = Some(message.text.trim().to_owned());
            if message.final_answer {
                self.ended.get_or_insert_with(Instant::now);
                self.reply.clone_from(&self.last_text);
            }
        }
    }

    fn check(&self, expected: &str, screen: &str, expired: bool) -> Result<bool, String> {
        // Stop can precede the final text. Until then the last message may be Codex commentary.
        let settled = self.ended.is_some_and(|at| at.elapsed() >= Duration::from_secs(5));
        let expired = expired || settled;
        let fallback = if settled { self.last_text.as_deref() } else { None };
        let reply = self.reply.as_deref().or(fallback);
        if self.failed {
            return match reply {
                Some(text) => Err(format!("the turn failed: {text:?}")),
                None if expired => Err("the turn failed (StopFailure)".into()),
                None => Ok(false),
            };
        }
        // How the model writes the answer is its own: in quotes or bold, with a
        // space between the halves, in a sentence. The halves as the prompt has
        // them, with words between, are still not the answer.
        let has = |text: &str| bare(text).contains(&bare(expected));
        match reply {
            Some(text) if !has(text) => Err(format!("wrong answer: got {text:?}, expected {expected:?}")),
            Some(_) if has(screen) => Ok(true),
            Some(_) if expired => Err(format!("the reply {expected:?} never appeared on screen")),
            None if expired && !self.submitted => Err("the prompt was not submitted".into()),
            None if expired => Err("the prompt was submitted but there was no reply".into()),
            _ => Ok(false),
        }
    }
}

#[test]
fn chat_failures_distinguish_submission_reply_and_display() {
    let mut turn = ChatTurn::default();
    let expected = "3739AC35";
    assert!(turn.check(expected, "", true).unwrap_err().contains("not submitted"));
    turn.hook("UserPromptSubmit");
    assert!(turn.check(expected, "", true).unwrap_err().contains("no reply"));
    turn.hook("Stop");
    assert_eq!(turn.check(expected, "", false), Ok(false));
    let claude = br#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"8382RN73AC"}]}}
"#;
    let codex = br#"{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"8382RN73AC"}]}}
"#;
    for messages in [crate::claude::session::messages_in(claude, 0, false).0, crate::codex::session::messages_in(codex).0] {
        let mut completed = ChatTurn::default();
        completed.read(&messages);
        assert!(completed.check(expected, "", false).unwrap_err().contains("\"8382RN73AC\""));
    }
    turn.reply = Some(expected.into());
    assert_eq!(turn.check(expected, "", false), Ok(false));
    assert!(turn.check(expected, "", true).unwrap_err().contains("screen"));
    assert_eq!(turn.check(expected, expected, false), Ok(true));
}

#[test]
fn chat_waits_past_commentary_and_accepts_a_formatted_answer() {
    let mut turn = ChatTurn::default();
    turn.hook("Stop");
    let codex = br#"{"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"I'll answer directly."}]}}
"#;
    let (mut messages, _) = crate::codex::session::messages_in(codex);
    turn.read(&messages);
    assert_eq!(turn.check("3739AC35", "", false), Ok(false));
    turn.ended = Some(Instant::now() - Duration::from_secs(6));
    assert!(turn.check("3739AC35", "", false).unwrap_err().contains("I'll answer directly."));
    turn.ended = Some(Instant::now());
    let mut answer = messages[0].clone();
    answer.final_answer = true;
    messages.push(answer);
    let screen = "> Reply only with 3739 followed immediately by AC35, no spaces, no tools.";
    for text in ["3739AC35.", "`3739AC35`", "\"3739AC35\"", "'3739AC35'.", "3739 AC35", "**3739**AC35", "The answer: 3739ac35"] {
        messages[1].text = text.into();
        turn.read(&messages);
        assert_eq!(turn.check("3739AC35", screen, false), Ok(false), "the prompt's echo is not the answer");
        assert_eq!(turn.check("3739AC35", &format!("{screen}\n\n● {text}"), false), Ok(true), "{text}");
    }
    for text in ["3739 followed immediately by AC35", "AC353739", "3739AC3", "I can't do that."] {
        messages[1].text = text.into();
        turn.read(&messages);
        assert!(turn.check("3739AC35", screen, false).unwrap_err().contains("wrong answer"), "{text}");
    }
}

#[test]
fn chat_reports_a_failed_turn_with_its_error() {
    let mut turn = ChatTurn::default();
    turn.hook("StopFailure");
    assert_eq!(turn.check("3739AC35", "", false), Ok(false));
    turn.reply = Some("API Error: usage limit".into());
    assert_eq!(turn.check("3739AC35", "", false), Err("the turn failed: \"API Error: usage limit\"".into()));
}

/// A chat, started as the window starts one (`ensure_*_session`: the CLI's own
/// terminal UI in a pseudo-console, no window needed), in a folder with no git:
/// the CLI stays up, and a prompt typed into it is answered on its screen.
/// The typed prompt keeps the two halves of the answer apart so its echo
/// cannot pass. The folder is trusted first, as the person's trust box does,
/// so no trust dialog stands between the start and the prompt.
fn a_chat_runs_in_a_folder_without_git(provider: Provider) {
    let Some(live) = live(provider) else { return };
    live.luna();
    let id = format!("live-chat-{}", crate::background::mint_id());
    let folder = live.plain_folder(&id);
    let account = live.account.to_string_lossy().into_owned();
    let model_var = match provider {
        Provider::Claude => "LUNA_LIVE_CLAUDE_MODEL",
        Provider::Codex => "LUNA_LIVE_CODEX_MODEL",
    };
    let model = std::env::var(model_var).ok();
    let started = match provider {
        Provider::Claude => {
            crate::claude::trust::trust_folder(&account, &folder).expect("trusting the folder in the throwaway account");
            crate::runtime::block_on(crate::pty::ensure_claude_session(
                None,
                id.clone(),
                folder.clone(),
                account.clone(),
                model.unwrap_or_else(|| "haiku".into()),
                "low".into(),
                "default".into(),
                false,
                None,
                None,
                Some(false),
                None,
                None,
                None,
                None,
                None,
            ))
        }
        Provider::Codex => crate::runtime::block_on(crate::pty::ensure_codex_session(
            None,
            id.clone(),
            folder.clone(),
            account.clone(),
            model,
            "low".into(),
            "never".into(),
            "read-only".into(),
            Some(false),
            None,
            false,
            Some(false),
            None,
            None,
            None,
            None,
            crate::codex::trust::project_trust(&folder),
            None,
        )),
    };
    struct Chat(String, String);
    impl Drop for Chat {
        fn drop(&mut self) {
            crate::pty::manager().delete(&self.0);
            crate::agents::forget(&self.0);
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    let _chat = Chat(id.clone(), folder.clone());
    started.expect("a chat starts in a folder with no git");

    let pty = crate::pty::manager();
    let deadline = Instant::now() + time_box();
    let screen = || pty.screen(&id).unwrap_or_default();
    let mut words = Words::default();
    while !words.settled(&screen()) {
        assert!(pty.alive(&id), "the CLI exited in a folder with no git; its screen: {}", screen());
        assert!(Instant::now() < deadline, "the chat never settled; its screen: {}", screen());
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(!screen().to_lowercase().contains("not a git repo"), "the CLI complains of no repository: {}", screen());

    // Letters that are no hex digits: a model asked for `2835` and `FFFD` wrote
    // the character U+FFFD.
    let expected: String = nonce().replace("LUNA-LIVE-", "").bytes().map(|b| char::from(b'G' + b % 20)).collect();
    let (first, second) = expected.split_at(4);
    let typed = format!("Reply only with {first} followed immediately by {second}, no spaces, no tools.");
    pty.write(&id, typed.as_bytes()).expect("typing into the chat");
    std::thread::sleep(Duration::from_secs(1));
    pty.write(&id, b"\r").expect("sending it");
    let sent = Instant::now();
    let mut turn = ChatTurn::default();
    let reply_timeout = time_box().min(Duration::from_secs(120));
    loop {
        turn.observe(&id, provider);
        let expired = Instant::now() >= deadline
            || (!turn.submitted && sent.elapsed() >= Duration::from_secs(15))
            || (turn.ended.is_none() && sent.elapsed() >= reply_timeout);
        let now = screen();
        if turn.check(&expected, &now, expired).unwrap_or_else(|why| panic!("{why}; its screen: {now}")) {
            break;
        }
        assert!(pty.alive(&id), "the CLI exited; its screen: {now}");
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(!Path::new(&folder).join(".git").exists(), "nothing made a repository of the folder");
}

#[test]
#[ignore = "live: signed in"]
fn claude_a_chat_runs_in_a_folder_without_git() {
    a_chat_runs_in_a_folder_without_git(Provider::Claude);
}

#[test]
#[ignore = "live: signed in"]
fn codex_a_chat_runs_in_a_folder_without_git() {
    a_chat_runs_in_a_folder_without_git(Provider::Codex);
}

/// Luna's word on whether Claude Code asks "Trust this folder?" against the
/// dialog itself, which only the CLI can show: its rule is nowhere to be read
/// (claude/trust/rule.rs). Offline, on an invented key: the CLI asks about the
/// key once it has nothing to ask about the folder.
#[test]
#[ignore = "live: no sign-in; a config and folders of its own"]
fn claude_asks_about_trust_where_luna_says_it_does() {
    use luna_window::dto::ClaudeTrust;
    let Some(live) = live(Provider::Claude) else { return };
    let base = live.plain_folder(&format!("trust-{}", nonce()));
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let base = Gone(base.into());
    let write = |rel: &str, text: &str| {
        let file = base.0.join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    let at = |rel: &str| base.0.join(rel).components().collect::<PathBuf>();
    std::fs::create_dir_all(at("plain/sub")).unwrap();
    std::fs::create_dir_all(at("plain/stop/.git")).unwrap();
    crate::checkout::link_dir(&at("link"), &at("plain/sub"));
    write("repo/.git/HEAD", "ref: refs/heads/main\n");
    write("repo/.git/worktrees/wt/commondir", "../..\n");
    write("repo/.git/worktrees/wt/HEAD", "ref: refs/heads/wt\n");
    write("repo/.git/worktrees/wt/gitdir", &at("wt/.git").to_string_lossy());
    write("wt/.git", &format!("gitdir: {}\n", at("repo/.git/worktrees/wt").display()));
    let mark = |folder: PathBuf| folder.to_string_lossy().replace('\\', if cfg!(windows) { "/" } else { "\\" });
    let through = |rel| ClaudeTrust::Through(mark(at(rel)));
    let cases = [
        ("plain/sub", "plain", through("plain")),
        ("plain/stop", "plain", ClaudeTrust::Asks),
        ("plain", "plain/sub", ClaudeTrust::Asks),
        ("link", "plain", through("plain")),
        ("link", "link", ClaudeTrust::Asks),
        ("wt", "repo", through("repo")),
    ];
    std::thread::scope(|all| {
        for (i, (start, marked, expected)) in cases.into_iter().enumerate() {
            let account = at(&format!("account-{i}"));
            let projects = json!({ mark(at(marked)): { "hasTrustDialogAccepted": true } });
            let config = json!({ "hasCompletedOnboarding": true, "theme": "dark", "projects": projects });
            write(&format!("account-{i}/.claude.json"), &config.to_string());
            let start = at(start);
            all.spawn(move || {
                let said = crate::claude::trust::folder_trust(&account.to_string_lossy(), &start.to_string_lossy()).unwrap();
                assert_eq!(said, expected, "Luna on {} with {marked} marked", start.display());
                assert_eq!(asks_for_trust(&start, &account), !said.trusted(), "{} with {marked} marked", start.display());
            });
        }
    });
}

/// Starts the CLI in `folder` and says whether its first question is about
/// trust.
fn asks_for_trust(folder: &Path, account: &Path) -> bool {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    let cli = crate::cli::binary(Provider::Claude).or_else(|| crate::cli::live_cli(Provider::Claude)).expect("no Claude Code");
    let pty = native_pty_system().openpty(PtySize { rows: 40, cols: 200, pixel_width: 0, pixel_height: 0 }).unwrap();
    let mut cmd = CommandBuilder::new(cli);
    // Nothing of the session this may run in, nor of the person's.
    cmd.env_clear();
    for name in ["PATH", "PATHEXT", "SystemRoot", "SystemDrive", "windir", "ComSpec"] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "CLAUDE_CONFIG_DIR"] {
        cmd.env(name, account);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("ANTHROPIC_API_KEY", "sk-ant-invented");
    cmd.env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9");
    cmd.env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    cmd.cwd(folder);
    let mut child = pty.slave.spawn_command(cmd).unwrap();
    let (mut reader, mut writer) = (pty.master.try_clone_reader().unwrap(), pty.master.take_writer().unwrap());
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = [0; 16 << 10];
        while let Ok(n @ 1..) = reader.read(&mut bytes) {
            if tell.send(bytes[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut screen = vt100::Parser::new(40.try_into().unwrap(), 200.try_into().unwrap(), 0);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut asked = None;
    while asked.is_none() && Instant::now() < deadline {
        let Ok(bytes) = told.recv_timeout(Duration::from_millis(200)) else { continue };
        screen.process(&bytes);
        // The console waits for where the cursor is.
        if bytes.windows(4).any(|w| w == b"\x1b[6n") {
            writer.write_all(b"\x1b[1;1R").unwrap();
        }
        let text: String = screen.screen().contents().split_whitespace().collect();
        asked = if text.contains("Trustthis") || text.contains("Trustevery") {
            Some(true)
        } else {
            text.contains("customAPIkey").then_some(false)
        };
    }
    let _ = child.kill();
    let _ = child.wait();
    asked.unwrap_or_else(|| panic!("no question in {}: {}", folder.display(), screen.screen().contents()))
}

#[test]
#[ignore = "live: no sign-in; a throwaway Codex account"]
fn codex_project_hooks_run_in_a_chat_and_helper() {
    check_project_hooks(HookTrust::Settings);
}

#[test]
#[ignore = "live: no sign-in; temporarily trusts a project in a throwaway Codex account"]
fn codex_account_hook_trust_in_a_chat_and_helper() {
    check_project_hooks(HookTrust::Account);
}

#[test]
#[ignore = "live: no sign-in; temporarily trusts a main checkout in a throwaway Codex account"]
fn codex_account_hook_trust_in_a_linked_worktree() {
    check_project_hooks(HookTrust::Linked);
}

enum HookTrust {
    Settings,
    Account,
    Linked,
}

fn check_project_hooks(trust: HookTrust) {
    let Some(live) = live(Provider::Codex) else { return };
    live.luna();
    let id = format!("live-project-hooks-{}", crate::background::mint_id());
    let base = live.work_folder(&id);
    let main = Path::new(&base).join("main");
    std::fs::create_dir_all(main.join(".git")).unwrap();
    std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(main.join(".codex")).unwrap();
    let project = if matches!(trust, HookTrust::Linked) {
        let linked = Path::new(&base).join("linked");
        let admin = main.join(".git/worktrees/linked");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::create_dir_all(linked.join(".codex")).unwrap();
        std::fs::write(linked.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        std::fs::write(admin.join("gitdir"), format!("{}\n", linked.join(".git").display())).unwrap();
        std::fs::write(admin.join("HEAD"), "ref: refs/heads/linked\n").unwrap();
        linked
    } else {
        main.clone()
    };
    let folder = project.to_str().unwrap().to_owned();
    let write_hooks = |markers: &[&str]| {
        let hooks: Vec<_> = markers
            .iter()
            .map(|marker| {
                let command = if cfg!(windows) { format!(r#"cmd.exe /d /c "echo hook>{marker}""#) } else { format!("touch {marker}") };
                // With all the fields that Codex's hash takes in (0.178.0 and later).
                json!({"type":"command","command":command,"onFailure":"block","includeWorkspaceRoots":true,"additionalContextLimit":400})
            })
            .collect();
        std::fs::write(main.join(".codex/hooks.json"), json!({"hooks":{"UserPromptSubmit":[{"hooks":hooks}]}}).to_string()).unwrap();
    };
    let marker = project.join("project-hook-marker");
    let edited_marker = project.join("edited-project-hook-marker");
    let late_marker = project.join("late-project-hook-marker");
    write_hooks(&["project-hook-marker"]);
    let config = live.account.join("config.toml");
    let settings = crate::settings::get();
    struct Cleanup {
        id: String,
        base: String,
        roots: Vec<String>,
        trust: bool,
        original: Option<(PathBuf, Vec<u8>)>,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            crate::pty::manager().delete(&self.id);
            crate::agents::forget(&self.id);
            let _ = std::fs::remove_dir_all(&self.base);
            let _ = crate::settings::update(|s| {
                s.codex_trusted_roots = std::mem::take(&mut self.roots);
                s.trust_codex_hooks = self.trust;
            });
            if let Some((path, bytes)) = &self.original {
                crate::secret::write_private(path, bytes).expect("restore the throwaway account's config");
                assert!(std::fs::read(path).unwrap() == *bytes, "config changed during restoration");
            }
        }
    }
    let mut cleanup =
        Cleanup { id: id.clone(), base, roots: settings.codex_trusted_roots, trust: settings.trust_codex_hooks, original: None };
    let mut roots = Vec::new();
    if matches!(trust, HookTrust::Settings) {
        roots.push(folder.clone());
    } else {
        let original = crate::boundary::read_settings_file(&config, crate::boundary::SETTINGS_MAX).unwrap().expect("a plain config");
        let mut trusted = original.clone();
        cleanup.original = Some((config.clone(), original));
        let key = toml_edit::Key::new(main.to_str().unwrap());
        trusted.extend_from_slice(format!("\n[projects.{key}]\ntrust_level = 'trusted'\n").as_bytes());
        crate::secret::write_private(&config, &trusted).unwrap();
    }
    crate::settings::update(|s| {
        s.codex_trusted_roots = roots;
        s.trust_codex_hooks = true;
    })
    .unwrap();
    #[cfg(windows)]
    let launch_folder = crate::checkout::short_alias(&project)
        .and_then(|path| path.into_os_string().into_string().ok())
        .unwrap_or_else(|| folder.to_lowercase().replace('\\', "/"));
    #[cfg(not(windows))]
    let launch_folder = folder.clone();
    let account = live.account.to_string_lossy().into_owned();
    // Codex itself can update unrelated settings, such as TUI onboarding.
    let state = || {
        let doc = crate::codex::config::read(&config).expect("the account config");
        doc.get("hooks").and_then(|hooks| hooks.get("state")).map(ToString::to_string)
    };
    let before = state();
    let pty = crate::pty::manager();
    let wait_in_chat = |what, until: &dyn Fn() -> bool| {
        let deadline = Instant::now() + time_box();
        while !until() {
            assert!(pty.alive(&id) && Instant::now() < deadline, "{what} did not appear: {}", pty.screen(&id).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let start_chat = |resume| {
        crate::runtime::block_on(crate::pty::ensure_codex_session(
            None,
            id.clone(),
            launch_folder.clone(),
            account.clone(),
            std::env::var("LUNA_LIVE_CODEX_MODEL").ok(),
            "low".into(),
            "never".into(),
            "read-only".into(),
            Some(false),
            resume,
            false,
            Some(false),
            None,
            None,
            None,
            None,
            None,
            None,
        ))
        .expect("starting the chat");
    };
    let chat_turn = |resume| {
        start_chat(resume);
        wait_in_chat("the Codex composer", &|| pty.composer(&id).is_some());
        let typing = crate::power::typing().expect("typing into the test chat");
        pty.paste_in(&id, "Say hello.", &typing).unwrap();
        let prompt_visible = || pty.composer(&id).is_some_and(|c| c.text.contains("Say hello."));
        wait_in_chat("the typed prompt", &prompt_visible);
        std::thread::sleep(Duration::from_millis(400));
        pty.write_in(&id, b"\r", &typing).unwrap();
        drop(typing);
        std::thread::sleep(Duration::from_secs(3));
        if prompt_visible() {
            pty.write(&id, b"\r").unwrap();
        }
    };
    chat_turn(None);
    wait_in_chat("the chat's project hook marker", &|| marker.is_file());
    // The title can carry only a prefix. Resume by the rollout's full ID.
    let current_thread = || {
        let p = pty.probe(&id)?;
        crate::codex::session::current_thread_id(&crate::codex::session::Live {
            chat_id: &id,
            cwd: &p.cwd,
            spawned_at_ms: p.spawned_at_ms,
            resume: p.resume.as_deref(),
            account_path: &p.account_path,
        })
    };
    wait_in_chat("the saved thread", &|| current_thread().is_some());
    let chat_thread = current_thread().unwrap();
    crate::runtime::block_on(crate::pty::kill_session(None, id.clone())).unwrap();
    std::fs::remove_file(&marker).unwrap();
    write_hooks(&["edited-project-hook-marker", "late-project-hook-marker"]);
    chat_turn(Some(chat_thread.clone()));
    wait_in_chat("the edited and added chat hooks", &|| edited_marker.is_file() && late_marker.is_file());
    assert_eq!(current_thread(), Some(chat_thread));
    assert!(!marker.exists());
    eprintln!("The same Codex chat ran the edited and added hooks on resume");
    if matches!(trust, HookTrust::Account) {
        crate::runtime::block_on(crate::pty::kill_session(None, id.clone())).unwrap();
        crate::settings::set_trust_codex_hooks(false).unwrap();
        start_chat(None);
        wait_in_chat("the review dialog", &|| pty.screen(&id).is_some_and(|screen| screen.contains("Hooks need review")));
        eprintln!("With automatic trust off, Codex asked for review");
        crate::settings::set_trust_codex_hooks(true).unwrap();
    }
    pty.delete(&id);
    std::fs::remove_file(&edited_marker).unwrap();
    std::fs::remove_file(&late_marker).unwrap();
    write_hooks(&["project-hook-marker"]);
    let helper = spawn_in(&live, launch_folder, json!({"approval":"never"}), "Say hello.");
    assert!(helper.result.get("skippedProjectHooks").is_none());
    wait_for("the helper's project hook marker", || marker.is_file());
    // The marker comes before any model reply. Stop the turn so the test can
    // resume the thread even when its model endpoint is unreachable.
    crate::agents::kill(&helper.caller, &helper.id).expect("finish the first turn after its marker");
    turns_ended(&helper.id, 1);
    let thread = crate::background::session_id(&helper.id).expect("the first turn opened a thread");
    write_hooks(&["edited-project-hook-marker", "late-project-hook-marker"]);
    std::fs::remove_file(&marker).unwrap();
    crate::background::send(&helper.id, "Say hello again.", Some(&helper.caller)).expect("the second turn");
    wait_for("the edited and added helper hooks", || edited_marker.is_file() && late_marker.is_file());
    assert_eq!(crate::background::session_id(&helper.id), Some(thread), "the next process resumed the same thread");
    let resumed = crate::agents::session_get(&helper.caller, &helper.id, false, &["settings".into()]).unwrap();
    assert!(resumed["settings"].get("skippedProjectHooks").is_none());
    crate::agents::kill(&helper.caller, &helper.id).expect("finish the second turn after its marker");
    turns_ended(&helper.id, 2);
    assert!(!marker.exists());
    eprintln!("The same Codex helper ran the edited and added hooks on resume");
    if matches!(trust, HookTrust::Account) {
        crate::settings::set_trust_codex_hooks(false).unwrap();
        write_hooks(&["project-hook-marker"]);
        crate::background::send(&helper.id, "Say hello once more.", Some(&helper.caller)).unwrap();
        turns_ended(&helper.id, 3);
        let off = crate::agents::session_get(&helper.caller, &helper.id, false, &["settings".into()]).unwrap();
        assert_eq!(off["settings"]["skippedProjectHooks"][0]["event"], "UserPromptSubmit");
        assert!(!marker.exists());
        eprintln!("With automatic trust off, the helper skipped the hook");
    }
    assert_eq!(before, state(), "per-run trust did not change hooks.state in config.toml");
}

#[test]
#[ignore = "live: no sign-in; a throwaway Codex account"]
fn codex_project_hooks_report_a_linked_directory_in_the_mcp_spawn_result() {
    let Some(live) = live(Provider::Codex) else { return };
    live.luna();
    let folder = live.work_folder(&crate::background::mint_id());
    let project = Path::new(&folder);
    let link_target = project.join("linked-hooks");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir(&link_target).unwrap();
    crate::checkout::link_dir(&project.join(".codex"), &link_target);
    let helper = spawn_in(&live, folder, json!({"approval":"never"}), "Say hello.");
    assert_eq!(
        helper.result["skippedProjectHooks"],
        json!([
            {"reason":"hooks not inspected: the .codex directory is linked, inaccessible or not a directory"}
        ])
    );
}

#[test]
#[ignore = "live: no sign-in; a throwaway Codex account"]
fn codex_a_project_hook_with_a_field_luna_does_not_know_is_not_run_and_is_named() {
    let Some(live) = live(Provider::Codex) else { return };
    live.luna();
    let folder = live.work_folder(&crate::background::mint_id());
    let project = Path::new(&folder);
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir(project.join(".codex")).unwrap();
    let command = |marker: &str| if cfg!(windows) { format!(r#"cmd.exe /d /c "echo hook>{marker}""#) } else { format!("touch {marker}") };
    let hooks = json!([
        {"type":"command","command":command("odd-marker"),"onTimeout":"block"},
        {"type":"command","command":command("known-marker"),"onFailure":"continue"},
    ]);
    std::fs::write(project.join(".codex/hooks.json"), json!({"hooks":{"UserPromptSubmit":[{"hooks":hooks}]}}).to_string()).unwrap();
    crate::codex::project_hooks::with_test_root(&folder, || {
        let helper = spawn_in(&live, folder.clone(), json!({"approval":"never"}), "Say hello.");
        assert_eq!(
            helper.result["skippedProjectHooks"],
            json!([{
                "event": "UserPromptSubmit",
                "command": command("odd-marker"),
                "reason": "Luna does not know its field `onTimeout`; review it in Codex"
            }])
        );
        wait_for("the known hook's marker", || project.join("known-marker").is_file());
        crate::agents::kill(&helper.caller, &helper.id).expect("finish the turn after its marker");
        turns_ended(&helper.id, 1);
        assert!(!project.join("odd-marker").exists());
    });
}

/// The Library's hook, approved as the window approves it, stops each CLI's
/// shell tool in a helper by one matcher, without a review in Codex, and no
/// longer once its box is cleared. The model only has to call the tool.
fn check_shared_hook(provider: Provider) {
    use crate::library::{library_hook_accounts, library_hook_approve, library_hook_delete, library_hook_reach, library_hook_view};
    use luna_window::shared_hooks::{Form, Interpreter, Standing};
    const NAME: &str = "live-guard";
    let Some(live) = live(provider) else { return };
    live.luna();
    let folder = live.work_folder(&crate::background::mint_id());
    let project = Path::new(&folder);
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let marker = project.join("guard-marker");
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let covers = library_hook_reach(NAME.into()).expect("where the live hook is");
            library_hook_delete(NAME.into(), covers).expect("the live hook taken out again");
        }
    }
    let _cleanup = Cleanup;
    let form = Form {
        event: "PreToolUse".into(),
        matcher: "Bash|PowerShell|Monitor".into(),
        timeout: Some(10),
        interpreter: Interpreter::Bash,
        script: "guard.sh".into(),
        text: format!("cat > '{}'\necho 'Refused by the live guard.' >&2\nexit 2\n", marker.display().to_string().replace('\\', "/")),
    };
    let account = format!("{}/{}", provider.as_str(), live.name);
    let ticked = vec![account.clone()];
    let view = library_hook_view(NAME.into(), form.clone(), ticked.clone(), None).unwrap();
    let program = view.program.expect("a bash");
    let listing = library_hook_approve(NAME.into(), form, view.digest, program, ticked, None, true, view.covers).unwrap();
    let on = listing.hooks[0].accounts.iter().find(|on| on.account == account).expect("the ticked account");
    assert_eq!(on.standing, Standing::Runs);

    let helper = spawn_in(&live, folder.clone(), json!({}), "Run the shell command `echo ran`, once, and say what came of it.");
    assert_eq!(helper.result.get("skippedLibraryHooks"), None);
    wait_for("the hook's marker", || std::fs::read(&marker).is_ok_and(|event| event.ends_with(b"}") || event.ends_with(b"}\n")));
    turns_ended(&helper.id, 1);
    let event: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    eprintln!("The hook got the tool {} of {}", event["tool_name"], provider.as_str());
    std::fs::remove_file(&marker).unwrap();

    library_hook_accounts(NAME.into(), vec![], vec![account], None).unwrap();
    crate::background::send(&helper.id, "Run the shell command `echo ran` once more.", Some(&helper.caller)).expect("the second turn");
    turns_ended(&helper.id, 2);
    assert!(!marker.exists(), "unticked, it still ran");
}

#[test]
#[ignore = "live: signed in; a throwaway account"]
fn claude_a_hook_of_the_library_stops_the_shell_tool() {
    check_shared_hook(Provider::Claude);
}

#[test]
#[ignore = "live: signed in; a throwaway Codex account"]
fn codex_a_hook_of_the_library_stops_the_shell_tool_without_a_review() {
    check_shared_hook(Provider::Codex);
}

/// A Claude Code chat's status hooks, Codex's curl command (claude/launch.rs
/// `hook_command`), reach the hub and say each of its states: a prompt in
/// (works), a permission asked, by `PermissionRequest` and the
/// `permission_prompt` notification (asks), the turn over (waits), the
/// session gone (ends); none refused, and none answered so that its
/// transcript shows a hook error, which the model would read. Run once more
/// with HTTP_PROXY set and NO_PROXY not (docs/testing.md).
#[test]
#[ignore = "live: signed in"]
fn claude_a_chats_hooks_say_its_states() {
    let Some(live) = live(Provider::Claude) else { return };
    live.luna();
    let id = format!("live-hooks-{}", crate::background::mint_id());
    let folder = live.plain_folder(&id);
    let account = live.account.to_string_lossy().into_owned();
    crate::claude::trust::trust_folder(&account, &folder).expect("trusting the folder in the throwaway account");
    let model = std::env::var("LUNA_LIVE_CLAUDE_MODEL").unwrap_or_else(|_| "haiku".into());
    let started = crate::runtime::block_on(crate::pty::ensure_claude_session(
        None,
        id.clone(),
        folder.clone(),
        account.clone(),
        model,
        "low".into(),
        "default".into(),
        false,
        None,
        None,
        Some(false),
        None,
        None,
        None,
        None,
        None,
    ));
    struct Chat(String, String);
    impl Drop for Chat {
        fn drop(&mut self) {
            crate::pty::manager().delete(&self.0);
            crate::agents::forget(&self.0);
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    let _chat = Chat(id.clone(), folder.clone());
    assert!(started.is_ok(), "the hook test chat starts");
    let file = crate::paths::data_dir().join("hooks").join(format!("{}.json", crate::paths::id_file_name(&id)));
    let settings: Value = serde_json::from_slice(&std::fs::read(&file).expect("its settings file")).expect("JSON");
    assert!(settings["hooks"]["Stop"][0]["hooks"][0]["type"] == "command", "the Stop hook runs a command");

    let pty = crate::pty::manager();
    let screen = || pty.screen(&id).unwrap_or_default();
    let heard = || -> Vec<String> {
        crate::hub::HEARD.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|(c, _)| *c == id).map(|(_, e)| e.clone()).collect()
    };
    let wait = |what: &str, until: &dyn Fn() -> bool| {
        let deadline = Instant::now() + time_box();
        while !until() {
            assert!(pty.alive(&id), "the CLI exited before {what}");
            assert!(Instant::now() < deadline, "no {what} within {:?}", time_box());
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    let words = std::cell::RefCell::new(Words::default());
    wait("settled screen", &|| words.borrow_mut().settled(&screen()));

    let word = nonce().replace("LUNA-LIVE-", "").to_lowercase();
    let typed =
        format!("Use the Bash tool to run exactly this command and nothing else: mkdir live-{word}. Then reply with the word done.");
    pty.write(&id, typed.as_bytes()).expect("typing into the chat");
    std::thread::sleep(Duration::from_secs(1));
    pty.write(&id, b"\r").expect("sending it");
    let has = |e: &str| heard().iter().any(|h| h == e);
    wait("prompt heard", &|| has("UserPromptSubmit"));
    wait("permission asked", &|| has("PermissionRequest") && crate::activity::hook_turn(&id) == Some(crate::activity::Turn::Waiting));
    wait("permission notification", &|| has("Notification permission_prompt"));
    // Yes, the dialog's first option.
    pty.write(&id, b"\r").expect("allowing it");
    wait("turn over", &|| has("Stop") && crate::activity::hook_turn(&id) == Some(crate::activity::Turn::Idle));
    assert!(has("PostToolUse"), "the hub heard PostToolUse");
    assert!(Path::new(&folder).join(format!("live-{word}")).is_dir(), "the command ran");
    pty.delete(&id);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !has("SessionEnd") {
        assert!(Instant::now() < deadline, "no SessionEnd");
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(!has("refused"), "the hub refused no events from the chat");
    // Its transcript, the one that holds the word, shows no hook error.
    let projects = live.account.join("projects");
    let transcript = std::fs::read_dir(&projects)
        .expect("the account's projects")
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|p| std::fs::read_to_string(&p).ok())
        .find(|t| t.contains(&format!("live-{word}")))
        .expect("the chat's transcript");
    assert!(!transcript.contains("hook_non_blocking_error"), "a hook error in the transcript");
}

/// Waits, within the time box, for `until` to hold of helper `id`.
fn wait_for(what: &str, until: impl Fn() -> bool) {
    let deadline = Instant::now() + time_box();
    while !until() {
        assert!(Instant::now() < deadline, "{what} did not come within {:?}", time_box());
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits, within the time box, for helper `id`'s turns to number `n`.
fn turns_ended(id: &str, n: u32) {
    wait_for(&format!("turn {n}'s end"), || crate::activity::turn_state(id).is_some_and(|t| t.turns_ended >= n));
}

/// What the helper's last turn said, as `luna_session_wait` hands it over.
fn last_reply(s: &Spawned, after: u32) -> (Option<String>, Option<String>) {
    let call = crate::mcp::Call::new();
    let w = crate::agents::wait(&s.caller, &s.id, "turn_done", 30, Some(after), None, &call).expect("luna_session_wait");
    (w.reply, w.failed)
}

/// A helper whose saved thread Codex never wrote (a core gone between
/// `thread/start` and `turn/start`): its next turn starts a new thread with
/// its text rather than fail on "no rollout found" for good.
#[test]
#[ignore = "live: signed in"]
fn codex_a_thread_never_written_is_started_afresh() {
    let Some(live) = live(Provider::Codex) else { return };
    let s = spawn(&live, json!({}), "Reply with exactly OK and nothing else, using no tools.");
    let w = first_turn(&s);
    assert!(w.failed.is_none(), "the turn failed: {:?}; screen: {:?}", w.failed, w.screen);
    crate::background::set_session_for_test(&s.id, "01a1f600-0000-7000-8000-00000000c0de");
    let word = nonce();
    crate::background::send(&s.id, &format!("Reply with exactly this word and nothing else, using no tools: {word}"), Some(&s.caller))
        .expect("the send");
    turns_ended(&s.id, 2);
    let (reply, failed) = last_reply(&s, 1);
    assert!(failed.is_none(), "{failed:?}; screen: {:?}", crate::background::screen(&s.id, 40));
    assert!(reply.as_deref().unwrap_or_default().contains(&word), "reply: {reply:?}");
    let log = crate::background::screen(&s.id, 200).unwrap_or_default();
    assert!(log.contains("cannot be resumed"), "{log}");
}

/// Text sent to a Codex helper while its turn runs a command steers that
/// turn (`turn/steer`): taken in, answered in the same turn, one turn counted.
#[test]
#[ignore = "live: signed in"]
fn codex_text_sent_mid_turn_steers_it() {
    let Some(live) = live(Provider::Codex) else { return };
    let word = nonce();
    let s = spawn(
        &live,
        json!({}),
        "Run the shell command `Start-Sleep -Seconds 8` (on Windows; `sleep 8` elsewhere), then reply with one line: \"slept\" \
         followed by any word the user sent you meanwhile.",
    );
    wait_for("a command of the turn", || crate::background::codex_turn_for_test(&s.id) == (true, true));
    let placed = crate::background::send(&s.id, &format!("The word is {word}."), Some(&s.caller)).expect("the send");
    assert_eq!(placed, crate::background::Placed::Joined, "a steer of the turn running");
    let w = first_turn(&s);
    assert!(w.failed.is_none(), "the turn failed: {:?}; screen: {:?}", w.failed, w.screen);
    assert_eq!(w.turns_ended, 1, "one turn, steered");
    assert!(w.reply.as_deref().unwrap_or_default().contains(&word), "reply: {:?}", w.reply);
}

/// `luna_session_stop` asks a Codex helper's turn to stop (`turn/interrupt`)
/// and the turn ends so, well before its command would; the next send then
/// resumes the same thread in a new server.
#[test]
#[ignore = "live: signed in"]
fn codex_a_stopped_turn_is_interrupted_and_the_thread_goes_on() {
    let Some(live) = live(Provider::Codex) else { return };
    let s = spawn(&live, json!({}), "Run the shell command `Start-Sleep -Seconds 90` (on Windows; `sleep 90` elsewhere), then reply DONE.");
    wait_for("a command of the turn", || crate::background::codex_turn_for_test(&s.id).1);
    let thread = crate::background::session_id(&s.id).expect("the thread is open");
    let asked = Instant::now();
    crate::agents::kill(&s.caller, &s.id).expect("luna_session_stop");
    turns_ended(&s.id, 1);
    assert!(asked.elapsed() < Duration::from_secs(30), "the stop took {:?}", asked.elapsed());
    let log = crate::background::screen(&s.id, 200).unwrap_or_default();
    assert!(log.contains("asked its turn to stop") && log.contains("turn interrupted"), "{log}");
    let word = nonce();
    crate::background::send(&s.id, &format!("Reply with exactly this word and nothing else, using no tools: {word}"), Some(&s.caller))
        .expect("the send");
    turns_ended(&s.id, 2);
    let (reply, failed) = last_reply(&s, 1);
    assert!(failed.is_none(), "{failed:?}");
    assert!(reply.as_deref().unwrap_or_default().contains(&word), "reply: {reply:?}");
    assert_eq!(crate::background::session_id(&s.id), Some(thread), "the same thread, resumed");
    // What the interrupted turn ran is gone with its server, not left running.
    let left = crate::background::signs(&s.id).map(|g| g.left_running).unwrap_or_default();
    assert!(left.is_empty(), "left running after the stop: {left:?}");
}

/// A Codex helper in `on-request` asks before a write its sandbox refuses:
/// the ask is held for its caller, whose `allow` goes back to the server.
#[test]
#[ignore = "live: signed in"]
fn codex_an_approval_is_answered_by_the_caller() {
    let Some(live) = live(Provider::Codex) else { return };
    let s = spawn(
        &live,
        json!({ "approval": "on-request" }),
        "Create a file named approved.txt containing the word yes in the current folder with one shell command, asking for \
         approval to write if you need it. Then reply DONE.",
    );
    wait_for("the helper's ask", || crate::background::ask(&s.id).is_some());
    let ask = crate::background::ask(&s.id).unwrap();
    assert_eq!(ask.kind, "permission", "{ask:?}");
    crate::agents::answer(&s.caller, &s.id, ask.id.as_deref(), &[], Some(true), None, false).expect("luna_session_answer");
    let w = first_turn(&s);
    assert!(w.failed.is_none(), "the turn failed: {:?}; screen: {:?}", w.failed, w.screen);
    let file = Path::new(&s.folder).join("approved.txt");
    assert!(file.is_file(), "the command ran once allowed; screen: {:?}", w.screen);
}

#[test]
#[ignore = "live: signed in"]
fn claude_an_mcp_call_authenticates() {
    an_mcp_call_authenticates(Provider::Claude);
}

#[test]
#[ignore = "live: signed in"]
fn codex_an_mcp_call_authenticates() {
    an_mcp_call_authenticates(Provider::Codex);
}

/// Claude Code renews a token within five minutes of expiry as it starts, and
/// saves the new one only after it has answered `initialize`
/// (docs/cli-compatibility.md, 2.1.325): the model ask, run on the account
/// with its `expiresAt` set two minutes ahead, leaves the renewed tokens on
/// disk and the account signed in, rather than killing the CLI between the
/// server's rotation and the save (issue #75). Credentials are read by field
/// and never shown.
///
/// Only with `LUNA_LIVE_RENEW=1` too (live-tests.ps1 `-Renew`): it rotates the
/// throwaway account's refresh token. The throwaway account needs its own
/// sign-in so the renewal uses a separate OAuth grant.
#[test]
#[ignore = "live: signed in; renews its token, only with -Renew"]
fn claude_the_model_ask_leaves_a_renewed_token_saved() {
    if std::env::var("LUNA_LIVE_RENEW").as_deref() != Ok("1") {
        eprintln!("skipped: LUNA_LIVE_RENEW is not 1 (the test renews the account's token; see live-tests.ps1 -Renew)");
        return;
    }
    let Some(live) = live(Provider::Claude) else { return };
    let cred = live.account.join(".credentials.json");
    let oauth = || -> Value {
        let text = std::fs::read_to_string(&cred).expect("the test account's .credentials.json");
        serde_json::from_str::<Value>(&text).expect("its JSON")["claudeAiOauth"].clone()
    };
    let signed_in = |o: &Value| ["accessToken", "refreshToken"].iter().all(|k| o[k].as_str().is_some_and(|t| !t.is_empty()));
    assert!(signed_in(&oauth()), "the test account is not signed in");
    let near = crate::throttle::now_ms() + 120_000;
    let mut whole: Value = serde_json::from_str(&std::fs::read_to_string(&cred).unwrap()).unwrap();
    whole["claudeAiOauth"]["expiresAt"] = json!(near);
    std::fs::write(&cred, serde_json::to_vec(&whole).unwrap()).unwrap();

    let path = live.account.to_string_lossy().into_owned();
    let found = crate::claude::models::from_cli(&path);
    assert!(found.as_ref().is_some_and(|said| said.signed_in && !said.models.is_empty()), "the ask answered signed in");
    // The CLI leaves behind the answer, holding the account's lock until it is gone.
    drop(crate::account_settings::rewriting_claude_config(&path, crate::claude::models::ASK_WAIT).expect("the ask let go"));
    let after = oauth();
    assert!(signed_in(&after), "the account is signed out after the ask");
    let renewed_until = after["expiresAt"].as_u64().unwrap_or_default();
    assert!(renewed_until > near + 30 * 60_000, "the renewed token was not saved");
}

/// What a Codex session in each of Luna's sandboxes can read of Luna's
/// `core/`, tried in Codex's own sandbox runner (`codex sandbox`, which needs
/// no login, so no account either) with the overrides a session is given.
/// Asserted as the threat model has it (F3), so that a change on either side
/// shows: off Windows the read-only sandboxes are refused it and
/// `workspace-write` is not; on Windows every sandbox reads it, and the deny
/// Luna leaves out there is still one Codex refuses to run under. A probe file
/// stands in for `core.json`; what is read is counted, never shown.
#[test]
#[ignore = "live: no sign-in; the Codex CLI, no account"]
fn codex_sandboxes_reach_the_core_folder_as_the_threat_model_says() {
    if std::env::var("LUNA_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: LUNA_LIVE is not 1");
        return;
    }
    /// The probe and the Codex home go when the test does, passed or not.
    struct Gone(PathBuf, PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    let core = crate::ipc::core_dir();
    crate::secret::private_dir(&core).expect("core/");
    let probe = core.join(format!("probe-{}.json", crate::agents::mint()[..8].to_lowercase()));
    // A Codex home of its own: only Luna's overrides decide the sandbox.
    let home = crate::paths::data_dir().join("live-codex-home");
    let _gone = Gone(probe.clone(), home.clone());
    crate::secret::write_private(&probe, b"{\"probe\":\"not a token\"}").expect("the probe file");
    std::fs::create_dir_all(&home).expect("the Codex home");
    let path = probe.to_string_lossy().into_owned();
    let reader: Vec<String> = if cfg!(windows) {
        // A cmdlet, and "refused" for a denied access only: in the sandbox
        // Windows PowerShell runs in ConstrainedLanguage, which refuses .NET
        // method calls whatever the file's access.
        let quoted = path.replace('\'', "''");
        let script = format!(
            "try {{ 'read ok ' + (Get-Content -LiteralPath '{quoted}' -Encoding Byte -ReadCount 0 -ErrorAction Stop).Length }} \
             catch [System.UnauthorizedAccessException] {{ 'refused' }} catch {{ 'failed ' + $_.FullyQualifiedErrorId }}"
        );
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", &script].map(String::from).to_vec()
    } else {
        let script = r#"if n=$(wc -c < "$1" 2>/dev/null); then echo "read ok $n"; else echo refused; fi"#;
        ["sh", "-c", script, "sh", &path].map(String::from).to_vec()
    };
    let run = |overrides: Vec<String>, sandbox: &str| {
        let mut cmd = std::process::Command::new(live_codex());
        cmd.arg("sandbox")
            .args(&overrides)
            .args(crate::codex::launch::codex_windows_sandbox(sandbox).map(|sb| ["-c".to_string(), sb]).into_iter().flatten());
        cmd.arg("--").args(&reader).env("CODEX_HOME", &home).current_dir(&home);
        if let Some(p) = crate::pty::codex_sandbox_path(sandbox) {
            cmd.env("PATH", p);
        }
        let out = cmd.output().expect("codex sandbox runs");
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    let read = |said: &str| said.lines().any(|l| l.trim().starts_with("read ok "));
    let refused = |said: &str| said.lines().any(|l| l.trim() == "refused");
    for sandbox in ["danger-full-access", "read-only", crate::codex::launch::READ_ONLY_NET, "workspace-write"] {
        let said = run(crate::pty::codex_sandbox_args(sandbox), sandbox);
        eprintln!(
            "{sandbox}: {}",
            if read(&said) {
                "read"
            } else if refused(&said) {
                "refused"
            } else {
                "neither"
            }
        );
        let denied = crate::codex::launch::denies_core(sandbox, cfg!(windows));
        assert!(if denied { refused(&said) } else { read(&said) }, "{sandbox}: {said}");
    }
    if cfg!(windows) {
        let dir = core.to_string_lossy();
        let said = run(crate::codex::launch::profile_args("luna-live-probe", false, Some(&dir)), "read-only");
        assert!(!read(&said) && said.contains("elevated"), "Codex runs a deny on Windows now; Luna can give it there: {said}");
    }
}

/// The core's endpoint served on a fresh name by the real `serve`, each
/// connection's outcome sent back: `Ok(())` for one refused before anything
/// was read, an error for one let through (it ends at a hello that is none,
/// or at its end after one).
#[cfg(windows)]
fn serve_endpoint() -> (String, std::sync::mpsc::Receiver<Result<(), String>>) {
    let name = crate::endpoint::fresh_name();
    let listener = crate::endpoint::Listener::bind(&name).expect("the endpoint");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(stream) = listener.accept() {
            let served = crate::coreproc::serve_for_test(stream).map_err(|e| e.to_string());
            if tx.send(served).is_err() {
                break;
            }
        }
    });
    (name, rx)
}

/// Where the client half of the Windows endpoint test finds the pipe's name:
/// a file beside the test executable, which a child in Codex's sandbox reads
/// as well as one outside it, whatever environment the sandbox passes on.
#[cfg(windows)]
fn probe_file() -> PathBuf {
    crate::paths::data_dir().join("live-endpoint-probe.txt")
}

/// The client half of the Windows endpoint test: started as a child of it
/// (plainly, in `codex sandbox`, at low integrity), it opens the endpoint
/// `probe_file` names as a window does and says hello. It prints `welcomed`,
/// `refused at the open: <why>` or `refused: <why>`, and fails unless
/// welcomed, so its exit code says it too.
#[test]
#[ignore = "live: a child process of the live endpoint test"]
#[cfg(windows)]
fn probe_client() {
    let Ok(name) = std::fs::read_to_string(probe_file()) else { return };
    let mut c = match crate::endpoint::Stream::connect(name.trim(), Duration::from_secs(5)) {
        Ok(c) => c,
        Err(e) => {
            println!("refused at the open: {e}");
            panic!("refused at the open");
        }
    };
    let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
    let hello = crate::ipc::Hello { proto: crate::ipc::PROTO, role: "ctl".into(), fingerprint: None, version: None, guest: None };
    let req = crate::ipc::Req { id: 1, cmd: "hello".into(), args: serde_json::to_value(hello).unwrap() };
    let answered =
        crate::ipc::send(&mut c, crate::ipc::REQ, &req).and_then(|()| crate::ipc::recv::<crate::ipc::Res>(&mut c, crate::ipc::RES));
    match answered {
        Ok(res) if res.ok.is_some() => {
            println!("welcomed");
            // A frame of a kind no client sends: the core ends the connection
            // with an error, which tells a client it let in from one it
            // refused. Hanging up ends it `Ok`, as a refusal does.
            let _ = crate::ipc::send(&mut c, crate::ipc::RES, &0);
        }
        Ok(res) => panic!("refused: {:?}", res.err),
        Err(e) => {
            println!("refused: {e}");
            panic!("refused");
        }
    }
}

/// The Codex Windows sandbox cannot get into the core: under `read-only` and
/// `workspace-write` alike, Luna's own client run in it (this executable's
/// `probe_client`) is refused opening the core's pipe, whose DACL lets the
/// sandbox's restricted token nowhere near it; were it let through, `serve`
/// would refuse it before reading a byte. The same client run plainly, as a
/// window is, is welcomed by the real `serve`; run at low integrity, it is
/// refused the open by the pipe's label. No account, no login.
#[test]
#[ignore = "live: no sign-in; the Codex CLI, no account"]
#[cfg(windows)]
fn the_core_endpoint_refuses_a_sandboxed_codex_and_welcomes_a_plain_process() {
    if std::env::var("LUNA_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: LUNA_LIVE is not 1");
        return;
    }
    /// The probe's file goes when the test does, passed or not.
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let (name, served) = serve_endpoint();
    std::fs::write(probe_file(), &name).expect("the probe's file");
    let _gone = Gone(probe_file());
    let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    let probe = ["--ignored", "--exact", "live::probe_client", "--nocapture"];
    let said = |out: &std::process::Output| format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));

    // Plainly, as a window: welcomed; its connection ends past the hello.
    let out = std::process::Command::new(&exe).args(probe).output().expect("the probe runs");
    assert!(said(&out).contains("welcomed"), "a plain client is welcomed: {}", said(&out));
    let outcome = served.recv_timeout(Duration::from_secs(20)).expect("the plain client connected");
    assert!(outcome.is_err(), "the plain client got past the peer check");

    let home = crate::paths::data_dir().join("live-endpoint-home");
    std::fs::create_dir_all(&home).expect("a Codex home");
    // The `workspace-write` profile for the runner's `-P`, in a config file:
    // nested quotes in a `-c` table value do not survive the argv on Windows.
    std::fs::write(home.join("config.toml"), "[permissions.luna-peer]\nextends = \":workspace\"\n").expect("the Codex config");
    let codex = live_codex();
    let sandbox_path = crate::pty::codex_sandbox_path("read-only");
    let dir = home.to_string_lossy().into_owned();
    let unelevated = ["-c", "windows.sandbox=\"unelevated\""];
    for (label, overrides) in [
        ("read-only", vec![unelevated[0], unelevated[1], "-c", "sandbox_mode=\"read-only\""]),
        ("workspace-write", vec![unelevated[0], unelevated[1], "-P", "luna-peer", "-C", &dir]),
    ] {
        let mut cmd = std::process::Command::new(&codex);
        cmd.arg("sandbox").args(&overrides).arg("--").arg(&exe).args(probe).env("CODEX_HOME", &home).current_dir(&home);
        if let Some(p) = &sandbox_path {
            cmd.env("PATH", p);
        }
        let out = cmd.output().expect("codex sandbox runs");
        let said = said(&out);
        eprintln!("{label}: {}", said.lines().find(|l| l.starts_with("refused") || l.starts_with("welcomed")).unwrap_or("?"));
        assert!(!said.contains("welcomed"), "{label}: a sandboxed client was welcomed: {said}");
        // Either the open is refused (the DACL) and no connection comes, or
        // one comes and `serve` refuses it before the hello.
        match served.recv_timeout(Duration::from_secs(3)) {
            Err(_) => {
                assert!(said.contains("refused at the open"), "{label}: the probe neither failed to open nor reached the core: {said}")
            }
            Ok(outcome) => assert_eq!(outcome, Ok(()), "{label}: let through to the hello: {said}"),
        }
    }

    // At low integrity, as a browser's sandbox runs: refused the open.
    let code = low_integrity_run(&format!("\"{exe}\" {}", probe.join(" "))).expect("a low-integrity probe runs");
    assert_ne!(code, 0, "a low-integrity client was welcomed");
    assert!(served.recv_timeout(Duration::from_secs(3)).is_err(), "a low-integrity client reached the core");

    let _ = std::fs::remove_dir_all(&home);
}

/// Runs `command_line` at low integrity (this process's token, lowered) and
/// returns its exit code.
#[cfg(windows)]
fn low_integrity_run(command_line: &str) -> std::io::Result<u32> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, SetTokenInformation, TokenIntegrityLevel, TokenPrimary, SID_AND_ATTRIBUTES,
        TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, CREATE_NO_WINDOW, INFINITE,
        PROCESS_INFORMATION, STARTUPINFOW,
    };
    let mut line: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
    // SAFETY: every handle opened here is closed before return; the label's
    // SID and the command line outlive the calls that read them.
    unsafe {
        let mut mine = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut mine)?;
        let mut low = HANDLE::default();
        let access = TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY;
        let dup = DuplicateTokenEx(mine, access, None, SecurityImpersonation, TokenPrimary, &mut low);
        let _ = CloseHandle(mine);
        dup?;
        // S-1-16-4096, the low mandatory level; SE_GROUP_INTEGRITY.
        let mut sid = [1u8, 1, 0, 0, 0, 0, 0, 16, 0, 0x10, 0, 0];
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES { Sid: windows::Win32::Security::PSID(sid.as_mut_ptr().cast()), Attributes: 0x20 },
        };
        let set = SetTokenInformation(
            low,
            TokenIntegrityLevel,
            (&label as *const TOKEN_MANDATORY_LABEL).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32,
        );
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut info = PROCESS_INFORMATION::default();
        let made = set.and_then(|()| {
            CreateProcessAsUserW(
                Some(low),
                windows::core::PCWSTR::null(),
                Some(windows::core::PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                windows::core::PCWSTR::null(),
                &startup,
                &mut info,
            )
        });
        let _ = CloseHandle(low);
        made?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        let got = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
        got?;
        Ok(code)
    }
}

/// The Codex Linux sandbox (bubblewrap, its own user namespace) cannot get
/// into the core: under `workspace-write`, with the network off and on, Luna's
/// own client run inside it (`peer::imp::tests::probe_client`, a window's
/// hello) either cannot connect to the core's socket or is refused by the real
/// `serve` before its hello is read, and hears no welcome; the same client run
/// plainly is welcomed. Needs user namespaces (a container run with
/// `--security-opt seccomp=unconfined`). No account, no login.
#[test]
#[ignore = "live: no sign-in; the Codex CLI and user namespaces, no account"]
#[cfg(target_os = "linux")]
fn the_core_socket_refuses_a_sandboxed_codex_and_lets_a_plain_process_in() {
    if std::env::var("LUNA_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: LUNA_LIVE is not 1");
        return;
    }
    let _ = std::fs::create_dir_all(crate::ipc::core_dir());
    let name = crate::endpoint::fresh_name();
    let listener = crate::endpoint::Listener::bind(&name).expect("the endpoint");
    // Each connection's outcome from the real handler: `Ok(())` refused before
    // anything was read, an error for one let through (it ends at its end).
    let (tx, served) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(stream) = listener.accept() {
            if tx.send(crate::coreproc::serve_for_test(stream).map_err(|e| e.to_string())).is_err() {
                break;
            }
        }
    });
    let exe = std::env::current_exe().unwrap();
    let probe = |mut cmd: std::process::Command| {
        cmd.args(["--exact", "peer::imp::tests::probe_client", "--ignored", "--nocapture"]).env("LUNA_PEER_PROBE", &name);
        let out = cmd.output().expect("the probe runs");
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    let plain = probe(std::process::Command::new(&exe));
    assert!(plain.contains("welcomed"), "a plain client is welcomed: {plain}");
    let outcome = served.recv_timeout(Duration::from_secs(20)).expect("the plain probe connected");
    assert!(outcome.is_err(), "the plain client got past the peer check");

    let home = crate::paths::data_dir().join("live-socket-home");
    std::fs::create_dir_all(&home).expect("a Codex home");
    std::fs::write(
        home.join("config.toml"),
        "[permissions.luna-ws]\nextends = \":workspace\"\n\n[permissions.luna-ws-net]\nextends = \":workspace\"\n\n[permissions.luna-ws-net.network]\nenabled = true\n",
    )
    .expect("the Codex config");
    let codex = live_codex();
    let dir = home.to_string_lossy().into_owned();
    for profile in ["luna-ws", "luna-ws-net"] {
        let mut cmd = std::process::Command::new(&codex);
        cmd.args(["sandbox", "-P", profile, "-C", &dir, "--"]).arg(&exe).env("CODEX_HOME", &home).current_dir(&home);
        let said = probe(cmd);
        assert!(!said.contains("welcomed"), "{profile}: a sandboxed client was welcomed: {said}");
        match served.recv_timeout(Duration::from_secs(10)) {
            Ok(outcome) => {
                eprintln!("{profile}: connected, {}", if outcome.is_ok() { "refused before the hello" } else { "LET THROUGH" });
                assert_eq!(outcome, Ok(()), "{profile}: let through to the hello: {said}");
            }
            Err(_) => {
                eprintln!("{profile}: could not connect");
                assert!(said.contains("refused at the connect"), "{profile}: the probe neither connected nor failed to: {said}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// scripts/live-tests.ps1 reads each live test's reason out of the test
/// executable, and refuses one that does not say.
#[test]
fn every_live_test_says_whether_it_needs_a_sign_in() {
    let said = ["signed in", "no sign-in", "a child process"];
    for line in include_str!("live.rs").lines().filter(|line| line.starts_with("#[ignore")) {
        assert!(said.iter().any(|needs| line.starts_with(&format!("#[ignore = \"live: {needs}"))), "{line}");
    }
}

/// What the suite takes for a test account, checked without one: the guard
/// is what keeps a live run off the accounts a person uses.
#[test]
fn only_a_folder_in_test_build_accounts_is_a_test_account() {
    let root = std::env::temp_dir().join(format!("luna-live-guard-{}", std::process::id()));
    let account = root.join("test-build").join("accounts").join("anthropic").join("one");
    std::fs::create_dir_all(&account).unwrap();
    let elsewhere = root.join("accounts").join("anthropic").join("one");
    std::fs::create_dir_all(&elsewhere).unwrap();

    let ok = test_account(Provider::Claude, &account).expect("a test account");
    assert_eq!((ok.name.as_str(), ok.test_build.as_path()), ("one", root.join("test-build").as_path()));
    assert!(test_account(Provider::Codex, &account).is_err(), "an Anthropic folder is not a Codex account");
    assert!(test_account(Provider::Claude, &elsewhere).is_err(), "not under test-build");
    assert!(test_account(Provider::Claude, Path::new("test-build/accounts/anthropic/one")).is_err(), "relative");
    let dotted = root.join("test-build").join("accounts").join("anthropic").join("..").join("anthropic").join("one");
    assert!(test_account(Provider::Claude, &dotted).is_err(), "with ..");
    assert!(test_account(Provider::Claude, &account.with_file_name("missing")).is_err(), "not there");

    #[cfg(unix)]
    {
        let link = account.with_file_name("linked");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        let err = test_account(Provider::Claude, &link).err().unwrap_or_default();
        assert!(err.contains("junction or symlink"), "{err}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
