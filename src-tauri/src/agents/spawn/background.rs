//! A spawn as a background helper: the `Spec` background.rs runs it from, and
//! the call that waits for its first turn.

use crate::agents::owed::{owe_asked, shown, Asked};
use crate::agents::registry::{chat_name, reg, register, set_name};
use crate::agents::spawn::folder::count_neighbors;
use crate::agents::spawn::{spawn_is, SpawnParams, Spawned};
use crate::agents::teardown::{forget, Auto};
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

/// The most a model's name may run to: the CLIs' own and a provider's
/// (`gpt-5.5-codex`, `openai/gpt-oss-120b`, `llama3.1:8b`,
/// `claude-opus-5-5[1m]`) are far shorter.
pub(crate) const MODEL_ID_MAX: usize = 256;

/// Whether `m` reads as a model's name: one a spawn names goes on a command
/// line, and one a config names to an agent, whose text is not to come back
/// whole, as a project's config is any folder's file.
pub(crate) fn model_id(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= MODEL_ID_MAX
        && !m.starts_with('-')
        && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._:/@+[]".contains(c))
}

/// The model a spawn names, passed on as given: which ones an account may run
/// is its CLI's to say. None, and the CLI goes by its own settings.
fn model_word(params: &SpawnParams) -> Result<Option<String>, String> {
    let Some(m) = asked(&params.model) else { return Ok(None) };
    if !model_id(m) {
        return Err("model is not a model's name: pass one as its CLI takes it, such as an id luna_account_get lists".into());
    }
    Ok(Some(m.to_owned()))
}

/// A Codex helper's modes: what its spawn names, over its account's and
/// project's config.
pub(in crate::agents) struct CodexModes {
    /// None: left to the config.
    approval: Option<String>,
    reviewer: Option<String>,
    /// `READ_ONLY_NET` for `read-only` with `networkEnabled`.
    sandbox: String,
    /// The sandbox is the config's.
    own_mode: bool,
}

impl CodexModes {
    pub(in crate::agents) fn of(params: &SpawnParams, mode: crate::codex::defaults::Mode) -> Result<CodexModes, String> {
        use crate::codex::defaults::{Mode, CLOSED_APPROVAL, CLOSED_SANDBOX, HELPER_APPROVAL, HELPER_REVIEWER, HELPER_SANDBOX, OWN};
        use crate::codex::launch::{AUTO_REVIEW, READ_ONLY_NET};
        if asked(&params.permission_mode).is_some() {
            return Err("permissionMode is a Claude setting; Codex takes approval, approvalsReviewer and sandbox".into());
        }
        let (approval_asked, reviewer_asked, sandbox_asked) =
            (asked(&params.approval), asked(&params.approvals_reviewer), asked(&params.sandbox));
        let network = params.network_enabled == Some(true);
        let approval = match approval_asked {
            // Luna's own words, gone: what to pass for the same.
            Some(AUTO_REVIEW) => {
                return Err(format!(
                    "approval \"{AUTO_REVIEW}\" is no Codex setting. For the same, pass approval \"on-request\", \
                     approvalsReviewer \"auto_review\" and sandbox \"workspace-write\""
                ))
            }
            Some("never") => Some("never"),
            Some("on-request" | "on-failure") => Some("on-request"),
            Some(a) => return Err(format!("unknown approval \"{a}\"; use never or on-request")),
            None => None,
        };
        let reviewer = match reviewer_asked {
            Some(r @ ("user" | "auto_review")) => Some(r),
            Some(r) => return Err(format!("unknown approvalsReviewer \"{r}\"; use user or auto_review")),
            None => None,
        };
        let sandbox = match sandbox_asked {
            Some(READ_ONLY_NET) => {
                return Err(format!(
                    "sandbox \"{READ_ONLY_NET}\" is no Codex setting. For the same, pass sandbox \"read-only\" and networkEnabled true"
                ))
            }
            Some("read-only") if network => Some(READ_ONLY_NET),
            Some(s @ ("read-only" | "workspace-write" | "danger-full-access")) => Some(s),
            Some(s) => return Err(format!("unknown sandbox \"{s}\"; use read-only, workspace-write or danger-full-access")),
            None => None,
        };
        if network && sandbox != Some(READ_ONLY_NET) {
            return Err("networkEnabled goes with sandbox read-only; the network of workspace-write is its config's \
                        sandbox_workspace_write.network_access"
                .into());
        }
        // Luna chooses only where the spawn leaves all of them unset.
        let luna = mode == Mode::Unset && approval.is_none() && reviewer.is_none() && sandbox.is_none();
        let by_default = |helper: &'static str, closed: &'static str| match mode {
            _ if luna => Some(helper),
            Mode::Closed => Some(closed),
            _ => None,
        };
        let approval = approval.or(by_default(HELPER_APPROVAL, CLOSED_APPROVAL));
        let sandbox = sandbox.or(by_default(HELPER_SANDBOX, CLOSED_SANDBOX));
        Ok(CodexModes {
            approval: approval.map(str::to_owned),
            reviewer: reviewer.or(luna.then_some(HELPER_REVIEWER)).map(str::to_owned),
            sandbox: sandbox.unwrap_or(OWN).to_owned(),
            own_mode: sandbox.is_none(),
        })
    }

    /// What it comes to over the config's own layers. The reviewer has no say:
    /// it answers for a person, and holds nothing.
    pub(in crate::agents) fn reach(&self, account_path: &str, folder: &str) -> crate::codex::defaults::Reach {
        let trust_key = crate::codex::trust::override_key(folder);
        crate::codex::defaults::reach(account_path, folder, Some(&trust_key), self.approval.as_deref(), Some(&self.sandbox))
    }
}

/// The settings a helper runs with: what the request asks for over the
/// account's defaults, refused in the words the new-chat dialog would use.
fn background_spec(params: &SpawnParams, provider: Provider, account_path: &str, folder: &str) -> Result<crate::background::Spec, String> {
    let tools = params.tools.unwrap_or(false);
    match provider {
        Provider::Claude => {
            let of_codex = [&params.approval, &params.approvals_reviewer, &params.sandbox];
            if of_codex.into_iter().any(|v| asked(v).is_some()) || params.network_enabled.is_some() {
                return Err(
                    "approval, approvalsReviewer, sandbox and networkEnabled are Codex settings; Claude takes permissionMode".into()
                );
            }
            let d = crate::claude::defaults::helper_mode(account_path, folder);
            let model = model_word(params)?;
            let effort = match asked(&params.effort) {
                Some(e) => effort_word(e)?,
                None => model.as_deref().map(|m| crate::claude::defaults::effort_of(account_path, folder, m)).unwrap_or_default(),
            };
            // Leave a configured mode to the CLI, and pass Auto when no
            // settings file chose a mode.
            let (mode, own_mode) = match asked(&params.permission_mode) {
                Some(p) if CLAUDE_MODES.contains(&p) => (p.to_string(), false),
                Some(p) => return Err(format!("unknown permission mode \"{p}\"; use {}", CLAUDE_MODES.join(", "))),
                None => (d.value, d.own),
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
                reviewer: None,
                old_reviewer: Default::default(),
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
            let CodexModes { approval, reviewer, sandbox, own_mode } = CodexModes::of(params, mode)?;
            let model = model_word(params)?;
            // A configured level goes for any model, as Codex itself has it;
            // with none, a model asked for runs at its own default, where
            // the account's catalog has the model.
            let listed = || crate::codex::models::models_known(account_path).into_iter().find(|m| Some(&m.slug) == model.as_ref());
            let effort = match asked(&params.effort) {
                Some(e) => effort_word(e)?,
                // `d`'s is the configured model's own level, not this one's.
                None if model.is_some() && d["effortFrom"] == crate::codex::defaults::OWN => {
                    listed().and_then(|m| m.default_effort).unwrap_or_default()
                }
                None => d["effort"].as_str().unwrap_or_default().to_string(),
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
                reviewer,
                old_reviewer: Default::default(),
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
    let named = [&params.permission_mode, &params.approval, &params.approvals_reviewer, &params.sandbox];
    if named.into_iter().any(|v| asked(v).is_some()) {
        None
    } else if spec.own_mode {
        Some("cli")
    } else if spec.provider == Provider::Claude || spec.reviewer.is_some() {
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
    start: impl FnOnce(&str, crate::background::Spec, &str, Option<u64>) -> Result<crate::codex::project_hooks::Skipped, String>,
) -> Result<Spawned, String> {
    let Settled { in_worktree, request, constraints, unrestricted, by_operator } = settled;
    let provider = if params.provider.as_deref() == Some("codex") { Provider::Codex } else { Provider::Claude };
    let project = params.folder.clone().unwrap_or_default();
    // A helper handed its caller's worktree works in it.
    let run_in = in_worktree.clone().unwrap_or_else(|| project.clone());
    // Outside the registry and helper locks: it reads the CLI's files.
    let mut spec = background_spec(&params, provider, &account_path, &run_in)?;
    spec.check_environment_sandbox(&run_in, None, false)?;
    spec.parent = Some(caller.to_string());
    spec.unrestricted = Some(unrestricted);
    spec.operator_under = by_operator.then(|| caller.to_string());
    let id = crate::background::mint_id();
    let mut settings = match provider {
        Provider::Claude => crate::claude::launch::with_role(
            serde_json::json!({
                "model": spec.model, "effort": spec.effort,
                "permissionMode": Some(&spec.mode).filter(|m| *m != crate::claude::defaults::OWN_MODE),
                "background": true,
            }),
            spec.read_only,
            spec.agent.as_deref(),
        ),
        Provider::Codex => {
            let mut settings = crate::codex::defaults::mode_settings(spec.approval.as_deref(), spec.reviewer.as_deref(), &spec.mode);
            settings["model"] = serde_json::json!(spec.model);
            settings["effort"] = serde_json::json!(spec.effort);
            settings["background"] = true.into();
            settings
        }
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
    let (name, given) = name_of(params.name.as_deref(), &params.prompt);
    set_name(&id, &name, given);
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
    let skipped = start(&id, spec, &params.prompt, Some(request)).inspect_err(|_| forget(&id))?;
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
    Ok(Spawned { id, same_folder, mode_from, account_choice: None, skipped })
}

/// A helper's name, and whether its caller gave it: else it is made of its
/// prompt's first words, and stays out of the log (`Registry::given`).
pub(in crate::agents) fn name_of(called: Option<&str>, prompt: &str) -> (String, bool) {
    match called.map(str::trim).filter(|n| !n.is_empty()) {
        Some(called) => (called.to_owned(), true),
        None => (crate::pty::title_from_prompt(prompt).unwrap_or_else(|| "helper".into()), false),
    }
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
            // `read-only` twice: with its network on the second time.
            let network_enabled = (sandbox == Some("network")).then_some(true);
            let sandbox = sandbox.map(|s| if s == "network" { "read-only" } else { s }.to_owned());
            background_spec(&SpawnParams { sandbox, network_enabled, ..Default::default() }, Provider::Codex, account, "").unwrap()
        };
        let configured = || own_sandbox(account, "", None, None, false);
        for sandbox in ["read-only", "network", "workspace-write"] {
            assert_eq!(
                require(&spec(Some(sandbox)).mode, true, configured).unwrap_err(),
                luna_window::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE
            );
            assert!(require(&spec(Some(sandbox)).mode, false, configured).is_ok());
        }
        assert!(require(&spec(Some("danger-full-access")).mode, true, configured).is_ok());
        let default = spec(None);
        assert_eq!(default.reviewer.as_deref(), Some("user"), "its approvals come to the session above it");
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
                    Ok(Default::default())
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
                Ok(Default::default())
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

    /// The config's level is for whatever model runs, as in New chat; only
    /// with none does a named model's own default go, never another model's.
    #[test]
    fn a_codex_helper_that_names_only_a_model_keeps_the_configured_effort() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let account = tempfile::tempdir().unwrap();
        let path = account.path().to_str().unwrap();
        let catalog = r#"{"models":[
            {"slug":"gpt-set","visibility":"list","default_reasoning_level":"medium"},
            {"slug":"gpt-other","visibility":"list","default_reasoning_level":"low"},
            {"slug":"gpt-bare","visibility":"list"}]}"#;
        std::fs::write(account.path().join("models_cache.json"), catalog).unwrap();
        let effort = |model: Option<&str>, effort: Option<&str>| {
            let params = SpawnParams { model: model.map(str::to_owned), effort: effort.map(str::to_owned), ..Default::default() };
            background_spec(&params, Provider::Codex, path, "").unwrap().effort
        };
        let config = |body: &str| std::fs::write(account.path().join("config.toml"), body).unwrap();
        config("model = \"gpt-set\"\nmodel_reasoning_effort = \"high\"\n");
        for model in [None, Some("gpt-set"), Some("gpt-other"), Some("gpt-bare"), Some("gpt-not-listed")] {
            assert_eq!(effort(model, None), "high", "{model:?}");
            assert_eq!(effort(model, Some("minimal")), "minimal", "{model:?}: the one asked for");
        }
        config("model = \"gpt-set\"\n");
        for (model, own) in [(None, "medium"), (Some("gpt-other"), "low"), (Some("gpt-bare"), ""), (Some("gpt-not-listed"), "")] {
            assert_eq!(effort(model, None), own, "{model:?}");
        }
    }

    /// Whatever the account's catalog and Luna's lists have: a model is the
    /// CLI's to know, and to refuse.
    #[test]
    fn a_named_model_goes_as_named_and_none_leaves_it_to_the_cli() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let account = tempfile::tempdir().unwrap();
        let path = account.path().to_str().unwrap();
        std::fs::write(account.path().join("models_cache.json"), r#"{"models":[{"slug":"gpt-listed","visibility":"list"}]}"#).unwrap();
        std::fs::write(account.path().join("config.toml"), "model = \"gpt-listed\"\n").unwrap();
        std::fs::write(account.path().join("settings.json"), r#"{ "model": "opus" }"#).unwrap();
        for provider in [Provider::Claude, Provider::Codex] {
            let model = |m: Option<&str>| {
                let params = SpawnParams { model: m.map(str::to_owned), ..Default::default() };
                background_spec(&params, provider, path, "").map(|s| s.model)
            };
            assert_eq!(model(None), Ok(None), "{provider:?} reads its own config");
            for named in ["gpt-not-listed", "claude-opus-5-5[1m]", "Opus", "openai/gpt-oss-120b"] {
                assert_eq!(model(Some(named)), Ok(Some(named.to_owned())), "{provider:?}");
            }
            for bad in ["--dangerously-skip-permissions", "two words", "line\nbreak"] {
                assert!(model(Some(bad)).is_err(), "{provider:?} {bad}");
            }
        }
    }

    #[test]
    fn a_codex_helpers_effort_is_a_word_passed_as_asked() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let account = tempfile::tempdir().unwrap();
        let path = account.path().to_str().unwrap();
        let effort = |e: &str| background_spec(&SpawnParams { effort: Some(e.into()), ..Default::default() }, Provider::Codex, path, "");
        for bad in ["high\"\nx=1", "--model", "two words"] {
            assert!(effort(bad).err().unwrap().contains("not an effort level"), "{bad}: a plain word only");
        }
        assert_eq!(effort("high").ok().unwrap().effort, "high");
        assert_eq!(effort("XHigh").ok().unwrap().effort, "XHigh", "passed as asked, not lowercased or refused");
        for config in ["model_provider = 'local'", "model_catalog_json = 'models.json'", "model = ["] {
            std::fs::write(account.path().join("config.toml"), config).unwrap();
            assert_eq!(effort("ultra").ok().unwrap().effort, "ultra", "{config}");
        }
    }

    /// A Codex helper's modes are Codex's own settings, each passed as named
    /// (on-failure is Codex's older word for on-request) and no other beside
    /// it: what is left out is its config's.
    #[test]
    fn a_codex_helper_runs_in_the_modes_its_spawn_names() {
        let spec = |approval: Option<&str>, reviewer: Option<&str>, sandbox: Option<&str>, network_enabled: Option<bool>| {
            let own = |v: Option<&str>| v.map(str::to_owned);
            let p = SpawnParams {
                approval: own(approval),
                approvals_reviewer: own(reviewer),
                sandbox: own(sandbox),
                network_enabled,
                ..Default::default()
            };
            background_spec(&p, Provider::Codex, "", "").map(|s| (s.approval, s.reviewer, s.mode))
        };
        let is = |approval: Option<&str>, reviewer: Option<&str>, mode: &str| {
            Ok((approval.map(str::to_owned), reviewer.map(str::to_owned), mode.to_owned()))
        };
        assert_eq!(spec(Some("never"), None, None, None), is(Some("never"), None, "codex"));
        assert_eq!(spec(Some("on-failure"), None, Some("workspace-write"), None), is(Some("on-request"), None, "workspace-write"));
        assert_eq!(spec(None, Some("auto_review"), None, None), is(None, Some("auto_review"), "codex"));
        // Codex's `--approve-for-me`, in its own settings; and each beside another.
        let reviewed = spec(Some("on-request"), Some("auto_review"), Some("workspace-write"), None);
        assert_eq!(reviewed, is(Some("on-request"), Some("auto_review"), "workspace-write"));
        assert_eq!(spec(None, Some("user"), Some("read-only"), None), is(None, Some("user"), "read-only"));
        // read-only with its network on, one word inside Luna.
        assert_eq!(spec(Some("never"), None, Some("read-only"), Some(true)), is(Some("never"), None, "read-only-net"));
        assert_eq!(spec(None, None, Some("read-only"), Some(false)), is(None, None, "read-only"));
        for sandbox in [None, Some("workspace-write"), Some("danger-full-access")] {
            assert!(spec(None, None, sandbox, Some(true)).unwrap_err().contains("goes with sandbox read-only"), "{sandbox:?}");
        }
        assert!(spec(Some("untrusted"), None, None, None).unwrap_err().contains("unknown approval"), "0.169.0 refuses to start with it");
        assert!(spec(None, Some("reviewer"), None, None).unwrap_err().contains("unknown approvalsReviewer"));
        let claude = SpawnParams { network_enabled: Some(true), ..Default::default() };
        assert!(background_spec(&claude, Provider::Claude, "", "").err().unwrap().contains("Codex settings"));
    }

    /// Luna's own words of before are refused, each with Codex's for the same.
    #[test]
    fn the_words_luna_made_up_are_refused_with_what_to_pass() {
        let spec = |p: SpawnParams| background_spec(&p, Provider::Codex, "", "").err().unwrap();
        let why = spec(SpawnParams { approval: Some("auto-review".into()), ..Default::default() });
        for part in ["approval \"on-request\"", "approvalsReviewer \"auto_review\"", "sandbox \"workspace-write\""] {
            assert!(why.contains(part), "{why}");
        }
        let why = spec(SpawnParams { sandbox: Some("read-only-net".into()), ..Default::default() });
        assert!(why.contains("sandbox \"read-only\" and networkEnabled true"), "{why}");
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
        // Codex's own Auto, its approvals to a person.
        assert_eq!((s.mode.as_str(), s.own_mode, s.approval.as_deref()), ("workspace-write", false, Some("on-request")));
        assert_eq!(s.reviewer.as_deref(), Some("user"));
        assert_eq!(mode_source(&omitted, &spec()), Some("luna"));
        for config in
            ["sandbox_mode = \"danger-full-access\"\n", "default_permissions = \"mine\"\n", "approvals_reviewer = \"auto_review\"\n"]
        {
            std::fs::write(account.join("config.toml"), config).unwrap();
            let s = spec();
            assert_eq!(
                (s.mode.as_str(), s.own_mode, s.approval.as_deref(), s.reviewer.as_deref()),
                ("codex", true, None, None),
                "{config}"
            );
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
        assert_eq!((s.mode.as_str(), s.approval, s.reviewer), ("workspace-write", None, None));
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
        assert_eq!((s.mode.as_str(), s.own_mode, mode_source(&omitted, &s)), ("claude", true, Some("cli")));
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
}
