//! The dialogs' fixtures: what the fake host answers each of their commands
//! with in the tests and the shots, two main Claude Code models and two older
//! ones under "Older" (one that takes no effort), two Codex ones, levels with
//! hints, a few helpers under a chat and a conversation to watch.

use super::cmd;
use crate::demo::FakeHost;
use crate::term::paste::Provider;
use serde_json::{Value, json};

pub fn claude_models() -> Value {
    json!([
        { "slug": "opus", "modelId": "claude-opus-5-6", "displayName": "Opus 5.6", "defaultEffort": "high", "efforts": ["low", "medium", "high", "xhigh", "max"], "more": false,
          "effortHints": { "high": "deeper thinking" } },
        { "slug": "sonnet", "modelId": "claude-sonnet-5-6", "displayName": "Sonnet 5.6", "defaultEffort": "medium", "efforts": ["low", "medium", "high"], "more": false },
        { "slug": "claude-haiku-4-5", "modelId": "claude-haiku-4-5", "displayName": "Haiku 4.5", "defaultEffort": null, "efforts": [], "more": true },
        { "slug": "claude-opus-4-7", "modelId": "claude-opus-4-7", "displayName": "Opus 4.7", "defaultEffort": "high", "efforts": ["low", "medium", "high"], "more": true },
    ])
}

pub fn claude_defaults() -> Value {
    json!({
        "model": { "value": "opus", "source": "account" },
        "effort": { "value": "", "source": "cli" },
        "permissionMode": { "value": "acceptEdits", "source": "account" },
        "allowRules": false,
        "effortByModel": {
            "claude-opus-5-6": { "value": "", "source": "cli" },
            "claude-sonnet-5-6": { "value": "", "source": "cli" },
            "claude-opus-4-7": { "value": "low", "source": "account", "key": "modelSettings.claude-opus-4-7.effortLevel" },
        },
    })
}

pub fn codex_models() -> Value {
    json!([
        { "slug": "gpt-6", "displayName": "GPT-6", "defaultEffort": "medium", "efforts": ["low", "medium", "high"],
          "effortHints": { "low": "Fast responses with lighter reasoning", "high": "Greater reasoning depth for complex problems" } },
        { "slug": "gpt-6-mini", "displayName": "GPT-6 mini", "defaultEffort": "low", "efforts": ["low", "medium"] },
    ])
}

pub fn codex_defaults() -> Value {
    json!({
        "model": { "value": "gpt-6", "source": "account" },
        "effort": { "value": "medium", "source": "codex" },
        "approval": { "value": "on-request", "source": "account" },
        "reviewer": null,
        "sandbox": null,
        "workspaceWrite": { "folders": 0, "network": false },
        "allowRules": false,
    })
}

/// What the core answers where no file of either CLI sets anything.
pub fn nothing_set(provider: Provider) -> Value {
    match provider {
        Provider::Claude => {
            json!({
                "model": null, "effort": { "value": "", "source": "cli" }, "permissionMode": null, "allowRules": false,
                "effortByModel": { "claude-opus-5-6": { "value": "medium", "source": "model" } },
            })
        }
        Provider::Codex => {
            json!({
                "model": null, "effort": { "value": "", "source": "codex" }, "approval": null, "reviewer": null, "sandbox": null,
                "workspaceWrite": { "folders": 0, "network": false }, "allowRules": false,
            })
        }
    }
}

/// The answers of the new-chat dialog's own scenes, over `answer_all`'s.
pub fn new_chat(host: &FakeHost, scene: &str) {
    let account = |json: Value| json!({ "value": json, "source": "account" });
    match scene {
        "dialog-new-chat" | "dialog-new-chat-keys" => host.answer(cmd::CLAUDE_DEFAULTS, nothing_set(Provider::Claude)),
        "dialog-new-chat-unread" => {
            let mut defaults = nothing_set(Provider::Claude);
            defaults["unread"] = json!(r"C:\accounts\anthropic\work\settings.json");
            host.answer(cmd::CLAUDE_DEFAULTS, defaults);
        }
        "dialog-new-chat-codex-picked" => host.answer(cmd::CODEX_DEFAULTS, nothing_set(Provider::Codex)),
        "dialog-new-chat-untrusted" | "dialog-new-chat-worktree-untrusted" => host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks")),
        "dialog-new-chat-trusted-above" => host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!({ "through": "C:/work" })),
        "dialog-new-chat-trust-unknown" => host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("unknown")),
        "dialog-new-chat-codex-untrusted" => {
            host.answer(
                cmd::CODEX_FOLDER_TRUSTED,
                json!({ "trusted": false, "project": { "key": r"C:\work", "canonicalPath": r"C:\work", "fileId": null } }),
            );
            let mut defaults = codex_defaults();
            defaults["sandbox"] = account(json!("workspace-write"));
            (defaults["allowRules"], defaults["trustOpen"]) = (json!(true), json!(true));
            host.answer(cmd::CODEX_DEFAULTS, defaults);
        }
        // A folder not in git: no worktree box.
        "dialog-new-chat-no-git" => host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": null, "inGit": false })),
        "dialog-new-chat-refused" => {
            host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": r"C:\work\parser is not there any more.", "inGit": false }))
        }
        // The core reads Luna's settings for none of what the page asks.
        "dialog-new-chat-settings-unread" => {
            host.answer(crate::host::cmd::SETTINGS_UNREAD, crate::demo::settings_unread());
            host.fail(crate::host::cmd::LIST_ACCOUNTS, Some("Luna cannot read its settings"));
        }
        "dialog-new-chat-no-accounts" => host.answer(crate::host::cmd::LIST_ACCOUNTS, json!([])),
        "dialog-new-chat-accounts" | "dialog-new-chat-signed-out" => {
            host.respond(crate::status::cmd::ACCOUNT_LIMITS, |args| {
                if args["accountPath"].as_str().is_some_and(|path| path.ends_with("home")) {
                    return json!({ "signedIn": false });
                }
                json!({ "signedIn": true, "haveUsage": true, "h5": 1.0, "week": 0.41,
                        "resetH5": "2026-11-19T15:05:00Z", "resetWeek": "2026-11-24T12:00:00Z", "scoped": [] })
            });
            host.answer(
                crate::status::cmd::CODEX_LIMITS,
                json!({ "signedIn": true, "haveUsage": true,
                        "windows": [{ "id": "primary", "label": "week", "used": 0.78, "resetsAt": "2026-11-22T09:00:00Z" }] }),
            );
        }
        // Usage refused: what was read before stays on the row, marked old.
        "dialog-new-chat-usage-refused" => host.answer(
            crate::status::cmd::ACCOUNT_LIMITS,
            json!({ "signedIn": true, "haveUsage": true, "h5": 0.42, "week": 0.17, "scoped": [], "usageRefused": true,
                    "resetH5": "2026-11-19T15:05:00Z", "resetWeek": "2026-11-24T12:00:00Z",
                    "fetchedAtMs": 1_795_078_800_000_u64 }),
        ),
        "dialog-new-chat-retired" => {
            let mut defaults = claude_defaults();
            defaults["model"] = account(json!("claude-opus-4-1"));
            host.answer(cmd::CLAUDE_DEFAULTS, defaults);
        }
        "dialog-new-chat-codex-retired" | "dialog-new-chat-codex-moves" => {
            let mut defaults = codex_defaults();
            defaults["model"] = account(json!(if scene.ends_with("moves") { "gpt-5.5" } else { "gpt-5.4" }));
            host.answer(cmd::CODEX_DEFAULTS, defaults);
            let mut models = codex_models();
            let older = json!({ "slug": "gpt-5.5", "displayName": "GPT-5.5", "defaultEffort": "medium", "efforts": ["low", "medium", "high"], "upgrade": "gpt-6" });
            models.as_array_mut().unwrap().push(older);
            host.answer(cmd::CODEX_MODELS, models);
        }
        _ => {}
    }
}

/// The helpers `background_helpers` lists: two under the chat `c-parser`, one
/// of them with a helper of its own and one the chat `c-notes` waits on, and
/// one under a chat that is gone.
pub fn helpers() -> Value {
    let now = crate::panels::now_ms();
    json!([
        { "id": "h-review", "parent": "c-parser", "name": "review-plan", "provider": "claude", "state": "working", "account": "work",
          "model": "sonnet", "effort": "medium", "startedMs": now - 12 * 60_000, "turnStartedMs": now - 4 * 60_000,
          "lastActivityMs": now - 5_000, "task": "Review the parser plan for missed error paths", "top": "c-parser" },
        { "id": "h-sub", "parent": "h-review", "name": "grep-callers", "provider": "claude", "state": "question", "account": "work",
          "model": "haiku", "effort": "", "startedMs": now - 3 * 60_000, "turnStartedMs": now - 60_000,
          "ask": { "kind": "question", "questions": [{ "text": "Include the vendored folder?" }] }, "task": "Find the callers of lex()",
          "top": "c-parser" },
        { "id": "h-done", "parent": "c-parser", "name": "write-tests", "provider": "codex", "state": "idle", "account": "main",
          "model": "gpt-6", "effort": "medium", "startedMs": now - 50 * 60_000, "lastActivityMs": now - 20 * 60_000,
          "task": "Write tests for the lexer", "top": "c-parser", "watchedBy": ["c-notes"] },
        { "id": "h-loose", "parent": "c-gone", "name": "stray", "provider": "claude", "state": "idle", "account": "work",
          "model": "opus", "effort": "high", "startedMs": now - 90 * 60_000, "task": null },
    ])
}

/// Three helpers under chat `parent`, for the popover its pane's badge
/// opens: one at work on a long task that asks a question, one between turns
/// with two jobs it started still running, which another chat waits on, and
/// one at work.
pub fn badge_helpers(parent: &str) -> Value {
    let now = crate::panels::now_ms();
    json!([
        { "id": "h-ask", "parent": parent, "name": "migrate-config", "provider": "claude", "state": "question", "account": "work",
          "model": "sonnet", "effort": "medium", "startedMs": now - 9 * 60_000, "turnStartedMs": now - 2 * 60_000,
          "lastActivityMs": now - 40_000, "top": parent,
          "ask": { "kind": "question", "questions": [{ "text": "Keep the old keys as aliases for one release?" }] },
          "task": "Move the settings file to the new schema, keep reading the old one for a release, warn once where an old key is found, and list every key that changed its name or its meaning" },
        { "id": "h-job", "parent": parent, "name": "dev-server", "provider": "codex", "state": "background", "account": "main",
          "model": "gpt-6", "effort": "low", "startedMs": now - 40 * 60_000, "lastActivityMs": now - 3 * 60_000, "top": parent,
          "leftRunning": ["npm run dev", "cargo watch -x test"], "watchedBy": ["c-notes"],
          "task": "Start the dev server and watch the tests" },
        { "id": "h-top", "parent": parent, "name": "review-plan", "provider": "claude", "state": "working", "account": "work",
          "model": "opus", "effort": "high", "startedMs": now - 12 * 60_000, "turnStartedMs": now - 4 * 60_000,
          "lastActivityMs": now - 5_000, "top": parent,
          "task": "Review the parser plan for missed error paths" },
    ])
}

/// Fourteen helpers at work under the chat `c-parser`: more than any window
/// is tall.
pub fn many_helpers() -> Value {
    let now = crate::panels::now_ms();
    Value::Array(
        (0..14)
            .map(|i| {
                json!({ "id": format!("h-many-{i}"), "parent": "c-parser", "name": format!("helper-{i}"), "provider": "claude",
                        "state": "working", "account": "work", "model": "sonnet", "effort": "medium",
                        "startedMs": now - (i as i64 + 1) * 60_000, "lastActivityMs": now - 5_000, "task": format!("Task number {i}"),
                        "top": "c-parser" })
            })
            .collect(),
    )
}

pub fn transcript() -> Value {
    json!({
        "messages": [
            { "role": "user", "text": "Review the parser plan for missed error paths.\nStart with lex()." },
            { "role": "assistant", "text": "I read plan.md. Two paths are not handled: a lone surrogate in a string, and an unterminated block comment at the end of the file." },
            { "role": "assistant", "text": "[tool] Read crates/parser/src/lex.rs" },
        ],
        "cursor": 3,
        "file": "C:\\accounts\\work\\projects\\x\\h-review.jsonl",
        "running": false,
    })
}

/// Every command of the dialogs' answered as a person's Luna might: nothing
/// is refused, every folder is trusted and in git, the run before ended by
/// itself.
pub fn answer_all(host: &FakeHost) {
    host.answer(cmd::CLAUDE_DEFAULTS, claude_defaults());
    host.answer(cmd::CLAUDE_DEFAULT_MODEL, json!("claude-opus-5-6"));
    host.answer(cmd::CLAUDE_MODELS, claude_models());
    host.answer(cmd::CODEX_DEFAULTS, codex_defaults());
    host.answer(cmd::CODEX_MODELS, codex_models());
    host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": null, "inGit": true }));
    host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("own"));
    host.answer(cmd::CODEX_FOLDER_TRUSTED, json!({ "trusted": true, "project": null }));
    host.answer(cmd::CLAUDE_TRUST_FOLDER, Value::Null);
    host.answer(cmd::DELETE_SESSION, json!(null));
    host.answer(cmd::BACKGROUND_HELPERS, helpers());
    host.answer(
        cmd::BACKGROUND_AT_STAKE,
        json!([
            { "id": "h-review", "working": "a turn, 4m in" },
            { "id": "h-sub", "working": "asks a question" },
            { "id": "h-done" },
        ]),
    );
    host.answer(cmd::BACKGROUND_DELETE, json!({}));
    host.answer(cmd::BACKGROUND_KILL, Value::Null);
    host.answer(cmd::BACKGROUND_TRANSCRIPT, transcript());
    host.answer(cmd::CRASH_REPORT, Value::Null);
}

/// The scenes the shots take: the dialogs, each a driver script.
pub fn scenes() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("dialog-new-chat", vec!["dialog new-chat"]),
        ("dialog-new-chat-targets", vec!["dialog new-chat"]),
        ("dialog-new-chat-places", vec!["dialog new-chat", "newchat menu target"]),
        ("dialog-new-chat-stopped", vec!["dialog new-chat", "newchat target staging"]),
        ("dialog-new-chat-starting", vec!["dialog new-chat", "newchat target staging", "newchat start"]),
        ("dialog-new-chat-start-failed", vec!["dialog new-chat", "newchat target staging", "newchat start"]),
        ("dialog-new-chat-place-down", vec!["dialog new-chat", "newchat target staging"]),
        ("dialog-new-chat-connecting", vec!["dialog new-chat"]),
        ("dialog-new-chat-environment-one-folder", vec!["dialog new-chat", "newchat target work"]),
        ("dialog-new-chat-environment-no-folders", vec!["dialog new-chat", "newchat target work"]),
        ("dialog-new-chat-guest-folder", vec!["dialog new-chat ~/projects", "newchat browse"]),
        ("dialog-new-chat-guest-folder-create", vec!["dialog new-chat ~/projects", "newchat browse", "newchat new-folder"]),
        ("dialog-new-chat-codex", vec!["dialog new-chat", "newchat account 3"]),
        ("dialog-new-chat-picked", vec!["dialog new-chat", "newchat model claude-opus-4-7", "newchat effort high", "newchat perm plan"]),
        (
            "dialog-new-chat-codex-picked",
            vec![
                "dialog new-chat",
                "newchat account 3",
                "newchat approval on-request",
                "newchat reviewer auto_review",
                "newchat sandbox read-only",
                "newchat network on",
            ],
        ),
        ("dialog-new-chat-unread", vec!["dialog new-chat"]),
        ("dialog-new-chat-codex-environment", vec!["dialog new-chat ~/projects", "newchat account 2"]),
        ("dialog-new-chat-accounts", vec!["dialog new-chat", "newchat account 1"]),
        ("dialog-new-chat-signed-out", vec!["dialog new-chat", "newchat account 2"]),
        ("dialog-new-chat-usage-refused", vec!["dialog new-chat"]),
        ("dialog-new-chat-no-accounts", vec!["dialog new-chat"]),
        ("dialog-new-chat-settings-unread", vec!["dialog new-chat"]),
        ("dialog-new-chat-no-folder", vec!["dialog new-chat"]),
        ("dialog-new-chat-refused", vec!["dialog new-chat"]),
        ("dialog-new-chat-perms", vec!["dialog new-chat", "newchat menu perm"]),
        ("dialog-new-chat-sandboxes", vec!["dialog new-chat", "newchat account 3", "newchat menu sandbox"]),
        ("dialog-new-chat-retired", vec!["dialog new-chat"]),
        ("dialog-new-chat-codex-retired", vec!["dialog new-chat", "newchat account 3"]),
        ("dialog-new-chat-codex-moves", vec!["dialog new-chat", "newchat account 3"]),
        (
            "dialog-new-chat-keys",
            vec!["dialog new-chat", "newchat perm plan", "keys shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab"],
        ),
        ("dialog-new-chat-models", vec!["dialog new-chat", "newchat menu model"]),
        ("dialog-new-chat-codex-models", vec!["dialog new-chat", "newchat account 3", "newchat menu model"]),
        ("dialog-new-chat-untrusted", vec!["dialog new-chat"]),
        ("dialog-new-chat-trusted-above", vec!["dialog new-chat"]),
        ("dialog-new-chat-trust-unknown", vec!["dialog new-chat", "newchat worktree on"]),
        ("dialog-new-chat-codex-untrusted", vec!["dialog new-chat", "newchat account 3"]),
        ("dialog-new-chat-worktree", vec!["dialog new-chat", "newchat worktree"]),
        ("dialog-new-chat-worktree-untrusted", vec!["dialog new-chat", "newchat worktree on"]),
        ("dialog-new-chat-no-git", vec!["dialog new-chat"]),
        ("dialog-quick-chat", vec!["dialog quick"]),
        ("dialog-delete", vec!["dialog delete c-notes"]),
        ("dialog-delete-helpers", vec!["dialog delete c-parser", "deletechat helpers", "deletechat stop"]),
        ("dialog-helpers", vec!["dialog helpers c-parser"]),
        ("dialog-helpers-idle", vec!["dialog helpers c-parser", "helpers tab idle"]),
        ("dialog-helpers-watch", vec!["dialog helpers c-parser", "helpers watch h-review"]),
        ("dialog-helpers-many", vec!["dialog helpers c-parser"]),
        // Hung from what opened it: a top pane's badge, a bottom pane's
        // (over it where it does not fit under), and the status bar's count.
        ("dialog-helpers-badge", vec!["dialog helpers c-parser pane-1-helpers/c-parser"]),
        ("dialog-helpers-badge-task", vec!["dialog helpers c-parser pane-1-helpers/c-parser", "helpers tab waiting", "helpers task h-ask"]),
        ("dialog-helpers-badge-bottom", vec!["dialog helpers c-old pane-4-helpers/c-old"]),
        ("dialog-helpers-status", vec!["dialog helpers all status-background"]),
        ("dialog-crash", vec!["dialog crash"]),
        ("dialog-settings-defaults", vec!["dialog defaults"]),
        ("dialog-docker-held", vec!["dialog docker-held"]),
        ("dialog-docker-held-keys", vec!["dialog docker-held", "keys", "keys", "keys", "keys tab tab tab"]),
        ("dialog-docker-network-join", vec!["dialog docker-network-join"]),
        ("dialog-helper-approval", vec!["dialog helper-approval"]),
        // Its keyboard wakes half a second after it came up: some steps go by.
        ("dialog-helper-approval-keys", vec!["dialog helper-approval", "keys", "keys", "keys", "keys tab"]),
        ("dialog-helper-approval-spawn", vec!["dialog helper-approval spawn"]),
        ("dialog-helper-approval-turn", vec!["dialog helper-approval turn"]),
        ("dialog-helper-approval-long", vec!["dialog helper-approval long"]),
        ("dialog-helper-approval-settings", vec!["dialog helper-approval settings"]),
        ("dialog-helper-approval-settings-after", vec!["dialog helper-approval settings-after"]),
        ("dialog-helper-approval-settings-long", vec!["dialog helper-approval settings-long"]),
        ("dialog-new-chat-approval-waits", vec!["dialog new-chat", "dialog helper-approval"]),
    ]
}
