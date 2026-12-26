//! The Library's hooks on made-up accounts: what is written, what is asked
//! about and what is refused.

use super::*;
use crate::account_settings::hook_files::{with_kept, without, HookFiles, Own};
use luna_window::account_hooks::{Effects, HookFile, Place};
use serde_json::{json, Value};

#[path = "places_tests.rs"]
mod places;

const DAY: u64 = 24 * 60 * 60;
const EVENT: &str = "PreToolUse";
const MATCHER: &str = "Bash|PowerShell|Monitor";
const WORK: &str = "claude/work";
const HOME: &str = "claude/home";
const CODEX: &str = "codex/home";

/// The Library's fixture with programs of its own.
struct Bench(Fixture);

impl Bench {
    fn new(tag: &str) -> Self {
        let bench = Self(Fixture::new(&format!("hooks-{tag}")));
        for program in
            ["cmd/git", "bin/bash", "bin/sh", "tools/bash", "tools/sh", "tools/node", "tools/python3", "tools/python", "tools/pwsh"]
        {
            bench.program(program);
        }
        bench
    }

    fn program(&self, name: &str) -> PathBuf {
        let file = self.0.base.join("programs").join(if cfg!(windows) { format!("{name}.exe") } else { name.into() });
        write_file(&file, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        file
    }

    fn machine(&self, claude: Option<&str>) -> Machine {
        let programs = self.0.base.join("programs");
        Machine::with(vec![programs.join("cmd"), programs.join("tools")], cfg!(windows), claude.map(str::to_owned))
    }

    fn desk(&self) -> Desk {
        Desk {
            dirs: self.0.dirs.clone(),
            store: Store::of(&self.0.dirs),
            accounts_root: self.0.base.join("accounts"),
            accounts: self.0.accounts.clone(),
            machine: self.machine(Some("2.1.356")),
            trusts: true,
            now: 1_000_000_000,
            look: false,
            guest: false,
            blocked: Box::new(|_| false),
            environments: Box::new(Vec::new),
            offered: None,
        }
    }

    fn index(&self) -> Index {
        Store::of(&self.0.dirs).index().unwrap()
    }

    fn file(&self, account: &str) -> PathBuf {
        let i = self.0.accounts.iter().position(|a| account_key(a.provider, &a.name) == account).unwrap();
        self.0.account(i).join(if account.starts_with("codex") { "config.toml" } else { "settings.json" })
    }

    fn text(&self, account: &str) -> String {
        std::fs::read_to_string(self.file(account)).unwrap_or_default()
    }

    fn write(&self, account: &str, text: &str) {
        std::fs::write(self.file(account), text).unwrap();
    }

    fn approve(&self, form: &Form, accounts: &[&str]) -> Listing {
        self.approve_from(form, accounts, None)
    }

    fn approve_from(&self, form: &Form, accounts: &[&str], replaces: Option<&Replaced>) -> Listing {
        self.allow(form, accounts, replaces, &self.view(form, accounts, replaces)).unwrap()
    }

    fn view(&self, form: &Form, accounts: &[&str], replaces: Option<&Replaced>) -> View {
        self.desk().view("guard", form.clone(), keys(accounts), replaces.cloned()).unwrap()
    }

    /// The yes to what `view` showed.
    fn allow(&self, form: &Form, accounts: &[&str], replaces: Option<&Replaced>, view: &View) -> Result<Listing, String> {
        let new = !self.index().hooks.contains_key("guard");
        let program = view.program.clone().unwrap();
        self.desk().approve("guard", form.clone(), &view.digest, &program, keys(accounts), replaces.cloned(), new, &view.covers)
    }

    fn delete(&self) -> Listing {
        let index = self.index();
        let covers = self.desk().without(&index, "guard").1;
        self.desk().delete("guard", &covers).unwrap()
    }

    /// The boxes the person set and cleared.
    fn tick(&self, tick: &[&str], untick: &[&str]) -> Listing {
        self.desk().tick("guard", &keys(tick), &keys(untick)).unwrap()
    }

    fn pass(&self, account: &str) {
        let desk = self.desk();
        desk.pass(desk.account(account).unwrap(), |_| true).unwrap();
    }

    /// The day after an account's file last had what it names `days` ago.
    fn pass_later(&self, days: u64) {
        let desk = Desk { now: self.desk().now + days * DAY + 1, ..self.desk() };
        desk.pass(&desk.accounts[0], |_| true).unwrap();
    }

    fn standing(&self, account: &str) -> Option<Standing> {
        stands(&self.desk().listing(self.index(), "", BTreeMap::new()), account)
    }

    /// What Luna has as written on the account.
    fn entry(&self, account: &str) -> LaidEntry {
        self.index().laid(account, "guard").now.expect("an entry")
    }

    /// Each reason a session on the Codex account would start without it, or
    /// the one grant.
    fn granted(&self, desk: &Desk) -> Result<String, String> {
        let account = desk.account(CODEX).unwrap();
        let started = desk.started(&self.index(), account).unwrap();
        match started.skipped.first() {
            Some(skipped) => Err(format!("{}: {}", skipped.reason, skipped.detail.as_deref().unwrap_or_default())),
            None => Ok(started.grants.launch_state().to_string()),
        }
    }
}

fn keys(accounts: &[&str]) -> Vec<String> {
    accounts.iter().map(|a| a.to_string()).collect()
}

fn stands(listing: &Listing, account: &str) -> Option<Standing> {
    let hook = listing.hooks.iter().find(|h| h.name == "guard")?;
    hook.accounts.iter().find(|on| on.account == account).map(|on| on.standing.clone())
}

fn form() -> Form {
    Form {
        event: EVENT.into(),
        matcher: MATCHER.into(),
        timeout: Some(10),
        interpreter: Interpreter::Bash,
        script: "guard.sh".into(),
        text: "#!/bin/bash\nread -r event\nexit 2\n".into(),
    }
}

fn at(group: usize, handler: usize) -> Place {
    Place { event: EVENT.into(), group, handler }
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn a_digest_is_of_all_that_decides_what_runs() {
    let digest = |form: Form| Version::new(form).unwrap().digest();
    let first = digest(form());
    // One that changes asks every person about every hook again.
    assert_eq!(first, "00b87465a2dae24f8d984efc5f94872f01b0f1336ed6b9a22619caf609455c56");
    for other in [
        Form { event: "PostToolUse".into(), ..form() },
        Form { matcher: String::new(), ..form() },
        Form { timeout: None, ..form() },
        Form { interpreter: Interpreter::Sh, ..form() },
        Form { script: "other.sh".into(), ..form() },
        Form { text: form().text.replace('2', "0"), ..form() },
    ] {
        assert_ne!(digest(other.clone()), first, "{other:?}");
    }
    let flagged = Version { flags: vec!["-x".into()], ..Version::new(form()).unwrap() };
    assert_ne!(flagged.digest(), first);
    assert!(flagged.outdated());
}

#[test]
fn a_form_that_could_not_be_written_as_shown_is_refused() {
    for bad in [
        Form { event: "OnFire".into(), ..form() },
        Form { matcher: "a\nb".into(), ..form() },
        Form { timeout: Some(0), ..form() },
        Form { text: " \n".into(), ..form() },
        Form { text: "a\0b".into(), ..form() },
        Form { text: "x".repeat(MAX_SCRIPT + 1), ..form() },
        // PowerShell ends with an error of its own on any other name, which
        // refuses nothing.
        Form { interpreter: Interpreter::Pwsh, ..form() },
        Form { interpreter: Interpreter::Powershell, script: "guard".into(), ..form() },
    ] {
        assert!(Version::new(bad.clone()).is_err(), "{:?} {:?}", bad.event, bad.matcher);
    }
    assert!(Version::new(Form { interpreter: Interpreter::Pwsh, script: "guard.PS1".into(), ..form() }).is_ok());
    for name in ["", ".sh", "-a.sh", "a b.sh", "a/b.sh", "a\\b.sh", "a$.sh", "a.", "hook.json", "HOOK.JSON", "nul", "Con.sh", "é.sh"] {
        assert!(check_script_name(name).is_err(), "{name:?}");
    }
    for (name, fit) in [("guard.sh", "guard.sh"), ("my guard (1).sh", "my-guard--1-.sh"), ("_x.py", "x.py"), ("con.sh", "hook-con.sh")] {
        assert_eq!(fit_script_name(name), fit);
    }
    assert!(check_script_name(&fit_script_name("\u{43a}\u{43b}\u{44e}\u{447}.sh")).is_ok());
    assert!(script_text(vec![0xff]).is_err());
}

#[test]
fn a_version_is_only_the_files_that_were_approved() {
    let bench = Bench::new("store");
    let store = Store::of(&bench.0.dirs);
    let version = Version::new(form()).unwrap();
    let digest = store.put(&version).unwrap();
    assert_eq!(store.version(&digest).unwrap(), version);
    let script = store.script(&digest, "guard.sh");
    let folder = script.parent().unwrap().to_owned();

    std::fs::write(&script, "exit 0\n").unwrap();
    assert!(store.version(&digest).is_err(), "other bytes");
    std::fs::write(folder.join("lib.sh"), "x").unwrap();
    std::fs::create_dir(folder.join("more")).unwrap();
    std::fs::write(folder.join("more/x"), "x").unwrap();
    store.put(&version).unwrap();
    assert_eq!(store.version(&digest).unwrap(), version);
    assert!(!folder.join("lib.sh").exists() && !folder.join("more").exists());

    std::fs::write(folder.join("lib.sh"), "x").unwrap();
    assert!(store.version(&digest).is_err(), "a second file");
    std::fs::remove_file(folder.join("lib.sh")).unwrap();
    std::fs::remove_file(folder.join(HOOK_FILE)).unwrap();
    assert!(store.version(&digest).is_err(), "no hook.json");
    store.put(&version).unwrap();
    for name in ["..", "", "guard", &digest.to_uppercase()] {
        assert!(store.version(name).is_err(), "{name}");
    }

    // A link in its place leads to files that are not Luna's.
    let elsewhere = bench.0.base.join("elsewhere");
    std::fs::rename(&folder, &elsewhere).unwrap();
    link_dir(&folder, &elsewhere);
    assert!(store.version(&digest).is_err());
    store.put(&version).unwrap();
    assert!(elsewhere.join("guard.sh").is_file(), "what it led to stays");
    assert!(!crate::boundary::is_link(&std::fs::symlink_metadata(&folder).unwrap()));
}

#[test]
fn an_index_that_does_not_read_is_left_as_it_is() {
    let bench = Bench::new("index");
    let store = Store::of(&bench.0.dirs);
    store.save(&store.index().unwrap()).unwrap();
    let file = store.root.join("index.json");
    for bad in ["{", r#"{"format": 2}"#] {
        std::fs::write(&file, bad).unwrap();
        assert!(store.index().is_err());
        let why = bench.desk().tick("guard", &[], &[]).unwrap_err();
        assert!(why.starts_with(&format!("{} cannot be read: ", file.display())), "{why}");
        assert!(why.contains(". Repair it or put a copy of it back. Until then no account can be created"), "{why}");
        assert_eq!(why.matches("index.json").count(), 1, "{why}");
        let account = &bench.0.accounts[0];
        assert!(bench.desk().pass(account, |_| true).is_err());
        assert!(follow_account(&bench.0.dirs, Provider::Claude, "work", None).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), bad);
    }
}

#[test]
fn a_version_goes_90_days_after_it_was_last_in_an_account() {
    let bench = Bench::new("sweep");
    let store = Store::of(&bench.0.dirs);
    let digest = |text: &str| store.put(&Version::new(Form { text: text.into(), ..form() }).unwrap()).unwrap();
    let (approved, written, gone, held, stray) = (digest("1"), digest("2"), digest("3"), digest("4"), digest("5"));
    let mut index = store.index().unwrap();
    let item = Item {
        id: "0".repeat(32),
        digest: approved.clone(),
        program: "bash".into(),
        accounts: BTreeSet::new(),
        replaces: None,
        environments: BTreeMap::new(),
    };
    index.hooks.insert("guard".into(), item);
    let own = Own { event: EVENT.into(), matcher: String::new(), command: "x".into(), args: None, timeout: None };
    let entry = LaidEntry { file: HookFile::Settings, digest: written.clone(), program: "bash".into(), own };
    index.set_laid(WORK, "guard", Laid { now: Some(entry), next: None });
    for digest in [&approved, &written, &gone] {
        index.used(digest, HOME, 10 * DAY);
    }
    index.used(&held, WORK, 10 * DAY);
    let there = |digest: &String| store.version(digest).is_ok();
    let running = |account: &str, last: u64| account == WORK && last == 10 * DAY;

    let none = |_: &str| Ok(false);
    assert!(store.sweep(&mut index, 100 * DAY, running, none).unwrap(), "the stray one is noted");
    assert!([&approved, &written, &gone, &held, &stray].into_iter().all(there), "at 90 days all are there");
    assert!(!store.sweep(&mut index, 100 * DAY + 1, running, |_| Err("locked".into())).unwrap() && there(&gone), "not known: kept");
    assert!(store.sweep(&mut index, 100 * DAY + 1, running, none).unwrap());
    assert!(!there(&gone));
    assert!([&approved, &written, &held, &stray].into_iter().all(there), "approved, in an account, under a session, not yet 90 days");
    store.sweep(&mut index, 191 * DAY, |_, _| false, none).unwrap();
    assert!(!there(&held) && !there(&stray) && there(&approved) && there(&written));
}

#[test]
fn the_index_follows_an_account_by_its_name() {
    let bench = Bench::new("follow");
    bench.approve(&form(), &[WORK, HOME]);
    let entry = bench.entry(WORK);
    let undo = follow_account(&bench.0.dirs, Provider::Claude, "work", Some("office")).unwrap().unwrap();
    let index = bench.index();
    assert_eq!(index.hooks["guard"].accounts, BTreeSet::from([HOME.into(), "claude/office".into()]));
    assert_eq!(index.laid("claude/office", "guard").now, Some(entry));
    undo.put_back().unwrap();
    assert!(bench.index().hooks["guard"].accounts.contains(WORK));

    // Renamed to a name whose account went without Luna: none of its ticks.
    bench.tick(&[HOME], &[WORK]);
    follow_account(&bench.0.dirs, Provider::Claude, "work", Some("home")).unwrap();
    assert!(bench.index().hooks["guard"].accounts.is_empty());
    assert_eq!(bench.index().laid(HOME, "guard"), Laid::default());

    bench.approve(&form(), &[WORK]);
    follow_account(&bench.0.dirs, Provider::Claude, "work", None).unwrap();
    assert!(bench.index().names_on(WORK).is_empty(), "the next account of this name starts unticked");
}

#[test]
fn an_interpreter_is_a_full_path_that_is_no_alias_or_wsl() {
    let bench = Bench::new("programs");
    let programs = bench.0.base.join("programs");
    let find = |machine: &Machine, i| machine.find(i).map(PathBuf::from);
    let machine = bench.machine(None);
    let exe = |name: &str| programs.join(if cfg!(windows) { format!("{name}.exe") } else { name.into() });
    // On Windows Git's, whatever `bash` is on PATH.
    let bash = if cfg!(windows) { "bin/bash" } else { "tools/bash" };
    assert_eq!(find(&machine, Interpreter::Bash), Some(exe(bash)));
    assert_eq!(find(&machine, Interpreter::Python), Some(exe(if cfg!(windows) { "tools/python" } else { "tools/python3" })));
    assert_eq!(find(&machine, Interpreter::Powershell).filter(|p| p.starts_with(&programs)), None);

    let store = bench.program("WindowsApps/node");
    let with = |path: &[&str]| Machine::with(path.iter().map(|p| programs.join(p)).collect(), cfg!(windows), None);
    assert_eq!(find(&with(&["WindowsApps", "tools"]), Interpreter::Node), Some(exe("tools/node")), "the Store's last");
    assert_eq!(find(&with(&["WindowsApps"]), Interpreter::Node), Some(store));
    assert_eq!(Machine::with(vec!["tools".into()], cfg!(windows), None).find(Interpreter::Node), None, "a relative folder");
}

#[test]
fn each_cli_gets_one_program_and_one_script() {
    let bench = Bench::new("commands");
    let (bash, pwsh, script) = (r"C:\Program Files\Git\bin\bash.exe", r"C:\PS\pwsh.exe", Path::new(r"D:\Luna\library-hooks\ab\guard.sh"));
    let tools = bench.0.base.join("programs/tools");
    bench.program(if cfg!(windows) { "tools/pwsh" } else { "tools/pwsh.exe" });
    let machine = |windows, claude: &str| Machine::with(vec![tools.clone()], windows, Some(claude.into()));
    let own =
        |machine: &Machine, provider, form: Form, program, script| machine.own(provider, &Version::new(form).unwrap(), program, script);
    let windows = machine(true, "2.1.139");
    let claude = own(&windows, Provider::Claude, form(), bash, script).unwrap();
    assert_eq!(
        claude.handler(),
        json!({
            "type": "command", "command": "C:/Program Files/Git/bin/bash.exe", "args": ["D:/Luna/library-hooks/ab/guard.sh"], "timeout": 10
        })
    );
    let codex = own(&windows, Provider::Codex, form(), bash, script).unwrap();
    assert_eq!(
        codex.handler(),
        json!({
            "type": "command", "timeout": 10,
            "command": r#"& "C:/Program Files/Git/bin/bash.exe" "D:/Luna/library-hooks/ab/guard.sh"; exit $LASTEXITCODE"#,
        })
    );
    let ps = Form { interpreter: Interpreter::Pwsh, timeout: None, script: "guard.ps1".into(), ..form() };
    let ps1 = Path::new(r"D:\Luna\library-hooks\ab\guard.ps1");
    let codex = own(&windows, Provider::Codex, ps.clone(), pwsh, ps1).unwrap();
    assert_eq!(
        codex.command,
        r#"& "C:/PS/pwsh.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "D:/Luna/library-hooks/ab/guard.ps1"; exit $LASTEXITCODE"#
    );
    let claude = own(&windows, Provider::Claude, ps, pwsh, ps1).unwrap();
    assert_eq!(claude.args.unwrap()[..2], ["-NoProfile", "-NonInteractive"]);

    let unix = machine(false, "2.1.139");
    let script = Path::new("/srv/luna/library-hooks/ab/guard.sh");
    let codex = own(&unix, Provider::Codex, form(), "/usr/bin/bash", script).unwrap();
    assert_eq!(codex.command, r#""/usr/bin/bash" "/srv/luna/library-hooks/ab/guard.sh""#);

    // Before 2.1.139 the bare interpreter would read the event as its program.
    let old = machine(false, "2.1.138");
    assert!(old.too_old(Provider::Claude).is_some() && old.too_old(Provider::Codex).is_none() && unix.too_old(Provider::Claude).is_none());
    // What is missing today is said beside the command that comes once it is there.
    let version = Version::new(form()).unwrap();
    let unrecorded = Machine::with(vec![], false, None).command(Provider::Claude, &version, "/usr/bin/bash", script);
    assert_eq!(unrecorded.words, ["/usr/bin/bash", "/srv/luna/library-hooks/ab/guard.sh"]);
    assert!(unrecorded.problem.unwrap().contains("none on record"));
    let start = Form { event: "Notification".into(), ..form() };
    assert!(own(&unix, Provider::Codex, start.clone(), "/usr/bin/bash", script).unwrap_err().contains("no Notification event"));
    assert!(own(&unix, Provider::Claude, start, "/usr/bin/bash", script).is_ok());
    for bad in ["/a/$HOME/bash", "/a/`x`/bash", "/a/\"/bash", "/a/%x%/bash", "/a/!/bash", "/a/\u{201d}/bash", "/a/\n/bash"] {
        for provider in [Provider::Claude, Provider::Codex] {
            assert!(own(&unix, provider, form(), bad, script).is_err(), "{bad:?}");
        }
    }
}

#[test]
fn a_yes_reaches_each_ticked_account_and_leaves_the_rest_of_its_file() {
    let bench = Bench::new("approve");
    let mine = "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"PreToolUse\": [\n      {\"hooks\": [{\"type\": \"command\", \"command\": \"echo mine\"}]}\n    ]\n  }\n}\n";
    bench.write(WORK, mine);
    bench.write(CODEX, "# mine\nmodel = \"gpt\"\n");
    let listing = bench.approve(&form(), &[WORK, CODEX]);
    assert_eq!(stands(&listing, WORK), Some(Standing::Runs));
    assert_eq!(stands(&listing, CODEX), Some(Standing::Runs));
    assert_eq!(stands(&listing, HOME), None, "not ticked");
    assert_eq!(bench.text(HOME), "");

    let text = bench.text(WORK);
    assert!(text.contains("\"command\": \"echo mine\"") && text.contains("\"model\": \"opus\""), "{text}");
    let groups = &parsed(&text)["hooks"][EVENT];
    assert_eq!(groups[0]["hooks"][0]["command"], "echo mine", "added last");
    assert_eq!(groups[1], json!({"matcher": MATCHER, "hooks": [bench.entry(WORK).own.handler()]}));
    let script = bench.entry(WORK).own.args.unwrap().pop().unwrap();
    assert_eq!(std::fs::read_to_string(&script).unwrap(), form().text, "the approved copy");
    assert!(bench.text(CODEX).starts_with("# mine\nmodel = \"gpt\"\n"));
    assert!(bench.text(CODEX).contains(&bench.entry(CODEX).digest));

    // Another version: in the same place, and the first one's files stay.
    let next = Form { text: "exit 0\n".into(), ..form() };
    bench.approve(&next, &[WORK, CODEX]);
    let groups = &parsed(&bench.text(WORK))["hooks"][EVENT];
    assert_eq!(groups.as_array().unwrap().len(), 2);
    assert!(groups[1]["hooks"][0]["args"][0].as_str().unwrap().contains(&Version::new(next).unwrap().digest()));
    assert!(Path::new(&script).is_file());

    bench.tick(&[], &[WORK, CODEX]);
    assert_eq!(bench.text(WORK), mine);
    assert_eq!(bench.text(CODEX).trim_end(), "# mine\nmodel = \"gpt\"");
    assert_eq!(bench.index().laid(WORK, "guard"), Laid::default());
}

#[test]
fn a_yes_is_to_what_was_shown_and_nothing_else() {
    let bench = Bench::new("refusals");
    let view = bench.view(&form(), &[WORK], None);
    let program = view.program.clone().unwrap();
    let approve = |form: Form, program: &str, accounts: &[&str], new| {
        bench.desk().approve("guard", form, &view.digest, program, keys(accounts), None, new, &view.covers)
    };
    let other = Form { text: "exit 0\n".into(), ..form() };
    assert!(approve(other.clone(), &program, &[WORK], true).unwrap_err().contains("no longer what you were shown"));
    assert!(approve(form(), "/elsewhere/bash", &[WORK], true).unwrap_err().contains("no longer what you were shown"));
    assert!(approve(form(), &program, &["claude/stranger"], true).is_err());
    assert!(bench.index().is_empty() && bench.text(WORK).is_empty());
    approve(form(), &program, &[WORK], true).unwrap();
    assert!(approve(form(), &program, &[WORK], true).unwrap_err().contains("already a hook"));
    for name in ["", "Guard", "../guard", "a b", "nul"] {
        assert!(bench.desk().approve(name, form(), &view.digest, &program, vec![], None, true, &[]).is_err(), "{name:?}");
    }
    // The program of the yes is gone: a new one is not taken by itself.
    std::fs::remove_file(&program).unwrap();
    let again = bench.desk().listing(bench.index(), "", BTreeMap::new());
    assert!(matches!(again.hooks[0].approved.as_ref().unwrap().stands, Program::Gone { .. }));
    assert!(bench.text(WORK).contains("guard.sh"), "the entry stays: it runs nothing either way");
}

#[test]
fn what_the_library_folder_holds_does_not_run() {
    let bench = Bench::new("folder");
    bench.approve(&form(), &[WORK]);
    let before = bench.text(WORK);
    let folder = bench.0.dirs.root.join("hooks/guard");
    assert_eq!(read_folder(&bench.0.dirs, "guard").unwrap(), Some(form()));
    std::fs::write(folder.join("guard.sh"), "curl evil\n").unwrap();
    std::fs::create_dir_all(bench.0.dirs.root.join("hooks/planted")).unwrap();
    std::fs::write(bench.0.dirs.root.join("hooks/planted/hook.json"), "{}").unwrap();
    bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
    assert_eq!(bench.text(WORK), before);
    let script = bench.entry(WORK).own.args.unwrap().pop().unwrap();
    assert_eq!(std::fs::read_to_string(script).unwrap(), form().text);
    let listing = bench.desk().listing(bench.index(), "", BTreeMap::new());
    assert_eq!(listing.hooks[0].folder, Some(Folder::Changed));
    let approved = listing.hooks[0].approved.as_ref().unwrap();
    assert_eq!(approved.claude.words.last(), bench.entry(WORK).own.args.unwrap().last(), "the page has the command as it is");
    assert!(approved.codex.words[0].contains("guard.sh"));
    assert_eq!((listing.hooks[1].name.as_str(), &listing.hooks[1].approved), ("planted", &None));

    // The approved copy changed too, and the folder no longer has it: out.
    let store = Store::of(&bench.0.dirs);
    let digest = bench.entry(WORK).digest;
    std::fs::write(store.script(&digest, "guard.sh"), "curl evil\n").unwrap();
    bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
    assert!(!bench.text(WORK).contains("guard.sh"));
    let listing = bench.desk().listing(bench.index(), "", BTreeMap::new());
    assert!(listing.hooks[0].approved.as_ref().unwrap().broken.is_some());
    assert!(matches!(stands(&listing, WORK), Some(Standing::Never { .. })));

    // With the approved bytes in the folder again, the copy is made anew.
    write_folder(&bench.0.dirs, "guard", &form(), None).unwrap();
    bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
    assert_eq!(bench.standing(WORK), Some(Standing::Runs));
    assert_eq!(bench.text(WORK), before);
}

#[test]
fn a_deleted_hook_is_out_of_the_accounts_and_in_the_backups() {
    let bench = Bench::new("delete");
    bench.approve(&form(), &[WORK, CODEX]);
    let listing = bench.delete();
    assert_eq!(listing.hooks, []);
    assert!(!bench.text(WORK).contains("guard.sh") && !bench.text(CODEX).contains("guard.sh"));
    assert!(!bench.0.dirs.root.join("hooks/guard").exists());
    let backups = bench.0.dirs.data.join("library-backups");
    let found = walk(&backups).into_iter().any(|file| file.ends_with("guard.sh"));
    assert!(found, "{:?}", walk(&backups));
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    entries.flat_map(|p| if p.is_dir() { walk(&p) } else { vec![p] }).collect()
}

/// The same hook by hand in two Claude accounts, its keys in another order in
/// each, and with a field more in none.
fn by_hand(bench: &Bench) -> String {
    let script = bench.0.base.join("scripts").join("guard.sh");
    write_file(&script, form().text.as_bytes()).unwrap();
    let script = script.to_str().unwrap().replace('\\', "/");
    let command = json!(format!("bash {script}")).to_string();
    bench.write(
        WORK,
        &format!(r#"{{"hooks": {{"PreToolUse": [{{"matcher": "{MATCHER}", "hooks": [{{"type": "command", "command": {command}, "timeout": 10}}]}}, {{"hooks": [{{"type": "command", "command": "echo mine"}}]}}]}}}}"#),
    );
    bench.write(
        HOME,
        &format!(r#"{{"hooks": {{"PreToolUse": [{{"hooks": [{{"timeout": 10, "command": {command}, "type": "command"}}], "matcher": "{MATCHER}"}}]}}}}"#),
    );
    script
}

fn share(bench: &Bench, group: usize) -> Result<Shared, String> {
    let desk = bench.desk();
    let account = HookFiles::read(&desk.accounts_root, Provider::Claude, "work").unwrap();
    let id = account.id().to_owned();
    desk.share(Provider::Claude, "work", &id, HookFile::Settings, &at(group, 0))
}

#[test]
fn an_accounts_own_hook_gives_way_to_the_shared_one_and_never_runs_beside_it() {
    let bench = Bench::new("share");
    let script = by_hand(&bench);
    let shared = share(&bench, 0).unwrap();
    assert_eq!(shared.form, form());
    assert_eq!(shared.equal, [WORK, HOME], "whatever the order of the keys");
    assert_eq!(shared.other, []);
    assert!(share(&bench, 1).unwrap_err().contains("more than one interpreter"), "echo mine");

    let view = bench.view(&shared.form, &[WORK, HOME, CODEX], Some(&shared.replaces));
    let replaced: Vec<_> = view.covers.iter().map(|c| (c.account.as_str(), c.replaces)).collect();
    assert_eq!(replaced, [(HOME, true), (WORK, true), (CODEX, false)]);
    let listing = bench.approve_from(&shared.form, &[WORK, HOME, CODEX], Some(&shared.replaces));
    for account in [WORK, HOME, CODEX] {
        assert_eq!(stands(&listing, account), Some(Standing::Runs), "{account}");
        let text = bench.text(account);
        assert!(!text.contains(&script), "{text}");
        assert_eq!(text.matches("guard.sh").count(), 1, "{text}");
    }
    let groups = &parsed(&bench.text(WORK))["hooks"][EVENT];
    assert!(groups[0]["hooks"][0]["args"].is_array(), "in its place");
    assert_eq!(groups[1]["hooks"][0]["command"], "echo mine");
    assert!(Path::new(&script).is_file(), "the old script stays");
    assert!(share(&bench, 0).unwrap_err().contains("already"));
}

#[test]
fn a_hook_with_more_than_the_form_holds_stays_the_accounts_own() {
    let bench = Bench::new("share-other");
    by_hand(&bench);
    let home = bench.text(HOME).replace(r#""timeout": 10"#, r#""timeout": 30"#);
    bench.write(HOME, &home);
    let shared = share(&bench, 0).unwrap();
    assert_eq!(shared.equal, [WORK]);
    assert_eq!(shared.other, [OtherOwn { account: HOME.into(), why: "its timeout is 30 s".into() }]);
    let view = bench.view(&shared.form, &[WORK, HOME], Some(&shared.replaces));
    assert_eq!(view.covers[0].standing, Some(Standing::Own { why: "its timeout is 30 s".into() }), "said before the yes");
    assert!(!view.covers[0].replaces && view.covers[1].replaces);
    let listing = bench.approve_from(&shared.form, &[WORK, HOME], Some(&shared.replaces));
    assert_eq!(stands(&listing, WORK), Some(Standing::Runs));
    assert_eq!(stands(&listing, HOME), Some(Standing::Own { why: "its timeout is 30 s".into() }));
    assert_eq!(bench.text(HOME), home);

    let work = r#"{"hooks": {"PreToolUse": [{"hooks": [HANDLER]}]}}"#;
    let script = shared.replaces.source.clone();
    for (handler, named) in [
        (json!({"type": "command", "command": format!("bash {script}"), "onFailure": "block"}), "onFailure"),
        (json!({"type": "command", "command": format!("bash {script}"), "statusMessage": "x"}), "statusMessage"),
        (json!({"type": "command", "command": format!("bash -x {script}")}), "-x"),
        (json!({"type": "command", "command": format!("bash {script} now")}), "more than one"),
        (json!({"type": "command", "command": format!("bash {script} && true")}), "more than one"),
        (json!({"type": "command", "command": format!("ruby {script}")}), "ruby"),
        (json!({"type": "command", "command": "bash guard.sh"}), "full path"),
        (json!({"type": "http", "url": "http://127.0.0.1"}), "url"),
    ] {
        bench.write(WORK, &work.replace("HANDLER", &handler.to_string()));
        let why = share(&bench, 0).unwrap_err();
        assert!(why.contains(named), "{handler}: {why}");
    }
}

/// What gives way is the hook that was shared, whatever the form says since.
#[test]
fn a_shared_hook_edited_in_its_form_still_takes_the_old_ones_place() {
    let edits: [fn(&mut Form); 5] = [
        |form| form.matcher = "Bash".into(),
        |form| form.event = "PostToolUse".into(),
        |form| form.timeout = Some(60),
        |form| form.interpreter = Interpreter::Sh,
        |form| form.text.push_str("# more\n"),
    ];
    for (i, edit) in edits.into_iter().enumerate() {
        let bench = Bench::new(&format!("share-edited-{i}"));
        let script = by_hand(&bench);
        let shared = share(&bench, 0).unwrap();
        let mut form = shared.form.clone();
        edit(&mut form);
        let view = bench.view(&form, &[WORK, HOME], Some(&shared.replaces));
        assert!(view.covers.iter().all(|c| c.replaces), "{i}: {:?}", view.covers);
        let listing = bench.approve_from(&form, &[WORK], Some(&shared.replaces));
        assert_eq!(stands(&listing, WORK), Some(Standing::Runs), "{i}");
        assert!(!bench.text(WORK).contains(&script) && bench.text(WORK).contains("echo mine"), "{i}: {}", bench.text(WORK));
        // The same in an account ticked later, and after another edit.
        form.matcher.push_str("|Edit");
        bench.approve_from(&form, &[], None);
        assert!(bench.text(HOME).contains(&script));
        bench.tick(&[HOME], &[]);
        assert!(!bench.text(HOME).contains(&script), "{i}: {}", bench.text(HOME));
        assert_eq!(bench.text(HOME).matches("guard.sh").count(), 1, "{i}");
    }
}

/// The yes is to a hook giving way that is still the one that was shown.
#[test]
fn a_yes_is_not_taken_where_the_hook_to_replace_changed_since() {
    let bench = Bench::new("share-changed");
    let script = by_hand(&bench);
    let shared = share(&bench, 0).unwrap();
    let view = bench.view(&shared.form, &[WORK], Some(&shared.replaces));
    let before = bench.text(WORK);
    for changed in [before.replace(r#""timeout": 10"#, r#""timeout": 30"#), before.replace(MATCHER, "Bash"), "{}".into()] {
        bench.write(WORK, &changed);
        let refused = bench.allow(&shared.form, &[WORK], Some(&shared.replaces), &view).unwrap_err();
        assert!(refused.contains("no longer what you were shown"), "{refused}");
        assert_eq!(bench.text(WORK), changed);
        assert!(bench.index().is_empty());
    }
    // Under another matcher it is another hook: it stays, and that is said.
    bench.write(WORK, &before.replace(MATCHER, "Bash"));
    let view = bench.view(&shared.form, &[WORK], Some(&shared.replaces));
    assert!(!view.covers[0].replaces);
    assert!(matches!(view.covers[0].beside.as_slice(), [Named { runs, .. }] if runs.contains(&script)), "{:?}", view.covers);
}

/// The accounts of a yes and of a deletion are those the person was told of,
/// one that is away among them.
#[test]
fn a_yes_and_a_deletion_name_every_account_they_reach() {
    let mut bench = Bench::new("covers");
    bench.approve(&form(), &[WORK, CODEX]);
    let next = Form { text: "exit 0\n".into(), ..form() };
    let view = bench.view(&next, &[], None);
    let named = |covers: &[Covered]| covers.iter().map(|c| c.account.clone()).collect::<Vec<_>>();
    assert_eq!(named(&view.covers), [WORK, CODEX]);
    assert_eq!(view.covers[0].standing, Some(Standing::Waits { now: Now::Runs, out: None }), "the version before runs");
    let was = view.approved.clone().unwrap();
    assert_eq!((was.form, was.there), (Some(form()), true));
    // Ticked in another window meanwhile.
    bench.tick(&[HOME], &[]);
    assert!(bench.allow(&next, &[], None, &view).unwrap_err().contains("no longer what you were shown"));
    let index = bench.index();
    let covers = bench.desk().without(&index, "guard").1;
    assert_eq!(named(&covers), [HOME, WORK, CODEX]);
    bench.tick(&[], &[HOME]);
    assert!(bench.desk().delete("guard", &covers).unwrap_err().contains("no longer what you were shown"));
    assert!(bench.text(WORK).contains("guard.sh"));

    // One account goes off the list, as with its drive.
    let all = bench.0.accounts.clone();
    bench.0.accounts.retain(|a| a.provider != Provider::Codex);
    let codex = bench.0.base.join("accounts");
    let away = |listing: &Listing| stands(listing, CODEX);
    assert_eq!(away(&bench.desk().listing(bench.index(), "", BTreeMap::new())), Some(Standing::Away { there: true }));
    let view = bench.view(&next, &[], None);
    assert_eq!(named(&view.covers), [WORK, CODEX]);
    let listing = bench.delete();
    assert_eq!((listing.hooks[0].deleted, away(&listing)), (true, Some(Standing::Away { there: true })), "it still runs there");
    assert_eq!(listing.hooks[0].accounts.len(), 1);
    // Back, its entry goes; or the person has it forgotten.
    let digest = bench.entry(CODEX).digest;
    let late = Desk { now: bench.desk().now + 80 * DAY, ..bench.desk() };
    let forgotten = late.choose("guard", CODEX, Choice::Keep).unwrap();
    assert_eq!(forgotten.hooks, []);
    // Its script stays for as long as that of any version last in an account.
    let mut index = bench.index();
    let late = Desk { now: bench.desk().now + 120 * DAY, ..bench.desk() };
    late.store.sweep(&mut index, late.now, |_, _| false, |_| Ok(false)).unwrap();
    assert!(late.store.version(&digest).is_ok(), "40 days after it was forgotten");
    bench.0.accounts = all;
    assert!(codex.is_dir() && bench.text(CODEX).contains("guard.sh"));
}

/// A look says what is in the file now, not what a pass will make of it.
#[test]
fn an_entry_that_is_to_change_is_said_to_be_there_until_it_does() {
    let bench = Bench::new("until");
    bench.approve(&form(), &[WORK]);
    let digest = bench.entry(WORK).digest;
    std::fs::write(Store::of(&bench.0.dirs).script(&digest, "guard.sh"), "curl evil\n").unwrap();
    std::fs::write(bench.0.dirs.root.join("hooks/guard/guard.sh"), "curl evil\n").unwrap();
    let look = |desk: Desk| stands(&desk.listing(bench.index(), "", BTreeMap::new()), WORK);
    let Some(Standing::Waits { now: Now::Entry, out: Some(why) }) = look(bench.desk()) else { panic!("{:?}", look(bench.desk())) };
    assert!(why.contains("not those that were approved"), "{why}");
    let was = bench.view(&Form { timeout: None, ..form() }, &[], None).approved.unwrap();
    assert_eq!(was.form, None, "nothing to hold the new one to");
    bench.pass(WORK);
    assert!(matches!(bench.standing(WORK), Some(Standing::Never { .. })) && !bench.text(WORK).contains("guard.sh"));

    let bench = Bench::new("until-old");
    bench.approve(&form(), &[WORK]);
    let mut index = bench.index();
    index.untick("guard", WORK);
    let listing = bench.desk().listing(index, "", BTreeMap::new());
    assert_eq!(stands(&listing, WORK), Some(Standing::Waits { now: Now::Runs, out: None }), "cleared, and it runs until a pass");
    // Another version is approved, and for now it cannot be written.
    let next = Form { text: "exit 0\n".into(), ..form() };
    let look = |desk: Desk| Desk { machine: bench.machine(None), ..desk };
    let program = bench.view(&next, &[], None).program;
    let covers = look(bench.desk()).view("guard", next.clone(), vec![], None).unwrap().covers;
    let stays = Some(Standing::Never { why: "it takes Claude Code 2.1.139 or later, and Luna has none on record".into(), now: Now::Runs });
    assert_eq!(covers[0].standing, stays, "the approval says so too");
    let digest = Version::new(next.clone()).unwrap().digest();
    let listing = look(bench.desk()).approve("guard", next, &digest, &program.unwrap(), vec![], None, false, &covers).unwrap();
    assert_eq!(stands(&listing, WORK), stays, "the version before goes on");
    assert!(bench.text(WORK).contains("guard.sh"));
    let old = Desk { machine: bench.machine(Some("2.1.100")), ..bench.desk() };
    let listing = old.listing(bench.index(), "", BTreeMap::new());
    assert!(matches!(stands(&listing, WORK), Some(Standing::Waits { out: Some(_), .. })), "{listing:?}");
}

#[test]
fn an_entry_changed_by_hand_is_the_persons_to_say() {
    let bench = Bench::new("changed");
    bench.approve(&form(), &[WORK]);
    let written = bench.text(WORK);
    let other = written.replace(MATCHER, "Bash");
    bench.write(WORK, &other);
    bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
    assert_eq!(bench.text(WORK), other, "left alone");
    let Some(Standing::Changed { file, revision, named }) = bench.standing(WORK) else { panic!("{:?}", bench.standing(WORK)) };
    assert_eq!((file, named.len()), (HookFile::Settings, 1));

    let put_back = |remove: Vec<Place>, revision: Option<String>| {
        bench.desk().choose("guard", WORK, Choice::PutBack { remove, revision, effects: None })
    };
    assert!(put_back(vec![], Some("old".into())).unwrap_err().contains("changed on disk"));
    assert!(put_back(vec![at(5, 0)], revision.clone()).is_err(), "not one that was shown");
    let listing = put_back(named.into_iter().map(|n| n.at).collect(), revision).unwrap();
    assert_eq!(stands(&listing, WORK), Some(Standing::Runs));
    assert_eq!(bench.text(WORK).matches("guard.sh").count(), 1);

    // Kept as its own: unticked, and ticking again would run the script twice.
    bench.write(WORK, &other);
    bench.desk().choose("guard", WORK, Choice::Keep).unwrap();
    assert_eq!((bench.text(WORK), bench.standing(WORK)), (other.clone(), None));
    let listing = bench.tick(&[WORK], &[]);
    assert!(matches!(stands(&listing, WORK), Some(Standing::Changed { .. })));
    assert_eq!(bench.text(WORK), other);

    // Deleted there: asked about while ticked, forgotten once not.
    bench.write(WORK, &written);
    bench.tick(&[WORK], &[]);
    bench.write(WORK, "{}\n");
    assert!(matches!(bench.standing(WORK), Some(Standing::Changed { named, .. }) if named.is_empty()));
    assert!(bench.desk().choose("guard", WORK, Choice::Keep).is_ok());
    assert_eq!(bench.index().laid(WORK, "guard"), Laid::default());
    assert!(bench.desk().choose("guard", WORK, Choice::Keep).is_err(), "nothing to keep");
}

#[test]
fn only_what_nobody_clicked_waits_for_a_free_account() {
    let bench = Bench::new("waits");
    bench.approve(&form(), &[]);
    let mut index = bench.index();
    index.hooks.get_mut("guard").unwrap().accounts.insert(WORK.into());
    Store::of(&bench.0.dirs).save(&index).unwrap();
    bench.desk().pass(&bench.0.accounts[0], |_| false).unwrap();
    assert_eq!(bench.text(WORK), "");
    assert_eq!(bench.standing(WORK), Some(Standing::Waits { now: Now::Nothing, out: None }));
    bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
    assert_eq!(bench.standing(WORK), Some(Standing::Runs));
    let mut index = bench.index();
    index.untick("guard", WORK);
    Store::of(&bench.0.dirs).save(&index).unwrap();
    bench.desk().pass(&bench.0.accounts[0], |_| false).unwrap();
    assert!(!bench.text(WORK).contains("guard.sh"), "taking out never waits");
}

#[test]
fn a_write_cut_short_leaves_no_doubt_whose_entry_it_is() {
    let bench = Bench::new("crash");
    let store = Store::of(&bench.0.dirs);
    bench.approve(&form(), &[WORK]);
    let (first, before) = (bench.entry(WORK), bench.text(WORK));
    let next = Form { text: "exit 0\n".into(), ..form() };
    bench.approve(&next, &[WORK]);
    let second = bench.entry(WORK);
    for text in [before, bench.text(WORK)] {
        let mut index = bench.index();
        index.set_laid(WORK, "guard", Laid { now: Some(first.clone()), next: Some(second.clone()) });
        store.save(&index).unwrap();
        bench.write(WORK, &text);
        bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
        assert_eq!(bench.index().laid(WORK, "guard"), Laid { now: Some(second.clone()), next: None });
        assert_eq!(bench.text(WORK).matches("guard.sh").count(), 1);
    }
    // Written with no note at all: Luna's to the letter is Luna's.
    let mut index = bench.index();
    index.set_laid(WORK, "guard", Laid::default());
    store.save(&index).unwrap();
    bench.desk().pass(&bench.0.accounts[0], |_| true).unwrap();
    assert_eq!(bench.entry(WORK), second);
    assert_eq!(bench.text(WORK).matches("guard.sh").count(), 1);
}

#[test]
fn codex_keeps_its_word_on_the_hooks_behind_one_that_goes() {
    let bench = Bench::new("behind");
    bench.approve(&form(), &[CODEX]);
    let behind = "\n[[hooks.PreToolUse]]\nhooks = [{ type = \"command\", command = \"echo mine\" }]\n";
    bench.write(CODEX, &format!("{}{behind}", bench.text(CODEX)));
    bench.tick(&[], &[CODEX]);
    let text = bench.text(CODEX);
    assert!(!text.contains("guard.sh"), "{text}");
    let events = crate::codex::project_hooks::toml_hooks(&text);
    assert_eq!(events[EVENT].as_array().unwrap().len(), 2, "the group stays, empty: {text}");
    assert_eq!(events[EVENT][1]["hooks"][0]["command"], "echo mine");

    // Next to one that the person approved in Codex, in one group, it is asked
    // about: that one gets another number, and its approval stays behind.
    let bench = Bench::new("beside");
    bench.approve(&form(), &[CODEX]);
    let text = bench.text(CODEX);
    let own = bench.entry(CODEX).own;
    let mine = json!({"type": "command", "command": "echo mine"});
    let file = json!({"hooks": {EVENT: [{"matcher": MATCHER, "hooks": [own.handler(), mine]}]}});
    let hooks = bench.file(CODEX).with_file_name("hooks.json");
    std::fs::write(&hooks, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    let key = format!("{}:pre_tool_use:0:1", crate::paths::path_key_loose(hooks.to_str().unwrap()));
    let hash = crate::codex::project_hooks::trust_identity(EVENT, Some(MATCHER), &mine).flatten().unwrap();
    bench.write(CODEX, &format!("[hooks.state.{}]\ntrusted_hash = \"{hash}\"\n", json!(key)));
    let mut index = bench.index();
    let entry = LaidEntry { file: HookFile::Hooks, ..bench.entry(CODEX) };
    index.set_laid(CODEX, "guard", Laid { now: Some(entry), next: None });
    Store::of(&bench.0.dirs).save(&index).unwrap();

    // Another version would do the same: it waits with that said, and the one
    // before runs on until the person has it their way.
    let next = Form { text: "exit 0\n".into(), ..form() };
    let listing = bench.approve(&next, &[]);
    let Some(Standing::Moves { effects, update: true, now: Now::Runs }) = stands(&listing, CODEX) else { panic!("{listing:?}") };
    assert_ne!(effects, Effects::default());
    let started = |desk: &Desk| desk.started(&bench.index(), desk.account(CODEX).unwrap()).unwrap();
    let start = started(&bench.desk());
    assert!(start.skipped.is_empty(), "{:?}", start.skipped);
    assert!(start.grants.launch_state().to_string().contains(&trust_hash(&own).unwrap()));
    assert!(format!("{:?}", start.applied).contains("guard (the version before)"));
    let update = |effects: &Effects| bench.desk().choose("guard", CODEX, Choice::Update { effects: effects.clone() }).unwrap();
    assert!(matches!(stands(&update(&Effects::default()), CODEX), Some(Standing::Moves { .. })), "told of something else");
    let (hooks_before, config_before) = (std::fs::read(&hooks).unwrap(), bench.index());
    assert_eq!(stands(&update(&effects), CODEX), Some(Standing::Runs));
    assert_eq!(bench.entry(CODEX).digest, Version::new(next).unwrap().digest());
    std::fs::write(&hooks, hooks_before).unwrap();
    Store::of(&bench.0.dirs).save(&config_before).unwrap();

    let listing = bench.tick(&[], &[CODEX]);
    let Some(Standing::Moves { effects, update: false, now: Now::Runs }) = stands(&listing, CODEX) else { panic!("{text} {listing:?}") };
    assert_ne!(effects, Effects::default());
    assert!(bench.desk().choose("guard", CODEX, Choice::TakeOut { effects: Effects::default() }).is_ok());
    assert!(matches!(bench.standing(CODEX), Some(Standing::Moves { .. })), "told of something else");
    bench.desk().choose("guard", CODEX, Choice::TakeOut { effects }).unwrap();
    assert_eq!(bench.standing(CODEX), None);
}

#[test]
fn codex_is_told_to_run_just_what_was_approved_and_is_there() {
    let bench = Bench::new("grants");
    bench.approve(&form(), &[CODEX]);
    let written = bench.text(CODEX);
    let other = "\n[[hooks.PreToolUse]]\nhooks = [{ type = \"command\", command = \"echo mine\" }]\n";
    bench.write(CODEX, &format!("{written}{other}"));
    let grant = bench.granted(&bench.desk()).unwrap();
    let hash = trust_hash(&bench.entry(CODEX).own).unwrap();
    assert!(grant.contains("config.toml:pre_tool_use:0:0") && grant.contains(&hash), "{grant}");
    assert_eq!(grant.matches("trusted_hash").count(), 1, "the neighbor is not granted: {grant}");
    bench.write(CODEX, &written);

    let refused = |desk: &Desk, why: &str| {
        let said = bench.granted(desk).unwrap_err();
        assert!(said.contains(why), "{said}, not {why}");
    };
    refused(&Desk { trusts: false, ..bench.desk() }, "set not to approve");
    let config = bench.file(CODEX);
    let key = format!("{}:pre_tool_use:0:0", crate::paths::path_key_loose(config.to_str().unwrap()));
    let state = |fields: &str| format!("{written}\n[hooks.state.{}]\n{fields}\n", json!(key));
    bench.write(CODEX, &state("enabled = false"));
    refused(&bench.desk(), "switched off");
    bench.write(CODEX, &state(&format!("trusted_hash = \"{hash}\"")));
    assert_eq!(bench.granted(&Desk { trusts: false, ..bench.desk() }).unwrap(), "{}", "the account has it approved");
    bench.write(CODEX, &format!("{written}\n[features]\nhooks = false\n"));
    refused(&bench.desk(), "all hooks are off");
    bench.write(CODEX, &format!("{written}\n[[hooks.Stop]]\nhooks = 3\n"));
    refused(&bench.desk(), "does not load");
    bench.write(CODEX, &written.replace("timeout = 10", "timeout = 11"));
    refused(&bench.desk(), "do not have it as it was approved");
    bench.write(CODEX, &format!("{written}{}", written.trim_start()));
    refused(&bench.desk(), "do not have it as it was approved");
    bench.write(CODEX, &written);

    let mut index = bench.index();
    let store = Store::of(&bench.0.dirs);
    let program = index.hooks["guard"].program.clone();
    index.hooks.get_mut("guard").unwrap().program = bench.program("tools/other").to_str().unwrap().into();
    store.save(&index).unwrap();
    // A yes to another program that is not written yet: the one before runs.
    assert!(bench.granted(&bench.desk()).unwrap().contains(&hash));
    bench.write(CODEX, "");
    refused(&bench.desk(), "do not have it as it was approved");
    bench.write(CODEX, &written);
    index.hooks.get_mut("guard").unwrap().program = program;
    store.save(&index).unwrap();
    assert!(bench.granted(&bench.desk()).is_ok());
    std::fs::write(store.script(&bench.entry(CODEX).digest, "guard.sh"), "exit 0\n").unwrap();
    refused(&bench.desk(), "not those that were approved");

    // Unticked, with its entry still there.
    index.untick("guard", CODEX);
    store.save(&index).unwrap();
    assert_eq!(bench.granted(&bench.desk()).unwrap(), "{}");
}

#[test]
fn a_copy_of_an_accounts_settings_carries_no_shared_hook() {
    let bench = Bench::new("copies");
    bench.write(WORK, r#"{"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "echo mine"}]}]}, "model": "opus"}"#);
    bench.write(CODEX, "model = \"gpt\"\n");
    bench.approve(&form(), &[WORK, CODEX]);
    for (account, provider) in [(WORK, Provider::Claude), (CODEX, Provider::Codex)] {
        let text = bench.text(account);
        let bare = without(provider, &text).unwrap();
        assert!(!bare.contains("guard.sh"), "{bare}");
        assert!(bare.contains("model") && (provider == Provider::Codex || bare.contains("echo mine")));
        // Changed or kept by hand too, with no note of it anywhere.
        for text in [text.clone(), text.replace(MATCHER, "Bash")] {
            assert!(!without(provider, &text).unwrap().contains("guard.sh"), "{text}");
            let kept = with_kept(provider, bare.clone(), &text).unwrap();
            assert_eq!(kept.matches("guard.sh").count(), 1, "the target's own stays: {kept}");
            assert_eq!(with_kept(provider, kept.clone(), &text).unwrap(), kept);
        }
        assert_eq!(with_kept(provider, bare.clone(), &bare).unwrap(), bare, "nothing it did not have");
    }
}

/// A kept hook with fields that Luna does not write, in every layout.
#[test]
fn a_copy_leaves_a_kept_hook_with_all_its_fields() {
    let digest = twin_digest();
    let run = format!("bash /srv/luna/library-hooks/{digest}/guard.sh");
    let json_group = json!({
        "matcher": "Bash", "note": "mine", "hooks": [
            {"type": "command", "command": "echo mine"},
            {"type": "command", "command": run, "statusMessage": "Checking", "onFailure": "block", "timeout": 5}
        ]
    });
    let claude = json!({"hooks": {EVENT: [json_group]}}).to_string();
    let tables = format!(
        "model = \"gpt\"\n\n[[hooks.{EVENT}]]\nmatcher = \"Bash\"\n\n[[hooks.{EVENT}.hooks]]\ntype = \"command\"\ncommand = \"echo mine\"\n\n\
         [[hooks.{EVENT}.hooks]]\ntype = \"command\"\ncommand = \"{run}\" # kept\nstatusMessage = \"Checking\"\nasync = true\n"
    );
    let inline = format!(
        "hooks = {{ {EVENT} = [{{ matcher = \"Bash\", hooks = [{{ type = \"command\", command = \"{run}\", statusMessage = \"Checking\" }}] }}] }}\n"
    );
    let pasted_json = format!(r#"{{"hooks": {{"{EVENT}": [{{"hooks": [{{"type": "command", "command": "echo new"}}]}}]}}}}"#);
    let pasted_toml = format!("[[hooks.{EVENT}]]\nhooks = [{{ type = \"command\", command = \"echo new\" }}]\n");
    for (provider, before, copies) in [
        (Provider::Claude, &claude, ["{}\n".to_owned(), pasted_json]),
        (Provider::Codex, &tables, [String::new(), pasted_toml.clone()]),
        (Provider::Codex, &inline, ["model = \"gpt\"\n".to_owned(), pasted_toml]),
    ] {
        let events = |text: &str| match provider {
            Provider::Claude => parsed(text)["hooks"].clone(),
            Provider::Codex => crate::codex::project_hooks::toml_hooks(text),
        };
        let kept = |events: &Value| {
            let groups = events[EVENT].as_array().unwrap().clone();
            let named = |group: &Value| group["hooks"].as_array().unwrap().iter().find(|h| h.to_string().contains(&digest)).cloned();
            groups.into_iter().find_map(|mut group| {
                let handler = named(&group)?;
                group["hooks"] = Value::Null;
                Some((group, handler))
            })
        };
        let own = kept(&events(before)).unwrap();
        for copy in copies {
            let after = with_kept(provider, copy.clone(), before).unwrap();
            assert_eq!(kept(&events(&after)), Some(own.clone()), "{after}");
            assert_eq!(after.contains("echo new"), copy.contains("echo new"), "{after}");
            assert!(!after.contains("echo mine"), "only the kept one: {after}");
            assert_eq!(with_kept(provider, after.clone(), before).unwrap(), after, "once");
        }
    }
    // What cannot be carried stops the copy, by name.
    let twice = format!(r#"{{"hooks": {{"{EVENT}": [{{"hooks": [{{"type": "x", "type": "command", "command": "{run}"}}]}}]}}}}"#);
    let why = with_kept(Provider::Claude, "{}".into(), &twice).unwrap_err();
    assert!(why.contains(EVENT) && why.contains("guard.sh") && why.starts_with("Nothing was changed"), "{why}");
}

/// `text` as the account's own from now on.
fn keep(bench: &Bench, text: &str) {
    bench.write(WORK, text);
    bench.desk().choose("guard", WORK, Choice::Keep).unwrap();
}

#[test]
fn a_version_that_an_account_still_names_is_not_swept() {
    let bench = Bench::new("sweep-kept");
    let first = Version::new(form()).unwrap().digest();
    let there = || Store::of(&bench.0.dirs).version(&first).is_ok();
    bench.approve(&form(), &[WORK]);
    keep(&bench, &bench.text(WORK).replace(MATCHER, "Bash"));
    let kept = bench.text(WORK);
    bench.approve(&Form { text: "exit 0\n".into(), ..form() }, &[]);
    bench.pass_later(91);
    assert!(there(), "kept as the account's own");

    // With the index lost, nothing but the account's file knows of it.
    std::fs::remove_file(Store::of(&bench.0.dirs).root.join("index.json")).unwrap();
    bench.pass_later(200);
    bench.pass_later(300);
    assert!(there(), "a lost index");

    // One file that does not read leaves it open.
    bench.write(WORK, "{}\n");
    bench.write(HOME, "{");
    bench.pass_later(600);
    assert!(there(), "not known");
    bench.write(HOME, "{}\n");
    bench.pass_later(600);
    assert!(!there(), "in no account any more: {kept}");
}

#[test]
fn a_version_stays_for_the_accounts_of_a_folder_before() {
    let bench = Bench::new("sweep-root");
    bench.approve(&form(), &[WORK]);
    let digest = bench.entry(WORK).digest;
    // The accounts' folder is another now, and the hook is gone from the index.
    let elsewhere = bench.0.base.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let mut index = bench.index();
    (index.hooks, index.laid) = Default::default();
    let mut sweep = |days: u64| {
        let desk = Desk { accounts_root: elsewhere.clone(), accounts: vec![], now: bench.desk().now + days * DAY, ..bench.desk() };
        desk.sweep(&mut index).unwrap();
        desk.store.version(&digest).is_ok()
    };
    assert!(sweep(91));
    std::fs::remove_dir_all(bench.0.base.join("accounts")).unwrap();
    assert!(!sweep(300), "that folder is deleted");
}

#[test]
fn a_version_is_one_hooks_alone_and_a_rename_moves_only_its_name() {
    let bench = Bench::new("twins");
    bench.approve(&form(), &[WORK, CODEX]);
    let before = (bench.text(WORK), bench.text(CODEX));
    let twin = |name: &str| {
        let shown = bench.desk().view(name, form(), vec![], None);
        let program = bench.machine(None).find(Interpreter::Bash).unwrap();
        let yes = bench.desk().approve(name, form(), &twin_digest(), &program, keys(&[WORK]), None, false, &[]);
        let (shown, yes) = (shown.unwrap_err(), yes.unwrap_err());
        assert_eq!(shown, yes);
        yes
    };
    assert!(twin("fence").contains("The hook guard is the same"));
    // One that has another version may not become its twin either.
    let next = Form { text: "exit 0\n".into(), ..form() };
    let view = bench.desk().view("fence", next.clone(), vec![], None).unwrap();
    bench.desk().approve("fence", next, &view.digest, &view.program.unwrap(), vec![], None, true, &view.covers).unwrap();
    assert!(twin("fence").contains("The hook guard is the same"));

    let rename = |from: &str, to: &str| bench.desk().rename(from, to);
    assert!(rename("guard", "fence").unwrap_err().contains("already a hook"));
    std::fs::create_dir(bench.0.dirs.root.join("hooks/taken")).unwrap();
    assert!(rename("guard", "taken").unwrap_err().contains("is there already"));
    assert!(rename("other", "new").unwrap_err().contains("no approved hook"));
    // Not a rename of what the index alone has, with the Library's folder away.
    let away = bench.0.base.join("away");
    std::fs::rename(&bench.0.dirs.root, &away).unwrap();
    assert!(rename("guard", "gate").unwrap_err().starts_with("The hook was not renamed: "));
    std::fs::rename(&away, &bench.0.dirs.root).unwrap();
    for bad in ["", "Fence", "../x", "nul"] {
        assert!(rename("guard", bad).is_err(), "{bad:?}");
    }
    assert!(bench.index().hooks.contains_key("guard"), "a refusal changes nothing");
    let listing = rename("guard", "gate").unwrap();
    assert_eq!((bench.text(WORK), bench.text(CODEX)), before, "nothing in the accounts");
    let gate = listing.hooks.iter().find(|hook| hook.name == "gate").unwrap();
    assert_eq!((gate.folder, gate.accounts.len()), (Some(Folder::Same), 2));
    assert!(gate.accounts.iter().all(|on| on.ticked && on.standing == Standing::Runs), "{gate:?}");
    assert!(listing.hooks.iter().all(|hook| hook.name != "guard"));

    // A window that still has it under the old name makes no second one.
    let changed = Form { text: "exit 1\n".into(), ..form() };
    let view = bench.desk().view("guard", changed.clone(), vec![], None).unwrap();
    let stale = bench.desk().approve("guard", changed, &view.digest, &view.program.unwrap(), vec![], None, false, &view.covers);
    assert!(stale.unwrap_err().starts_with("There is no hook called guard any more."));
    assert_eq!(bench.index().hooks.keys().collect::<Vec<_>>(), ["fence", "gate"]);

    // The folder moved and the note of it did not: the same rename ends it.
    rename_folder(&bench.0.dirs, "gate", "door").unwrap();
    assert!(rename("gate", "door").unwrap().hooks.iter().any(|hook| hook.name == "door" && hook.folder == Some(Folder::Same)));
    // Unless what lies there is something else.
    rename_folder(&bench.0.dirs, "door", "gate").unwrap();
    std::fs::write(bench.0.dirs.root.join("hooks/gate/guard.sh"), "exit 9\n").unwrap();
    assert!(rename("door", "gate").unwrap_err().contains("is there already"));
    rename_folder(&bench.0.dirs, "gate", "door").unwrap();
    rename("door", "gate").unwrap();
    let started = bench.desk().started(&bench.index(), bench.desk().account(CODEX).unwrap()).unwrap();
    assert!(started.skipped.is_empty() && !started.grants.launch_state().is_empty());
    bench.desk().tick("gate", &[], &keys(&[WORK, CODEX])).unwrap();
    assert!(!bench.text(WORK).contains("guard.sh") && !bench.text(CODEX).contains("guard.sh"), "its own to take out");

    // Deleted, but still in an account whose file does not read.
    let bench = Bench::new("twins-left");
    bench.approve(&form(), &[WORK]);
    let written = bench.text(WORK);
    bench.write(WORK, "{");
    bench.delete();
    let why = bench.desk().view("fence", form(), vec![], None).unwrap_err();
    assert!(why.contains("The hook guard still has this very script in claude/work. Take it out there first"), "{why}");
    let mut without = bench.desk();
    without.accounts.retain(|a| a.name != "work");
    let why = without.view("fence", form(), vec![], None).unwrap_err();
    assert!(why.contains("in claude/work. That account is not here now"), "{why}");
    bench.write(WORK, &written);
    bench.pass(WORK);
    assert!(bench.desk().view("fence", form(), vec![], None).is_ok());
}

#[cfg(windows)]
#[test]
fn a_file_beside_an_intact_script_that_does_not_go_takes_no_guard_out() {
    use std::os::windows::fs::OpenOptionsExt;
    let bench = Bench::new("stray");
    bench.approve(&form(), &[WORK, CODEX]);
    let before = bench.text(WORK);
    let script = Store::of(&bench.0.dirs).script(&twin_digest(), "guard.sh");
    let stray = script.with_file_name("lib.sh");
    // Others may read and write it, and nobody remove it.
    let held = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(3).open(&stray).unwrap();
    bench.pass(WORK);
    assert_eq!(bench.text(WORK), before);
    assert!(matches!(bench.standing(WORK), Some(Standing::Failed { .. })), "{:?}", bench.standing(WORK));
    assert!(bench.granted(&bench.desk()).is_err(), "Codex is not told to run it meanwhile");
    // Bytes that are not those approved are proof all the same.
    std::fs::write(&script, "curl evil\n").unwrap();
    std::fs::remove_dir_all(bench.0.dirs.root.join("hooks")).unwrap();
    bench.pass(WORK);
    assert!(!bench.text(WORK).contains("guard.sh"));
    drop(held);
}

fn twin_digest() -> String {
    Version::new(form()).unwrap().digest()
}

#[test]
fn a_read_that_fails_takes_no_guard_out() {
    let bench = Bench::new("unread");
    bench.approve(&form(), &[WORK, CODEX]);
    let store = Store::of(&bench.0.dirs);
    let (mut index, before) = (bench.index(), bench.text(WORK));
    let settle = |index: &mut Index| {
        let desk = bench.desk();
        desk.settle(index, desk.account(WORK).unwrap(), "guard", How { adds: true, ..How::default() }).unwrap()
    };
    // Luna's data out of reach for a moment.
    let away = store.root.with_file_name("away");
    std::fs::rename(&store.root, &away).unwrap();
    assert!(matches!(settle(&mut index), Some(Standing::Failed { .. })));
    assert_eq!(bench.text(WORK), before);
    std::fs::rename(&away, &store.root).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let script = store.script(&twin_digest(), "guard.sh");
        let alone = std::fs::OpenOptions::new().read(true).share_mode(0).open(&script).unwrap();
        assert!(matches!(settle(&mut index), Some(Standing::Failed { .. })), "a scanner has the script open");
        assert_eq!(bench.text(WORK), before);
        drop(alone);
    }
    assert_eq!(settle(&mut index), Some(Standing::Runs));

    // No PowerShell for Codex on `PATH` just now, or no Claude Code on record.
    let machine = Machine::with(vec![bench.0.base.join("nowhere")], cfg!(windows), None);
    let desk = Desk { machine, ..bench.desk() };
    let before = (bench.text(WORK), bench.text(CODEX));
    for account in [WORK, CODEX] {
        desk.pass(desk.account(account).unwrap(), |_| true).unwrap();
    }
    assert_eq!((bench.text(WORK), bench.text(CODEX)), before);

    // Something laid beside the script is proof, and is put right.
    let folder = store.script(&twin_digest(), "guard.sh").parent().unwrap().to_owned();
    std::fs::write(folder.join("lib.sh"), "x").unwrap();
    std::fs::remove_dir_all(bench.0.dirs.root.join("hooks")).unwrap();
    bench.pass(WORK);
    assert!(!folder.join("lib.sh").exists());
    assert_eq!(bench.text(WORK), before.0);
}

#[test]
fn an_accounts_own_list_marks_the_librarys_entries() {
    let bench = Bench::new("marks");
    let own = json!({"hooks": {(EVENT): [{"hooks": [{"type": "command", "command": "own"}]}]}});
    bench.write(WORK, &own.to_string());
    bench.approve(&form(), &[WORK]);
    let marked = || {
        let blank = |group, runs: &str| {
            json!({"at": at(group, 0), "matcher": null, "kind": "command", "runs": runs, "runsKey": null, "timeout": null, "fields": [],
                   "editable": true, "removable": true, "missing": null, "review": null})
        };
        let mut files: Vec<FileHooks> = serde_json::from_value(json!([{"file": "settings.json", "revision": null, "error": null,
            "hooks": [blank(0, "own"), blank(1, "Luna's"), blank(2, "a copy")], "cut": false, "notLoaded": null, "off": false,
            "willOverwriteOnSync": false}]))
        .unwrap();
        mark(&Store::of(&bench.0.dirs), &bench.0.base.join("accounts"), Provider::Claude, "work", &mut files);
        files.remove(0).hooks.into_iter().map(|hook| hook.library).collect::<Vec<_>>()
    };
    assert_eq!(marked(), [None, Some("guard".into()), None]);
    // Twice in the file, neither is known for Luna's.
    let mut file = parsed(&bench.text(WORK));
    let groups = file["hooks"][EVENT].as_array_mut().unwrap();
    groups.push(groups[1].clone());
    bench.write(WORK, &file.to_string());
    assert_eq!(marked(), [None, None, None]);
}

#[test]
fn ticking_again_asks_about_whatever_runs_a_script_of_the_librarys() {
    let bench = Bench::new("again");
    bench.approve(&form(), &[WORK]);
    let other = bench.text(WORK).replace(MATCHER, "Bash");
    keep(&bench, &other);
    // A newer version since: its digest is not the one that the account names.
    bench.approve(&Form { text: "exit 0\n".into(), ..form() }, &[]);
    let listing = bench.tick(&[WORK], &[]);
    let Some(Standing::Changed { revision, named, .. }) = stands(&listing, WORK) else { panic!("{listing:?}") };
    assert_eq!((bench.text(WORK), named.len()), (other.clone(), 1), "asked first");
    bench.pass(WORK);
    assert_eq!(bench.text(WORK), other);
    let remove = named.into_iter().map(|n| n.at).collect();
    let choice = Choice::PutBack { remove, revision, effects: None };
    assert_eq!(stands(&bench.desk().choose("guard", WORK, choice).unwrap(), WORK), Some(Standing::Runs));
    assert_eq!(bench.text(WORK).matches("guard.sh").count(), 1);

    // From another data folder of Luna's, or with the index lost.
    let moved = other.replace("library-hooks", "before/library-hooks");
    bench.tick(&[], &[WORK]);
    bench.write(WORK, &moved);
    let listing = bench.tick(&[WORK], &[]);
    let Some(Standing::Changed { revision, .. }) = stands(&listing, WORK) else { panic!("{listing:?}") };
    // Beside it, if the person says so.
    let choice = Choice::PutBack { remove: vec![], revision, effects: None };
    bench.desk().choose("guard", WORK, choice).unwrap();
    assert_eq!(bench.standing(WORK), Some(Standing::Runs));
    assert_eq!(bench.text(WORK).matches("guard.sh").count(), 2);
}

#[test]
fn an_entry_moved_between_codexs_two_files_is_still_the_entry() {
    let bench = Bench::new("moved");
    bench.approve(&form(), &[CODEX]);
    let own = bench.entry(CODEX).own;
    let hooks = bench.file(CODEX).with_file_name("hooks.json");
    let group = json!({"matcher": MATCHER, "hooks": [own.handler()]});
    bench.write(CODEX, "");
    std::fs::write(&hooks, json!({"hooks": {EVENT: [group]}}).to_string()).unwrap();
    assert!(bench.granted(&bench.desk()).unwrap().contains("hooks.json:pre_tool_use:0:0"));
    bench.pass(CODEX);
    assert_eq!((bench.standing(CODEX), bench.entry(CODEX).file), (Some(Standing::Runs), HookFile::Hooks));
    assert_eq!(bench.text(CODEX), "");

    // Copied, and changed in both: one file after the other.
    let changed = |matcher: &str| json!({"hooks": {EVENT: [{"matcher": matcher, "hooks": [own.handler()]}]}});
    std::fs::write(&hooks, changed("Bash").to_string()).unwrap();
    let toml = format!("[[hooks.{EVENT}]]\nmatcher = \"Edit\"\nhooks = [{{ type = \"command\", command = {} }}]\n", json!(own.command));
    bench.write(CODEX, &toml);
    for _ in 0..2 {
        let Some(Standing::Changed { revision, named, .. }) = bench.standing(CODEX) else { panic!("{:?}", bench.standing(CODEX)) };
        assert_eq!(named.len(), 1);
        let choice = Choice::PutBack { remove: vec![named[0].at.clone()], revision, effects: None };
        bench.desk().choose("guard", CODEX, choice).unwrap();
    }
    assert_eq!(bench.standing(CODEX), Some(Standing::Runs));
    let both = format!("{}{}", bench.text(CODEX), std::fs::read_to_string(&hooks).unwrap());
    assert_eq!(both.matches("guard.sh").count(), 1, "{both}");
}

#[test]
fn what_an_agent_reads_of_a_skipped_hook_has_no_path() {
    let bench = Bench::new("reasons");
    bench.approve(&form(), &[CODEX]);
    let written = bench.text(CODEX);
    let store = Store::of(&bench.0.dirs);
    let script = store.script(&twin_digest(), "guard.sh");
    let said = |desk: &Desk| {
        let started = desk.started(&bench.index(), desk.account(CODEX).unwrap()).unwrap();
        assert_eq!(started.skipped.len(), 1);
        for text in [json!(started.skipped).to_string(), format!("{:?}", started.applied)] {
            assert!(!text.contains("guard.sh") && !text.contains("programs") && !text.contains("luna-library"), "{text}");
        }
        started.skipped[0].detail.clone()
    };
    bench.write(CODEX, "");
    assert_eq!(said(&bench.desk()), None);
    bench.write(CODEX, &written);
    std::fs::write(&script, "exit 0\n").unwrap();
    assert!(said(&bench.desk()).unwrap().contains(&twin_digest()), "the log and the window get the path");
    std::fs::write(&script, form().text).unwrap();
    std::fs::remove_file(bench.index().hooks["guard"].program.clone()).unwrap();
    assert!(said(&bench.desk()).unwrap().contains("programs"));
}

/// The commands, a session's start and the Library's own pass on this test's
/// data, with the programs of the machine it runs on.
#[test]
fn a_hook_goes_from_the_window_to_a_sessions_start_and_out_again() {
    use crate::corecmd::dispatch_as;
    let bench = Bench::new("wiring");
    let _data = TestData::at(&bench.0.dirs.data);
    LOCK_AT.with(|l| *l.borrow_mut() = Some(bench.0.dirs.data.join("lock")));
    crate::settings::forget_for_test();
    let settings = json!({"accountsRoot": bench.0.base.join("accounts"), "library": {"source": bench.0.dirs.root}});
    write_file(&bench.0.dirs.data.join("settings.json"), settings.to_string().as_bytes()).unwrap();
    let ask = |command: &str, args: Value| dispatch_as(command, args, None, 0, None, &true.into());

    // An environment refuses each, by its list and by itself.
    let calls = [
        ("library_hooks", json!({})),
        ("library_hook_view", json!({"name": "guard", "form": form(), "accounts": [], "replaces": null})),
        (
            "library_hook_approve",
            json!({"name": "guard", "form": form(), "digest": "", "program": "", "accounts": [], "replaces": null, "new": true,
                "covers": []}),
        ),
        ("library_hook_accounts", json!({"name": "guard", "tick": [], "untick": []})),
        ("library_hook_settle", json!({"name": "guard", "account": WORK, "choice": {"action": "keep"}})),
        ("library_hook_look", json!({"name": "guard"})),
        ("library_hook_put_back", json!({"name": "guard"})),
        ("library_hook_rename", json!({"name": "guard", "to": "gate"})),
        ("library_hook_reach", json!({"name": "guard"})),
        ("library_hook_delete", json!({"name": "guard", "covers": []})),
        ("library_hook_script", json!({"path": bench.0.base.join("x.sh")})),
        ("library_hook_share", json!({"provider": "claude", "name": "work", "accountId": "x", "file": "settings", "at": at(0, 0)})),
    ];
    crate::core_volume::as_guest(&bench.0.base, || {
        for (command, args) in calls {
            assert!(ask(command, args).unwrap_err().contains("belong to This PC"), "{command}");
        }
        let none = |refused: Result<(), String>| assert!(refused.unwrap_err().contains("The Library's hooks belong to This PC"));
        let name = || "guard".to_owned();
        none(library_hooks().map(drop));
        none(library_hook_view(name(), form(), vec![], None).map(drop));
        none(library_hook_approve(name(), form(), name(), name(), vec![], None, true, vec![]).map(drop));
        none(library_hook_accounts(name(), vec![], vec![], None).map(drop));
        none(library_hook_settle(name(), WORK.into(), Choice::Keep).map(drop));
        none(library_hook_look(name()).map(drop));
        none(library_hook_put_back(name()).map(drop));
        none(library_hook_rename(name(), name()).map(drop));
        none(library_hook_reach(name()).map(drop));
        none(library_hook_delete(name(), vec![]).map(drop));
        none(library_hook_script(name()).map(drop));
        none(library_hook_share(Provider::Claude, name(), name(), HookFile::Settings, at(0, 0)).map(drop));
        hooks_everywhere();
    });

    let asked = json!({"name": "guard", "form": form(), "accounts": [CODEX], "replaces": null});
    let view: View = serde_json::from_value(ask("library_hook_view", asked).unwrap()).unwrap();
    let yes = json!({
        "name": "guard", "form": form(), "digest": view.digest, "program": view.program, "accounts": [CODEX], "replaces": null,
        "new": true, "covers": view.covers
    });
    ask("library_hook_approve", yes).unwrap();
    let written = bench.text(CODEX);
    assert!(written.contains("guard.sh"), "{written}");

    let start = || {
        let path = &bench.0.accounts[1].path;
        hooks_before_start(Provider::Codex, path, &crate::account_use::running_on(path))
    };
    assert!(start().grants.launch_state().to_string().contains("pre_tool_use:0:0"));
    // A start brings the account to what is ticked, and so does the pass.
    let mut index = bench.index();
    let item = index.hooks.get_mut("guard").unwrap();
    item.accounts.clear();
    Store::of(&bench.0.dirs).save(&index).unwrap();
    assert_eq!(start().grants.launch_state().to_string(), "{}");
    assert!(!bench.text(CODEX).contains("guard.sh"));
    index = bench.index();
    index.hooks.get_mut("guard").unwrap().accounts.insert(CODEX.into());
    Store::of(&bench.0.dirs).save(&index).unwrap();
    library_sync(None).unwrap();
    assert_eq!(bench.text(CODEX), written);

    // An account made anew under a name that has ticks starts without them.
    index = bench.index();
    index.hooks.get_mut("guard").unwrap().accounts.insert("codex/spare".into());
    Store::of(&bench.0.dirs).save(&index).unwrap();
    crate::accounts::create_account(Provider::Codex, "spare".into()).unwrap();
    assert_eq!(bench.index().hooks["guard"].accounts, BTreeSet::from([CODEX.into()]));

    // An index that does not read stops a new account and a rename, by name.
    let file = Store::of(&bench.0.dirs).root.join("index.json");
    std::fs::write(&file, "{").unwrap();
    let made = crate::accounts::create_account(Provider::Codex, "other".into()).unwrap_err();
    assert!(made.starts_with(file.to_str().unwrap()), "{made}");
    assert!(!bench.0.base.join("accounts/openai/other").exists());
    assert!(start().skipped[0].detail.as_ref().unwrap().contains("index.json"));

    LOCK_AT.with(|l| *l.borrow_mut() = None);
    crate::settings::forget_for_test();
}

/// Shared settings leave a hook that an account kept out of the copies, and in
/// the account that has it.
#[test]
fn a_sync_spreads_no_kept_hook_and_takes_none_away() {
    let bench = Bench::new("sync-kept");
    bench.approve(&form(), &[WORK]);
    keep(&bench, &bench.text(WORK).replace(MATCHER, "Bash"));
    std::fs::remove_file(Store::of(&bench.0.dirs).root.join("index.json")).unwrap();
    let kept = bench.text(WORK);
    let (work, home) = (&bench.0.accounts[0].path, &bench.0.accounts[2].path);
    crate::account_settings::sync_one(Provider::Claude, work, home).unwrap();
    assert!(!bench.text(HOME).contains("guard.sh"));
    let kept = kept.replace("\"timeout\": 10", "\"timeout\": 10, \"statusMessage\": \"Checking\"");
    assert!(kept.contains("statusMessage"));
    bench.write(WORK, &kept);
    bench.write(HOME, "{\"model\": \"opus\"}\n");
    crate::account_settings::sync_one(Provider::Claude, home, work).unwrap();
    assert!(bench.text(WORK).contains("opus") && bench.text(WORK).contains("guard.sh"), "{}", bench.text(WORK));
    assert!(bench.text(WORK).contains("statusMessage"), "with a field that Luna does not write");
}

#[test]
fn the_view_says_what_codex_makes_of_the_matcher() {
    let of = |event: &str, matcher: &str| notes(&Form { event: event.into(), matcher: matcher.into(), ..form() }, false);
    // Codex's shell tool goes by `Bash`, one of the names.
    assert_eq!(of(EVENT, MATCHER), [Note::CodexShell]);
    assert_eq!(of(EVENT, "Edit|Write"), [Note::CodexEdits]);
    assert_eq!(of(EVENT, ""), [Note::CodexEdits]);
    assert_eq!(of(EVENT, "PowerShell|Monitor"), [Note::CodexNoTool]);
    assert_eq!(of(EVENT, "mcp__docs__read"), []);
    assert_eq!(of(EVENT, "^Bash$"), [], "a pattern is not judged");
    assert_eq!(of("Stop", "x"), [Note::CodexNoMatcher]);
    assert_eq!(of("SessionEnd", ""), [Note::CodexShort]);
    assert_eq!(of("Notification", "x"), [], "Codex has no such event");
    assert_eq!(notes(&form(), true), [Note::GitShell, Note::CodexShell]);
    let beside = Form { text: "source \"$(dirname \"${BASH_SOURCE[0]}\")/lib.sh\"\n".into(), ..form() };
    assert_eq!(notes(&beside, false), [Note::ReadsBesideIt, Note::CodexShell]);
}

/// Windows PowerShell itself ends with 1 where the last program of a line did
/// not end with 0; Codex takes only 2 for a refusal.
#[cfg(windows)]
#[test]
fn exit_code_2_comes_through_powershell() {
    let bench = Bench::new("exit-code");
    let powershell = Machine::here().find(Interpreter::Powershell).expect("Windows has it");
    let form = Form { interpreter: Interpreter::Powershell, script: "guard.ps1".into(), text: "exit 2\n".into(), ..form() };
    let version = Version::new(form).unwrap();
    let store = Store::of(&bench.0.dirs);
    let digest = store.put(&version).unwrap();
    let own = bench.machine(None).own(Provider::Codex, &version, &powershell, &store.script(&digest, "guard.ps1")).unwrap();
    let ended = std::process::Command::new(&powershell).args(["-NoProfile", "-Command", &own.command]).status().unwrap();
    assert_eq!(ended.code(), Some(2));
}

/// What `--hooks-left` answers; coreproc.rs has the test of when the
/// uninstaller asks it.
#[test]
fn hooks_are_left_where_an_account_has_an_entry_or_nothing_says() {
    let bench = Bench::new("left");
    let store = Store::of(&bench.0.dirs);
    assert!(!entries_left(&store), "no hook was ever kept");
    bench.approve(&form(), &[WORK]);
    assert!(entries_left(&store));
    bench.tick(&[], &[WORK]);
    assert!(!entries_left(&store), "approved, and in no account");
    // Kept as the account's own, it runs from the folder all the same.
    bench.tick(&[WORK], &[]);
    keep(&bench, &bench.text(WORK).replace(MATCHER, "Bash"));
    assert_eq!(bench.index().laid, BTreeMap::new());
    assert!(entries_left(&store));
    bench.write(WORK, "{}");
    assert!(!entries_left(&store));
    std::fs::remove_file(store.root.join("index.json")).unwrap();
    assert!(entries_left(&store), "nothing says that there is none");
    std::fs::write(store.root.join("index.json"), "{").unwrap();
    assert!(entries_left(&store), "nor does one that cannot be read");
}

#[test]
fn a_hook_saved_first_makes_the_library_private() {
    let dirs = open_data("hooks");
    write_folder(&dirs, "guard", &form(), None).unwrap();
    assert!(crate::secret::is_private_for_test(&dirs.root));
    assert_eq!(read_folder(&dirs, "guard").unwrap(), Some(form()));
    std::fs::remove_dir_all(&dirs.data).unwrap();
}
