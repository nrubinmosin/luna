use super::*;
use serde_json::json;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("luna-fake-test-{}", uuid()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn account(&self, provider: Provider) -> PathBuf {
        create_below(&self.0, &["accounts", provider.accounts_dir(), "smoke"]).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn link_dir(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(output.status.success());
    }
}

fn unlink_dir(link: &Path) {
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
}

fn provision(data: &Path) {
    fs::create_dir_all(data.join("accounts")).unwrap();
    fs::write(data.join(PROVISION), PROVISION_TEXT).unwrap();
}

#[test]
fn mismatched_core_data_dir_cannot_nominate_a_fake_root() {
    let scratch = Scratch::new();
    let own = scratch.0.join("own");
    let elsewhere = scratch.0.join("elsewhere");
    provision(&elsewhere);
    let exe = own.join("luna.exe");
    let why = provisioned_accounts(&exe, &elsewhere).and_then(Scope::required).unwrap_err();
    assert!(why.to_string().contains("executable's own folder"));
    // The marker and offline flag alone are insufficient without provisioning.
    fs::create_dir_all(own.join("accounts")).unwrap();
    assert!(provisioned_accounts(&exe, &own).and_then(Scope::required).is_err());
    provision(&own);
    assert_eq!(provisioned_accounts(&exe, &own).and_then(Scope::required).unwrap(), own.join("accounts"));
    #[cfg(windows)]
    {
        let core = own.join("core").join(crate::ipc::copy_key());
        fs::create_dir_all(&core).unwrap();
        let copy = core.join("luna-core.exe");
        assert_eq!(provisioned_accounts(&copy, &own).and_then(Scope::required).unwrap(), own.join("accounts"));
        assert!(provisioned_accounts(&copy, &elsewhere).and_then(Scope::required).is_err());
        let other = own.join("core").join("different-build").join("luna-core.exe");
        assert!(provisioned_accounts(&other, &own).and_then(Scope::required).is_err());
    }
}

#[test]
fn a_custom_accounts_root_disables_the_provision() {
    let scratch = Scratch::new();
    provision(&scratch.0);
    let root = provisioned_accounts(&scratch.0.join("luna.exe"), &scratch.0).and_then(Scope::required).unwrap();
    assert!(default_accounts_only(root.clone(), Some("elsewhere")).required().is_err());
    assert!(default_accounts_only(root.clone(), root.to_str()).required().is_err());
    assert_eq!(default_accounts_only(root.clone(), None).required().unwrap(), root);
}

#[test]
fn a_linked_ancestor_disables_the_provision() {
    let scratch = Scratch::new();
    let target = scratch.0.join("elsewhere");
    provision(&target.join("test-build"));
    let link = scratch.0.join("linked-ancestor");
    link_dir(&link, &target);
    let data = link.join("test-build");
    let result = provisioned_accounts(&data.join("luna.exe"), &data).and_then(Scope::required);
    unlink_dir(&link);
    assert!(result.unwrap_err().to_string().contains("linked-ancestor is not an unlinked directory"));
}

#[test]
fn marker_is_absent_or_typed_and_confined() {
    let scratch = Scratch::new();
    let root = scratch.0.join("accounts");
    let account = scratch.account(Provider::Claude);
    let path = account.to_str().unwrap();
    assert!(marker(&root, path, Provider::Claude).unwrap().is_none());
    let account = provision_account(&root, Provider::Claude, "other").unwrap();
    let path = account.to_str().unwrap();
    assert!(marker(&root, path, Provider::Claude).unwrap().is_some());
    assert!(marker(&root, path, Provider::Codex).is_err());
    assert!(marker(&scratch.0.join("other-accounts"), path, Provider::Claude).unwrap().is_none());
    fs::write(account.join(MARKER), r#"{"provider":"claude","scenario":"arbitrary","command":"sh"}"#).unwrap();
    assert!(marker(&root, path, Provider::Claude).is_err());
}

#[test]
fn crlf_provision_is_valid_and_bad_bytes_do_not_fall_back() {
    let scratch = Scratch::new();
    provision(&scratch.0);
    let exe = scratch.0.join("luna.exe");
    let sentinel = scratch.0.join(PROVISION);
    fs::write(&sentinel, b"luna disposable fake accounts v1\r\n").unwrap();
    provisioned_accounts(&exe, &scratch.0).and_then(Scope::required).unwrap();
    fs::write(sentinel, b"wrong provision").unwrap();
    for offline in [false, true] {
        let err = select(Provider::Claude, "", offline, provisioned_accounts(&exe, &scratch.0)).unwrap_err();
        assert!(err.contains("expected 'luna disposable fake accounts v1' followed by LF or CRLF"));
    }
}

#[test]
fn only_unrequested_absent_provision_allows_managed_selection() {
    let scratch = Scratch::new();
    let outside = scratch.0.join("outside");
    provision(&outside);
    let exe = scratch.0.join("luna.exe");
    for data in [&outside, &scratch.0] {
        assert!(select(Provider::Claude, "", false, provisioned_accounts(&exe, data)).unwrap().is_none());
        assert!(select(Provider::Claude, "", true, provisioned_accounts(&exe, data)).is_err());
    }
}

#[test]
fn copied_markers_and_replaced_accounts_do_not_inherit_provision() {
    let scratch = Scratch::new();
    provision(&scratch.0);
    let root = scratch.0.join("accounts");
    let original = provision_account(&root, Provider::Claude, "harness").unwrap();
    let clone = scratch.account(Provider::Claude);
    fs::copy(original.join(MARKER), clone.join(MARKER)).unwrap();
    assert!(marker(&root, clone.to_str().unwrap(), Provider::Claude).unwrap_err().contains("not provisioned"));
    assert!(provision_account(&root, Provider::Claude, "smoke").is_err(), "never adopt an existing account");
    fs::rename(&original, original.with_file_name("former")).unwrap();
    fs::rename(&clone, &original).unwrap();
    assert!(marker(&root, original.to_str().unwrap(), Provider::Claude).unwrap_err().contains("directory identity changed"));
}

#[test]
fn even_harness_provisioned_accounts_refuse_credentials() {
    let scratch = Scratch::new();
    provision(&scratch.0);
    let root = scratch.0.join("accounts");
    for provider in Provider::ALL {
        let account = provision_account(&root, provider, "harness").unwrap();
        for credential in [".credentials.json", "auth.json"] {
            let file = account.join(credential);
            fs::write(&file, b"synthetic credential").unwrap();
            let err = marker(&root, account.to_str().unwrap(), provider).unwrap_err();
            assert!(err.contains("requires no credential file") && err.contains(credential));
            fs::remove_file(file).unwrap();
        }
    }
}

#[test]
fn a_linked_account_is_refused() {
    let scratch = Scratch::new();
    let dir = scratch.account(Provider::Claude);
    fs::write(dir.join(MARKER), r#"{"provider":"claude","scenario":"smoke"}"#).unwrap();
    let link = dir.with_file_name("linked");
    link_dir(&link, &dir);
    let result = marker(&scratch.0.join("accounts"), link.to_str().unwrap(), Provider::Claude);
    unlink_dir(&link);
    assert!(result.is_err());
}

#[test]
fn a_linked_claude_project_is_refused_even_when_it_holds_no_match() {
    let scratch = Scratch::new();
    let account = scratch.account(Provider::Claude);
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let projects = create_below(&account, &["projects"]).unwrap();
    let project = projects.join("linked-project");
    link_dir(&project, &elsewhere);
    let result = transcript::Transcript::open(Provider::Claude, &account, &scratch.0, &uuid(), false);
    unlink_dir(&project);
    assert!(result.err().is_some_and(|e| e.to_string().contains("linked-project is not an unlinked directory")));
}

#[test]
fn a_linked_rollout_day_is_refused_even_when_it_holds_no_match() {
    let scratch = Scratch::new();
    let account = scratch.account(Provider::Codex);
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let month = create_below(&account, &["sessions", "2000", "01"]).unwrap();
    let day = month.join("01");
    link_dir(&day, &elsewhere);
    let result = transcript::Transcript::open(Provider::Codex, &account, &scratch.0, &uuid(), false);
    unlink_dir(&day);
    assert!(result.err().is_some_and(|e| e.to_string().contains("01 is not an unlinked directory")));
}

#[test]
fn hook_command_failure_is_not_an_empty_success() {
    assert!(interactive::hook_decision(Provider::Claude, Some(1), b"").is_err());
    assert!(interactive::hook_decision(Provider::Codex, None, b"").is_err());
    assert!(!interactive::hook_decision(Provider::Codex, Some(2), b"").unwrap());
    assert!(interactive::hook_decision(Provider::Claude, Some(0), b"").unwrap());
}

#[test]
fn claude_transcript_resolves_by_pid() {
    let scratch = Scratch::new();
    let account = scratch.account(Provider::Claude);
    let cwd = &scratch.0;
    let id = uuid();
    let mut t = transcript::Transcript::open(Provider::Claude, &account, cwd, &id, true).unwrap();
    t.turn("smoke", ANSWER, None).unwrap();
    let pid = std::process::id();
    let registry = transcript::Registry::open(&account, cwd, &id, pid).unwrap();
    let saved = crate::claude::session::transcript_of(Some(pid), None, "", 0, account.to_str().unwrap()).unwrap();
    assert_eq!(saved.file_stem().unwrap(), id.as_str());
    let (messages, _) = crate::claude::session::messages_from(&saved, 0, false);
    assert_eq!(messages.len(), 2);
    drop(registry);
    assert!(!account.join("sessions").join(format!("{pid}.json")).exists());
}

#[test]
fn codex_rollouts_in_one_cwd_stay_distinct() {
    let scratch = Scratch::new();
    let account = scratch.account(Provider::Codex);
    let cwd = &scratch.0;
    let acct = account.to_str().unwrap();
    let one = uuid();
    let two = uuid();
    for (id, word) in [(&one, "first"), (&two, "second")] {
        let mut t = transcript::Transcript::open(Provider::Codex, &account, cwd, id, true).unwrap();
        t.turn(word, ANSWER, None).unwrap();
        let path = crate::codex::session::rollout_of_thread(acct, id).unwrap();
        let (messages, _) = crate::codex::session::messages_from(&path, 0);
        assert_eq!(messages.len(), 2);
        assert!(fs::read_to_string(path).unwrap().contains(&json!(word).to_string()));
    }
    assert_ne!(crate::codex::session::rollout_of_thread(acct, &one), crate::codex::session::rollout_of_thread(acct, &two));
}

#[test]
fn both_composers_are_recognized() {
    for provider in Provider::ALL {
        let bytes = interactive::composer(provider, "a draft");
        let read = crate::pty::read_composer(bytes.as_bytes(), 24, 80, provider).unwrap();
        assert_eq!(read.text, "a draft");
    }
}

#[test]
fn wrong_mcp_token_is_refused() {
    crate::hub::start();
    verify::wrong_mcp_token_is_refused(&crate::hub::mcp_url().unwrap()).unwrap();
}

#[test]
fn helper_turn_finishes_once() {
    let scratch = Scratch::new();
    let account = scratch.account(Provider::Claude);
    let init = json!({"type":"control_request","request_id":"probe","request":{"subtype":"initialize"}});
    let user = |text| json!({"type":"user","uuid":"user-1","message":{"role":"user","content":text}});
    let stream = |frames: &[serde_json::Value]| {
        let input = frames.iter().map(|frame| format!("{frame}\n")).collect::<String>();
        let mut output = Vec::new();
        helper::claude_stream(&account, &scratch.0, &[], input.as_bytes(), &mut output).unwrap();
        std::str::from_utf8(&output).unwrap().lines().map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap()).collect::<Vec<_>>()
    };
    let completed = stream(&[init, user("one turn"), user("not a second turn")]);
    assert_eq!(completed[0]["response"]["request_id"], "probe");
    assert_eq!(completed.iter().filter(|frame| frame["type"] == "result").count(), 1);
    let interrupt = json!({"type":"control_request","request_id":"stop","request":{"subtype":"interrupt"}});
    let stopped = stream(&[user("wait-for-interrupt"), interrupt]);
    assert_eq!(stopped.last().unwrap()["response"]["request_id"], "stop");
    assert!(stopped.iter().all(|frame| frame["type"] != "result"));
}

#[test]
fn codex_helper_persists_the_protocol_turn_id() {
    let scratch = Scratch::new();
    let account = scratch.account(Provider::Codex);
    let thread = uuid();
    let cwd = &scratch.0;
    let open = json!({"method":"thread/resume","id":1,"params":{"threadId":thread,"cwd":cwd}});
    let start = json!({"method":"turn/start","id":2,"params":{"threadId":thread,"input":[{"type":"text","text":"one turn"}]}});
    let input = format!("{open}\n{start}\n");
    let mut output = Vec::new();
    helper::codex_stream(&account, cwd, input.as_bytes(), &mut output).unwrap();
    let frames: Vec<serde_json::Value> =
        std::str::from_utf8(&output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let started = &frames.iter().find(|f| f["id"] == 2).unwrap()["result"]["turn"]["id"];
    assert!(started.is_string());
    assert_eq!(frames.iter().find(|f| f["method"] == "turn/completed").unwrap()["params"]["turn"]["id"], *started);
    let file = crate::codex::session::rollout_of_thread(account.to_str().unwrap(), &thread).unwrap();
    let log: Vec<serde_json::Value> = fs::read_to_string(file).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    for event in ["task_started", "task_complete"] {
        let row = log.iter().find(|r| r["type"] == "event_msg" && r["payload"]["type"] == event).unwrap();
        assert_eq!(row["payload"]["turn_id"], *started);
    }
}
