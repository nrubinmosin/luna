//! Who may let a helper do what it would otherwise be held from
//! (docs/adr/0046-authority-is-one-bit.md).
//!
//! Luna compares modes by one bit. A session runs unrestricted when nothing
//! contains it: Claude Code in `bypassPermissions`, Codex in the sandbox
//! `danger-full-access`, whatever its approval policy. Every other mode is
//! held, and held modes are not ranked: their names do not say which of two
//! allows more.
//!
//! - A helper starts unrestricted only under a parent that is
//!   (`of_spawn`), and a `luna_session_answer` with `allow` counts only
//!   from a session that is (`lets_itself`). Anything else goes to the
//!   operator (operator.rs, escalate.rs).
//! - What cannot be read counts against whoever asks: a helper that may be
//!   unrestricted needs leave as one that is, and what only may be gives no
//!   leave to others.
//! - A person's chat counts by its launch, recorded in its settings
//!   (`UNRESTRICTED`), until its CLI reports another mode (`chat_reports`). A
//!   helper counts once its CLI has said, in the turn running now, that it
//!   runs so (background/events.rs `runs_in`). Either only while its process
//!   is there (registry.rs `Standing`).
//! - Each turn of a helper that has leave asks again whether it still does,
//!   its parent being another one, or in another mode, since
//!   (`hold_to_parent`): if not, it starts held. After a restart of the core
//!   Luna may not be able to tell yet (`Leave`): that turn alone does. What its CLI says it runs in
//!   is held to that at every turn, as its config, an agent's definition or a
//!   managed policy may say otherwise.

use crate::agents::registry::{descendants, is_dev, parent_of, reg, stands, Known, Standing};
use crate::agents::spawn::background::{asked, CodexModes};
use crate::agents::spawn::SpawnParams;
use crate::claude::defaults::{Configured, UNRESTRICTED_MODE};
use crate::codex::defaults::{FULL_ACCESS, HELPER_APPROVAL, HELPER_REVIEWER, HELPER_SANDBOX, OWN};
use crate::provider::Provider;
use serde_json::Value;
use std::sync::atomic::Ordering::SeqCst;

/// Where a chat's settings keep the bit. Not among what
/// `luna_session_get` shows: it is Luna's reading of the mode, not the mode.
pub(crate) const UNRESTRICTED: &str = "unrestricted";

/// Beside it, for a chat whose mode is left to Claude Code: whether the last
/// hook to name one named another than bypass (`chat_reports`).
pub(crate) const REPORTED_OTHER: &str = "reportedOther";

/// In what `register` is given for such a chat, where it is resumed: whether it
/// comes back in the mode its settings name (`resumes_by_settings`). Not kept.
pub(crate) const RESUMES_BY_SETTINGS: &str = "resumesBySettings";

/// A mode in its CLI's own words, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mode {
    pub(crate) words: String,
    pub(crate) from: String,
}

/// A spawn only the operator can let through: what the helper would run in,
/// and what its parent does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Need {
    pub(crate) child: Mode,
    pub(crate) parent: Mode,
}

/// Whether a chat's launch says which mode it runs in, so that nothing of its
/// CLI's is to be heard first. Always for Codex, whose hooks name no sandbox:
/// where Luna passes none, `codex_chat` and `codex_resumes_held` have read what
/// it goes by.
pub(in crate::agents) fn passes_its_mode(provider: Provider, settings: &Value) -> bool {
    provider == Provider::Codex
        || settings["modeFrom"] != "cli"
            && settings["permissionMode"].as_str().is_some_and(|mode| !mode.is_empty() && mode != crate::claude::defaults::OWN_MODE)
}

/// The bit of a chat's settings. One from before Luna recorded it goes by
/// the mode it names itself; a mode left to its CLI is not known, so held.
pub(in crate::agents) fn recorded(provider: Provider, settings: &Value) -> bool {
    if let Some(unrestricted) = settings[UNRESTRICTED].as_bool() {
        return unrestricted;
    }
    match provider {
        Provider::Claude => settings["permissionMode"] == UNRESTRICTED_MODE && settings["modeFrom"] != "cli",
        Provider::Codex => settings["sandbox"] == FULL_ACCESS && settings["approval"] != crate::codex::launch::AUTO_REVIEW,
    }
}

/// What lets `caller` allow on its own word, if anything does now: it runs
/// unrestricted, for all its CLI has yet to say (`Registry::unproven`), and its
/// process is there. Asked once more where the decision
/// is made, as the launch may end meanwhile. The test build's dev caller
/// stands in for the person.
pub(in crate::agents) fn lets_itself(caller: &str) -> Option<Standing> {
    let r = reg().lock().unwrap_or_else(|e| e.into_inner());
    if !stands(&r, caller) {
        return None;
    }
    if is_dev(caller) {
        return Some(std::sync::Arc::new(true.into()));
    }
    r.standing.get(caller).filter(|s| s.load(SeqCst) && !r.unproven.contains(caller)).cloned()
}

/// Claude Code said, in a hook of the person's chat `id`, which mode it is in:
/// one started unrestricted that has moved to another counts as held for the
/// rest of its launch, and its helpers with it. A hook never gives the bit, as
/// what runs in the chat could send one; it only bears out the one of a launch
/// that did not settle it (`Registry::unproven`).
pub(crate) fn chat_reports(id: &str, mode: &str) {
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let Some(k) = r.known.get_mut(id).filter(|k| k.is_persons_chat() && k.provider == Provider::Claude) else { return };
    if !passes_its_mode(k.provider, &k.settings) {
        k.settings[REPORTED_OTHER] = (mode != UNRESTRICTED_MODE).into();
    }
    if mode == UNRESTRICTED_MODE {
        r.unproven.remove(id);
        return;
    }
    if !recorded(k.provider, &k.settings) {
        return;
    }
    k.settings[UNRESTRICTED] = false.into();
    if let Some(standing) = r.standing.get(id) {
        standing.store(false, SeqCst);
    }
    drop(r);
    crate::log::info("agents", &format!("{}: no longer unrestricted, its CLI reports another mode", crate::agents::label(id)));
    leave_lost(id);
}

/// Whether a helper let run unrestricted once still may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    Yes,
    /// Its parent is known to run held, or is gone for good.
    No,
    /// A session above it was started again, or is yet to be, and nothing has
    /// said since which mode it runs in.
    NotYet,
}

/// The operator's yes was to it under the parent it has now, or that parent
/// runs unrestricted and still may itself. One with no parent left may not.
fn still_allowed(id: &str) -> Leave {
    allowed_within(id, 16)
}

fn allowed_within(id: &str, generations: u8) -> Leave {
    let Some(parent) = parent_of(id).filter(|_| generations > 0) else { return Leave::No };
    if is_dev(&parent) || crate::background::leave_of(id).is_some_and(|leave| leave.operator_under.as_ref() == Some(&parent)) {
        return Leave::Yes;
    }
    // In one look: a chat about to register is unknown or itself, never gone.
    let by_chat = {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        match r.known.get(&parent) {
            // Not among the chats the last core saved, and yet to be started.
            // One that is deleted leaves its helpers to another parent or to
            // none.
            None => Some(Leave::NotYet),
            Some(k) if !k.is_persons_chat() => None,
            // Its pane has yet to start it under this core, in whichever mode
            // it is set to by then: what was saved of it is no answer.
            Some(k) if k.waiting => Some(Leave::NotYet),
            Some(k) if !recorded(k.provider, &k.settings) => Some(Leave::No),
            Some(_) if r.unproven.contains(&parent) => Some(Leave::NotYet),
            Some(_) => Some(Leave::Yes),
        }
    };
    if let Some(leave) = by_chat {
        return leave;
    }
    match crate::background::leave_of(&parent) {
        Some(leave) if leave.from_before => match leave.ran_unrestricted {
            Some(true) => Leave::Yes,
            Some(false) => Leave::No,
            None => Leave::NotYet,
        },
        Some(leave) if leave.may_run_unrestricted && (leave.held_for_now || leave.ran_unrestricted != Some(false)) => {
            let spoke = !leave.held_for_now && leave.ran_unrestricted.is_some();
            match allowed_within(&parent, generations - 1) {
                Leave::Yes if !spoke => Leave::NotYet,
                above => above,
            }
        }
        // Being made, or being deleted: what is under it then has another parent.
        None => Leave::NotYet,
        Some(_) => Leave::No,
    }
}

/// Whether the launch of chat `id` counts as unrestricted, and whether a hook
/// of its has to say so first.
#[cfg(test)]
pub(crate) fn bit_for_test(id: &str) -> (bool, bool) {
    let r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let k = &r.known[id];
    (recorded(k.provider, &k.settings), r.unproven.contains(id))
}

/// The chat `id` was started again, and has not said its mode.
#[cfg(test)]
pub(crate) fn unproven_for_test(id: &str) {
    reg().lock().unwrap_or_else(|e| e.into_inner()).unproven.insert(id.to_string());
}

/// Whether helper `id` was let run unrestricted and Luna cannot tell yet
/// whether it still may.
pub(crate) fn not_known_yet(id: &str) -> bool {
    crate::background::leave_of(id).is_some_and(|leave| leave.may_run_unrestricted) && still_allowed(id) == Leave::NotYet
}

/// The registry's words for a helper's mode.
const MODE_SETTINGS: [&str; 6] = ["permissionMode", "approval", "approvalsReviewer", "sandbox", "networkEnabled", "modeFrom"];

/// As a turn of helper `id` is about to start: one let run unrestricted that
/// may no longer (`still_allowed`) starts in its CLI's own Auto from here on.
/// Where Luna cannot tell yet, this turn does, its own mode is kept, and the
/// next turn is judged again. Its parent hears which. Called with no lock held.
pub(crate) fn hold_to_parent(id: &str) {
    let Some(leave) = crate::background::leave_of(id).filter(|leave| leave.may_run_unrestricted) else { return };
    let for_now = match still_allowed(id) {
        Leave::Yes => {
            return if leave.held_for_now {
                back_to_its_own(id)
            }
        }
        Leave::No => false,
        Leave::NotYet if leave.held_for_now => return,
        Leave::NotYet => true,
    };
    let own = for_now.then(|| {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let words = |k: &Known| MODE_SETTINGS.iter().filter_map(|key| Some((key.to_string(), k.settings.get(key)?.clone()))).collect();
        Value::Object(r.known.get(id).map(words).unwrap_or_default())
    });
    let Some(provider) = crate::background::start_held(id, own) else { return };
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let Some(k) = r.known.get_mut(id) else { return };
    let words = match provider {
        Provider::Claude => {
            k.settings["permissionMode"] = crate::claude::defaults::LUNA_MODE.into();
            format!("permissionMode {}", crate::claude::defaults::LUNA_MODE)
        }
        Provider::Codex => {
            let held = crate::codex::defaults::mode_settings(Some(HELPER_APPROVAL), Some(HELPER_REVIEWER), HELPER_SANDBOX);
            if let (Some(settings), Value::Object(held)) = (k.settings.as_object_mut(), held) {
                settings.remove("networkEnabled");
                settings.extend(held);
            }
            format!("approval {HELPER_APPROVAL}, sandbox {HELPER_SANDBOX}")
        }
    };
    k.settings["modeFrom"] = "luna".into();
    if let Some(parent) = k.parent.clone() {
        let line = if for_now {
            format!(
                "Helper {id} was started unrestricted. Since Luna's core restarted, not every session above it has said yet that it still \
                 runs so. Until they have, its turns run held: {words}. Its own mode is kept, and Luna looks again as each turn starts"
            )
        } else {
            format!(
                "Helper {id} was started unrestricted, which its parent does not run as now, so from this turn on it runs held: {words}. \
                 For an unrestricted one, spawn it anew: Luna asks the user"
            )
        };
        r.news.push((parent, line));
    }
    drop(r);
    let why = if for_now { "its parent has not said yet that it runs unrestricted" } else { "its parent does not run unrestricted" };
    crate::log::info("agents", &format!("{}: starts held, {why}", crate::agents::label(id)));
}

/// Helper `id`, held for now, may run unrestricted after all.
fn back_to_its_own(id: &str) {
    let Some(Value::Object(own)) = crate::background::let_again(id) else { return };
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(settings) = r.known.get_mut(id).and_then(|k| k.settings.as_object_mut()) {
        for key in MODE_SETTINGS {
            settings.remove(key);
        }
        settings.extend(own);
    }
    drop(r);
    crate::log::info("agents", &format!("{}: starts in its own mode again, its parent runs unrestricted", crate::agents::label(id)));
}

/// Helper `id` has another parent: it and those under it that may no longer
/// run unrestricted finish the turn they are in, and allow nothing in it.
pub(in crate::agents) fn parent_changed(id: &str) {
    silence([id.to_string()]);
    leave_lost(id);
}

/// Session `id` runs unrestricted no more: `parent_changed` for those under it.
pub(in crate::agents) fn leave_lost(id: &str) {
    let under = descendants(&reg().lock().unwrap_or_else(|e| e.into_inner()), id);
    silence(under);
}

fn silence(helpers: impl IntoIterator<Item = String>) {
    for id in helpers {
        if crate::background::leave_of(&id).is_some_and(|leave| leave.may_run_unrestricted) && still_allowed(&id) != Leave::Yes {
            crate::background::says_nothing_more(&id);
        }
    }
}

/// The mode a session was started in, as a message names it.
fn mode_of(k: &Known) -> Mode {
    let text = |key: &str| k.settings[key].as_str().filter(|v| !v.is_empty());
    let words = match k.provider {
        Provider::Claude => match text("permissionMode") {
            None | Some(crate::claude::defaults::OWN_MODE) => "permissionMode as Claude Code's own settings have it".into(),
            Some(mode) => format!("permissionMode {mode}"),
        },
        Provider::Codex => match (text("approval"), text("sandbox")) {
            (None | Some(OWN), None | Some(OWN)) => "approval_policy and sandbox_mode as Codex's own config has them".into(),
            (approval, sandbox) => {
                let word = |v: Option<&str>| v.filter(|v| *v != OWN).unwrap_or("from Codex's own config").to_owned();
                format!("approval_policy {}, sandbox_mode {}", word(approval), word(sandbox))
            }
        },
    };
    let moved = k.is_persons_chat() && k.settings[UNRESTRICTED] == false && k.settings["permissionMode"] == UNRESTRICTED_MODE;
    let from = match (text("modeFrom"), k.is_persons_chat()) {
        _ if moved => "as it was started; its CLI has reported another mode since",
        (Some("cli"), _) => "from its CLI's settings when it started",
        (Some("luna"), _) => "Luna's default when it started",
        (Some("closed"), _) => "Luna's, as its Codex config would not read",
        (_, true) => "named when the chat was started",
        (_, false) => "named in its spawn",
    };
    Mode { words, from: from.into() }
}

/// `mode_of` for the operator's request.
pub(in crate::agents) fn mode_of_session(id: &str) -> Mode {
    let r = reg().lock().unwrap_or_else(|e| e.into_inner());
    match r.known.get(id) {
        Some(k) => mode_of(k),
        None => Mode { words: "a mode Luna does not know".into(), from: "no record of its start".into() },
    }
}

/// What the helper `params` ask for would run in, where that is unrestricted
/// or may be; None where it is held. A mode no CLI has is the spawn's own
/// refusal to make, so held here.
fn unrestricted_child(params: &SpawnParams, provider: Provider, account: &str, folder: &str) -> Result<Option<Mode>, String> {
    if provider == Provider::Codex {
        let modes = CodexModes::of(params, crate::codex::defaults::helper_mode(account, folder))?;
        let reach = modes.reach(account, folder);
        return Ok(reach.may_be_unrestricted().then(|| {
            let (words, from) = reach.words();
            Mode { words, from }
        }));
    }
    if let Some(named) = asked(&params.permission_mode) {
        let mode = Mode { words: format!("permissionMode {named}"), from: "named in the spawn".into() };
        return Ok((named == UNRESTRICTED_MODE).then_some(mode));
    }
    let configured = crate::claude::defaults::configured_mode(account, folder);
    if !configured.may_be_unrestricted() {
        return Ok(None);
    }
    Ok(match configured {
        Configured::Mode(mode, file) => Some(Mode { words: format!("permissionMode {mode}"), from: file.display().to_string() }),
        Configured::Unknown(what, file) => Some(Mode { words: what, from: file.display().to_string() }),
        Configured::Unset => None,
    })
}

/// What a spawn by `caller` comes to: whether its helper runs unrestricted
/// or may, for all Luna can read, and the operator's yes it needs first, if any. Reads the CLIs' settings:
/// called with no lock held.
pub(in crate::agents) fn of_spawn(
    caller: &str,
    params: &SpawnParams,
    provider: Provider,
    account: &str,
    folder: &str,
) -> Result<(bool, Option<Need>), String> {
    let Some(child) = unrestricted_child(params, provider, account, folder)? else { return Ok((false, None)) };
    let need = lets_itself(caller).is_none().then(|| Need { child, parent: mode_of_session(caller) });
    Ok((true, need))
}

/// Why a spawn did not go through: both sides in their CLIs' words, where each
/// came from, and what to do about it. `why`: what came of asking the
/// operator, a clause of its own.
pub(in crate::agents) fn refusal(need: &Need, provider: Provider, why: &str) -> String {
    let fix = match provider {
        Provider::Claude => "permissionMode auto",
        Provider::Codex => "sandbox workspace-write",
    };
    format!(
        "this helper would run unrestricted, or Luna cannot tell that it would not: {} ({}). You do not: {} ({}). Only a \
         session that runs unrestricted starts one that does, or the operator lets it, and {why}. No helper was started. \
         Name a mode in the spawn, {fix} for one",
        need.child.words, need.child.from, need.parent.words, need.parent.from
    )
}

/// Whether a chat of the person's on Claude Code starts unrestricted: `mode`
/// as it is passed, or the settings' own where it is left to them. An `agent`
/// may name a mode of its own there, which Luna does not read.
pub(crate) fn claude_chat(mode: &str, agent: Option<&str>, account: &str, folder: &str) -> bool {
    if mode == crate::claude::defaults::OWN_MODE {
        return agent.is_none() && crate::claude::defaults::configured_mode(account, folder).is_unrestricted();
    }
    mode == UNRESTRICTED_MODE
}

/// Whether a chat resumed with no mode passed comes back in the one its CLI's
/// settings name, so that `claude_chat` is right about it: `--resume` restores
/// the mode the session was last in, but for bypass and for Manual (`default`).
/// Reads the transcript: called with no lock held.
pub(crate) fn resumes_by_settings(transcript: Option<&std::path::Path>) -> bool {
    transcript.and_then(crate::claude::session::last_permission_mode).is_some_and(|mode| mode == UNRESTRICTED_MODE || mode == "default")
}

/// `claude_chat` for Codex's `approval` and `sandbox`.
pub(crate) fn codex_chat(approval: &str, sandbox: &str, account: &str, folder: &str, trust_key: Option<&str>) -> bool {
    crate::codex::defaults::reach(account, folder, trust_key, Some(approval), Some(sandbox)).is_unrestricted()
}

/// Whether Codex thread `resume` comes back in a sandbox, whatever its config
/// says now: with no `sandbox` passed Codex restores the one saved with it. A
/// saved one Luna cannot tell counts as none, as no hook would clear the doubt.
/// Reads the rollout: called with no lock held.
pub(crate) fn codex_resumes_held(sandbox: &str, account: &str, folder: &str, trust_key: Option<&str>, resume: Option<&str>) -> bool {
    use crate::codex::environment::{own_sandbox, Sandbox};
    sandbox == OWN && resume.is_some() && own_sandbox(account, folder, trust_key, resume, false) == Sandbox::Sandboxed
}

/// Why a helper's turn was ended: its CLI says it runs unrestricted, which
/// neither its parent nor the operator let it.
pub(crate) fn turn_refused(reported: &str) -> String {
    format!(
        "its CLI ran this turn unrestricted ({reported}), which the helper was not started with, so Luna ended the turn. \
         Its settings, its agent's definition or a managed policy say so since. Spawn a new helper with a mode named"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::registry::register;
    use crate::agents::teardown::forget;
    use crate::codex::defaults::NEVER;
    use serde_json::json;
    use std::path::{Path, PathBuf};

    const BYPASS: &str = "bypassPermissions";

    struct Folders {
        root: PathBuf,
        account: String,
        folder: String,
    }

    impl Folders {
        fn new(name: &str) -> Folders {
            crate::codex::config::use_empty_machine_layers_for_test();
            let root = std::env::temp_dir().join(format!("luna-authority-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let made = |part: &str| {
                let dir = root.join(part);
                std::fs::create_dir_all(&dir).unwrap();
                dir.to_string_lossy().into_owned()
            };
            Folders { account: made("account"), folder: made("project"), root }
        }

        /// Writes `body` as a layer of `provider`'s, and gives its path.
        fn config(&self, provider: Provider, of_project: bool, body: &str) -> String {
            let file = match (provider, of_project) {
                (Provider::Claude, false) => Path::new(&self.account).join("settings.json"),
                (Provider::Claude, true) => Path::new(&self.folder).join(".claude").join("settings.json"),
                (Provider::Codex, false) => Path::new(&self.account).join("config.toml"),
                (Provider::Codex, true) => Path::new(&self.folder).join(".codex").join("config.toml"),
            };
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, body).unwrap();
            file.to_string_lossy().into_owned()
        }

        fn spawn(&self, caller: &str, params: &SpawnParams, provider: Provider) -> (bool, Option<Need>) {
            of_spawn(caller, params, provider, &self.account, &self.folder).unwrap()
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn claude(mode: &str) -> SpawnParams {
        SpawnParams { permission_mode: Some(mode.into()), ..Default::default() }
    }

    fn codex(approval: &str, sandbox: &str) -> SpawnParams {
        SpawnParams { approval: Some(approval.into()), sandbox: Some(sandbox.into()), ..Default::default() }
    }

    /// The settings of a chat whose mode is left to Claude Code's own.
    fn own(unrestricted: bool) -> Value {
        json!({ "permissionMode": crate::claude::defaults::OWN_MODE, "modeFrom": "cli", UNRESTRICTED: unrestricted })
    }

    /// The same as `pty/start.rs` gives them where the chat is resumed.
    fn resumed(unrestricted: bool, by_settings: bool) -> Value {
        let mut settings = own(unrestricted);
        settings[RESUMES_BY_SETTINGS] = by_settings.into();
        settings
    }

    fn chat(id: &str, provider: Provider, settings: Value) {
        register(id, provider, "C:/p", "C:/acc", None, true, settings);
    }

    /// The managed settings of the machine the tests run on are none of theirs.
    fn managed() -> bool {
        crate::claude::defaults::managed_mode_for_test()
    }

    #[test]
    fn a_named_mode_is_unrestricted_or_held_and_only_an_unrestricted_parent_gives_the_first() {
        let f = Folders::new("named");
        let parents = [
            ("au-c-bypass", Provider::Claude, json!({ "permissionMode": BYPASS }), true),
            ("au-c-auto", Provider::Claude, json!({ "permissionMode": "auto" }), false),
            ("au-x-full", Provider::Codex, json!({ "approval": NEVER, "sandbox": FULL_ACCESS }), true),
            ("au-x-asks", Provider::Codex, json!({ "approval": "on-request", "sandbox": FULL_ACCESS }), true),
            ("au-x-boxed", Provider::Codex, json!({ "approval": NEVER, "sandbox": "workspace-write" }), false),
            ("au-x-review", Provider::Codex, json!({ "approval": "auto-review", "sandbox": FULL_ACCESS }), false),
        ];
        for (id, provider, settings, _) in &parents {
            chat(id, *provider, settings.clone());
        }
        // Without a sandbox, what Codex would ask makes no difference.
        let open = [
            (Provider::Claude, claude(BYPASS)),
            (Provider::Codex, codex(NEVER, FULL_ACCESS)),
            (Provider::Codex, codex("on-request", FULL_ACCESS)),
        ];
        let held = ["default", "acceptEdits", "auto", "plan", "dontAsk"].map(|mode| (Provider::Claude, claude(mode))).into_iter().chain(
            [(NEVER, "workspace-write"), (NEVER, "read-only"), ("on-request", "workspace-write"), ("on-request", "")]
                .map(|(approval, sandbox)| (Provider::Codex, codex(approval, sandbox))),
        );
        let held: Vec<_> = held.collect();
        for (id, _, _, unrestricted) in &parents {
            assert_eq!(lets_itself(id).is_some(), *unrestricted, "{id}");
            for (provider, params) in &open {
                let (is, need) = f.spawn(id, params, *provider);
                assert!(is);
                assert_eq!(need.is_none(), *unrestricted, "{id} {provider:?} {need:?}");
                if let Some(need) = need {
                    assert_eq!(need.child.from, "named in the spawn");
                    assert_eq!(need.parent.from, "named when the chat was started");
                }
            }
            // Held modes are not compared: any parent starts any.
            for (provider, params) in &held {
                assert_eq!(f.spawn(id, params, *provider), (false, None), "{id} {provider:?}");
            }
        }
        for (id, ..) in &parents {
            forget(id);
        }
    }

    #[test]
    fn a_mode_left_out_counts_as_the_config_has_it() {
        if managed() {
            return;
        }
        let f = Folders::new("config");
        chat("au-cfg-held", Provider::Codex, json!({ "approval": "on-request", "sandbox": "workspace-write" }));
        chat("au-cfg-open", Provider::Claude, json!({ "permissionMode": BYPASS }));
        let none = SpawnParams::default();
        // Nothing set: Luna passes a held mode.
        for provider in [Provider::Claude, Provider::Codex] {
            assert_eq!(f.spawn("au-cfg-held", &none, provider), (false, None));
        }
        let open_claude = r#"{ "permissions": { "defaultMode": "bypassPermissions" } }"#;
        let open_codex = "approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n";
        let mut files = Vec::new();
        for (provider, body, words) in [
            (Provider::Claude, open_claude, "permissionMode bypassPermissions"),
            (Provider::Codex, open_codex, "approval_policy never, sandbox_mode danger-full-access"),
        ] {
            let file = f.config(provider, false, body);
            let (is, need) = f.spawn("au-cfg-held", &none, provider);
            let need = need.expect("above its parent");
            assert!(is);
            assert_eq!((need.child.words.as_str(), &need.child.from), (words, &file));
            assert_eq!(need.parent.words, "approval_policy on-request, sandbox_mode workspace-write");
            assert_eq!(f.spawn("au-cfg-open", &none, provider), (true, None), "its parent runs unrestricted too");
            files.push(file);
        }
        // A reviewer named by itself leaves the sandbox to the config, and
        // answers for no sandbox that is not there.
        let reviewer = SpawnParams { approvals_reviewer: Some("auto_review".into()), ..Default::default() };
        let (is, need) = f.spawn("au-cfg-held", &reviewer, Provider::Codex);
        assert!(is);
        assert_eq!(need.expect("above its parent").child.from, files[1]);
        let reviewed = SpawnParams { approvals_reviewer: Some("auto_review".into()), ..codex("on-request", "workspace-write") };
        assert_eq!(f.spawn("au-cfg-held", &reviewed, Provider::Codex), (false, None));
        // A held mode named in the spawn beats the config.
        assert_eq!(f.spawn("au-cfg-held", &claude("default"), Provider::Claude), (false, None));
        assert_eq!(f.spawn("au-cfg-held", &codex("on-request", "workspace-write"), Provider::Codex), (false, None));
        // The project's word is above the account's, either way.
        f.config(Provider::Claude, true, r#"{ "permissions": { "defaultMode": "plan" } }"#);
        assert_eq!(f.spawn("au-cfg-held", &none, Provider::Claude), (false, None));
        // But a `bypassPermissions` or an `auto` of the project's own is not
        // in force (claude/defaults.rs `in_force`).
        let account = f.config(Provider::Claude, false, r#"{ "permissions": { "defaultMode": "plan" } }"#);
        f.config(Provider::Claude, true, open_claude);
        assert_eq!(f.spawn("au-cfg-held", &none, Provider::Claude), (false, None));
        f.config(Provider::Claude, false, open_claude);
        assert_eq!(f.spawn("au-cfg-held", &none, Provider::Claude).1.expect("the account's still is").child.from, account);
        f.config(Provider::Claude, true, r#"{ "permissions": { "defaultMode": "auto" } }"#);
        assert_eq!(f.spawn("au-cfg-held", &none, Provider::Claude), (false, None), "neither is, and Luna passes Auto");
        for id in ["au-cfg-held", "au-cfg-open"] {
            forget(id);
        }
    }

    #[test]
    fn a_config_luna_cannot_read_counts_against_the_helper() {
        if managed() {
            return;
        }
        let f = Folders::new("unknown");
        chat("au-unk-held", Provider::Claude, json!({ "permissionMode": "default" }));
        let none = SpawnParams::default();
        for body in ["{ not json", r#"{ "permissions": { "defaultMode": "yolo" } }"#, r#"{ "permissions": { "defaultMode": 7 } }"#] {
            let file = f.config(Provider::Claude, false, body);
            let (is, need) = f.spawn("au-unk-held", &none, Provider::Claude);
            assert!(is, "{body}");
            assert_eq!(need.expect("the operator's").child.from, file, "{body}");
            assert_eq!(f.spawn("au-unk-held", &claude("default"), Provider::Claude), (false, None), "a named mode is known");
        }
        // For Codex Luna names a held pair itself where the config will not
        // read, so nothing is left to it.
        f.config(Provider::Codex, false, "approval_policy = [never\n");
        assert_eq!(f.spawn("au-unk-held", &none, Provider::Codex), (false, None));
        // One key named and the other left to a profile of the config's own.
        f.config(Provider::Codex, false, "default_permissions = \"mine\"\n[permissions.mine]\n");
        let never = SpawnParams { approval: Some(NEVER.into()), ..Default::default() };
        assert!(f.spawn("au-unk-held", &never, Provider::Codex).1.is_some());
        // A managed layer goes over what the spawn names, whatever it says.
        let policy = f.root.join("managed_config.toml");
        crate::codex::config::MANAGED_FOR_TEST.with(|file| file.replace(Some(policy.clone())));
        for (body, held) in [
            ("approval_policy = \"never\"\n", true),
            ("sandbox_mode = \"danger-full-access\"\n", false),
            ("approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n", false),
            ("approval_policy = [never\n", false),
        ] {
            std::fs::write(&policy, body).unwrap();
            let need = f.spawn("au-unk-held", &codex("on-request", "workspace-write"), Provider::Codex).1;
            assert_eq!(need.is_none(), held, "{body}");
            assert!(held || need.unwrap().child.from.contains("managed_config.toml"));
        }
        crate::codex::config::MANAGED_FOR_TEST.with(|file| file.replace(None));
        forget("au-unk-held");
    }

    #[test]
    fn a_persons_chat_counts_by_how_it_was_launched() {
        if managed() {
            return;
        }
        let f = Folders::new("chat");
        let by_claude = |mode: &str, agent: Option<&str>| claude_chat(mode, agent, &f.account, &f.folder);
        assert!(by_claude(BYPASS, None) && !by_claude("auto", None));
        let own = crate::claude::defaults::OWN_MODE;
        assert!(!by_claude(own, None), "nothing set");
        f.config(Provider::Claude, false, "{ not json");
        assert!(!by_claude(own, None), "unknown counts as held");
        f.config(Provider::Claude, false, r#"{ "permissions": { "defaultMode": "bypassPermissions" } }"#);
        assert!(by_claude(own, None));
        assert!(!by_claude(own, Some("checker")), "an agent may name a mode of its own");
        f.config(Provider::Claude, true, r#"{ "permissions": { "defaultMode": "auto" } }"#);
        assert!(!by_claude(own, None), "the project's auto puts the account's out of force");
        f.config(Provider::Claude, false, "{}");
        f.config(Provider::Claude, true, r#"{ "permissions": { "defaultMode": "bypassPermissions" } }"#);
        assert!(!by_claude(own, None), "a folder's own files never make a chat unrestricted");

        let by_codex = |approval: &str, sandbox: &str| codex_chat(approval, sandbox, &f.account, &f.folder, None);
        assert!(by_codex(NEVER, FULL_ACCESS) && by_codex("on-request", FULL_ACCESS) && !by_codex(NEVER, "workspace-write"));
        assert!(!by_codex(OWN, OWN), "nothing set");
        f.config(Provider::Codex, false, "approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n");
        assert!(by_codex(OWN, OWN));
        f.config(Provider::Codex, true, "sandbox_mode = \"workspace-write\"\n");
        assert!(!by_codex(OWN, OWN), "a project layer Codex may read says otherwise");
        f.config(Provider::Codex, false, "approval_policy = [never\n");
        assert!(!by_codex(OWN, OWN), "unknown counts as held");

        // The record is the start's: a mode left to the CLI is not guessed.
        chat("au-chat-own", Provider::Claude, json!({ "permissionMode": BYPASS, "modeFrom": "cli" }));
        chat("au-chat-said", Provider::Claude, json!({ "permissionMode": own, "modeFrom": "cli", UNRESTRICTED: true }));
        let lets = |id: &str| lets_itself(id).is_some();
        assert!(!lets("au-chat-own") && lets("au-chat-said"));
        assert!(!lets("au-nobody"), "no record");
        forget("au-chat-said");
        assert!(!lets("au-chat-said"), "nor once it is gone");
        forget("au-chat-own");
    }

    /// A chat's say ends with its process and its token with it, whoever
    /// looked it up before; a launch after it starts afresh.
    #[test]
    fn a_launch_that_is_over_or_replaced_allows_nothing() {
        use crate::agents::{caller_of, session_exited};
        let id = "au-ends";
        let start = || register(id, Provider::Claude, "C:/p", "C:/acc", None, true, json!({ "permissionMode": BYPASS })).unwrap();
        let first = start();
        let held_on = lets_itself(id).expect("it runs unrestricted");
        session_exited(id, Some(0));
        assert!(!held_on.load(SeqCst), "decided on after its exit");
        assert!(lets_itself(id).is_none() && caller_of(&first).is_none());

        let second = start();
        let held_on = lets_itself(id).unwrap();
        let third = start();
        assert!(!held_on.load(SeqCst) && caller_of(&second).is_none(), "replaced");
        assert!(lets_itself(id).is_some() && caller_of(&third).as_deref() == Some(id));
        forget(id);
    }

    /// A helper's turn has its own token and say; the exit of an earlier one
    /// takes nothing from the next.
    #[test]
    fn a_helpers_say_and_token_are_its_turns() {
        use crate::agents::{caller_of, turn_exited, turn_starts};
        let (parent, id) = ("au-turn-top", "au-turn");
        chat(parent, Provider::Claude, json!({ "permissionMode": BYPASS }));
        let settings = json!({ "permissionMode": BYPASS, "background": true });
        let spawned = register(id, Provider::Claude, "C:/p", "C:/acc", Some(parent), true, settings).unwrap();
        assert!(lets_itself(id).is_none(), "the mode it was given is not what it runs in");
        let (one, first) = turn_starts(id).unwrap();
        assert!(caller_of(&spawned).is_none() && caller_of(one.as_deref().unwrap()).as_deref() == Some(id));
        first.store(true, SeqCst);
        assert!(lets_itself(id).is_some(), "its CLI has said so");
        let (two, second) = turn_starts(id).unwrap();
        assert!(!first.load(SeqCst));
        turn_exited(id, &first);
        assert!(caller_of(two.as_deref().unwrap()).is_some(), "the turn after it");
        second.store(true, SeqCst);
        turn_exited(id, &second);
        assert!(lets_itself(id).is_none() && !second.load(SeqCst) && caller_of(two.as_deref().unwrap()).is_none());
        for id in [id, parent] {
            forget(id);
        }
    }

    #[test]
    fn a_chat_whose_cli_reports_another_mode_is_held_from_then_on() {
        let id = "au-moved";
        chat(id, Provider::Claude, json!({ "permissionMode": BYPASS }));
        chat_reports(id, BYPASS);
        let held_on = lets_itself(id).expect("as launched");
        chat_reports(id, "plan");
        assert!(lets_itself(id).is_none() && !held_on.load(SeqCst));
        assert!(mode_of_session(id).from.contains("another mode since"));
        chat_reports(id, BYPASS);
        assert!(lets_itself(id).is_none(), "a hook gives nothing");
        // Codex's hooks name a mode of Claude Code's by its approval alone.
        let codex = "au-moved-x";
        chat(codex, Provider::Codex, json!({ "approval": "on-request", "sandbox": FULL_ACCESS }));
        chat_reports(codex, "default");
        assert!(lets_itself(codex).is_some());
        for id in [id, codex] {
            forget(id);
        }
    }

    /// What a chat's helpers may do on its leave ends with it: at another mode
    /// its CLI reports, and at a start in a held one.
    #[test]
    fn a_chat_that_is_held_from_now_on_silences_what_runs_under_it() {
        use crate::agents::turn_starts;
        use crate::background::{gone_for_test, let_for_test};
        let [top, lead, id] = ["au-lost-top", "au-lost-lead", "au-lost-kid"];
        for by_hook in [true, false] {
            chat(top, Provider::Claude, json!({ "permissionMode": BYPASS }));
            let standings = [(lead, top), (id, lead)].map(|(id, parent)| {
                register(
                    id,
                    Provider::Claude,
                    "C:/p",
                    "C:/acc",
                    Some(parent),
                    true,
                    json!({ "permissionMode": BYPASS, "background": true }),
                );
                let_for_test(id, Provider::Claude, Some(true), None, Some(true));
                let (_, standing) = turn_starts(id).unwrap();
                standing.store(true, SeqCst);
                crate::background::standing_for_test(id, standing.clone());
                standing
            });
            if by_hook {
                chat_reports(top, "default");
            } else {
                chat(top, Provider::Claude, json!({ "permissionMode": "auto" }));
            }
            for (standing, id) in standings.iter().zip([lead, id]) {
                assert!(!standing.load(SeqCst) && lets_itself(id).is_none(), "{id} by hook: {by_hook}");
            }
            for id in [id, lead, top] {
                gone_for_test(id);
                forget(id);
            }
        }
    }

    /// A chat back from another core whose launch leaves its mode to Claude Code,
    /// with nothing to bear that mode out, gives leave once a hook of its has said
    /// which one it is; one Luna passes the mode to gives what that launch does,
    /// and no more.
    #[test]
    fn a_chat_back_from_another_core_gives_leave_by_its_launch_or_once_it_has_reported_its_mode() {
        use crate::background::{gone_for_test, let_for_test};
        let [top, id] = ["au-back-top", "au-back-kid"];
        let f = Folders::new("back");
        let asks_the_operator = |provider| f.spawn(top, &claude(BYPASS), provider).1.is_some();
        for (provider, settings, settled) in [
            (Provider::Claude, json!({ "permissionMode": BYPASS }), true),
            (Provider::Codex, json!({ "approval": NEVER, "sandbox": FULL_ACCESS }), true),
            (Provider::Claude, own(true), false),
        ] {
            chat(top, provider, settings.clone());
            register(id, Provider::Claude, "C:/p", "C:/acc", Some(top), true, json!({ "background": true }));
            let_for_test(id, Provider::Claude, Some(true), None, Some(true));
            assert_eq!(still_allowed(id), Leave::Yes, "as launched here");
            reg().lock().unwrap().known.get_mut(top).unwrap().waiting = true;
            assert_eq!(still_allowed(id), Leave::NotYet, "saved, and not started yet");
            // Started more than once without a word of its hooks.
            for _ in 0..2 {
                chat(top, provider, settings.clone());
                assert_eq!(still_allowed(id), if settled { Leave::Yes } else { Leave::NotYet }, "{provider:?}");
                assert_eq!(lets_itself(top).is_some(), settled);
                assert_eq!(asks_the_operator(Provider::Claude), !settled, "a spawn that would start held is the operator's to let");
            }
            chat_reports(top, BYPASS);
            assert_eq!(still_allowed(id), Leave::Yes);
            assert!(lets_itself(top).is_some());
            for id in [id, top] {
                gone_for_test(id);
                forget(id);
            }
        }
        // One left unproven, then started in a mode that is passed.
        for (mode, leave) in [(BYPASS, Leave::Yes), ("auto", Leave::No)] {
            chat(top, Provider::Claude, json!({ "permissionMode": crate::claude::defaults::OWN_MODE, UNRESTRICTED: true }));
            register(id, Provider::Claude, "C:/p", "C:/acc", Some(top), true, json!({ "background": true }));
            let_for_test(id, Provider::Claude, Some(true), None, Some(true));
            unproven_for_test(top);
            assert_eq!(still_allowed(id), Leave::NotYet);
            chat(top, Provider::Claude, json!({ "permissionMode": mode }));
            assert_eq!(still_allowed(id), leave, "{mode}");
            assert_eq!(lets_itself(top).is_some(), leave == Leave::Yes, "{mode}");
            for id in [id, top] {
                gone_for_test(id);
                forget(id);
            }
        }
    }

    /// One core goes and another takes up what it saved, by way of the files.
    fn restart(chats: &[&str], helpers: &[&str]) {
        use crate::agents::persist::{chats_now, take_up_chats, SavedChats};
        let mut saved = chats_now();
        saved.chats.retain(|c| chats.contains(&c.id.as_str()));
        assert_eq!(saved.chats.len(), chats.len(), "each is saved, for the helpers it let run so");
        let bytes = serde_json::to_vec(&SavedChats { chats: saved.chats, no_handoff: true, ..Default::default() }).unwrap();
        let helpers_saved: Vec<Value> = helpers.iter().map(|id| crate::background::save_for_test(id)).collect();
        let mut r = reg().lock().unwrap();
        for id in chats.iter().chain(helpers) {
            r.known.remove(*id);
            r.standing.remove(*id);
            r.unproven.remove(*id);
        }
        drop(r);
        take_up_chats(serde_json::from_slice(&bytes).unwrap());
        for helper in helpers_saved {
            crate::background::restore_for_test(helper);
        }
    }

    /// An unrestricted chat, a helper of it and one of that helper's, both let to
    /// run so and at work.
    fn unrestricted_line(provider: Provider, chat_settings: Value, [top, lead, id]: [&str; 3]) {
        chat(top, Provider::Claude, chat_settings);
        let settings = match provider {
            Provider::Claude => json!({ "permissionMode": BYPASS, "background": true }),
            Provider::Codex => json!({ "approval": NEVER, "sandbox": FULL_ACCESS, "background": true }),
        };
        for (id, parent) in [(lead, top), (id, lead)] {
            register(id, provider, "C:/p", "C:/acc", Some(parent), true, settings.clone());
            crate::background::let_for_test(id, provider, Some(true), None, Some(true));
            crate::background::names_its_mode_for_test(id);
            assert_eq!(still_allowed(id), Leave::Yes);
        }
    }

    /// A turn of `id` starts, and its CLI says it runs in what it was asked to:
    /// what that is, and whether it may allow on its own word.
    fn turn(id: &str) -> (String, bool) {
        hold_to_parent(id);
        let (_, standing) = crate::agents::turn_starts(id).unwrap();
        let mode = crate::background::asks_to_run_in_for_test(id);
        let ended = crate::background::says_it_runs_for_test(id, standing.clone(), mode.contains(BYPASS) || mode.contains(FULL_ACCESS));
        assert!(!ended, "{mode}");
        (mode, standing.load(SeqCst))
    }

    fn end(ids: [&str; 3]) {
        for id in ids {
            crate::background::gone_for_test(id);
            forget(id);
        }
    }

    const EITHER: [(Provider, &str); 2] = [(Provider::Claude, "auto"), (Provider::Codex, "on-request workspace-write")];

    /// After a restart of the core nothing says yet that an unrestricted chat
    /// still is: a turn that starts meanwhile runs held, and the modes its
    /// helpers were let to run in are theirs again once it has said so.
    #[test]
    fn a_restart_holds_helpers_only_until_the_chat_has_said_its_mode() {
        use crate::agents::{news_for, settings_of};
        let ids @ [top, lead, id] = ["au-re-top", "au-re-lead", "au-re-kid"];
        for (provider, held) in EITHER {
            unrestricted_line(provider, own(true), ids);
            let before = [lead, id].map(|id| (crate::background::asks_to_run_in_for_test(id), settings_of(id)));
            restart(&[top], &[lead, id]);
            for id in [lead, id] {
                assert!(not_known_yet(id), "{provider:?}");
                assert_eq!(turn(id), (held.to_owned(), false));
                assert!(
                    mode_of_session(id).words.contains("auto") || mode_of_session(id).words.contains(HELPER_SANDBOX),
                    "shown as it runs"
                );
            }
            // Said once, however many turns it takes.
            turn(lead);
            let words = held.rsplit(' ').next().unwrap();
            let told =
                |to: &str, of: &str| news_for(to).into_iter().filter(|line| line.contains(of) && line.contains(words)).collect::<Vec<_>>();
            for (to, of) in [(top, lead), (lead, id)] {
                let told = told(to, of);
                assert!(told.len() == 1 && told[0].contains("Its own mode is kept") && !told[0].contains("spawn it anew"), "{told:?}");
            }
            // Another core before the chat is back, which then says nothing yet.
            restart(&[top], &[lead, id]);
            chat(top, Provider::Claude, own(true));
            assert!(not_known_yet(lead) && not_known_yet(id));
            assert_eq!(turn(lead), (held.to_owned(), false));

            chat_reports(top, BYPASS);
            assert!(!not_known_yet(lead) && not_known_yet(id), "the one between has yet to run in its own mode");
            for (id, before) in [lead, id].into_iter().zip(before) {
                assert_eq!(turn(id), (before.0.clone(), true), "{provider:?}");
                assert_eq!((crate::background::asks_to_run_in_for_test(id), settings_of(id)), before);
                assert!(!crate::background::leave_of(id).unwrap().held_for_now);
            }
            end(ids);
        }
    }

    /// The chat is held after all, or gone: so are its helpers, for good.
    #[test]
    fn a_restart_holds_helpers_for_good_once_the_chat_is_known_to_be_held() {
        use crate::agents::news_for;
        let ids @ [top, lead, id] = ["au-rh-top", "au-rh-lead", "au-rh-kid"];
        let back_held = || chat(top, Provider::Claude, json!({ "permissionMode": "auto" }));
        let says_plan = || {
            chat(top, Provider::Claude, own(true));
            chat_reports(top, "plan");
        };
        let gone = || forget(top);
        let ways: [(&str, &dyn Fn()); 3] = [("back held", &back_held), ("says plan", &says_plan), ("deleted", &gone)];
        for (provider, held) in EITHER {
            for (way, settle) in &ways {
                for held_meanwhile in [true, false] {
                    unrestricted_line(provider, own(true), ids);
                    restart(&[top], &[lead, id]);
                    if held_meanwhile {
                        turn(lead);
                        turn(id);
                    }
                    settle();
                    for id in [lead, id] {
                        assert!(!not_known_yet(id), "{way}");
                        assert_eq!(turn(id), (held.to_owned(), false), "{way}");
                        assert!(!crate::background::leave_of(id).unwrap().may_run_unrestricted, "{way}: rewritten");
                    }
                    assert!(news_for(lead).iter().any(|line| line.contains(id) && line.contains("spawn it anew")), "{way}");
                    // Nothing it says later gives the mode back.
                    chat(top, Provider::Claude, json!({ "permissionMode": BYPASS }));
                    assert_eq!(turn(lead), (held.to_owned(), false), "{way}");
                    end(ids);
                }
            }
        }
    }

    /// A chat that is passed its mode and was moved to another gets that mode
    /// again as it is started: a helper whose turn comes first is held for that
    /// turn, and for good only if the chat then starts held.
    #[test]
    fn a_chat_that_was_moved_and_is_yet_to_start_holds_its_helpers_for_now() {
        let ids @ [top, lead, id] = ["au-rp-top", "au-rp-lead", "au-rp-kid"];
        for (provider, held) in EITHER {
            for back in [BYPASS, "auto"] {
                unrestricted_line(provider, json!({ "permissionMode": BYPASS }), ids);
                chat_reports(top, "plan");
                restart(&[top], &[lead, id]);
                assert_eq!(still_allowed(lead), Leave::NotYet);
                assert!(lets_itself(top).is_none());
                for id in [lead, id] {
                    assert_eq!(turn(id), (held.to_owned(), false), "{provider:?}: it gets nothing meanwhile");
                    assert!(crate::background::leave_of(id).unwrap().held_for_now, "{provider:?}");
                }
                chat(top, Provider::Claude, json!({ "permissionMode": back }));
                for id in [lead, id] {
                    let (mode, says) = turn(id);
                    assert_eq!((mode == held, says), (back != BYPASS, back == BYPASS), "{provider:?} {back}");
                    assert_eq!(crate::background::leave_of(id).unwrap().may_run_unrestricted, back == BYPASS, "{provider:?} {back}");
                }
                end(ids);
            }
        }
    }

    /// Resumed in the mode its settings name, as its transcript bears out: its
    /// helpers have theirs again with no hook of the chat's heard.
    #[test]
    fn a_resumed_chat_that_goes_by_its_settings_lets_its_helpers_on_without_a_hook() {
        let ids @ [top, lead, id] = ["au-rs-top", "au-rs-lead", "au-rs-kid"];
        for (provider, held) in EITHER {
            for reported in [None, Some(BYPASS)] {
                unrestricted_line(provider, own(true), ids);
                let before = [lead, id].map(crate::background::asks_to_run_in_for_test);
                if let Some(mode) = reported {
                    chat_reports(top, mode);
                }
                restart(&[top], &[lead, id]);
                assert_eq!(turn(lead), (held.to_owned(), false), "not before it is started");
                chat(top, Provider::Claude, resumed(true, true));
                assert!(lets_itself(top).is_some() && !not_known_yet(lead));
                for (id, before) in [lead, id].into_iter().zip(before) {
                    assert_eq!(turn(id), (before, true), "{provider:?}");
                }
                assert_eq!(crate::agents::settings_of(top).get(RESUMES_BY_SETTINGS), None, "of that launch alone");
                end(ids);
            }
        }
    }

    /// Where the transcript does not bear it out, or the last hook the core
    /// before heard named another mode, a hook has to; and what was saved of the
    /// chat is no answer either way.
    #[test]
    fn a_resumed_chat_that_may_be_in_another_mode_has_to_say_which() {
        let ids @ [top, lead, id] = ["au-ro-top", "au-ro-lead", "au-ro-kid"];
        for (provider, held) in EITHER {
            for (reported, by_settings) in [(None, false), (Some("plan"), true), (Some("plan"), false)] {
                unrestricted_line(provider, own(true), ids);
                if let Some(mode) = reported {
                    chat_reports(top, mode);
                }
                let case = format!("{provider:?} {reported:?} {by_settings}");
                // Another core may come before it has said a word.
                for _ in 0..2 {
                    restart(&[top], &[lead, id]);
                    assert_eq!(still_allowed(lead), Leave::NotYet, "{case}: saved");
                    chat(top, Provider::Claude, resumed(true, by_settings));
                    assert_eq!(still_allowed(lead), Leave::NotYet, "{case}");
                    assert!(lets_itself(top).is_none(), "{case}");
                    assert_eq!(turn(lead), (held.to_owned(), false), "{case}");
                    assert!(crate::background::leave_of(lead).unwrap().held_for_now, "{case}: not for good");
                }
                chat_reports(top, BYPASS);
                assert!(lets_itself(top).is_some(), "{case}");
                assert!(turn(lead).1 && turn(id).1, "{case}");
                // Borne out since, the next start needs no hook.
                chat(top, Provider::Claude, resumed(true, true));
                assert_eq!(still_allowed(lead), Leave::Yes, "{case}");
                end(ids);
            }
        }
    }

    /// Its settings name another mode by the time it is resumed: that launch
    /// is held, whatever was saved and whatever a hook says.
    #[test]
    fn a_resumed_chat_whose_settings_changed_meanwhile_holds_its_helpers_for_good() {
        let ids @ [top, lead, id] = ["au-rc-top", "au-rc-lead", "au-rc-kid"];
        for (provider, held) in EITHER {
            unrestricted_line(provider, own(true), ids);
            restart(&[top], &[lead, id]);
            chat(top, Provider::Claude, resumed(false, false));
            assert_eq!(still_allowed(lead), Leave::No);
            chat_reports(top, BYPASS);
            assert!(lets_itself(top).is_none());
            for id in [lead, id] {
                assert_eq!(turn(id), (held.to_owned(), false));
                assert!(!crate::background::leave_of(id).unwrap().may_run_unrestricted, "{provider:?}: for good");
            }
            end(ids);
        }
    }

    /// The same in one core: Claude Code restores the mode there too.
    #[test]
    fn a_chat_resumed_in_the_same_core_is_judged_the_same() {
        let top = "au-rl-top";
        chat(top, Provider::Claude, own(true));
        assert!(lets_itself(top).is_some(), "a new conversation is in its settings' mode");
        for (by_settings, reported) in [(true, None), (false, None), (true, Some("plan"))] {
            if let Some(mode) = reported {
                chat_reports(top, mode);
            }
            chat(top, Provider::Claude, resumed(true, by_settings));
            assert_eq!(lets_itself(top).is_some(), by_settings && reported.is_none(), "{by_settings} {reported:?}");
            chat_reports(top, BYPASS);
            assert!(lets_itself(top).is_some());
        }
        // In a mode that is passed, none of it counts.
        chat_reports(top, "plan");
        chat(top, Provider::Claude, json!({ "permissionMode": BYPASS }));
        assert!(lets_itself(top).is_some());
        assert_eq!(crate::agents::settings_of(top).get(REPORTED_OTHER), None);
        forget(top);
    }

    /// A chat no core saved is not gone: it has yet to be started.
    #[test]
    fn a_chat_that_was_not_saved_is_waited_for() {
        let ids @ [top, lead, id] = ["au-rn-top", "au-rn-lead", "au-rn-kid"];
        let settings = json!({ "permissionMode": BYPASS });
        unrestricted_line(Provider::Claude, settings.clone(), ids);
        restart(&[top], &[lead, id]);
        reg().lock().unwrap().known.remove(top);
        assert_eq!(turn(lead), ("auto".to_owned(), false));
        assert!(crate::background::leave_of(lead).unwrap().held_for_now);
        chat(top, Provider::Claude, settings);
        assert_eq!(turn(lead), (BYPASS.to_owned(), true));
        assert_eq!(turn(id), (BYPASS.to_owned(), true));
        end(ids);
    }

    /// Each turn asks again whether the helper may run as it was let to.
    #[test]
    fn a_turn_starts_held_once_nothing_lets_it_run_unrestricted() {
        use crate::agents::news_for;
        use crate::background::{gone_for_test, let_for_test, modes_for_test, set_parent_for_test};
        let (top, lead, id) = ("au-cap-top", "au-cap-lead", "au-cap");
        let helper = |id: &str, provider: Provider, parent: &str, leave: Option<bool>, operator: Option<&str>, ran: Option<bool>| {
            let settings = match provider {
                Provider::Claude => json!({ "permissionMode": BYPASS, "background": true }),
                Provider::Codex => json!({ "approval": NEVER, "sandbox": FULL_ACCESS, "background": true }),
            };
            register(id, provider, "C:/p", "C:/acc", Some(parent), true, settings);
            let_for_test(id, provider, leave, operator, ran);
            set_parent_for_test(id, Some(parent.into()));
        };
        let starts = |id: &str| {
            hold_to_parent(id);
            crate::background::leave_of(id).unwrap().may_run_unrestricted
        };
        let gone = |ids: &[&str]| {
            for id in ids {
                gone_for_test(id);
                forget(id);
            }
        };

        // Its parent, a chat, still runs unrestricted, and then does not.
        for (provider, modes, named) in [
            (Provider::Claude, ("auto", None), "permissionMode auto"),
            (Provider::Codex, ("workspace-write", Some("on-request")), "sandbox workspace-write"),
        ] {
            chat(top, Provider::Claude, json!({ "permissionMode": BYPASS }));
            helper(id, provider, top, Some(true), None, Some(true));
            assert!(starts(id));
            chat(top, Provider::Claude, json!({ "permissionMode": "auto" }));
            assert!(!starts(id));
            let (mode, approval) = modes_for_test(id);
            assert_eq!((mode.as_str(), approval.as_deref()), modes, "passed, whatever its config says");
            assert!(mode_of_session(id).words.contains(modes.0), "and shown as it runs");
            assert!(news_for(top).iter().any(|line| line.contains(id) && line.contains(named)), "{:?}", news_for(top));
            gone(&[id, top]);
        }

        // Under the operator's yes, until its parent is another held one.
        chat(top, Provider::Claude, json!({ "permissionMode": "auto" }));
        helper(lead, Provider::Claude, top, Some(false), None, Some(false));
        helper(id, Provider::Claude, lead, Some(true), Some(lead), Some(true));
        assert!(starts(id));
        let (_, standing) = crate::agents::turn_starts(id).unwrap();
        crate::background::standing_for_test(id, standing.clone());
        standing.store(true, SeqCst);
        gone_for_test(lead);
        forget(lead);
        assert!(!standing.load(SeqCst), "the turn it is in allows nothing more");
        assert!(!starts(id));
        gone(&[id, top]);

        // A lead that was let to, and whose CLI said it runs held, or nothing
        // yet.
        chat(top, Provider::Claude, json!({ "permissionMode": BYPASS }));
        for (ran, stays, for_now) in [(Some(true), true, false), (Some(false), false, false), (None, true, true)] {
            helper(lead, Provider::Claude, top, Some(true), None, ran);
            helper(id, Provider::Claude, lead, Some(true), None, Some(true));
            assert_eq!(starts(id), stays, "{ran:?}");
            assert_eq!(crate::background::leave_of(id).unwrap().held_for_now, for_now, "{ran:?}");
            gone(&[id, lead]);
        }
        // Nobody left above it, and one from before the rule.
        helper(id, Provider::Claude, top, Some(true), None, Some(true));
        gone(&[top]);
        assert!(!starts(id));
        gone(&[id]);
        helper(id, Provider::Claude, "au-cap-nobody", None, None, None);
        hold_to_parent(id);
        assert_eq!(modes_for_test(id).0, BYPASS, "left as it was spawned");
        gone(&[id]);
    }
}
