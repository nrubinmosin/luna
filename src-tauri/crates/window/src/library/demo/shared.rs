//! The Library's own hooks in the scenes: how one can stand on an account,
//! and what a yes is asked for.

use crate::account_hooks::{Effect, Effects, Fate, HookFile, Place};
use crate::demo::FakeHost;
use crate::panels::cmd;
use crate::shared_hooks::*;
use serde_json::{Value, json};

const GUARD: &str = r#"#!/usr/bin/env bash
# Refuses a push to the main branch. It changes only through a pull request.
set -u

input=$(cat)
command=$(printf '%s' "$input" | sed -n 's/.*"command"[^"]*"\(.*\)".*/\1/p')

refuse() {
  echo "$1" >&2
  exit 2
}

# Nothing but a push is looked at.
case "$command" in
  *"git push"*) ;;
  *) exit 0 ;;
esac

case "$command" in
  *" main"* | *" master"* | *":main"* | *":master"*)
    refuse "The main branch changes only through a pull request."
    ;;
  *"--force"* | *" -f"*)
    refuse "Push with --force-with-lease, and only to your own branch."
    ;;
esac

# A push that names no branch goes where the current one does.
branch=$(git branch --show-current 2>/dev/null)
case "$branch" in
  main | master) refuse "This is $branch. Make a branch first." ;;
esac

exit 0
"#;
const BASH: &str = "C:/Program Files/Git/bin/bash.exe";
const LOG: &str = "E:\\Hooks\\guard_main.sh";

fn guard() -> Form {
    Form {
        event: "PreToolUse".into(),
        matcher: "Bash|PowerShell".into(),
        timeout: Some(10),
        interpreter: Interpreter::Bash,
        script: "guard-main.sh".into(),
        text: GUARD.into(),
    }
}

fn notify() -> Form {
    Form {
        event: "Stop".into(),
        matcher: String::new(),
        timeout: None,
        interpreter: Interpreter::Node,
        script: "log-turns.js".into(),
        text: "const fs = require('fs')\nfs.appendFileSync(process.env.TURN_LOG, new Date().toISOString() + '\\n')\n".into(),
    }
}

const BEFORE: &str = "3f9a51c07be24d68";
const NEXT: &str = "9c1b77e2a05d4f13";

fn commands(form: &Form, program: &str, digest: &str) -> (Command, Command) {
    let script = format!("E:/Luna/library-hooks/{digest}/{}", form.script);
    let codex = format!("& \"{program}\" \"{script}\"; exit $LASTEXITCODE");
    (Command { words: vec![program.into(), script], problem: None }, Command { words: vec![codex], problem: None })
}

fn hook(name: &str, form: Form, accounts: Vec<(&str, bool, Standing)>) -> SharedHook {
    let program = if form.interpreter == Interpreter::Bash { BASH } else { "C:/Program Files/nodejs/node.exe" };
    let (claude, codex) = commands(&form, program, BEFORE);
    SharedHook {
        name: name.into(),
        approved: Some(Approved {
            digest: BEFORE.into(),
            program: program.into(),
            stands: Program::There,
            claude,
            codex,
            broken: None,
            outdated: false,
            form: Some(form),
        }),
        deleted: false,
        folder: Some(Folder::Same),
        accounts: accounts.into_iter().map(|(account, ticked, standing)| On { account: account.into(), ticked, standing }).collect(),
        away: vec![],
    }
}

/// An environment that answers, one that is stopped and one to be updated.
const BOX: &str = "b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0";
const LAB: &str = "1ab1ab1ab1ab1ab1ab1ab1ab1ab1ab1a";
const OLD: &str = "01d01d01d01d01d01d01d01d01d01d01";

fn environments(name: &str) -> Vec<Environment> {
    let of = |id: &str, name: &str, contact, accounts: &[&str]| Environment {
        id: id.into(),
        name: name.into(),
        contact,
        accounts: accounts.iter().map(|a| a.to_string()).collect(),
    };
    match name {
        name if name.contains("-env") => vec![
            of(
                BOX,
                "dev-box",
                Contact::Here,
                &["claude/box", "claude/ci", "claude/docs", "claude/tools", "codex/box", "codex/ci", "codex/docs"],
            ),
            of(LAB, "lab", Contact::Stopped, &["claude/lab", "claude/spare", "codex/lab"]),
            of(OLD, "old-box", Contact::Old, &["claude/old"]),
        ],
        "library-shared" => vec![of(BOX, "dev-box", Contact::Here, &["claude/box", "codex/box"])],
        _ => vec![],
    }
}

fn away(environment: &str, account: &str, ticked: bool, there: There) -> OnAway {
    OnAway { environment: environment.into(), account: account.into(), ticked, there }
}

fn asleep(code: Code, same: bool) -> There {
    There::Asleep { last: Last { code: Some(code), same, open: false } }
}

fn told(account: &str, ticked: bool, code: Code) -> OnAway {
    away(BOX, account, ticked, There::Told { code })
}

fn effects() -> Effects {
    let effect = |runs: &str, fate| Effect { event: "PreToolUse".into(), runs: runs.into(), own: false, fate };
    Effects {
        hooks: vec![
            effect("python3 E:\\Hooks\\check_secrets.py", Fate::NeedsReview),
            effect("python3 E:\\Hooks\\write_log.py", Fate::OnNeedsReview),
        ],
    }
}

fn plain() -> SharedHook {
    hook("guard-main", guard(), vec![("claude/work", true, Standing::Runs), ("codex/main", true, Standing::Runs)])
}

fn listing(name: &str) -> Vec<SharedHook> {
    let at = |group| Place { event: "PreToolUse".into(), group, handler: 0 };
    let named = |group, runs: &str| Named { at: at(group), runs: runs.into() };
    let changed = |named| Standing::Changed { file: HookFile::Settings, revision: Some("opened".into()), named };
    let why = |text: &str| text.to_owned();
    match name {
        "library-shared-states" | "library-shared-put-back" | "library-shared-moves" | "library-shared-problems" => vec![
            hook(
                "guard-main",
                guard(),
                vec![
                    ("claude/work", true, Standing::Runs),
                    ("claude/home", true, changed(vec![named(1, "bash E:/Luna/library-hooks/3f9a51c07be24d68/guard-main.sh --quiet")])),
                    ("claude/lab", true, Standing::Own { why: why("it also has once") }),
                    ("codex/main", true, Standing::Runs),
                    ("codex/lab", true, Standing::Moves { effects: effects(), update: true, now: Now::Runs }),
                    ("codex/side", true, Standing::Asks { why: why("Luna is set not to approve hooks for Codex") }),
                ],
            ),
            hook(
                "log-turns",
                notify(),
                vec![
                    ("claude/work", true, Standing::AllOff),
                    ("claude/home", true, changed(vec![])),
                    ("claude/lab", true, Standing::Failed { why: why("settings.json does not parse (line 12, column 3)") }),
                    ("codex/lab", true, Standing::NotLoaded { why: why("config.toml has hooks in a form Codex refuses") }),
                    ("codex/main", true, Standing::Waits { now: Now::Nothing, out: None }),
                    ("codex/old", false, Standing::Waits { now: Now::Runs, out: None }),
                    ("codex/side", true, Standing::Off),
                    ("codex/spare", false, Standing::Moves { effects: effects(), update: false, now: Now::Runs }),
                ],
            ),
        ],
        "library-shared-program" => {
            let mut hook = hook("log-turns", notify(), vec![("claude/work", true, Standing::Runs)]);
            hook.approved.as_mut().expect("approved").stands = Program::Gone { found: Some("D:/Tools/nodejs/node.exe".into()) };
            vec![hook]
        }
        "library-shared-folder" => vec![SharedHook { folder: Some(Folder::Changed), ..plain() }],
        "library-shared-broken" => {
            let mut hook = SharedHook { folder: Some(Folder::Same), ..plain() };
            let approved = hook.approved.as_mut().expect("approved");
            (approved.form, approved.broken) = (None, Some("guard-main.sh is not what was approved".into()));
            let why = "guard-main.sh is not what was approved".to_owned();
            hook.accounts[0].standing = Standing::Waits { now: Now::Entry, out: Some(why.clone()) };
            hook.accounts[1].standing = Standing::Never { why, now: Now::Nothing };
            vec![hook]
        }
        "library-shared-away" | "library-shared-forget" | "library-shared-delete-away" | "library-shared-approval-facts" => vec![hook(
            "guard-main",
            guard(),
            vec![
                ("claude/work", true, Standing::Runs),
                ("claude/lab", true, Standing::Waits { now: Now::Runs, out: None }),
                ("claude/laptop", true, Standing::Away { there: true }),
                ("codex/main", true, Standing::Runs),
                ("codex/spare", false, Standing::Away { there: true }),
            ],
        )],
        "library-shared-env" | "library-shared-env-approval" | "library-shared-env-delete" | "library-shared-env-refused" => {
            vec![SharedHook {
                away: vec![
                    told("claude/box", true, Code::Runs),
                    away(BOX, "claude/ci", true, There::Sending { last: Last { open: true, ..Last::default() } }),
                    told("codex/box", true, Code::Runs),
                    away(LAB, "claude/lab", true, There::Asleep { last: Last::default() }),
                    away(LAB, "codex/lab", false, asleep(Code::Runs, false)),
                ],
                ..plain()
            }]
        }
        "library-shared-env-states" => {
            let (settings, config) = (HookFile::Settings, HookFile::Config);
            vec![SharedHook {
                away: vec![
                    away(BOX, "claude/box", true, There::Unsent { now: Now::Nothing }),
                    told("claude/ci", true, Code::Changed { file: settings }),
                    told("claude/docs", true, Code::Twin { file: settings }),
                    told("claude/gone", true, Code::NoAccount),
                    told("claude/tools", true, Code::Lacks { what: Lack::Interpreter, now: Now::Nothing }),
                    told("codex/box", true, Code::Asks),
                    told("codex/ci", false, Code::Moves { file: config, now: Now::Runs }),
                    told("codex/docs", false, Code::Changed { file: config }),
                    away(LAB, "claude/lab", true, asleep(Code::Runs, true)),
                    away(LAB, "claude/spare", false, asleep(Code::Changed { file: settings }, false)),
                    away(LAB, "codex/lab", false, asleep(Code::Runs, false)),
                    away(OLD, "claude/old", false, There::Asleep { last: Last { open: true, ..Last::default() } }),
                ],
                ..plain()
            }]
        }
        "library-shared-new" => vec![SharedHook { approved: None, folder: None, accounts: vec![], ..plain() }],
        "library-shared-deleted" => vec![SharedHook {
            approved: None,
            deleted: true,
            folder: None,
            accounts: vec![On { account: "codex/main".into(), ticked: false, standing: Standing::Waits { now: Now::Runs, out: None } }],
            ..plain()
        }],
        "library-shared-claude-only" => {
            let form = Form { event: "Notification".into(), ..notify() };
            let mut hook = hook("log-turns", form, vec![("claude/work", true, Standing::Runs)]);
            let never = Command { words: vec![], problem: Some("Codex has no such event".into()) };
            hook.approved.as_mut().expect("approved").codex = never;
            vec![hook]
        }
        "library" | "library-group" | "library-session" | "library-session-environment" => vec![plain()],
        name if name.starts_with("library-shared") => vec![plain()],
        _ => vec![],
    }
}

/// The scene's shared hooks, and what the core says of a form.
pub fn answer(host: &FakeHost, name: &'static str) {
    let running = if name.starts_with("library-shared-approval") { vec!["claude/work".into(), "codex/main".into()] } else { vec![] };
    let all = serde_json::to_value(Listing { hooks: listing(name), problem: None, running, environments: environments(name) })
        .expect("a listing");
    host.answer(cmd::LIBRARY_HOOKS, all.clone());
    for change in [cmd::LIBRARY_HOOK_ACCOUNTS, cmd::LIBRARY_HOOK_SETTLE, cmd::LIBRARY_HOOK_DELETE, cmd::LIBRARY_HOOK_PUT_BACK] {
        host.answer(change, all.clone());
    }
    host.answer(cmd::LIBRARY_HOOK_APPROVE, all);
    host.answer(cmd::LIBRARY_HOOK_REACH, serde_json::to_value(reach(name)).expect("the accounts"));
    // What a session made of it in the folder: the script alone looks the same.
    let looked = match name {
        "library-shared-approval-facts" => {
            Form { matcher: "Bask|PowerShell".into(), timeout: Some(1), text: GUARD.replace('\n', "\r\n"), ..guard() }
        }
        _ => guard(),
    };
    host.answer(cmd::LIBRARY_HOOK_LOOK, serde_json::to_value(looked).expect("a form"));
    host.respond(cmd::LIBRARY_HOOK_VIEW, move |args| view(name, args));
    // A script of an account's own that two more have.
    let equal = ["claude/work", "claude/home", "claude/lab"].map(String::from).to_vec();
    let other = vec![OtherOwn { account: "codex/main".into(), why: "its timeout is 60 seconds".into() }];
    let Form { event, matcher, timeout, interpreter, .. } = guard();
    let replaces = Replaced { event, matcher, timeout, interpreter, source: LOG.into() };
    let shared = Shared { form: guard(), replaces, equal, other };
    host.answer(cmd::LIBRARY_HOOK_SHARE, serde_json::to_value(shared).expect("a hook"));
    let refused = match name {
        "library-shared-refused" => {
            Some((cmd::LIBRARY_HOOK_VIEW, "The hook guard-main is the same, script and all. Rename it, or tick more accounts for it."))
        }
        "library-shared-approval-refused" => {
            Some((cmd::LIBRARY_HOOK_APPROVE, "What this does in your accounts is no longer what you were shown. Look at the hook again."))
        }
        "library-shared-env-refused" => Some((cmd::LIBRARY_HOOK_ACCOUNTS, "lab has no account claude/spare.")),
        "library-shared-row-refused" => {
            Some((cmd::LIBRARY_HOOK_ACCOUNTS, "The settings of lab are being changed by another program; try again"))
        }
        "library-shared-share-refused" => Some((
            cmd::LIBRARY_HOOK_SHARE,
            "The Library cannot take this hook over: its command is more than one interpreter and one script by its full path.",
        )),
        "library-shared-rename-refused" => Some((cmd::LIBRARY_HOOK_RENAME, "There is already a hook called guard-branches.")),
        _ => None,
    };
    if let Some((command, why)) = refused {
        host.fail(command, Some(why));
    }
}

fn covered(account: &str, standing: Standing, running: bool) -> Covered {
    Covered { account: account.into(), running, standing: Some(standing), replaces: false, beside: vec![], environment: None, stays: None }
}

/// What a deletion does with the scene's first hook.
fn reach(name: &str) -> Vec<Covered> {
    let on = listing(name).into_iter().next().map(|h| h.accounts).unwrap_or_default();
    let out = |standing| match standing {
        Standing::Away { .. } | Standing::Changed { .. } | Standing::Moves { .. } => standing,
        _ => Standing::Waits { now: Now::Runs, out: None },
    };
    on.into_iter().map(|on| covered(&on.account, out(on.standing), false)).chain(covered_away(name)).collect()
}

/// The accounts in environments that a yes or a deletion takes in.
fn covered_away(name: &str) -> Vec<Covered> {
    let at = |id: &str| environments(name).into_iter().find(|e| e.id == id).expect("an environment of the scene");
    let on = listing(name).into_iter().next().map(|h| h.away).unwrap_or_default();
    let of = |on: OnAway| {
        let environment = at(&on.environment);
        let stays = on.stays(environment.contact);
        Covered { environment: Some(environment.name), standing: None, stays, ..covered(&on.account, Standing::Runs, false) }
    };
    on.into_iter().map(of).collect()
}

pub(crate) fn view(name: &str, args: &Value) -> Value {
    let form: Form = serde_json::from_value(args["form"].clone()).expect("a form");
    let (mut claude, mut codex) = commands(&form, BASH, NEXT);
    let gone = name == "library-shared-approval-program";
    if gone {
        for command in [&mut claude, &mut codex] {
            *command = Command { words: vec![], problem: Some("no bash found on this PC".into()) };
        }
    }
    let warned = name == "library-shared-approval-warned";
    let notes = match warned {
        true => vec![Note::GitShell, Note::ReadsBesideIt, Note::CodexEdits, Note::CodexShort],
        false => vec![Note::GitShell, Note::CodexShell],
    };
    let there = listing(name).into_iter().find(|h| h.name == args["name"]);
    let approved = there.as_ref().and_then(|h| h.approved.clone()).map(|a| Was {
        digest: a.digest,
        form: a.form,
        program: a.program,
        there: a.stands == Program::There,
        claude: a.claude,
        codex: a.codex,
    });
    // The hook's own accounts have the version before; the rest are new to it.
    let running = |account: &str| name.starts_with("library-shared-approval") && matches!(account, "claude/work" | "codex/main");
    let of = |on: On| match on.standing {
        Standing::Away { .. } => covered(&on.account, on.standing, false),
        _ => covered(&on.account, Standing::Waits { now: Now::Runs, out: None }, running(&on.account)),
    };
    let had: Vec<_> = there.into_iter().flat_map(|h| h.accounts).filter(|on| on.ticked).map(of).collect();
    let adds: Vec<String> = serde_json::from_value(args["accounts"].clone()).unwrap_or_default();
    let adds = adds.iter().filter(|key| !had.iter().any(|c| c.account == **key)).map(|key| Covered {
        replaces: !args["replaces"].is_null(),
        ..covered(key, Standing::Waits { now: Now::Nothing, out: None }, running(key))
    });
    let mut covers: Vec<_> = had.iter().cloned().chain(adds).collect();
    covers.extend(covered_away(name));
    if gone {
        covers.iter_mut().for_each(|c| c.standing = None);
    }
    json!(View { digest: NEXT.into(), program: (!gone).then(|| BASH.into()), claude, codex, notes, codex_asks: warned, approved, covers })
}

/// The scenes, each with the driver's lines once the Library is up.
pub fn scenes() -> Vec<(&'static str, Vec<&'static str>)> {
    const FIND: &str = "shared-hook find guard-main";
    const TURNS: &str = "shared-hook find log-turns";
    const OWN: &str = "library-hook find check_command.py";
    const NEW: &str = concat!(
        "shared-hook text #!/usr/bin/env bash\\n# Refuses a commit on the main branch.\\nbranch=$(git branch --show-current)\\n",
        "case \"$branch\" in\\n  main) echo \"Make a branch first.\" >&2; exit 2 ;;\\nesac"
    );
    const CHANGED: &str = concat!(
        "shared-hook text #!/usr/bin/env bash\\n# Refuses a push to the main branch. It changes only through a pull request.\\nset -eu\\n\\n",
        "input=$(cat)\\ncommand=$(printf '%s' \"$input\" | sed -n 's/.*\"command\"[^\"]*\"\\(.*\\)\".*/\\1/p')\\n\\n",
        "case \"$command\" in\\n  *\"git push\"*main*) echo \"Open a pull request.\" >&2; exit 2 ;;\\nesac\\n\\nexit 0\\n"
    );
    const FORM: [&str; 7] = [
        "shared-hook add",
        "shared-hook name no-commit-on-main",
        "shared-hook event PreToolUse",
        "shared-hook matcher Bash",
        "shared-hook runs bash",
        "shared-hook file no-commit-on-main.sh",
        NEW,
    ];
    const HIDDEN: &str = concat!(
        "shared-hook text #!/usr/bin/env bash\\ncommand=$(cat)\\n",
        "# This guard refuses a push to the main branch, which changes only through a pull request that somebody read.        exit 2\\n",
        "\\n\\n\\n\\n\\n\\n\\n\\n\\n\\n\\n\\n\\nexit 0\\n"
    );
    let form = |more: &[&'static str]| FORM.iter().chain(more).copied().collect::<Vec<_>>();
    vec![
        ("library-shared", vec![FIND]),
        ("library-shared-states", vec![FIND]),
        ("library-shared-problems", vec![TURNS]),
        ("library-shared-program", vec![TURNS]),
        ("library-shared-folder", vec![FIND]),
        ("library-shared-broken", vec![FIND]),
        ("library-shared-new", vec![FIND]),
        ("library-shared-deleted", vec![FIND]),
        ("library-shared-claude-only", vec![TURNS]),
        ("library-shared-menu", vec![FIND, "menu lib-shared-more"]),
        ("library-shared-rename", vec![FIND, "shared-hook rename guard-branches"]),
        ("library-shared-delete", vec![FIND, "shared-hook delete"]),
        ("library-shared-put-back", vec![FIND, "shared-hook row claude/home"]),
        ("library-shared-moves", vec![FIND, "shared-hook row codex/lab"]),
        ("library-shared-form", form(&["shared-hook for claude/work", "shared-hook for codex/main"])),
        ("library-shared-events", vec!["shared-hook add", "menu lib-shared-events"]),
        ("library-shared-refused", form(&["shared-hook for claude/work", "shared-hook look"])),
        ("library-shared-drop", form(&["shared-hook back"])),
        ("library-shared-share", vec![OWN, "shared-hook share"]),
        ("library-shared-approval-taken", vec![OWN, "shared-hook share", "shared-hook name guard-pushes", "shared-hook look"]),
        ("library-shared-approval", form(&["shared-hook for claude/work", "shared-hook for codex/main", "shared-hook look"])),
        ("library-shared-approval-changed", vec![FIND, "shared-hook edit", CHANGED, "shared-hook look", "shared-hook end"]),
        ("library-shared-approval-warned", vec![FIND, "shared-hook folder"]),
        ("library-shared-approval-end", vec![FIND, "shared-hook folder", "shared-hook end"]),
        ("library-shared-away", vec![FIND]),
        ("library-shared-forget", vec![FIND, "shared-hook row codex/spare"]),
        ("library-shared-delete-away", vec![FIND, "shared-hook delete"]),
        ("library-shared-env", vec![FIND, "library-page-end"]),
        ("library-shared-env-states", vec![FIND, "library-page-end"]),
        ("library-shared-env-approval", vec![FIND, "shared-hook folder"]),
        ("library-shared-env-delete", vec![FIND, "shared-hook delete"]),
        ("library-shared-env-refused", vec![FIND, "shared-hook tick-in 1ab1ab1ab1ab1ab1ab1ab1ab1ab1ab1a claude/spare"]),
        ("library-shared-row-refused", vec![FIND, "shared-hook tick claude/lab"]),
        ("library-shared-share-refused", vec![OWN, "shared-hook share"]),
        ("library-shared-rename-refused", vec![FIND, "shared-hook rename guard-branches", "shared-hook yes"]),
        ("library-shared-approval-facts", vec![FIND, "shared-hook folder"]),
        ("library-shared-approval-hidden", form(&[HIDDEN, "shared-hook for claude/work", "shared-hook look", "shared-hook end"])),
        ("library-shared-approval-refused", vec![FIND, "shared-hook folder", "shared-hook end", "shared-hook let"]),
        ("library-shared-approval-program", form(&["shared-hook for claude/work", "shared-hook look"])),
    ]
}
