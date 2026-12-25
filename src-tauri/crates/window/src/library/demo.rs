//! The Library's scenes: the approved design's own example, an account
//! folder on This PC and one Docker environment, and what a person may meet
//! besides. Its names are made up.

pub(crate) mod shared;

use crate::account_hooks::HookFile;
use crate::demo::FakeHost;
use crate::panels::cmd;
use crate::panels::demo::{LIBRARY_ROOT, LIBRARY_ROOT_ID};
use serde_json::{Value, json};

/// The environment that answers, and one that is stopped.
pub const ENV: &str = "dev-box";
pub const STOPPED: &str = "ci";
const ARCHIVE: &str = "C:\\Users\\me\\AppData\\Luna\\library-conflicts\\Review batch 2026-12-22 14-32-05";
const PC_ACCOUNTS: [&str; 4] = ["claude/work", "claude/home", "claude/lab", "codex/main"];
const ENV_ACCOUNTS: [&str; 3] = ["claude/work", "claude/box", "codex/main"];

fn account(key: &str) -> Value {
    let (provider, name) = key.split_once('/').expect("cli/name");
    json!({ "provider": provider, "name": name })
}

pub fn accounts(guest: bool) -> Value {
    let (keys, root, cut) = if guest {
        (&ENV_ACCOUNTS[..], "/home/agent/.luna/accounts", '/')
    } else {
        (&PC_ACCOUNTS[..], "C:\\Users\\me\\luna-accounts", '\\')
    };
    let one = |key: &&str| {
        let mut a = account(key);
        let vendor = if a["provider"] == "claude" { "anthropic" } else { "openai" };
        a["path"] = json!(format!("{root}{cut}{vendor}{cut}{}", a["name"].as_str().unwrap()));
        a
    };
    keys.iter().map(one).collect()
}

fn skill(name: &str, description: &str, accounts: &[&str], more: Value) -> Value {
    with(json!({ "name": name, "description": description, "accounts": accounts, "audience": "every" }), more)
}

fn with(mut value: Value, more: Value) -> Value {
    for (key, field) in more.as_object().into_iter().flatten() {
        value[key] = field.clone();
    }
    value
}

/// The library as This PC has it, or as the environment answers, which is
/// sent nothing that is only for This PC.
pub fn overview(guest: bool) -> Value {
    let pc_only = json!({ "runsOn": "thisPc" });
    let env_only = json!({ "runsOn": "environments" });
    let mut instructions = vec![
        skill("container-rules", "Rules for Docker environments", &["all"], env_only.clone()),
        skill("helper-brief", "How a helper reports back", &["all"], json!({ "audience": ["helper"], "perSession": true })),
        skill("pc-rules", "Rules for Windows and its shell", &["all"], pc_only.clone()),
    ];
    let mut skills = vec![
        skill("code-review", "Reviews a change before it is committed", &["all"], json!({ "audience": ["chat", "lead"] })),
        skill("codex-patterns", "Prompt patterns that suit Codex", &["codex"], Value::Null),
        skill("commit-message", "Writes a commit message that passes the checks", &["all"], Value::Null),
        skill("deploy-staging", "Deploys a branch to staging", &["claude"], env_only),
        skill("draft-notes", "", &["all"], json!({ "problem": "It has no SKILL.md file" })),
        skill("browser-shots", "Drives a browser through Docker", &["all"], pc_only),
        skill("release", "Cuts a release from start to finish", &["claude/work"], json!({ "runs": skill_runs() })),
        skill("sql-migrations", "Writes and checks database migrations", &[], Value::Null),
        skill("weekly-report", "Turns a week of commits into a report", &["claude/home"], json!({ "audience": ["chat"] })),
    ];
    let mut places = Vec::new();
    let mut copy = |kind: &str, name: &str, keys: &[&str], folder: Option<&str>, status: &str| {
        for key in keys {
            let mut target = with(account(key), json!({ "kind": "account" }));
            if let Some(path) = folder {
                target["kind"] = json!("folder");
                target["path"] = json!(path);
            }
            let mut place = json!({ "target": target, "status": status });
            place[kind] = json!(name);
            places.push(place);
        }
    };
    let (keys, folders) = if guest {
        for list in [&mut instructions, &mut skills] {
            list.retain(|item| item["runsOn"] != "thisPc");
        }
        copy("instructions", "container-rules", &ENV_ACCOUNTS, None, "current");
        copy("skill", "deploy-staging", &["claude/work", "claude/box"], None, "current");
        (&ENV_ACCOUNTS[..], json!([{ "path": "/home/agent/projects/shop", "found": true, "skills": {} }]))
    } else {
        copy("instructions", "pc-rules", &["claude/work", "claude/home", "codex/main"], None, "current");
        copy("instructions", "pc-rules", &["claude/lab"], None, "occupied");
        copy("skill", "browser-shots", &PC_ACCOUNTS, None, "current");
        copy("skill", "weekly-report", &["claude/home"], None, "current");
        copy("skill", "sql-migrations", &PC_ACCOUNTS, Some("E:\\Projects\\shop"), "current");
        let folders = json!([
            { "path": "E:\\Projects\\luna", "found": true, "skills": { "release": [] } },
            { "path": "E:\\Projects\\shop", "found": true, "skills": { "codex-patterns": [], "sql-migrations": ["all"] } },
            { "path": "E:\\Projects\\shop\\legacy", "found": true, "parents": ["E:\\Projects\\shop"], "skills": { "codex-patterns": ["codex"] } },
        ]);
        (&PC_ACCOUNTS[..], folders)
    };
    copy("skill", "code-review", keys, None, "current");
    copy("skill", "codex-patterns", &["codex/main"], None, "current");
    copy("skill", "commit-message", keys, None, "current");
    copy("skill", "release", &["claude/work"], None, "current");
    let main = if guest { "container-rules" } else { "pc-rules" };
    let system =
        [("role-lead", "role", "library"), ("role-helper", "role", "luna"), ("note", "note", "luna"), ("environment", "role", "luna")].map(
            |(name, kind, state)| {
                json!({ "name": name, "kind": kind, "state": state, "version": "0.31.0", "sha256": "4f1c2a9b7d3e5f60aa",
                    "path": format!("{LIBRARY_ROOT}\\system\\{name}\\TEXT.md") })
            },
        );
    json!({
        "root": if guest { "/home/agent/.luna/library" } else { LIBRARY_ROOT },
        "isDefault": true, "found": true,
        "instructions": instructions, "skills": skills, "folders": folders, "places": places, "system": system,
        "accounts": keys.iter().map(|k| account(k)).collect::<Vec<_>>(),
        "instructionsFor": keys.iter().map(|k| ((*k).to_owned(), json!(main))).collect::<serde_json::Map<_, _>>(),
    })
}

/// An account folder's hooks, as `account_hooks` answers.
pub fn hooks(guest: bool, args: &Value) -> Value {
    let key = format!("{}/{}", args["provider"].as_str().unwrap_or_default(), args["name"].as_str().unwrap_or_default());
    let mut group = std::collections::BTreeMap::<&str, usize>::new();
    let mut hook = |event: &'static str, kind: &str, runs: &str, more: Value| {
        let n = group.entry(event).or_default();
        let at = json!({ "event": event, "group": *n, "handler": 0 });
        *n += 1;
        with(
            json!({ "at": at, "matcher": null, "kind": kind, "runs": runs, "timeout": null, "fields": [],
                    "editable": kind == "command", "removable": true, "missing": null, "review": null }),
            more,
        )
    };
    let mut checks = || {
        hook("PreToolUse", "command", "python3 E:\\Hooks\\check_command.py --strict", json!({ "matcher": "Bash|Edit", "timeout": "30" }))
    };
    let file = |name: HookFile, hooks: Vec<Value>| json!({ "file": name, "revision": "opened", "hooks": hooks, "error": null, "cut": false, "off": false, "willOverwriteOnSync": key == "claude/home" });
    let hooks = match (guest, key.as_str()) {
        (true, "claude/work" | "claude/box") => {
            vec![hook("PreToolUse", "command", "bash ~/hooks/check_paths.sh", json!({ "matcher": "Bash", "timeout": "10" }))]
        }
        (false, "claude/work") => vec![
            checks(),
            hook(
                "PostToolUse",
                "http",
                "https://hooks.example.com/tools",
                json!({ "matcher": "Write", "timeout": "5", "fields": ["headers {…}"], "others": "b2" }),
            ),
        ],
        (false, "claude/home") => vec![
            checks(),
            hook(
                "Stop",
                "command",
                "pwsh -NoProfile -File \"E:\\Hooks\\notify.ps1\"",
                json!({ "timeout": "10", "missing": "E:\\Hooks\\notify.ps1" }),
            ),
        ],
        (false, "claude/lab") => vec![checks()],
        (false, "codex/main") => vec![
            hook("Stop", "command", "python3 E:\\Hooks\\codex_done.py", json!({ "timeout": "10", "review": "needed" })),
            hook("Stop", "command", "python3 E:\\Hooks\\check_secrets.py", Value::Null),
            hook("Stop", "command", "python3 E:\\Hooks\\write_log.py", json!({ "review": "off" })),
        ],
        _ => Vec::new(),
    };
    if key.starts_with("codex/") {
        json!([file(HookFile::Config, hooks), file(HookFile::Hooks, Vec::new())])
    } else {
        json!([file(HookFile::Settings, hooks)])
    }
}

fn skill_runs() -> Value {
    json!([{ "says": "Tools allowed without asking: \"SKILL.md\"", "value": "Bash(git tag *)" },
        { "says": "A command that runs when the skill is used: \"SKILL.md\"", "value": "git status" }])
}

/// More of it than the largest of the windows shows at once.
fn many_runs() -> Value {
    let run = |command: &str| json!({ "says": "A command that runs when the skill is used: \"SKILL.md\"", "value": command });
    let mut runs = vec![json!({ "says": "Tools allowed without asking: \"SKILL.md\"", "value": "Bash(git tag *) Bash(git push *)" })];
    runs.extend((1..=9).map(|n| run(&format!("git log --oneline --max-count 20 -- crates/part-{n}"))));
    runs.extend((1..=9).map(|n| run(&format!("cat crates/part-{n}/CHANGELOG.md"))));
    runs.push(run("sh scripts/publish.sh --all"));
    runs.into()
}

/// A command of several lines, one of them with a comment.
fn lines_run() -> Value {
    let command = "cargo test --locked\ncargo build --release  # takes a while\n\ngit tag v1.4.0 \\\n  --message \"The next release\"\ngit push --tags";
    json!([{ "says": "A command that runs when the skill is used: \"SKILL.md\"", "value": command },
        { "says": "A command that runs when the skill is used: \"SKILL.md\"", "value": "git status" }])
}

/// More edits than the list of them has room for.
const MANY: [&str; 18] = [
    "instructions/container-rules.md",
    "instructions/house-style.md",
    "instructions/release-notes-and-changelog-fragments.md",
    "instructions/review-checklist.md",
    "instructions/test-data.md",
    "skills/api-mocks",
    "skills/browser-shots",
    "skills/commit-message",
    "skills/database-migrations",
    "skills/dependency-bumps",
    "skills/error-messages",
    "skills/feature-flags",
    "skills/flaky-test-triage",
    "skills/load-testing",
    "skills/log-reading",
    "skills/release-checks",
    "skills/schema-review",
    "skills/translation-files",
];

fn edits(name: &str) -> Value {
    if name.starts_with("library-review-runs") {
        let runs = match name {
            "library-review-runs-long" => many_runs(),
            "library-review-runs-lines" => lines_run(),
            _ => skill_runs(),
        };
        return json!([{ "id": "4", "target": ENV, "item": "skills/release", "view": "shown", "page": 0, "pages": 1,
            "runs": runs, "authors": [{ "session": "notes", "why": "Tagging asked each time." }],
            "diff": "Changed SKILL.md\n\nIn SKILL.md\n  ---\n  name: release\n  description: Cuts a release from start to finish\n+ allowed-tools: Bash(git tag *)\n  ---\n  \n  # release\n… 12 lines the same on both sides\n  \n  ## Before the tag\n  \n+ !`git status`" }]);
    }
    if name == "library-review-refused" {
        return json!([{ "id": "3", "target": ENV, "item": "skills/browser-shots", "view": "shown", "page": 0, "pages": 1,
            "refused": "This item runs only on This PC. An environment cannot delete it.",
            "diff": "Deleted SKILL.md\n\nIn SKILL.md\n- # browser-shots" }]);
    }
    if name == "library-review-list" {
        return MANY
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let diff = format!("Changed {item}\n\nIn {item}\n- Keep it short.\n+ Keep it under 60 lines.");
                json!({ "id": i.to_string(), "target": ENV, "item": item, "view": "shown", "page": 0, "pages": 1, "diff": diff })
            })
            .collect();
    }
    json!([
        { "id": "1", "target": ENV, "item": "skills/commit-message", "conflict": true, "request": "notes requested Accept",
          "view": "shown", "ageSeconds": 42,
          "authors": [{ "session": "notes", "why": "The check refuses a subject over 72 characters." },
                      { "session": "checks", "why": "Record the checks that ran." }],
          "moreAuthors": 2, "directEdits": true, "page": 0, "pages": 2,
          "diff": "Changed SKILL.md\nAdded references/checks.md\n\nIn SKILL.md\n… 6 lines the same on both sides\n  # commit-message\n  \n  1. Say what is true now that was not before.\n- 2. Keep the subject short.\n+ 2. Keep the subject to 72 characters at most.\n  3. Say what you checked and what you did not." },
        { "id": "2", "target": ENV, "item": "instructions/container-rules.md", "view": "second", "diff": "Changed instructions/container-rules.md\n\nIn instructions/container-rules.md\n  - The shell is bash. Projects are in ~/projects.\n+ - Use pnpm, not npm." },
        { "id": "3", "target": ENV, "item": "skills/api-mocks", "view": "third", "diff": "Added SKILL.md\n\nIn SKILL.md\n+ # api-mocks\n+ \n+ Start the mock with docker compose up mock." },
    ])
}

/// One answer for the plan and for its acceptance: each reads the fields it
/// knows.
fn plan(name: &str) -> Value {
    if name.starts_with("library-review-runs") {
        return json!({ "token": "demo", "accept": [], "hold": [{ "id": "4", "view": "shown", "target": ENV, "item": "skills/release",
            "paths": [["Update", "SKILL.md"]], "reason": crate::dto::SKILL_RUNS }] });
    }
    if name == "library-review-refused" {
        return json!({ "token": "demo", "accept": [], "hold": [{ "id": "3", "view": "shown", "target": ENV, "item": "skills/browser-shots",
            "paths": [["Delete", "SKILL.md"]], "reason": "This item runs only on This PC. An environment cannot delete it." }] });
    }
    if name == "library-review-list" {
        let unit = |(i, item): (usize, &&str)| json!({ "id": i.to_string(), "view": "shown", "target": ENV, "item": item, "paths": [["Update", item]] });
        return json!({ "token": "demo", "accept": MANY.iter().enumerate().map(unit).collect::<Value>(), "hold": [] });
    }
    json!({
        "token": "demo",
        "accept": [
            { "id": "2", "view": "second", "target": ENV, "item": "instructions/container-rules.md", "paths": [["Update", "instructions/container-rules.md"]] },
            { "id": "3", "view": "third", "target": ENV, "item": "skills/api-mocks",
              "paths": [["Add", "SKILL.md"], ["Add", "references/cards.md"], ["Add", "references/refunds.md"]], "more": [24, 0, 0] },
        ],
        "hold": [{ "id": "1", "view": "shown", "target": ENV, "item": "skills/commit-message",
                   "paths": [["Update", "SKILL.md"], ["Add", "references/checks.md"]],
                   "reason": "A newer version is on This PC." }],
        "accepted": 1,
        "items": [{ "id": "2", "target": ENV, "item": "instructions/container-rules.md", "paths": [["Updated", "instructions/container-rules.md"]] }],
        "archive": ARCHIVE,
    })
}

/// Whether the scene has the stopped environment beside the one that answers.
pub fn has_stopped(name: &str) -> bool {
    matches!(name, "library-stopped" | "library-stopped-skill")
}

/// The scene's library on both hosts.
pub fn answer(host: &FakeHost, guest: &FakeHost, name: &'static str) {
    shared::answer(host, name);
    let mut pc = overview(false);
    let read = |entry: &Value, root: &str| {
        let (path, text) = if let Some(name) = entry["instructions"].as_str() {
            let text = match name {
                "pc-rules" => {
                    "# Working on This PC\n\n- Answer in the language I write in.\n- Agree a plan with me before changing files.\n- The shell is PowerShell 7. Paths start with a drive letter.\n- Builds run in Docker, never on the host.\n"
                }
                "container-rules" => {
                    "# Working in a container\n\n- Answer in the language I write in.\n- The shell is bash. Projects are in ~/projects.\n"
                }
                _ => {
                    "# Reporting back\n\n- First line: DONE, BLOCKED or QUESTION.\n- Name the files you changed.\n- Keep it under 300 words.\n"
                }
            };
            (format!("instructions\\{name}.md"), text.to_owned())
        } else if let Some(name) = entry["system"].as_str() {
            (format!("system\\{name}\\TEXT.md"), "You are a lead. Your task comes from another agent.\nReport in English.\n".into())
        } else {
            let name = entry["skill"].as_str().unwrap_or_default();
            let body = "1. Read the project's own rules first.\n2. Do the work in **small steps**.\n3. Say what you checked and what you did not.\n\n```sh\ngit diff --stat\n```\n";
            (
                format!("skills\\{name}\\SKILL.md"),
                format!("---\nname: {name}\ndescription: What it is for, in a line.\n---\n\n# {name}\n\n{body}"),
            )
        };
        let exists = entry["skill"] != "draft-notes";
        json!({ "path": format!("{root}\\{path}"), "text": if exists { text } else { String::new() }, "exists": exists,
                "root": root, "rootId": LIBRARY_ROOT_ID, "revision": "r1" })
    };
    host.respond(cmd::LIBRARY_READ, move |args| read(&args["entry"], LIBRARY_ROOT));
    host.answer(cmd::ENVIRONMENT_LIST, json!({}));
    host.answer(cmd::LIST_ACCOUNTS, accounts(false));
    guest.answer(cmd::LIST_ACCOUNTS, accounts(true));
    for (host, env) in [(host, false), (guest, true)] {
        host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": "", "id": "f00d:01" }));
        host.respond(cmd::ACCOUNT_HOOKS, move |args| hooks(env, args));
    }
    // The first of Codex's hooks on Stop gone, those after it take the places
    // before theirs: more of them than the question has room for in a small
    // window, some too long for its line.
    let effect = |runs: String, fate: &str| json!({ "event": "Stop", "runs": runs, "own": false, "fate": fate });
    let mut effects = vec![
        effect("python3 E:\\Hooks\\check_secrets.py".into(), "off"),
        effect("python3 E:\\Hooks\\write_log.py".into(), "onNeedsReview"),
    ];
    for (i, fate) in ["off", "onNeedsReview", "needsReview", "needsReview", "needsReview", "approved"].into_iter().enumerate() {
        effects.push(effect(format!("python3 ~/hooks/check_{i}.py --log ~/.codex/hooks/check_{i}.log --strict"), fate));
    }
    if name != "library-hook-remove" {
        effects.clear();
    }
    host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": { "hooks": effects } }));
    host.answer(cmd::CHANGE_ACCOUNT_HOOK, json!({ "status": "conflict", "revision": "new-on-disk" }));
    guest.answer(
        crate::cmd::FOLDER_CHILDREN,
        json!({ "path": "/home/agent/projects", "parent": "/home/agent", "entries": ["parser", "shop"], "next": null, "id": "projects" }),
    );
    if name.starts_with("library-review") && name != "library-review-empty" {
        host.answer(cmd::LIBRARY_INBOX, edits(name));
        host.answer(cmd::LIBRARY_BATCH, plan(name));
    }
    match name {
        "library-long" => {
            pc["accounts"].as_array_mut().unwrap().push(account("codex/a-very-long-account-name-for-testing-narrow-pages"));
            pc["folders"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "path": "E:\\Projects\\A very long project folder for narrow pages", "found": true,
                "skills": { "commit-message": ["all"] } }));
        }
        "library-paused" | "library-replacement" | "library-confirm" => {
            let replacement = name == "library-replacement";
            let message = if replacement {
                "The Library folder D:\\Library is a different folder than last time. Nothing is copied from it until you say yes. \
                 It would then replace the 5 copies in claude/home, claude/work and codex/main, and a copy it has nothing for would go.\n\
                 Instructions: claude/home and codex/main\nSkill commit-message: claude/home, claude/work and codex/main"
            } else {
                "No account would get a skill from the Library now. Luna waits for your yes before it takes out the 5 copies in \
                 claude/home, claude/work and codex/main.\n\
                 Skill browser-shots: claude/home and codex/main\nSkill commit-message: claude/home, claude/work and codex/main"
            };
            pc["removalConfirmation"] = json!({ "token": "demo", "message": message, "replacement": replacement });
        }
        "library-unfinished" => {
            pc["unfinishedWrite"] = json!(true);
            pc["sourceProblem"] = json!(format!(
                "Luna has not finished writing skills/release to the Library. Layout is paused and the copies in accounts stay as they are. \
                 {LIBRARY_ROOT}\\skills\\release is in the way. Skill is missing SKILL.md. Move it out of the library folder or repair it, \
                 then choose Try again. The previous version is at {LIBRARY_ROOT}\\skills\\.luna-3f1c8ab2946d70e5b1c2d3e4f5a60718.old."
            ));
        }
        "library-source-missing" => {
            pc = json!({ "root": "D:\\Library", "found": false,
                         "sourceProblem": "The library folder D:\\Library is not there. Layout is paused." });
        }
        "library-missing-file" => {
            // `pc-rules` deleted by hand, beside one file for both places.
            let files = pc["instructions"].as_array_mut().expect("files");
            let at = files.iter().position(|i| i["name"] == "pc-rules").expect("pc-rules");
            let gone = files.remove(at);
            files.retain(|i| i["name"] != "container-rules");
            files.push(skill("house-rules", "How everyone works here", &["all"], Value::Null));
            files.push(skill("terse", "Short answers", &[], Value::Null));
            pc["missingInstructions"] = json!([gone]);
            pc["instructionsFor"] = json!({});
            pc["places"].as_array_mut().expect("places").retain(|p| p["instructions"] != "pc-rules");
        }
        "library-settings-unread" => {
            let why = "Luna's settings cannot be read, so nothing in the library can be changed or laid out. \
                       E:\\Luna\\settings.json: EOF while parsing a value at line 1 column 28";
            host.fail(cmd::LIBRARY_OVERVIEW, Some(why));
            host.answer(crate::host::cmd::SETTINGS_UNREAD, crate::demo::settings_unread());
        }
        "library-hook-none" => {
            host.respond(cmd::ACCOUNT_HOOKS, |args| hooks(args["name"] == "lab", args));
        }
        "library-hook-broken" => {
            host.respond(cmd::ACCOUNT_HOOKS, |args| {
                let mut files = hooks(false, args);
                if args["name"] == "lab" {
                    files[0]["hooks"] = json!([]);
                    files[0]["error"] = json!("settings.json does not parse (line 12, column 3). Correct the file itself first.");
                }
                files
            });
        }
        "library-session-broken" => {
            host.respond(cmd::ACCOUNT_HOOKS, |args| {
                let mut files = hooks(false, args);
                if args["provider"] == "codex" {
                    let own = files[0]["hooks"].take();
                    files[1]["hooks"] = own;
                    files[0]["hooks"] = json!([]);
                    files[0]["error"] = json!("config.toml does not parse (line 12, column 3). Correct the file itself first.");
                    files[0]["stopsCli"] = json!(true);
                }
                files
            });
        }
        "library-empty" => {
            for field in ["instructions", "skills", "folders", "places"] {
                pc[field] = json!([]);
            }
            host.respond(cmd::ACCOUNT_HOOKS, |args| hooks(true, &json!({ "provider": args["provider"], "name": "none" })));
        }
        _ => {}
    }
    let mut env = overview(true);
    if name == "library-empty" {
        for field in ["instructions", "skills", "folders", "places"] {
            env[field] = json!([]);
        }
        guest.respond(cmd::ACCOUNT_HOOKS, |args| hooks(false, &json!({ "provider": args["provider"], "name": "none" })));
    }
    if name == "library-new-account" {
        // Made there just now: no pass has laid out its copies yet.
        for place in env["places"].as_array_mut().into_iter().flatten().filter(|p| p["target"]["name"] == "box") {
            (place["status"], place["due"]) = (json!("missing"), json!(true));
        }
    }
    if name == "library-environment-only" {
        // A skill that only a folder of the environment gives.
        env["folders"][0]["skills"] = json!({ "sql-migrations": ["claude"] });
        pc["folders"][1]["skills"] = json!({});
    }
    // A folder's choice as the environment keeps it.
    let kept = env.clone();
    guest.respond(cmd::LIBRARY_SET_FOLDER_SKILL, move |args| {
        let mut o = kept.clone();
        for folder in o["folders"].as_array_mut().into_iter().flatten().filter(|f| f["path"] == args["path"]) {
            folder["skills"][args["skill"].as_str().unwrap_or_default()] = args["accounts"].clone();
        }
        o
    });
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, env);
    host.answer(cmd::LIBRARY_OVERVIEW, pc.clone());
    host.answer(cmd::LIBRARY_SYNC, pc);
}

/// The scenes, each with the driver's lines once the window is up.
pub fn scenes() -> Vec<(&'static str, Vec<&'static str>)> {
    let up = |name, lines: &[&'static str]| (name, std::iter::once("panel library").chain(lines.iter().copied()).collect());
    let own = vec![
        up("library", &[]),
        up("library-everyone", &["select skill commit-message"]),
        up("library-everyone-end", &["select skill commit-message", "library-page-end"]),
        up("library-only-work", &["select skill release"]),
        up("library-place", &["select instructions pc-rules"]),
        up("library-helpers", &["select instructions helper-brief"]),
        up("library-inner", &["select skill codex-patterns"]),
        up("library-broken", &["select skill draft-notes"]),
        up("library-environment-only", &["select skill sql-migrations"]),
        up("library-new-account", &["select skill deploy-staging"]),
        up("library-stopped-skill", &["select skill sql-migrations"]),
        up("library-long", &["select skill commit-message"]),
        up("library-rule", &["select skill codex-patterns", "library-rule pc E:\\Projects\\shop\\legacy"]),
        up("library-rule-environment", &["select skill commit-message", "library-rule dev-box /home/agent/projects/shop"]),
        up("library-folder-browser", &["select skill commit-message", "library-rule dev-box"]),
        up("library-folders", &["library-group folders"]),
        up("library-folder-remove", &["library-group folder-remove"]),
        up("library-group", &["library-group hooks"]),
        up("library-new-menu", &["menu lib-new"]),
        up("library-more-menu", &["select skill commit-message", "menu lib-more"]),
        up("library-folder-menu", &["menu lib-source-menu"]),
        up("library-split", &["select skill commit-message", "library-split", "library-page-end"]),
        up("library-system", &["select system role-lead", "compare role-lead"]),
        up("library-system-environment", &["select system environment"]),
        up("library-hook", &["library-hook find check_command.py"]),
        up("library-hook-environment", &["library-hook find check_paths.sh"]),
        up("library-hook-missing", &["library-hook find notify.ps1"]),
        up("library-hook-codex", &["library-hook find codex_done.py"]),
        up("library-hook-http", &["library-hook find hooks.example.com"]),
        up("library-hook-form", &["library-hook find check_command.py", "library-hook edit 0", "library-hook timeout 45"]),
        up("library-hook-events", &["library-hook add", "menu lib-hook-events"]),
        up(
            "library-hook-conflict",
            &[
                "library-hook add",
                "library-hook account codex/main",
                "library-hook event Stop",
                "library-hook command notify-send done",
                "library-hook save",
            ],
        ),
        up("library-hook-drop", &["library-hook add", "library-hook command notify-send done", "library-hook accounts"]),
        up("library-hook-none", &["library-hook of claude/lab"]),
        up("library-hook-broken", &["library-hook of claude/lab"]),
        up("library-hook-remove", &["library-hook find codex_done.py", "library-hook remove 0"]),
        up("library-session", &["library-check claude/work in=E:\\Projects\\luna"]),
        up("library-session-own", &["library-check claude/lab"]),
        up("library-session-environment", &["library-check at=dev-box claude/box"]),
        up("library-session-broken", &["library-check codex/main"]),
        up("library-session-account", &["library-check claude/work", "menu lib-check-account"]),
        up("library-stopped", &["library-check at=ci"]),
        up("library-create", &["library-create skill a-skill-name-long-enough-to-exercise-the-name-field"]),
        up("library-create-instructions", &["library-create instructions work-rules"]),
        up("library-review", &["library-incoming", "library-edit 0"]),
        up("library-review-list", &["library-incoming"]),
        up("library-review-refused", &["library-incoming", "library-edit 0"]),
        up("library-review-runs", &["library-incoming", "library-edit 0"]),
        up("library-review-runs-long", &["library-incoming", "library-edit 0"]),
        up("library-review-runs-lines", &["library-incoming", "library-edit 0"]),
        up("library-review-confirm", &["library-incoming", "library-accept-all open"]),
        up("library-review-saved", &["library-incoming", "library-accept-all", "library-saved"]),
        up("library-review-empty", &["library-incoming"]),
        up("library-problems", &["library-problems"]),
        up("library-paused", &[]),
        up("library-replacement", &[]),
        up("library-confirm", &["library-confirm-layout"]),
        up("library-unfinished", &[]),
        up("library-source-missing", &[]),
        up("library-settings-unread", &[]),
        up("library-missing-file", &["select instructions terse"]),
        up("library-empty", &[]),
        ("library-from-accounts", vec!["panel accounts", "hooks 1"]),
    ];
    own.into_iter().chain(shared::scenes().iter().map(|(name, lines)| up(*name, lines))).collect()
}
