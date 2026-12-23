//! The panels' fixtures: what the fake host answers each of their commands
//! with in the tests and the shots, a library, two Claude Code accounts and a
//! Codex one, and settings as a person might have them.

use super::cmd;
use crate::demo::FakeHost;
use serde_json::{Value, json};

pub const SKILL_TEXT: &str = "---\nname: review\ndescription: Reviews a change for correctness bugs before it is committed.\n---\n\n# Review\n\n\
    Read the diff whole first. Then, for each file:\n\n1. Say what it changes, in a line.\n2. Look for **correctness** bugs: \
    off-by-one, a missed error path, a race.\n3. Name the line and the failure it causes.\n\n```sh\ngit diff --stat\n```\n";

/// The demo library's folder, and its identity on its drive.
pub const LIBRARY_ROOT: &str = "C:\\Users\\me\\AppData\\Luna\\library";
pub const LIBRARY_ROOT_ID: &str = "00000000a1b2c3d4:000000000000000000010000000000a1";

pub fn overview() -> Value {
    json!({
        "root": LIBRARY_ROOT,
        "isDefault": true,
        "found": true,
        "instructions": [
            { "name": "main", "description": "Talking to the operator", "problem": null, "accounts": ["all"], "audience": "every", "perSession": false },
            { "name": "terse", "description": "Short answers", "problem": null, "accounts": ["claude/work"], "audience": "every", "perSession": false },
            { "name": "lead-rules", "description": "", "problem": "The file is blank", "accounts": [], "audience": ["lead"], "perSession": true },
        ],
        "noInstructions": [],
        "instructionsFor": { "claude/work": "terse", "claude/home": "main", "codex/main": "main" },
        "oldInstructions": null,
        "skills": [
            { "name": "review", "description": "Reviews a change for correctness bugs before it is committed.", "problem": null, "accounts": ["all"], "audience": "every" },
            { "name": "release", "description": "Cuts a release end to end.", "problem": null, "accounts": ["all", "!claude/home"], "audience": ["chat", "lead"] },
            { "name": "draft", "description": "", "problem": "The front matter has no description", "accounts": [], "audience": "every" },
        ],
        "accounts": [
            { "provider": "claude", "name": "work" },
            { "provider": "claude", "name": "home" },
            { "provider": "codex", "name": "main" },
        ],
        "folders": [
            { "path": "E:\\Projects", "skills": { "review": ["codex"] }, "found": true },
            { "path": "E:\\Projects\\luna", "skills": { "release": [] }, "found": true,
              "parents": ["E:\\Projects"] },
        ],
        "overridden": [],
        "system": [
            { "name": "role-lead", "kind": "role", "state": "library", "version": "0.20.0", "sha256": "9a8b7c6d5e4f3a2b1c", "path": "C:\\lib\\system\\role-lead\\TEXT.md", "problem": null },
            { "name": "role-helper", "kind": "role", "state": "luna", "version": "0.20.0", "sha256": "4f1c2a9b7d3e5f60aa", "path": "C:\\lib\\system\\role-helper\\TEXT.md", "problem": null },
            { "name": "note", "kind": "note", "state": "luna", "version": "0.20.0", "sha256": "7c2e9a41d05b3f86e1", "path": "C:\\lib\\system\\note\\TEXT.md", "problem": null },
            { "name": "session-handoff", "kind": "skill", "state": "luna", "version": "0.19.0", "sha256": "0011223344556677", "path": "", "problem": null },
        ],
        "systemAside": [],
        "places": [
            { "instructions": "terse", "target": { "kind": "account", "provider": "claude", "name": "work" }, "status": "current" },
            { "instructions": "main", "target": { "kind": "account", "provider": "claude", "name": "home" }, "status": "current" },
            { "instructions": "main", "target": { "kind": "account", "provider": "codex", "name": "main" }, "status": "current" },
            { "skill": "review", "target": { "kind": "account", "provider": "claude", "name": "work" }, "status": "current" },
            { "skill": "review", "target": { "kind": "account", "provider": "claude", "name": "home" }, "status": "current" },
            { "skill": "review", "target": { "kind": "account", "provider": "codex", "name": "main" }, "status": "current" },
            { "skill": "release", "target": { "kind": "account", "provider": "claude", "name": "work" }, "status": "current" },
            { "skill": "release", "target": { "kind": "account", "provider": "codex", "name": "main" }, "status": "current" }
        ],
    })
}

pub fn accounts() -> Value {
    json!([
        { "provider": "claude", "name": "work", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\work" },
        { "provider": "claude", "name": "home", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\home" },
        { "provider": "codex", "name": "main", "path": "C:\\Users\\me\\luna-accounts\\openai\\main" },
    ])
}

pub const PROJECT_GROUP: &str = r"E:\Projects\Sprouter\Asuri";
pub const PROJECT_REPO: &str = r"E:\Projects\Sprouter\Asuri\asuri-app";

pub fn folder_scope_overview() -> Value {
    let mut o = overview();
    o["folders"] = json!([
        { "path": PROJECT_REPO, "found": true, "parents": [PROJECT_GROUP], "scopeParent": PROJECT_GROUP,
          "skills": { "review": ["codex"], "release": [] } },
        { "path": PROJECT_GROUP, "found": true, "skills": { "review": ["all"] },
          "repositories": ["asuri-app", "asuri-landing"], "moreRepositories": 2 },
    ]);
    o
}

pub const GUEST_PROJECT: &str = "/home/agent/projects/Asuri";
pub const GUEST_REPO: &str = "/home/agent/projects/Asuri/asuri-app";

pub fn guest_folder_scope_overview() -> Value {
    let mut o = folder_scope_overview();
    o["root"] = json!("/home/agent/library");
    o["accounts"] = json!([{ "provider": "claude", "name": "guest-work" }]);
    o["instructionsFor"] = json!({ "claude/guest-work": "main" });
    o["folders"][0]["path"] = json!(GUEST_REPO);
    o["folders"][0]["parents"] = json!([GUEST_PROJECT]);
    o["folders"][0]["scopeParent"] = json!(GUEST_PROJECT);
    o["folders"][1]["path"] = json!(GUEST_PROJECT);
    o
}

/// A library split by where its entries run: an account file of each place,
/// and skills of one place beside one of both.
pub fn runs_on_overview() -> Value {
    let mut o = overview();
    o["instructions"][0]["runsOn"] = json!("thisPc");
    o["instructions"][2]["problem"] = Value::Null;
    o["instructions"][2]["description"] = json!("How a lead reports");
    o["instructions"][2]["accounts"] = json!(["all"]);
    o["instructions"][2]["runsOn"] = json!("environments");
    let instructions = o["instructions"].as_array_mut().unwrap();
    instructions.insert(0, json!({ "name": "env-rules", "description": "Working in a container", "accounts": ["all"], "audience": "every", "runsOn": "environments" }));
    o["skills"] = json!([
        { "name": "deploy-check", "description": "Checks a deployment before it goes out.", "accounts": ["all"], "audience": "every", "runsOn": "environments" },
        o["skills"][1], o["skills"][0]
    ]);
    o["skills"][1]["runsOn"] = json!("thisPc");
    o["system"].as_array_mut().unwrap().push(json!({ "name": "environment", "kind": "role", "state": "luna", "version": "0.31.0",
        "sha256": "5d1f0c3b7a9e2468bd", "path": "C:\\lib\\system\\environment\\TEXT.md", "problem": null }));
    o
}

/// One file split in two: `main` for both places, and `pc-rules`, for This PC
/// only, chosen for all accounts beside it.
pub fn split_overview() -> Value {
    let mut o = runs_on_overview();
    o["instructions"] = json!([
        { "name": "main", "description": "Talking to the operator", "accounts": ["all"], "audience": "every" },
        { "name": "pc-rules", "description": "Windows, its shell and its drives", "accounts": ["all"], "audience": "every", "runsOn": "thisPc" },
        { "name": "terse", "description": "Short answers", "accounts": [], "audience": "every" },
    ]);
    o["instructionsFor"] = json!({ "claude/work": "pc-rules", "claude/home": "pc-rules", "codex/main": "pc-rules" });
    for place in o["places"].as_array_mut().unwrap().iter_mut().filter(|place| place["instructions"].is_string()) {
        place["instructions"] = json!("pc-rules");
    }
    o
}

/// The same as an environment has it, which is sent nothing of This PC's own.
pub fn guest_runs_on_overview() -> Value {
    let mut o = runs_on_overview();
    let guest = guest_folder_scope_overview();
    for field in ["root", "accounts", "folders"] {
        o[field] = guest[field].clone();
    }
    for kind in ["instructions", "skills"] {
        o[kind].as_array_mut().unwrap().retain(|entry| entry["runsOn"] != "thisPc");
    }
    o["instructionsFor"] = json!({ "claude/guest-work": "env-rules" });
    let account = json!({ "kind": "account", "provider": "claude", "name": "guest-work" });
    o["places"] = json!([
        { "instructions": "env-rules", "target": account, "status": "current" },
        { "skill": "review", "target": account, "status": "current" },
        { "skill": "deploy-check", "target": account, "status": "current" }
    ]);
    o
}

/// Every command of the panels' answered as a person's Luna might.
pub fn answer_all(host: &FakeHost) {
    host.answer(cmd::ENVIRONMENT_WORK, json!([]));
    host.respond(crate::cmd::SESSION_PROPERTIES, |args| match args["id"].as_str() {
        Some("c-parser") => json!({
            "title": "Mockups for UI polish", "provider": "claude", "account": "team-claude",
            "conversation": "b8d1f2e4-6a3c-47e9-9d05-2c7e1a9f3b60", "role": "chat",
            "children": [
                { "id": "props-helper", "title": "Fix tray overlay", "status": "working" },
                { "id": "ci", "title": "CI red on slice/ui", "status": "waiting" },
                { "id": "docs", "title": "Check docs links" },
                { "id": "review", "title": "Review the pane menu" }
            ],
            "constraints": [], "launchModel": "claude-opus-5-5", "launchModelComparable": true,
            "launchEffort": "medium", "answeredModel": "claude-opus-5-5",
            "folder": "E:\\Projects\\luna\\.claude\\worktrees\\sparkling-popping-fox",
            "checkout": { "repository": "E:\\Projects\\luna", "linked": true, "branch": "worktree-sparkling-popping-fox" },
            "permission": "At launch: default", "status": "waiting", "pid": 7241, "turns": 11,
            "startedMs": 1_798_267_200_000u64, "lastActivity": "2026-12-25T13:15:00Z",
            "context": { "pct": 68, "tokens": 136000, "window": 200000, "basis": "Model window" },
            "transcript": if cfg!(windows) {
                r"E:\Programs\Luna\accounts\anthropic\team-claude\projects\luna\b8d1f2e4.jsonl"
            } else {
                "/opt/luna/accounts/anthropic/team-claude/projects/luna/b8d1f2e4.jsonl"
            },
            "tools": true, "toolsSeenMs": 1_798_271_700_000u64,
            "launch": { "command": "claude --model [redacted] --permission-mode default --settings [redacted] --mcp-config [redacted]",
                "version": "2.1.330",
                "library": [
                    { "kind": "account", "name": "terse", "entry": {"instructions": "terse"} },
                    { "kind": "addition", "name": "docs", "entry": {"instructions": "docs"} },
                    { "kind": "skill", "name": "Code Review", "entry": {"skill": "Code Review"} },
                    { "kind": "hiddenSkill", "name": "report", "entry": {"skill": "report"}, "reason": "The skill’s audience excludes this role." }
                ],
                "applied": [
                    { "key": "permission-mode", "group": "runtime", "value": "default", "why": "Chosen in the new chat dialog." },
                    { "key": "luna-tools", "group": "mcp", "value": "Token in LUNA_MCP_TOKEN", "why": "Luna's MCP server was enabled for this chat." },
                    { "key": "role.layers", "group": "library", "value": "Account instructions and chat additions", "why": "The library gives this chat its instructions." }
                ]
            }
        }),
        Some("props-helper") => json!({
            "title": "Fix tray overlay", "provider": "codex", "account": "team-codex-shared-by-everyone-who-reviews-the-parser-and-docs",
            "conversation": "019a3f7e-2b41-7c90-8d1e-6f0a4b9c2d35", "role": "helper",
            "parent": { "id": "c-parser", "title": "Mockups for UI polish" }, "children": [],
            "constraints": ["c-parser · Keep the tray in working order when the board is hidden."],
            "launchModel": "gpt-5.5", "launchModelComparable": true, "answeredModel": "gpt-5.5",
            "reroutedModel": "gpt-5.5-mini", "launchEffort": "high",
            "folder": "E:\\Notes\\tray", "permission": "Reported at thread open: on-request · workspaceWrite",
            "status": "working", "turns": 6, "pid": 9288, "context": { "pct": 12, "tokens": 31000, "window": 258000, "basis": "Model window" },
            "tools": true, "servers": [
                { "name": "github", "status": "Connected", "tool_count": 24 },
                { "name": "sentry", "status": "Failed", "reason": "The provider reported a startup failure." },
                { "name": "linear", "status": "Needs sign-in", "reason": "The provider reported that authentication is required." }
            ],
            "transcript": "E:\\Notes\\tray\\rollout.jsonl",
            "launch": { "command": "codex app-server -c [redacted]", "version": "0.171.0",
                "library": [
                    { "kind": "account", "name": "terse", "entry": {"instructions": "terse"} },
                    { "kind": "role", "name": "role-helper", "entry": {"system": "role-helper"} },
                    { "kind": "addition", "name": "docs", "entry": {"instructions": "docs"} },
                    { "kind": "constraints", "name": "constraints" },
                    { "kind": "skill", "name": "Code Review", "entry": {"skill": "Code Review"} },
                    { "kind": "hiddenSkill", "name": "release", "entry": {"skill": "release"}, "reason": "The skill’s audience excludes this role." }
                ], "applied": [
                { "key": "helper.headless", "group": "runtime", "value": "app-server", "why": "Luna reads its output as a stream." }
            ] }
        }),
        _ => Value::Null,
    });
    host.answer(cmd::LIBRARY_OVERVIEW, overview());
    host.answer(cmd::LIBRARY_SYNC, overview());
    for c in [
        cmd::LIBRARY_SET_SOURCE,
        cmd::LIBRARY_CHOOSE_INSTRUCTIONS,
        cmd::LIBRARY_SET_INSTRUCTIONS,
        cmd::LIBRARY_SET_ACCOUNTS,
        cmd::LIBRARY_SET_AUDIENCE,
        cmd::LIBRARY_SET_RUNS_ON,
        cmd::LIBRARY_SET_FOLDER,
        cmd::LIBRARY_SET_FOLDER_SKILL,
        cmd::LIBRARY_SYSTEM_RESET,
        cmd::LIBRARY_NEW_SKILL,
        cmd::LIBRARY_DELETE_SKILL,
        cmd::LIBRARY_NEW_INSTRUCTIONS,
        cmd::LIBRARY_RENAME_INSTRUCTIONS,
        cmd::LIBRARY_DELETE_INSTRUCTIONS,
    ] {
        host.answer(c, overview());
    }
    host.answer(cmd::LIBRARY_RENAME_SKILL, json!({ "outcome": "committed", "why": null, "overview": overview() }));
    // Each entry its own file, so the editor shows the one picked.
    host.respond(cmd::LIBRARY_READ, |args| {
        let entry = &args["entry"];
        let (path, text) = if let Some(name) = entry["instructions"].as_str() {
            (format!("instructions\\{name}.md"), format!("# {name}\n\nAnswer in short sentences. Say what you changed and why.\n"))
        } else if let Some(name) = entry["system"].as_str() {
            (format!("system\\{name}\\TEXT.md"), "You are a lead. Report in English.\n".to_owned())
        } else {
            let name = entry["skill"].as_str().unwrap_or("review");
            (format!("skills\\{name}\\SKILL.md"), SKILL_TEXT.to_owned())
        };
        json!({ "path": format!("{LIBRARY_ROOT}\\{path}"), "text": text, "exists": true,
                "root": LIBRARY_ROOT, "rootId": LIBRARY_ROOT_ID, "revision": "r1" })
    });
    host.answer(cmd::LIBRARY_WRITE_CHECKED, json!({ "conflict": null, "revision": "r2", "overview": overview() }));
    host.answer(cmd::LIBRARY_DRAFT, Value::Null);
    host.answer(cmd::LIBRARY_CHECK_SYSTEM, Value::Null);
    host.answer(cmd::LIBRARY_SYSTEM_COMPARE, json!({ "luna": "You are a lead.\n", "yours": "You are a lead. Report in English.\n" }));

    host.answer(crate::desktop::cmd::GSYNC_STATUS, json!({ "state": "noNvidia" }));
    host.answer(cmd::APP_VERSION, json!("0.20.0"));
    host.answer(cmd::WINDOW_PREFS, json!({ "sound": true, "newChat": { "worktree": true, "tools": false } }));
    host.answer(cmd::GET_ACCOUNTS_ROOT, json!({ "path": "C:\\Users\\me\\luna-accounts", "isDefault": true }));
    host.answer(cmd::SET_ACCOUNTS_ROOT, json!({ "path": "D:\\accounts", "isDefault": false }));
    let helpers = json!({ "maxHelpers": 32, "min": 1, "max": 64,
        "delegateAutoCompactTokens": 0, "leadHandoff": { "on": true, "threshold": 60 } });
    for c in [cmd::HELPER_SETTINGS, cmd::SET_MAX_HELPERS] {
        host.answer(c, helpers.clone());
    }
    host.respond(cmd::SET_DELEGATE_AUTO_COMPACT_TOKENS, move |args| {
        let mut updated = helpers.clone();
        updated["delegateAutoCompactTokens"] = args["tokens"].clone();
        updated
    });
    host.answer(cmd::CODEX_TRUSTED_ROOTS, json!(["E:\\Projects"]));
    host.answer(cmd::EDIT_CODEX_TRUSTED_ROOT, json!(["E:\\Projects", "D:\\work"]));
    host.answer(cmd::TRUST_CODEX_HOOKS, json!(true));
    host.respond(cmd::SET_TRUST_CODEX_HOOKS, |args| args["on"].clone());
    host.answer(cmd::COPY_ON_SELECT, json!("off"));
    host.respond(cmd::SET_COPY_ON_SELECT, |args| args["value"].clone());
    // Claude Code keeps a version to go back to; Codex's is one Luna turned away.
    host.respond(cmd::CLI_STATUS, |args| {
        let (provider, version, path) = match args["provider"].as_str() {
            Some("codex") => ("codex", "0.171.0", "C:\\luna\\codex-cli\\current\\codex.exe"),
            _ => ("claude", "2.1.330", "C:\\luna\\claude-cli\\current\\claude.exe"),
        };
        json!({ "provider": provider, "phase": "idle", "version": version, "path": path, "latest": version, "got": 0, "total": null,
                "error": null, "note": null, "checkedAtMs": 1_763_540_000_000u64 })
    });
    host.respond(cmd::CLI_VERSIONS, |args| {
        let row = |version: &str, current: bool, previous: bool, bad: Value| {
            json!({ "dir": version, "version": version, "current": current, "previous": previous, "inUse": current, "belowFloor": false, "bad": bad })
        };
        match args["provider"].as_str() {
            Some("codex") => json!({
                "provider": "codex",
                "versions": [row("0.171.0", true, false, Value::Null), row("0.170.0", false, true, json!("rolled back by hand"))],
                "canary": null,
                "wayBack": { "dir": "0.170.0", "version": "0.170.0", "refusal": "0.170.0 was turned away (rolled back by hand)" },
            }),
            _ => json!({
                "provider": "claude",
                "versions": [row("2.1.330", true, false, Value::Null), row("2.1.328", false, true, Value::Null)],
                "canary": null,
                "wayBack": { "dir": "2.1.328", "version": "2.1.328", "refusal": null },
            }),
        }
    });
    host.answer(cmd::CLI_ROLL_BACK, json!({ "from": "2.1.330", "to": "2.1.328" }));
    host.answer(cmd::CLI_UPDATE_NOW, Value::Null);
    host.answer(
        crate::desktop::cmd::UPDATE_CHECK,
        json!({ "current": "0.20.0", "offer": { "version": "0.20.1", "notes": "- The library's editor keeps its caret steady.\n- Settings say a CLI's check in words.", "pubDate": "2026-11-20", "coreFingerprint": null } }),
    );

    host.answer(cmd::LIST_ACCOUNTS, accounts());
    host.answer(
        cmd::ACCOUNT_LIMITS,
        json!({ "signedIn": true, "email": "me@example.com", "plan": "Max", "haveUsage": true, "h5": 0.42, "week": 0.71,
                "resetH5": "2026-11-19T15:00:00Z", "resetWeek": "2026-11-24T09:00:00Z",
                "scoped": [{ "label": "Fable", "used": 0.88, "resetsAt": "2026-11-24T09:00:00Z" }], "other": [],
                "source": "network", "fetchedAtMs": 1_763_540_000_000u64, "stale": false, "refreshError": null, "rateLimited": null }),
    );
    host.answer(
        cmd::CODEX_LIMITS,
        // Signed out, as a fresh account is: its row offers Sign in.
        json!({ "signedIn": false, "email": null, "plan": null, "haveUsage": false, "windows": [],
                "source": "network", "fetchedAtMs": 1_763_540_000_000u64, "stale": false, "rateLimited": null }),
    );
    host.answer(
        cmd::CREATE_ACCOUNT,
        json!({ "provider": "claude", "name": "new", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\new", "id": "f00d:02" }),
    );
    host.answer(cmd::ACCOUNT_SELECTORS, Value::Null);
    host.answer(cmd::MOVE_ACCOUNT_SELECTORS, Value::Null);
    host.answer(
        cmd::RENAME_ACCOUNT,
        json!({ "provider": "claude", "name": "office", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\office" }),
    );
    host.answer(cmd::ACCOUNT_IDENTITY, json!({ "path": "C:\\Users\\me\\luna-accounts\\anthropic\\work", "id": "f00d:01" }));
    host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": accounts()[0]["path"], "id": "f00d:01" }));
    host.answer(cmd::DELETE_ACCOUNT_CHECKED, Value::Null);
    let sync = json!({ "claude": "work", "codex": null, "onStart": false });
    for c in [cmd::SETTINGS_SYNC_STATE, cmd::SET_SETTINGS_PARENT, cmd::SET_SETTINGS_SYNC_ON_START] {
        host.answer(c, sync.clone());
    }
    host.answer(cmd::SYNC_SETTINGS_NOW, json!({ "synced": ["home"], "failed": [] }));
    // One account kept from agents, as its switch shows it.
    host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/home"]));
    host.answer(cmd::SET_AGENT_ACCOUNT, json!(["claude/home"]));
}

/// The panels' scenes for the shots: each opened, then the driver's lines.
pub fn scenes() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("properties-claude", vec!["properties c-parser"]),
        ("properties-codex", vec!["properties props-helper", "property-section mcp"]),
        ("properties-reroute", vec!["properties props-helper"]),
        ("properties-state", vec!["properties c-parser", "property-section state"]),
        ("properties-command", vec!["properties c-parser", "property-expand-command"]),
        ("properties-library", vec!["properties props-helper", "property-section library"]),
        ("library", vec!["panel library"]),
        ("library-skill", vec!["panel library", "select skill review"]),
        ("library-instructions", vec!["panel library", "select instructions terse"]),
        ("library-where", vec!["panel library", "menu lib-where"]),
        ("library-environment-where", vec!["panel library", "menu lib-where"]),
        ("library-environment-folder", vec!["panel library", "library-guest-place work /home/agent/projects/Asuri/asuri-app"]),
        ("library-environment-browser", vec!["panel library", "library-guest-place work"]),
        ("library-except", vec!["panel library", "library-except"]),
        ("library-preview-account", vec!["panel library", "menu lib-preview-account"]),
        ("library-preview-role", vec!["panel library", "menu lib-preview-role"]),
        ("library-runs-on", vec!["panel library", "select skill deploy-check", "library-runs-on"]),
        ("library-runs-on-system", vec!["panel library", "select system environment"]),
        ("library-runs-on-placement", vec!["panel library"]),
        ("library-runs-on-split", vec!["panel library"]),
        ("library-runs-on-folder", vec!["panel library", "select folder E:\\Projects\\luna", "library-placement-end"]),
        ("library-runs-on-overview", vec!["panel library", "library-overview"]),
        ("library-runs-on-review", vec!["panel library", "library-incoming"]),
        (
            "library-environment-runs-on-folder",
            vec!["panel library", "library-guest-place work /home/agent/projects/Asuri/asuri-app", "library-placement-end"],
        ),
        ("library-environment-runs-on-place", vec!["panel library", "menu lib-preview-place"]),
        ("library-environment-runs-on-preview", vec!["panel library", "library-preview-place work", "library-placement-end"]),
        ("library-environment-runs-on-stopped", vec!["panel library", "library-preview-place staging"]),
        (
            "library-create",
            vec![
                "panel library",
                "select folder E:\\Projects\\A very long project folder for narrow placement menus",
                "library-create a-skill-name-long-enough-to-exercise-the-name-field",
            ],
        ),
        ("library-split", vec!["panel library", "select skill review", "library-split"]),
        ("library-folder", vec!["panel library", "select folder E:\\Projects\\luna"]),
        ("library-folder-project", vec!["panel library", r"select folder E:\Projects\Sprouter\Asuri"]),
        ("library-folder-widen", vec!["panel library", r"select folder E:\Projects\Sprouter\Asuri\asuri-app"]),
        ("library-system", vec!["panel library", "select system role-lead", "compare role-lead"]),
        ("library-incoming", vec!["panel library", "library-incoming"]),
        ("library-review-confirm", vec!["panel library", "library-incoming", "library-accept-all open"]),
        ("library-review-saved", vec!["panel library", "library-incoming", "library-accept-all", "library-saved"]),
        ("library-review-empty", vec!["panel library", "library-incoming"]),
        ("library-overview", vec!["panel library", "library-overview"]),
        ("library-problems", vec!["panel library", "library-problems"]),
        ("library-paused", vec!["panel library"]),
        ("library-replacement", vec!["panel library"]),
        ("library-unfinished", vec!["panel library"]),
        ("library-source-missing", vec!["panel library"]),
        ("settings", vec!["panel settings"]),
        ("settings-environments", vec!["panel settings"]),
        ("settings-environments-empty-grants", vec!["panel settings"]),
        ("settings-environments-downloading", vec!["panel settings"]),
        ("settings-environments-replacing", vec!["panel settings"]),
        ("settings-environments-legacy", vec!["panel settings"]),
        ("settings-environments-remove-legacy", vec!["panel settings", "environment remove work"]),
        ("settings-environments-remove", vec!["panel settings", "environment remove work"]),
        ("settings-environments-stop", vec!["panel settings", "environment stop work"]),
        ("settings-environments-update", vec!["panel settings", "environment update work"]),
        ("settings-environments-stopping", vec!["panel settings", "environment stop work", "environment-confirm yes"]),
        ("settings-environments-forget", vec!["panel settings", "environment forget archive"]),
        ("settings-environments-other-engine", vec!["panel settings", "environment forget previous"]),
        ("settings-environments-trouble", vec!["panel settings"]),
        ("settings-editor", vec!["panel settings"]),
        ("settings-editor-default", vec!["panel settings"]),
        ("settings-chats", vec!["panel settings", "page chats"]),
        ("settings-agents", vec!["panel settings", "page agents"]),
        ("settings-agents-browser", vec!["panel settings", "page agents", "environment trust-folder work"]),
        ("settings-updates", vec!["panel settings", "page updates", "update-check"]),
        ("settings-update-confirm", vec!["panel settings", "page updates", "update-check", "update-confirm"]),
        ("accounts", vec!["panel accounts"]),
        ("accounts-targets", vec!["panel accounts", "accounts-target This PC"]),
        ("accounts-guest", vec!["panel accounts", "accounts-target work"]),
        ("accounts-device", vec!["panel accounts", "accounts-target work", "signin 1"]),
        ("accounts-rules", vec!["panel accounts", "accounts-target This PC", "rename 0", "rename-to office"]),
        ("accounts-paste-sources", vec!["panel accounts", "paste-settings 0"]),
        ("accounts-paste-review", vec!["panel accounts", "accounts-target This PC", "paste-settings 0", "paste-settings source work"]),
        ("accounts-add", vec!["panel accounts", "adding"]),
        ("accounts-parent", vec!["panel accounts", "menu accounts-parent-claude"]),
        ("accounts-shared-single", vec!["panel accounts", "menu accounts-parent-codex"]),
        ("accounts-rename", vec!["panel accounts", "rename 0"]),
        ("accounts-delete", vec!["panel accounts", "delete 0"]),
        ("accounts-signin", vec!["panel accounts", "signin 2"]),
        (
            "accounts-paste-confirmation",
            vec![
                "panel accounts",
                "accounts-target This PC",
                "paste-settings 0",
                "paste-settings source work",
                "paste-settings check 2",
                "paste-settings apply",
            ],
        ),
        ("accounts-hooks", vec!["panel accounts", "hooks open 0"]),
        ("accounts-hooks-none", vec!["panel accounts", "hooks open 0"]),
        ("accounts-hooks-codex", vec!["panel accounts", "hooks open 2"]),
        ("accounts-hooks-unloaded", vec!["panel accounts", "hooks open 2"]),
        ("accounts-hooks-form", vec!["panel accounts", "hooks open 0", "hooks edit 0", "hooks timeout 45"]),
        ("accounts-hooks-events", vec!["panel accounts", "hooks open 2", "hooks add", "hooks events"]),
        (
            "accounts-hooks-conflict",
            vec!["panel accounts", "hooks open 2", "hooks add", "hooks event Stop", "hooks command notify-send done", "hooks save"],
        ),
        ("accounts-hooks-remove", vec!["panel accounts", "hooks open 2", "hooks remove 0"]),
        ("accounts-editor-json", vec!["panel accounts", "edit-account 0"]),
        ("accounts-editor-toml", vec!["panel accounts", "edit-account 2"]),
        ("accounts-editor-invalid", vec!["panel accounts", "edit-account 0", "config text {", "config save"]),
        ("accounts-editor-conflict", vec!["panel accounts", "edit-account 0", "config text {}", "config save"]),
        ("accounts-editor-draft", vec!["panel accounts", "edit-account 0", "config text { \"model\": \"opus\" }", "config check"]),
        ("accounts-editor-recovery", vec!["panel accounts", "edit-account 0"]),
        ("accounts-editor-kept-draft", vec!["panel accounts", "edit-account 0", "config text {}", "config review-kept"]),
    ]
}

pub fn account_paste(host: &FakeHost, source: bool) {
    host.respond(cmd::ACCOUNT_SETTINGS_PASTE, move |args| match args["action"].as_str() {
        Some("select") => json!(json!({"statusLine":{"command":"ech\u{43e} ready"}}).to_string()),
        Some("current") => json!({"revision":"a".repeat(64),"rows":[]}),
        _ => json!({"revision":"a".repeat(64),"rows": if source { json!([
            {"key":["model"],"value":{"data":"sonnet"},"empty_table":false},
            {"key":["env","ANTHROPIC_API_KEY"],"value":null,"empty_table":false},
            {"key":["statusLine","command"],"value":{"data":"ech\u{43e} ready"},"empty_table":false},
            {"key":["alwaysThinkingEnabled"],"value":{"data":true},"empty_table":false},
            {"key":["logFile"],"value":{"data":"/home/agent/logs"},"empty_table":false}
        ]) } else { json!([{"key":["model"],"value":{"data":"opus"},"empty_table":false}]) }}),
    });
    host.respond(
        cmd::EDIT_ACCOUNT_IDENTITY,
        |args| json!({ "path": accounts()[0]["path"], "id": if args["name"] == "home" { "f00d:02" } else { "f00d:01" } }),
    );
}

/// Settings editor fixtures are scoped to these scenes, leaving the shared
/// account action fixtures alone.
pub fn account_editor(host: &FakeHost, scene: &str) {
    let codex = scene == "accounts-editor-toml";
    let problem = json!({ "message": "does not parse as JSON", "line": 1, "column": 1 });
    if codex {
        host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": accounts()[2]["path"], "id": "c0de:01" }));
    }
    host.answer(
        cmd::READ_ACCOUNT_CONFIG,
        json!({
            "text": if codex {
                "# Codex settings\nmodel = \"gpt-5.5\"\napproval_policy = \"on-request\"\n\n[tui]\nnotifications = false\n"
            } else {
                "{\n  \"model\": \"sonnet\",\n  \"env\": {\n    \"BASH_DEFAULT_TIMEOUT_MS\": \"120000\"\n  },\n  \"cleanupPeriodDays\": 30\n}\n"
            },
            "revision": "opened", "format": if codex { "toml" } else { "json" }, "willOverwriteOnSync": false
        }),
    );
    host.answer(cmd::CHECK_ACCOUNT_CONFIG, Value::Null);
    if scene == "accounts-editor-recovery" {
        host.fail(cmd::READ_ACCOUNT_CONFIG, Some("The settings file is not UTF-8. Reload after repairing it or copy your draft."));
        host.answer(cmd::ACCOUNT_CONFIG_DRAFT, json!({ "text": "{\r\n  \"model\": \"opus\"\r\n}\r\n", "revision": "old" }));
    }
    if scene == "accounts-editor-kept-draft" {
        host.refuse(cmd::SET_ACCOUNT_CONFIG_DRAFT, 1);
        host.answer(cmd::REVIEW_ACCOUNT_CONFIG_DRAFT, json!({ "text": "{\r\n  \"model\": \"opus\"\r\n}\r\n", "token": "reviewed" }));
    }
    if scene == "accounts-editor-invalid" {
        host.answer(cmd::WRITE_ACCOUNT_CONFIG_CHECKED, json!({ "status": "invalid", "problem": problem }));
    } else {
        host.answer(cmd::WRITE_ACCOUNT_CONFIG_CHECKED, json!({ "status": "conflict", "revision": "new-on-disk" }));
    }
}

pub fn account_hooks(host: &FakeHost, scene: &str) {
    let hook = |event: &str, group: usize, handler: usize, kind: &str, runs: &str| {
        json!({
            "at": { "event": event, "group": group, "handler": handler }, "matcher": null, "kind": kind, "runs": runs, "timeout": null,
            "fields": [], "editable": kind == "command", "removable": true, "missing": null, "review": null
        })
    };
    let with = |mut hook: Value, more: Value| {
        for (key, value) in more.as_object().unwrap() {
            hook[key] = value.clone();
        }
        hook
    };
    let file = |name: &str, sync: bool, hooks: Vec<Value>| json!({ "file": name, "revision": "opened", "hooks": hooks, "error": null, "cut": false, "off": false, "willOverwriteOnSync": sync });
    let files = if scene == "accounts-hooks-none" {
        vec![file("settings.json", false, Vec::new())]
    } else if matches!(scene, "accounts-hooks" | "accounts-hooks-form") {
        vec![file(
            "settings.json",
            true,
            vec![
                with(
                    hook("PreToolUse", 0, 0, "command", "python3 C:\\Users\\me\\hooks\\check_command.py --strict"),
                    json!({ "matcher": "Bash|Edit", "timeout": "30", "fields": ["statusMessage Checking the command"] }),
                ),
                with(
                    hook("Stop", 0, 0, "command", "pwsh -NoProfile -File \"C:\\Users\\me\\hooks\\notify.ps1\""),
                    json!({ "missing": "C:\\Users\\me\\hooks\\notify.ps1" }),
                ),
                with(
                    hook("PostToolUse", 0, 0, "http", "https://hooks.example.com/tools"),
                    json!({ "matcher": "Write", "timeout": "5", "fields": ["headers {…}"] }),
                ),
            ],
        )]
    } else {
        host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": accounts()[2]["path"], "id": "c0de:01" }));
        let mut files = vec![
            file(
                "config.toml",
                false,
                vec![
                    with(hook("Stop", 0, 0, "command", "notify-send \"Codex is done\""), json!({ "timeout": "10", "review": "needed" })),
                    with(hook("Stop", 1, 0, "command", "date >> ~/codex.log"), json!({ "review": "off" })),
                    hook("Stop", 2, 0, "command", "python3 ~/hooks/check_secrets.py"),
                ],
            ),
            file("hooks.json", false, vec![with(hook("PreToolUse", 0, 0, "mcp_tool", "policy/check"), json!({ "matcher": "^shell$" }))]),
        ];
        if scene == "accounts-hooks-unloaded" {
            files[0]["hooks"] = json!([with(
                hook("Stop", 0, 0, "command", "pwsh -NoProfile -File C:\\hooks\\notify.ps1"),
                json!({ "runsKey": "commandWindows", "fields": ["command sh ~/hooks/notify.sh"] })
            )]);
            files[0]["hooks"]
                .as_array_mut()
                .unwrap()
                .push(with(hook("Stop", 1, 0, "prompt", "Is the work done?"), json!({ "editable": false })));
            files[1]["notLoaded"] = json!("it has `$schema` at the top, where Codex takes only `description` and `hooks`");
        }
        files
    };
    // The first hook on Stop gone, the two after it take the places before theirs.
    let effect = |runs: &str, fate: &str| json!({ "event": "Stop", "runs": runs, "own": false, "fate": fate });
    let effects = match scene {
        // More than the question has room for in a small window, some with a
        // command too long for its line.
        "accounts-hooks-remove" => {
            let mut effects = vec![effect("date >> ~/codex.log", "onNeedsReview"), effect("python3 ~/hooks/check_secrets.py", "off")];
            effects.extend(
                ["off", "onNeedsReview", "needsReview", "needsReview", "needsReview", "approved"]
                    .iter()
                    .enumerate()
                    .map(|(i, fate)| effect(&format!("python3 ~/hooks/check_{i}.py --log ~/.codex/hooks/check_{i}.log --strict"), fate)),
            );
            effects
        }
        _ => Vec::new(),
    };
    host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": { "hooks": effects } }));
    host.answer(cmd::ACCOUNT_HOOKS, json!(files));
    host.answer(cmd::CHANGE_ACCOUNT_HOOK, json!({ "status": "conflict", "revision": "new-on-disk" }));
}

pub fn account_cards(host: &FakeHost) {
    let mut list = accounts().as_array().unwrap().clone();
    list.insert(0, json!({ "provider": "claude", "name": "main", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\main" }));
    host.answer(cmd::LIST_ACCOUNTS, json!(list));
    host.respond(cmd::ACCOUNT_LIMITS, |args| {
        let path = args["accountPath"].as_str().unwrap_or_default();
        if path.ends_with("home") {
            return json!({ "signedIn": false });
        }
        let main = path.ends_with("main");
        json!({
            "signedIn": true, "email": if main { "you@example.com" } else { "work@example.com" },
            "plan": if main { "Max 20x" } else { "Team" }, "haveUsage": true,
            "h5": if main { 0.62 } else { 0.78 }, "week": if main { 0.02 } else { 0.34 },
            "resetH5": "2026-12-02T18:14:00Z", "resetWeek": "2026-12-06T09:00:00Z",
            "scoped": if main { json!([{ "label": "Fable", "used": 0.01, "resetsAt": "2026-12-06T09:00:00Z" }]) } else { json!([]) }
        })
    });
    host.answer(
        cmd::CODEX_LIMITS,
        json!({ "signedIn": true, "email": "you@example.com", "plan": "Pro", "haveUsage": true,
            "windows": [
                { "label": "5 hours", "used": 0.02, "resetsAt": "2026-12-02T20:38:00Z" },
                { "label": "Weekly", "used": 0.05, "resetsAt": "2026-12-08T19:11:00Z" }
            ] }),
    );
    host.answer(cmd::SETTINGS_SYNC_STATE, json!({ "claude": "main", "codex": null, "onStart": true }));
    host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/work"]));
}
