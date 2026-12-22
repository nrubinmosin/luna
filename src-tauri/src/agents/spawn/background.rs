//! A spawn as a background helper: the `Spec` background.rs runs it from, and
//! the call that waits for its first turn.

use crate::agents::owed::{owe_asked, shown, Asked};
use crate::agents::registry::{chat_name, reg, register, set_name};
use crate::agents::spawn::folder::count_neighbors;
use crate::agents::spawn::{spawn_is, SpawnParams, Spawned};
use crate::agents::teardown::{forget, Auto};
use crate::codex::models::CodexModel;
use crate::provider::Provider;

/// The permission modes a Claude Code helper starts in: every one `claude -p
/// --permission-mode` takes but `manual`, Luna's `default` by another name
/// (2.1.322's choices; docs/cli-compatibility.md). `auto` has a model review
/// what would go further and refuses what it cannot review; `dontAsk` runs what
/// the allow rules let through and refuses the rest. Neither waits on a person.
pub(in crate::agents) const CLAUDE_MODES: [&str; 6] = ["default", "acceptEdits", "plan", "bypassPermissions", "auto", "dontAsk"];

/// Given and not blank.
pub(in crate::agents) fn asked(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// An effort a spawn names, passed on as given: which levels a model takes is
/// its CLI's to say, not Luna's list's. Only a word is one, never text for an
/// argument or a `-c`.
fn effort_word(e: &str) -> Result<String, String> {
    let word = e.len() <= 32 && !e.starts_with('-') && e.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    word.then(|| e.to_owned()).ok_or_else(|| format!("\"{e}\" is not an effort level; use a word such as low, medium or high"))
}

/// A Claude helper's model: what the spawn asks for, held to the account's
/// list, over the account's and project's default.
fn claude_model(
    models: &[crate::claude::models::ClaudeModel],
    asked: Option<&str>,
    default: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(m) = asked else { return Ok(default.map(str::to_owned)) };
    let listed =
        models.iter().any(|x| x.slug.eq_ignore_ascii_case(m) || x.model_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(m)));
    // A spelling the list does not carry that names a family plainly
    // (`opusplan`, `claude-opus-5[1m]`): the CLI's to read.
    if listed || crate::claude::models::ALIASES.iter().any(|a| m.to_lowercase().contains(a)) {
        return Ok(Some(m.to_string()));
    }
    let all: Vec<&str> = models.iter().map(|x| x.slug.as_str()).collect();
    Err(format!("unknown Claude model \"{m}\"; this account lists {}, or a full id such as claude-opus-5", all.join(", ")))
}

/// An explicit model uses the account's own catalog, or the CLI's bundled
/// catalog on a fresh account. Configured defaults only use the account list.
fn codex_spawn_models(
    mut models: Vec<CodexModel>,
    requested: Option<&str>,
    bundled: impl FnOnce() -> Vec<CodexModel>,
) -> Result<Vec<CodexModel>, String> {
    let Some(model) = requested else { return Ok(models) };
    let built_in = models.is_empty();
    if built_in {
        models = bundled();
    }
    if !models.is_empty() && !models.iter().any(|entry| entry.slug == model) {
        let all: Vec<&str> = models.iter().map(|entry| entry.slug.as_str()).collect();
        if built_in {
            let version = crate::cli::current_version(Provider::Codex).map(|v| format!("Codex {v}")).unwrap_or_else(|| "Codex".into());
            return Err(format!(
                "the installed {version} built-in list does not list model \"{model}\"; it has {}. A newer model may need you to use this account once first",
                all.join(", ")
            ));
        }
        return Err(format!("this Codex account does not list model \"{model}\"; it has {}", all.join(", ")));
    }
    Ok(models)
}

/// A Codex helper's approval and sandbox: what its spawn names, over its
/// account's and project's config.
pub(in crate::agents) struct CodexModes {
    /// None: auto-review, or left to the config.
    approval: Option<String>,
    auto_review: bool,
    sandbox: String,
    /// The sandbox is the config's.
    own_mode: bool,
    /// The reviewer `user` is passed too (`Spec::asks_person`).
    asks_person: bool,
}

impl CodexModes {
    pub(in crate::agents) fn of(params: &SpawnParams, mode: crate::codex::defaults::Mode) -> Result<CodexModes, String> {
        use crate::codex::defaults::{Mode, CLOSED_APPROVAL, CLOSED_SANDBOX, HELPER_APPROVAL, HELPER_SANDBOX, OWN};
        use crate::codex::launch::{AUTO_REVIEW, AUTO_REVIEW_SANDBOX};
        if asked(&params.permission_mode).is_some() {
            return Err("permissionMode is a Claude setting; Codex takes approval and sandbox".into());
        }
        let (approval_asked, sandbox_asked) = (asked(&params.approval), asked(&params.sandbox));
        // Luna defaults the pair only when the spawn leaves both unset.
        let asks_person = mode == Mode::AutoReview && approval_asked.is_none() && sandbox_asked.is_none();
        let (approval, auto_review) = match approval_asked {
            Some(AUTO_REVIEW) => (None, true),
            Some("never") => (Some("never".to_string()), false),
            Some("on-request" | "on-failure") => (Some("on-request".to_string()), false),
            Some(a) => return Err(format!("unknown approval \"{a}\"; use never, on-request or {AUTO_REVIEW}")),
            None if asks_person => (Some(HELPER_APPROVAL.to_string()), false),
            None if mode == Mode::Closed => (Some(CLOSED_APPROVAL.to_string()), false),
            None => (None, false),
        };
        let (sandbox, own_mode) = match sandbox_asked {
            Some(s) if auto_review && s != AUTO_REVIEW_SANDBOX => {
                return Err(format!("{AUTO_REVIEW} runs in {AUTO_REVIEW_SANDBOX} only; leave sandbox out"))
            }
            Some(s) if ["read-only", crate::codex::launch::READ_ONLY_NET, "workspace-write", "danger-full-access"].contains(&s) => {
                (s.to_string(), false)
            }
            Some(s) => return Err(format!("unknown sandbox \"{s}\"; use read-only, read-only-net, workspace-write, danger-full-access")),
            None if auto_review => (AUTO_REVIEW_SANDBOX.to_string(), false),
            None if asks_person => (HELPER_SANDBOX.to_string(), false),
            None if mode == Mode::Closed => (CLOSED_SANDBOX.to_string(), false),
            None => (OWN.to_string(), true),
        };
        Ok(CodexModes { approval, auto_review, sandbox, own_mode, asks_person })
    }

    /// What it comes to over the config's own layers.
    pub(in crate::agents) fn reach(&self, account_path: &str, folder: &str) -> crate::codex::defaults::Reach {
        let approval = if self.auto_review { Some(crate::codex::launch::AUTO_REVIEW) } else { self.approval.as_deref() };
        let trust_key = crate::codex::trust::override_key(folder);
        crate::codex::defaults::reach(account_path, folder, Some(&trust_key), approval, Some(&self.sandbox))
    }
}

/// The settings a helper runs with: what the request asks for over the
/// account's defaults, refused in the words the new-chat dialog would use.
fn background_spec(params: &SpawnParams, provider: Provider, account_path: &str, folder: &str) -> Result<crate::background::Spec, String> {
    let tools = params.tools.unwrap_or(false);
    match provider {
        Provider::Claude => {
            if asked(&params.approval).is_some() || asked(&params.sandbox).is_some() {
                return Err("approval and sandbox are Codex settings; Claude takes permissionMode".into());
            }
            let d = crate::claude::defaults::flags(account_path, folder);
            // The account's own list (claude/models.rs), or the four aliases
            // where Luna knows none yet.
            let models = crate::claude::models::models_known(account_path);
            let model = claude_model(&models, asked(&params.model), d["model"].as_str())?;
            let effort = match asked(&params.effort) {
                Some(e) => effort_word(e)?,
                None => model.as_deref().map(|m| crate::claude::defaults::effort_of(account_path, folder, m)).unwrap_or_default(),
            };
            // Leave a configured mode to the CLI, and pass Luna's Auto when
            // no settings file chose a mode.
            let (mode, own_mode) = match asked(&params.permission_mode) {
                Some(p) if CLAUDE_MODES.contains(&p) => (p.to_string(), false),
                Some(p) => return Err(format!("unknown permission mode \"{p}\"; use {}", CLAUDE_MODES.join(", "))),
                None => (d["permissionMode"].as_str().unwrap_or(crate::claude::defaults::LUNA_MODE).to_string(), d["modeFrom"] == "cli"),
            };
            Ok(crate::background::Spec {
                provider,
                account_path: account_path.to_string(),
                folder: folder.to_string(),
                model,
                effort,
                mode,
                own_mode,
                approval: None,
                auto_review: false,
                asks_person: false,
                unrestricted: None,
                operator_under: None,
                kept: None,
                tools,
                read_only: params.read_only.unwrap_or(false),
                agent: params.agent.clone(),
                parent: None,
                connectors: params.connectors.unwrap_or(false),
                constraints: Vec::new(),
                project_hook_grants: None,
                token: None,
            })
        }
        Provider::Codex => {
            let (d, mode) = crate::codex::defaults::helper_defaults(account_path, folder);
            let CodexModes { approval, auto_review, sandbox, own_mode, asks_person } = CodexModes::of(params, mode)?;
            let requested = asked(&params.model);
            let models = codex_spawn_models(crate::codex::models::models_known(account_path), requested, || {
                if crate::codex::config::uses_openai_catalog(account_path, folder) {
                    crate::codex::models::bundled_models(account_path)
                } else {
                    Vec::new()
                }
            })?;
            let model = requested.or_else(|| d["model"].as_str()).map(str::to_owned);
            let listed = model.as_deref().and_then(|m| models.iter().find(|x| x.slug == m));
            // As in the dialog: a model asked for brings its own default level.
            let effort = match (asked(&params.effort), listed) {
                (Some(e), _) => effort_word(e)?,
                (None, Some(l)) if requested.is_some() && l.default_effort.is_some() => l.default_effort.clone().unwrap_or_default(),
                // The default model's own level is not another model's.
                (None, _) if requested.is_some() && d["effortFrom"] == crate::codex::defaults::OWN => String::new(),
                (None, _) => d["effort"].as_str().unwrap_or_default().to_string(),
            };
            Ok(crate::background::Spec {
                provider,
                account_path: account_path.to_string(),
                folder: folder.to_string(),
                model,
                effort,
                mode: sandbox,
                own_mode,
                approval,
                auto_review,
                asks_person,
                unrestricted: None,
                operator_under: None,
                kept: None,
                tools,
                read_only: false,
                agent: None,
                parent: None,
                connectors: params.connectors.unwrap_or(false),
                constraints: Vec::new(),
                project_hook_grants: None,
                token: None,
            })
        }
    }
}

/// `background_spec` for a spawn that names nothing.
#[cfg(test)]
pub(crate) fn background_spec_for_test(provider: Provider, account_path: &str, folder: &str) -> crate::background::Spec {
    background_spec(&SpawnParams::default(), provider, account_path, folder).unwrap()
}

/// `background_spec` for a spawn that names a model, and an effort if any.
#[cfg(test)]
pub(crate) fn background_spec_on_for_test(
    provider: Provider,
    account_path: &str,
    model: &str,
    effort: Option<&str>,
) -> crate::background::Spec {
    let params = SpawnParams { model: Some(model.into()), effort: effort.map(str::to_owned), ..Default::default() };
    background_spec(&params, provider, account_path, "").unwrap()
}

fn mode_source(params: &SpawnParams, spec: &crate::background::Spec) -> Option<&'static str> {
    if asked(&params.permission_mode).or(asked(&params.approval)).or(asked(&params.sandbox)).is_some() {
        None
    } else if spec.own_mode {
        Some("cli")
    } else if spec.provider == Provider::Claude || spec.asks_person {
        Some("luna")
    } else {
        Some("closed")
    }
}

/// What `spawn_with` settled of a helper beyond what was asked for.
pub(in crate::agents) struct Settled {
    pub(in crate::agents) in_worktree: Option<String>,
    /// The record of its spawn (`SpawnUnderWay`).
    pub(in crate::agents) request: u64,
    pub(in crate::agents) constraints: Vec<crate::agents::Constraint>,
    /// It runs unrestricted, or may, and somebody who can let it has
    /// (agents/authority.rs).
    pub(in crate::agents) unrestricted: bool,
    /// That was the operator.
    pub(in crate::agents) by_operator: bool,
}

/// `spawn` for a helper with no row: started here, in the core, on the
/// settings `background_spec` works out.
pub(in crate::agents) fn spawn_background(
    caller: &str,
    params: SpawnParams,
    account_path: String,
    settled: Settled,
    start: impl FnOnce(&str, crate::background::Spec, &str, Option<u64>) -> Result<Vec<crate::codex::project_hooks::SkippedHook>, String>,
) -> Result<Spawned, String> {
    let Settled { in_worktree, request, constraints, unrestricted, by_operator } = settled;
    let provider = if params.provider.as_deref() == Some("codex") { Provider::Codex } else { Provider::Claude };
    let project = params.folder.clone().unwrap_or_default();
    // A helper handed its caller's worktree works in it.
    let run_in = in_worktree.clone().unwrap_or_else(|| project.clone());
    // Outside the registry and helper locks: a fresh Codex account may have
    // to wait for the CLI's bundled catalog before the helper can start.
    let mut spec = background_spec(&params, provider, &account_path, &run_in)?;
    spec.check_environment_sandbox(&run_in, None, false)?;
    spec.parent = Some(caller.to_string());
    spec.unrestricted = Some(unrestricted);
    spec.operator_under = by_operator.then(|| caller.to_string());
    let id = crate::background::mint_id();
    let mut settings = match provider {
        Provider::Claude => crate::claude::launch::with_role(
            serde_json::json!({
                "model": spec.model, "effort": spec.effort, "permissionMode": spec.mode, "background": true,
            }),
            spec.read_only,
            spec.agent.as_deref(),
        ),
        Provider::Codex => serde_json::json!({
            "model": spec.model, "effort": spec.effort,
            "approval": match (&spec.approval, spec.auto_review) {
                (_, true) => crate::codex::launch::AUTO_REVIEW,
                (Some(a), false) => a.as_str(),
                (None, false) => crate::codex::defaults::OWN,
            },
            "sandbox": spec.mode,
            "background": true,
        }),
    };
    if params.resume_on_restart == Some(true) {
        settings["resumeOnRestart"] = serde_json::json!(true);
    }
    if spec.connectors {
        settings["connectors"] = serde_json::json!(true);
    }
    let mode_from = mode_source(&params, &spec);
    if let Some(source) = mode_from {
        settings["modeFrom"] = serde_json::json!(source);
    }
    // Kept in the registry too, where `luna_session_get` shows them and every
    // spawn of its own reads them to pass on (`constraints_for`).
    if !constraints.is_empty() {
        settings["constraints"] = serde_json::json!(constraints);
    }
    spec.constraints = constraints;
    let tools = spec.tools;
    // Once it has started: the ask holds the account's `.claude.json`
    // (claude/models.rs `from_cli`), which a start may write.
    let refresh = (provider == Provider::Claude).then(|| account_path.clone());
    let auto_delete = params.auto_delete.unwrap_or(true);
    let token = register(&id, provider, &run_in, &account_path, Some(caller), tools, settings.clone());
    // A token only with Luna's tools: a Claude Code helper's asks come on its
    // own stdout, not through Luna's server.
    spec.token = token;
    let name = params
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .or_else(|| crate::pty::title_from_prompt(&params.prompt))
        .unwrap_or_else(|| "helper".into());
    set_name(&id, &name);
    {
        let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
        // Nobody sees it to delete it: it goes once its answer is out,
        // unless its caller means to delete it itself.
        if auto_delete {
            r.auto.insert(id.clone(), Auto::default());
        }
    }
    if let Err(e) = spawn_is(request, &id) {
        forget(&id);
        return Err(e);
    }
    let skipped_project_hooks = start(&id, spec, &params.prompt, Some(request)).inspect_err(|_| forget(&id))?;
    if let Some(account) = refresh {
        crate::claude::models::refresh_for_launch(&account);
    }
    crate::agentlog::spawned(&crate::agentlog::Spawn {
        id: &id,
        parent: caller,
        parent_name: chat_name(caller),
        folder: &project,
        provider: provider.as_str(),
        account: params.account_name().unwrap_or(""),
        settings: &settings,
        name: Some(name),
        prompt: &params.prompt,
        auto_delete,
        background: true,
    });
    let same_folder = count_neighbors(&run_in, caller, &[caller, &id]);
    shown(caller, &id, 0);
    owe_asked(caller, &id, 0, 0, &Asked { text: &params.prompt, key: params.request_key.as_deref(), reply: true });
    Ok(Spawned { id, same_folder, mode_from, account_choice: None, skipped_project_hooks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::spawn::SpawnParams;

    #[test]
    fn a_guest_that_denies_namespaces_honors_full_access_in_codex_settings() {
        use crate::codex::environment::{own_sandbox, require, Sandbox};
        crate::codex::config::use_empty_machine_layers_for_test();
        let root = std::env::temp_dir().join(format!("luna-spawn-guest-sandbox-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let account = root.to_str().unwrap();
        let spec = |sandbox: Option<&str>| {
            let p = SpawnParams { sandbox: sandbox.map(str::to_owned), ..Default::default() };
            background_spec(&p, Provider::Codex, account, "").unwrap()
        };
        let configured = || own_sandbox(account, "", None, None, false);
        for sandbox in ["read-only", "read-only-net", "workspace-write"] {
            assert_eq!(
                require(&spec(Some(sandbox)).mode, true, configured).unwrap_err(),
                luna_window::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE
            );
            assert!(require(&spec(Some(sandbox)).mode, false, configured).is_ok());
        }
        assert!(require(&spec(Some("danger-full-access")).mode, true, configured).is_ok());
        let default = spec(None);
        assert!(!default.auto_review, "its approvals come to the session above it");
        assert!(require(&default.mode, true, configured).is_err());
        for (config, full) in [
            ("approval_policy = \"never\"", false),
            ("sandbox_mode = \"read-only\"", false),
            ("sandbox_mode = \"danger-full-access\"", true),
            ("sandbox_mode = \"workspace-write\"", false),
        ] {
            std::fs::write(root.join("config.toml"), config).unwrap();
            let inherited = spec(None);
            assert!(inherited.own_mode);
            assert_eq!(require(&inherited.mode, true, configured).is_ok(), full);
            assert!(require(&default.mode, true, configured).is_err(), "the default still needs its sandbox");
        }
        let inherited = spec(None);
        assert!(require(&inherited.mode, true, || Sandbox::Unknown).is_ok());
        assert_eq!(inherited.mode, crate::codex::defaults::OWN);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_spawn_result_echoes_the_mode_that_reaches_launch() {
        use crate::agents::test_support::spawn_taken;
        crate::codex::config::use_empty_machine_layers_for_test();
        let root = std::env::temp_dir().join(format!("luna-spawn-mode-result-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (caller, request) = ("spawn-mode-result", 9_811_020);
        for (config, echo, mode) in [
            ("", "luna", "workspace-write"),
            ("sandbox_mode = \"read-only\"\n", "cli", "codex"),
            ("approval_policy = \"sometimes\"\n", "closed", "read-only"),
        ] {
            std::fs::write(root.join("config.toml"), config).unwrap();
            reg().lock().unwrap().spawns.insert(request, spawn_taken(request, caller, None, false));
            let params = SpawnParams { provider: Some("codex".into()), prompt: "review".into(), ..Default::default() };
            let spawned = spawn_background(
                caller,
                params,
                root.to_string_lossy().into_owned(),
                Settled { in_worktree: None, request, constraints: Vec::new(), unrestricted: false, by_operator: false },
                |id, spec, prompt, promise| {
                    assert_eq!(spec.unrestricted, Some(false), "a later turn is held to it");
                    assert_eq!((spec.mode.as_str(), prompt, promise), (mode, "review", Some(request)));
                    assert_eq!(reg().lock().unwrap().known[id].settings["modeFrom"], echo);
                    Ok(Vec::new())
                },
            )
            .unwrap();
            assert_eq!(serde_json::json!(spawned)["modeFrom"], echo);
            forget(&spawned.id);
            reg().lock().unwrap().spawns.remove(&request);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Right after an update: the account's catalog, no longer current, and
    /// settings are the old CLI's, with 5.5 as `opus` and a level saved for
    /// it. The helper is spawned with none, and the CLI is asked for its
    /// models behind it.
    #[test]
    fn a_helper_spawned_right_after_an_update_gets_no_effort_and_the_list_is_asked_for() {
        use crate::agents::test_support::spawn_taken;
        let root = std::env::temp_dir().join(format!("luna-spawn-effort-{}", std::process::id()));
        let catalog = root.join("cache").join("model-catalog");
        std::fs::create_dir_all(&catalog).unwrap();
        std::fs::write(catalog.join("org-user-cc.json"), include_str!("../../claude/testdata/model-catalog-2.1.322.json")).unwrap();
        std::fs::write(root.join("settings.json"), r#"{ "modelSettings": { "claude-opus-5-5": { "effortLevel": "xhigh" } } }"#).unwrap();
        let account = root.to_string_lossy().into_owned();
        let (caller, request) = ("spawn-effort", 9_811_021);
        for (effort, want) in [(None, ""), (Some("low"), "low")] {
            crate::claude::models::REFRESHED.take();
            reg().lock().unwrap().spawns.insert(request, spawn_taken(request, caller, None, false));
            let params = SpawnParams {
                provider: Some("claude".into()),
                prompt: "review".into(),
                model: Some("opus".into()),
                effort: effort.map(str::to_owned),
                ..Default::default()
            };
            let settled = Settled { in_worktree: None, request, constraints: Vec::new(), unrestricted: false, by_operator: false };
            let spawned = spawn_background(caller, params, account.clone(), settled, |_, spec, _, _| {
                assert_eq!((spec.model.as_deref(), spec.effort.as_str()), (Some("opus"), want));
                assert!(crate::claude::models::REFRESHED.with_borrow(Vec::is_empty), "asked only once it has started");
                Ok(Vec::new())
            })
            .unwrap();
            assert_eq!(crate::claude::models::REFRESHED.take(), std::slice::from_ref(&account));
            forget(&spawned.id);
            reg().lock().unwrap().spawns.remove(&request);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_codex_helpers_effort_is_asked_for_configured_the_catalogs_or_none() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let account = tempfile::tempdir().unwrap();
        let path = account.path().to_str().unwrap();
        let effort = |effort: Option<&str>| {
            let params = SpawnParams { effort: effort.map(str::to_owned), ..Default::default() };
            background_spec(&params, Provider::Codex, path, "").unwrap().effort
        };
        assert_eq!(effort(None), "", "nothing says one: Codex picks");
        assert_eq!(effort(Some("low")), "low");
        std::fs::write(account.path().join("config.toml"), "model_reasoning_effort = \"xhigh\"\n").unwrap();
        assert_eq!(effort(None), "xhigh");
    }

    #[test]
    fn a_fresh_codex_accounts_requested_model_uses_the_bundled_catalog() {
        let bundled = || {
            vec![CodexModel {
                slug: "gpt-test".into(),
                display_name: "Test model".into(),
                default_effort: Some("high".into()),
                efforts: vec!["high".into()],
                effort_hints: Default::default(),
            }]
        };
        let refusal = codex_spawn_models(vec![], Some("gpt-missing"), bundled).unwrap_err();
        assert!(refusal.contains("built-in list does not list model \"gpt-missing\"; it has gpt-test"));
        assert!(refusal.contains("use this account once first"));
        assert_eq!(codex_spawn_models(vec![], Some("gpt-test"), bundled).unwrap()[0].default_effort.as_deref(), Some("high"));
        assert!(codex_spawn_models(vec![], Some("gpt-missing"), Vec::new).unwrap().is_empty());
        assert!(codex_spawn_models(vec![], None, || panic!("a configured model needs no bundled lookup")).unwrap().is_empty());
        assert_eq!(
            codex_spawn_models(bundled(), Some("gpt-missing"), || panic!("the account list takes priority")).unwrap_err(),
            "this Codex account does not list model \"gpt-missing\"; it has gpt-test"
        );
    }

    #[test]
    fn read_only_net_goes_with_never_and_not_with_auto_review() {
        let spec = |approval: &str| {
            let p = SpawnParams { sandbox: Some("read-only-net".into()), approval: Some(approval.into()), ..Default::default() };
            background_spec(&p, Provider::Codex, "", "")
        };
        assert_eq!(spec("never").ok().unwrap().mode, "read-only-net");
        crate::codex::config::use_empty_machine_layers_for_test();
        let account = tempfile::tempdir().unwrap();
        let path = account.path().to_str().unwrap();
        let effort = |e: &str| background_spec(&SpawnParams { effort: Some(e.into()), ..Default::default() }, Provider::Codex, path, "");
        for bad in ["high\"\nx=1", "--model", "two words"] {
            assert!(effort(bad).err().unwrap().contains("not an effort level"), "{bad}: a plain word only");
        }
        assert_eq!(effort("high").ok().unwrap().effort, "high");
        assert_eq!(effort("XHigh").ok().unwrap().effort, "XHigh", "passed as asked, not lowercased or refused");
        for config in
            ["model_provider = 'local'", "model_catalog_json = 'models.json'", "openai_base_url = 'http://localhost'", "model = ["]
        {
            std::fs::write(account.path().join("config.toml"), config).unwrap();
            assert_eq!(effort("ultra").ok().unwrap().effort, "ultra", "{config}");
            let params = SpawnParams { model: Some("local-model".into()), effort: Some("ultra".into()), ..Default::default() };
            let spec = background_spec(&params, Provider::Codex, path, "").unwrap();
            assert_eq!(spec.model.as_deref(), Some("local-model"), "{config}");
        }
        assert!(spec("auto-review").err().unwrap().contains("workspace-write only"), "the reviewer's sandbox is fixed");
    }

    /// A Codex helper asks its caller (background/appserver.rs): the
    /// approval its parent names is passed, on-failure as on-request.
    #[test]
    fn a_codex_helper_runs_in_the_approval_its_parent_names() {
        let spec = |approval: &str| {
            let p = SpawnParams { sandbox: Some("workspace-write".into()), approval: Some(approval.into()), ..Default::default() };
            background_spec(&p, Provider::Codex, "", "")
        };
        let named = |a: &str| spec(a).map(|s| (s.approval, s.auto_review));
        assert_eq!(named("never"), Ok((Some("never".into()), false)));
        assert_eq!(named("on-request"), Ok((Some("on-request".into()), false)));
        assert_eq!(named("on-failure"), Ok((Some("on-request".into()), false)));
        assert_eq!(named("auto-review"), Ok((None, true)));
        assert!(spec("untrusted").err().unwrap().contains("unknown approval"), "0.169.0 refuses to start with it");
    }

    #[test]
    fn codex_helper_modes_follow_the_spawn_then_config_then_luna() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let root = std::env::temp_dir().join(format!("luna-spawn-own-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (account, repo) = (root.join("account"), root.join("repo"));
        std::fs::create_dir_all(&account).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let (acc, dir) = (account.to_string_lossy().into_owned(), repo.to_string_lossy().into_owned());
        let omitted = SpawnParams::default();
        let spec = || background_spec(&omitted, Provider::Codex, &acc, &dir).unwrap();
        let s = spec();
        // Codex's own Auto, its approvals to a person: not Luna's auto-review.
        assert_eq!((s.mode.as_str(), s.own_mode, s.approval.as_deref()), ("workspace-write", false, Some("on-request")));
        assert_eq!((s.auto_review, s.asks_person), (false, true));
        assert_eq!(mode_source(&omitted, &spec()), Some("luna"));
        for config in
            ["sandbox_mode = \"danger-full-access\"\n", "default_permissions = \"mine\"\n", "approvals_reviewer = \"auto_review\"\n"]
        {
            std::fs::write(account.join("config.toml"), config).unwrap();
            let s = spec();
            assert_eq!((s.mode.as_str(), s.own_mode, s.approval.as_deref(), s.auto_review), ("codex", true, None, false), "{config}");
            assert_eq!(mode_source(&omitted, &s), Some("cli"));
        }
        // A value Luna does not know, in the account's or the repository's layer.
        std::fs::write(account.join("config.toml"), "approval_policy = \"sometimes\"\n").unwrap();
        let s = spec();
        assert_eq!((s.mode.as_str(), s.own_mode, s.approval.as_deref()), ("read-only", false, Some("on-request")));
        assert_eq!(mode_source(&omitted, &s), Some("closed"));
        std::fs::write(account.join("config.toml"), "").unwrap();
        std::fs::create_dir_all(repo.join(".codex")).unwrap();
        std::fs::write(repo.join(".codex").join("config.toml"), "sandbox_mode = [broken\n").unwrap();
        let s = spec();
        assert_eq!((s.mode.as_str(), s.own_mode, s.approval.as_deref()), ("read-only", false, Some("on-request")));
        // Named, it is passed as named.
        let p = SpawnParams { sandbox: Some("workspace-write".into()), ..Default::default() };
        let s = background_spec(&p, Provider::Codex, &acc, &dir).unwrap();
        assert_eq!((s.mode.as_str(), s.own_mode), ("workspace-write", false));
        assert_eq!(mode_source(&p, &s), None);
        std::fs::remove_file(repo.join(".codex").join("config.toml")).unwrap();
        let s = background_spec(&p, Provider::Codex, &acc, &dir).unwrap();
        assert_eq!((s.mode.as_str(), s.approval, s.auto_review, s.asks_person), ("workspace-write", None, false, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn claude_helper_modes_follow_the_spawn_then_config_then_luna() {
        if crate::claude::defaults::managed_mode_for_test() {
            return;
        }
        let root = std::env::temp_dir().join(format!("luna-spawn-claude-mode-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let account = root.to_string_lossy();
        let spec = |p| background_spec(p, Provider::Claude, &account, "").unwrap();
        let omitted = SpawnParams::default();
        assert_eq!(mode_source(&omitted, &spec(&omitted)), Some("luna"));
        let s = spec(&omitted);
        assert_eq!((s.mode.as_str(), s.own_mode), ("auto", false));
        std::fs::write(root.join("settings.json"), r#"{ "permissions": { "defaultMode": "dontAsk" } }"#).unwrap();
        let s = spec(&omitted);
        assert_eq!((s.mode.as_str(), s.own_mode, mode_source(&omitted, &s)), ("dontAsk", true, Some("cli")));
        let explicit = SpawnParams { permission_mode: Some("plan".into()), ..Default::default() };
        let s = spec(&explicit);
        assert_eq!((s.mode.as_str(), s.own_mode, mode_source(&explicit, &s)), ("plan", false, None));
        for body in ["{broken", r#"{ "permissions": { "defaultMode": 0 } }"#] {
            std::fs::write(root.join("settings.json"), body).unwrap();
            let s = spec(&omitted);
            assert_eq!((s.mode.as_str(), s.own_mode, mode_source(&omitted, &s)), ("claude", true, Some("cli")));
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    fn model(slug: &str, efforts: &[&str], default: Option<&str>) -> crate::claude::models::ClaudeModel {
        crate::claude::models::ClaudeModel {
            slug: slug.into(),
            model_id: None,
            display_name: slug.into(),
            default_effort: default.map(str::to_owned),
            efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
            effort_hints: Default::default(),
            more: false,
        }
    }

    #[test]
    fn a_claude_helpers_model_is_held_to_the_accounts_list() {
        let list = [model("opus", &["low", "medium"], Some("medium")), model("claude-opus-4-7", &["medium"], None)];
        let pick = |asked, default| claude_model(&list, asked, default);
        assert_eq!(pick(None, Some("claude-opus-4-7")).unwrap().as_deref(), Some("claude-opus-4-7"));
        assert_eq!(pick(Some("opus"), Some("claude-opus-4-7")).unwrap().as_deref(), Some("opus"));
        assert_eq!(pick(Some("opusplan"), None).unwrap().as_deref(), Some("opusplan"), "a family spelling passes");
        assert!(pick(Some("gpt-6"), None).unwrap_err().contains("this account lists opus, claude-opus-4-7"));
    }
}
