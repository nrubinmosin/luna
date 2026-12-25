use super::config::{config_file, edit, read_for_write, Edited, Missing};
use crate::boundary::{AbsPath, AccountPath};
use luna_window::dto::{ClaudeTrust, ClaudeTrustedFolder, ClaudeWithout};
use rule::{Cover, Marks, Place};
use serde_json::{Map, Value};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

mod rule;

// Claude Code keeps per-project state in <CLAUDE_CONFIG_DIR>/.claude.json under
// a `projects` map keyed by the absolute cwd with forward slashes. Without a
// `hasTrustDialogAccepted` entry the CLI opens its trust prompt — and it refuses
// to do that under --worktree, which is why a fresh folder had to be opened once
// without isolation first. The file is written through config.rs `edit`.

/// Whether an entry of `projects` is a folder the account trusts.
fn trusts(entry: &Value) -> bool {
    entry[TRUST].as_bool() == Some(true)
}

const TRUST: &str = "hasTrustDialogAccepted";

/// The marked names of an account's config. One that will not read is an
/// error and never no marks, which would say that nothing is trusted. No
/// config: none.
fn marked(account_path: &str) -> Result<Vec<String>, String> {
    let cfg = read_for_write(&config_file(account_path)?)?.unwrap_or_default();
    let projects = cfg.get("projects").and_then(Value::as_object);
    Ok(projects.into_iter().flatten().filter(|(_, entry)| trusts(entry)).map(|(name, _)| name.clone()).collect())
}

/// Whether Claude Code may go by something else than those marks: with a
/// `.config.json` in the account it reads that file, and with
/// `CLAUDE_CODE_SANDBOXED` in its environment, which a chat has from Luna's,
/// it trusts every folder. What the marks say is then no answer.
fn beyond_marks(account_path: &str) -> bool {
    let older = std::fs::symlink_metadata(Path::new(account_path).join(".config.json"));
    std::env::var_os("CLAUDE_CODE_SANDBOXED").is_some() || !older.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// `folder` as Claude Code spells one it is started in, links aside.
fn spelled(folder: &str) -> String {
    rule::normal(Path::new(folder)).unwrap_or_else(|| folder.to_owned())
}

/// How long an answer about folders may take, all told: a disk that sleeps
/// or is gone can hold each look for much longer.
const LOOK: Duration = Duration::from_secs(3);

/// Looks that outlast `LOOK` go on until the system lets them go; with this
/// many at it nothing more is looked at.
const LOOKERS: usize = 16;

/// What `look` says of each of `count` things, in turn; None for each it did
/// not come to within `limit`.
fn in_time<T: Send + 'static>(count: usize, limit: Duration, look: impl Fn(usize) -> T + Send + 'static) -> Vec<Option<T>> {
    static LOOKING: AtomicUsize = AtomicUsize::new(0);
    struct Looker;
    impl Drop for Looker {
        fn drop(&mut self) {
            LOOKING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let mut said: Vec<Option<T>> = std::iter::repeat_with(|| None).take(count).collect();
    let before = LOOKING.fetch_add(1, Ordering::SeqCst);
    let looker = Looker;
    if before >= LOOKERS {
        return said;
    }
    let deadline = Instant::now() + limit;
    let (tell, told) = std::sync::mpsc::channel();
    let looking = std::thread::Builder::new().name("claude-trust".into()).spawn(move || {
        let _looker = looker;
        for at in 0..count {
            if tell.send(look(at)).is_err() {
                break;
            }
        }
    });
    if looking.is_ok() {
        for slot in &mut said {
            let Ok(one) = told.recv_timeout(deadline.saturating_duration_since(Instant::now())) else { break };
            *slot = Some(one);
        }
    }
    said
}

/// Whether Claude Code trusts `folder` for a chat Luna starts there, or asks.
/// The page's paths are held to an account folder of Luna's and a plain
/// absolute folder (boundary.rs) before the account's config is read.
pub fn claude_folder_trusted(account_path: AccountPath, folder: AbsPath) -> Result<ClaudeTrust, String> {
    folder_trust(&String::from(account_path), &String::from(folder))
}

pub(crate) fn folder_trust(account_path: &str, folder: &str) -> Result<ClaudeTrust, String> {
    let marks = Marks::new(marked(account_path)?);
    if beyond_marks(account_path) {
        return Ok(ClaudeTrust::Unknown);
    }
    let folder = spelled(folder);
    let said = in_time(1, LOOK, move |_| trust_of(&folder, &marks)).pop().flatten();
    Ok(said.unwrap_or(ClaudeTrust::Unknown))
}

fn trust_of(folder: &str, marks: &Marks) -> ClaudeTrust {
    match rule::real(folder) {
        Place::At(start) if marks.has(&start) => ClaudeTrust::Own,
        Place::At(start) => match rule::cover(&start, marks) {
            Cover::Through(through) => ClaudeTrust::Through(through),
            Cover::No => ClaudeTrust::Asks,
            Cover::Unknown => ClaudeTrust::Unknown,
        },
        // On a share, by its name alone: nothing there is looked at.
        _ if !rule::here(folder) && marks.has(folder) => ClaudeTrust::Own,
        _ if marks.none_but(folder) && !marks.has(folder) => ClaudeTrust::Asks,
        _ => ClaudeTrust::Unknown,
    }
}

/// Marks the folder trusted for this account when the person asks in the
/// new-chat dialog. Sets the same bit as the CLI's own trust prompt, under the
/// name the CLI looks for (a link's target), under Claude Code's config lock.
pub fn claude_trust_folder(account_path: AccountPath, folder: AbsPath) -> Result<(), String> {
    trust_folder(&String::from(account_path), &String::from(folder))
}

pub(crate) fn trust_folder(account_path: &str, folder: &str) -> Result<(), String> {
    let folder = spelled(folder);
    let key = match rule::real(&folder) {
        Place::At(start) => start,
        Place::Gone | Place::Unknown => folder,
    };
    // A model ask's CLI rewriting the file meanwhile would undo the mark:
    // the few seconds of one are waited out (claude/models.rs).
    edit(account_path, crate::claude::models::ASK_WAIT, Missing::Create, |cfg| {
        let projects = cfg.entry("projects").or_insert_with(|| Value::Object(Map::new()));
        if !projects.is_object() {
            *projects = Value::Object(Map::new());
        }
        let entry = projects.as_object_mut().unwrap().entry(key.clone()).or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        entry.as_object_mut().unwrap().insert(TRUST.into(), Value::Bool(true));
        true
    })?;
    Ok(())
}

/// The folders the account's config marks trusted, by its own names and in
/// its order, each with what Claude Code does there without the mark.
pub fn claude_trusted_folders(account_path: AccountPath) -> Result<Vec<ClaudeTrustedFolder>, String> {
    trusted_folders(&String::from(account_path))
}

/// Those names alone, for a chat that asks (mcp/settings.rs): nothing on them
/// is looked at. And whether Claude Code may trust more than they say.
pub(crate) fn trusted_names(account_path: AccountPath) -> Result<(Vec<String>, bool), String> {
    let account_path = String::from(account_path);
    Ok((marked(&account_path)?, beyond_marks(&account_path)))
}

fn trusted_folders(account_path: &str) -> Result<Vec<ClaudeTrustedFolder>, String> {
    let names = marked(account_path)?;
    let (asked, marks) = (names.clone(), Marks::new(names.iter().cloned()));
    let looked_at = if beyond_marks(account_path) { 0 } else { names.len() };
    let mut said = in_time(looked_at, LOOK, move |at| without(&asked[at], &marks));
    said.resize(names.len(), None);
    let folder = |(folder, without): (String, Option<ClaudeWithout>)| ClaudeTrustedFolder {
        folder,
        without: without.unwrap_or(ClaudeWithout::Unknown),
    };
    Ok(names.into_iter().zip(said).map(folder).collect())
}

/// What Claude Code does in a marked folder once its own mark is gone. The
/// config is a file any program of the person's writes, so a name in it is
/// looked at only where it is a plain path of this machine.
fn without(name: &str, marks: &Marks) -> ClaudeWithout {
    let elsewhere = cfg!(windows) && (name.starts_with("//") || name.starts_with(r"\\"));
    // No start folder is ever spelled so.
    if !elsewhere && rule::normal(Path::new(name)).as_deref() != Some(name) {
        return ClaudeWithout::Unused;
    }
    match rule::real(name) {
        // A linked worktree can name its main checkout so.
        Place::At(start) if start != name && rule::may_have_worktrees(&start) => ClaudeWithout::Unknown,
        Place::At(start) if start != name => ClaudeWithout::Unused,
        Place::At(start) => match rule::cover(&start, marks) {
            Cover::Through(through) => ClaudeWithout::Through(through),
            Cover::No => ClaudeWithout::Asks,
            Cover::Unknown => ClaudeWithout::Unknown,
        },
        Place::Gone | Place::Unknown if marks.none_but(name) => ClaudeWithout::Asks,
        Place::Gone | Place::Unknown => ClaudeWithout::Unknown,
    }
}

/// Takes the account's trust in a folder back: `folder` is a name of
/// `claude_trusted_folders`, word for word, and opens no path. Only the mark
/// goes; what else Claude Code keeps about the folder stays. Whether there was
/// one: a name that is not marked is left as it is.
pub fn claude_untrust_folder(account_path: AccountPath, folder: String) -> Result<bool, String> {
    untrust_folder(&String::from(account_path), &folder)
}

fn untrust_folder(account_path: &str, folder: &str) -> Result<bool, String> {
    let edited = edit(account_path, crate::claude::models::ASK_WAIT, Missing::Skip, |cfg| {
        let entry = cfg.get_mut("projects").and_then(|projects| projects.get_mut(folder));
        let Some(entry) = entry.filter(|entry| trusts(entry)).and_then(Value::as_object_mut) else { return false };
        entry.shift_remove(TRUST).is_some()
    })?;
    Ok(edited == Edited::Written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp(tag: &str) -> PathBuf {
        rule::temp(&format!("trust-{tag}"))
    }

    fn key(dir: &Path) -> String {
        spelled(&dir.to_string_lossy())
    }

    /// An account that trusts `folders`, beside one entry it does not trust.
    fn account(root: &Path, folders: &[&Path]) -> String {
        let dir = root.join("account");
        fs::create_dir_all(&dir).unwrap();
        let mut projects = Map::new();
        projects.insert("/not/trusted".into(), serde_json::json!({ TRUST: false }));
        for folder in folders {
            projects.insert(key(folder), serde_json::json!({ "allowedTools": [], TRUST: true, "lastCost": 1 }));
        }
        let cfg = serde_json::json!({ "numStartups": 3, "projects": projects, "userID": "x" });
        fs::write(dir.join(".claude.json"), serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
        dir.to_string_lossy().into_owned()
    }

    fn listed(account: &str) -> Vec<(String, ClaudeWithout)> {
        trusted_folders(account).unwrap().into_iter().map(|f| (f.folder, f.without)).collect()
    }

    #[test]
    fn a_trust_taken_back_takes_the_one_mark_and_nothing_else() {
        let root = temp("back");
        let (one, two) = (root.join("one"), root.join("two"));
        for dir in [&one, &two] {
            fs::create_dir(dir).unwrap();
        }
        let acc = account(&root, &[&one, &two]);
        let file = Path::new(&acc).join(".claude.json");
        let before = fs::read_to_string(&file).unwrap();
        assert_eq!(listed(&acc), [(key(&one), ClaudeWithout::Asks), (key(&two), ClaudeWithout::Asks)]);

        // A name that is not on the list word for word changes nothing.
        for other in [format!("{}/", key(&one)), "/not/trusted".into(), "nowhere".into(), String::new()] {
            assert_eq!(untrust_folder(&acc, &other), Ok(false), "{other}");
            assert_eq!(fs::read_to_string(&file).unwrap(), before, "{other}");
        }
        assert_eq!(untrust_folder(&acc, &key(&one)), Ok(true));
        assert_eq!(listed(&acc), [(key(&two), ClaudeWithout::Asks)]);
        // Every other key is there still, in its place.
        let mut expected: Value = serde_json::from_str(&before).unwrap();
        expected["projects"][key(&one)].as_object_mut().unwrap().shift_remove(TRUST);
        assert_eq!(fs::read_to_string(&file).unwrap(), serde_json::to_string_pretty(&expected).unwrap());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_config_that_will_not_read_is_no_empty_list() {
        let root = temp("unread");
        let acc = root.to_string_lossy().into_owned();
        let file = root.join(".claude.json");
        assert!(listed(&acc).is_empty(), "no config yet");
        assert_eq!(folder_trust(&acc, "/p"), Ok(ClaudeTrust::Asks));
        assert_eq!(untrust_folder(&acc, "/p"), Ok(false));
        assert!(!file.exists(), "and none is made");
        for text in ["{\"projects\": {", "[]"] {
            fs::write(&file, text).unwrap();
            assert!(trusted_folders(&acc).is_err() && folder_trust(&acc, "/p").is_err(), "{text}");
            assert!(untrust_folder(&acc, "/p").is_err(), "{text}");
            assert_eq!(fs::read_to_string(&file).unwrap(), text, "left as it was");
        }
        fs::write(&file, r#"{"projects": {"/p": true, "/q": {"hasTrustDialogAccepted": "yes"}}}"#).unwrap();
        assert!(listed(&acc).is_empty(), "only the CLI's own mark counts");
        let _ = fs::remove_dir_all(&root);
    }

    /// Claude Code 2.1.358 went by the marks of a `.config.json`, which are
    /// not read here: no folder is said to ask.
    #[test]
    fn an_account_with_an_older_config_is_not_known() {
        let root = temp("older");
        let one = root.join("one");
        fs::create_dir(&one).unwrap();
        let acc = account(&root, &[&one]);
        let folder = one.to_string_lossy();
        assert_eq!(folder_trust(&acc, &folder), Ok(ClaudeTrust::Own));
        fs::write(Path::new(&acc).join(".config.json"), "{}").unwrap();
        assert_eq!(folder_trust(&acc, &folder), Ok(ClaudeTrust::Unknown));
        assert_eq!(folder_trust(&acc, &root.to_string_lossy()), Ok(ClaudeTrust::Unknown));
        assert_eq!(listed(&acc), [(key(&one), ClaudeWithout::Unknown)]);
        fs::remove_file(Path::new(&acc).join(".claude.json")).unwrap();
        assert_eq!(folder_trust(&acc, &folder), Ok(ClaudeTrust::Unknown), "without the file Luna reads too");
        let _ = fs::remove_dir_all(&root);
    }

    /// Run again with the variable set, which must not reach the other tests
    /// of this process.
    #[test]
    fn a_luna_started_as_sandboxed_does_not_know() {
        const NAME: &str = "claude::trust::tests::a_luna_started_as_sandboxed_does_not_know";
        if std::env::var_os("CLAUDE_CODE_SANDBOXED").is_none() {
            let again = std::process::Command::new(std::env::current_exe().unwrap())
                .args([NAME, "--exact", "--nocapture"])
                .env("CLAUDE_CODE_SANDBOXED", "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&again.stdout);
            assert!(again.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let root = temp("sandboxed");
        let one = root.join("one");
        fs::create_dir(&one).unwrap();
        let acc = account(&root, &[&one]);
        assert_eq!(folder_trust(&acc, &one.to_string_lossy()), Ok(ClaudeTrust::Unknown));
        assert_eq!(folder_trust(&acc, &root.to_string_lossy()), Ok(ClaudeTrust::Unknown));
        assert_eq!(listed(&acc), [(key(&one), ClaudeWithout::Unknown)]);
        let _ = fs::remove_dir_all(&root);
    }

    /// A worktree goes by the name its `.git` file has for the main checkout,
    /// a link's included (`by-link` in rule.rs).
    #[test]
    fn a_links_name_is_in_use_where_worktrees_may_go_by_it() {
        let root = temp("by-link");
        for dir in ["plain", "repo/.git/worktrees/wt", "bare.git/worktrees/wt"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for (dir, expected) in [("plain", ClaudeWithout::Unused), ("repo", ClaudeWithout::Unknown), ("bare.git", ClaudeWithout::Unknown)] {
            let link = root.join(format!("{dir}-link"));
            crate::checkout::link_dir(&link, &root.join(dir).components().collect::<PathBuf>());
            assert_eq!(without(&key(&link), &Marks::new([key(&link)])), expected, "{dir}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_trust_is_not_taken_back_through_a_link() {
        let root = temp("link");
        let one = root.join("one");
        let acc = account(&root, &[&one]);
        let file = Path::new(&acc).join(".claude.json");
        let target = root.join("elsewhere.json");
        fs::rename(&file, &target).unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        let before = fs::read_to_string(&target).unwrap();
        assert!(untrust_folder(&acc, &key(&one)).unwrap_err().contains("link"));
        assert_eq!(fs::read_to_string(&target).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    /// The tick in New chat is kept under the name the CLI looks for: a
    /// link's target, the drive's letter as it was given.
    #[test]
    fn a_ticked_folder_is_marked_where_the_cli_looks() {
        let root = temp("tick");
        let (real, link) = (root.join("real"), root.join("link"));
        fs::create_dir(&real).unwrap();
        crate::checkout::link_dir(&link, &real);
        let acc = account(&root, &[]);
        let link = link.to_string_lossy();
        assert_eq!(folder_trust(&acc, &link), Ok(ClaudeTrust::Asks));
        trust_folder(&acc, &link).unwrap();
        let Place::At(marked_as) = rule::real(&key(&real)) else { panic!("{}", real.display()) };
        assert_eq!(marked(&acc).unwrap(), [marked_as]);
        assert_eq!(folder_trust(&acc, &link), Ok(ClaudeTrust::Own));
        #[cfg(windows)]
        {
            let other = |s: &str| if s.starts_with(char::is_uppercase) { s.to_lowercase() } else { s.to_uppercase() };
            let real = key(&real);
            let real = format!("{}{}", other(&real[..1]), &real[1..]);
            assert_eq!(folder_trust(&acc, &real), Ok(ClaudeTrust::Unknown));
            trust_folder(&acc, &real).unwrap();
            assert!(marked(&acc).unwrap().contains(&real));
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Marks that no start of the CLI ever goes by, and those Luna does not
    /// look at: a share would be connected to as the person.
    #[test]
    fn a_name_the_cli_does_not_use_is_told_from_one_not_looked_at() {
        let root = temp("names");
        let (real, link) = (root.join("real"), root.join("link"));
        fs::create_dir(&real).unwrap();
        crate::checkout::link_dir(&link, &real);
        let (real, link) = (key(&real), key(&link));
        let marks = Marks::new([real.clone(), link.clone()]);
        let mut unused = vec![link, format!("{real}/"), "relative/p".into(), "/p/../q".into()];
        let mut unknown = vec![format!("{real}/gone")];
        if cfg!(windows) {
            unused.extend([real.replace('/', "\\"), real[..2].to_owned()]);
            unknown.extend(["//host.invalid/share/p", r"\\host.invalid\share\p", "//?/C:/p"].map(str::to_owned));
        } else {
            unknown.push("/net/host.invalid/p".into());
        }
        for name in unused {
            assert_eq!(without(&name, &marks), ClaudeWithout::Unused, "{name}");
        }
        for name in unknown {
            assert_eq!(without(&name, &marks), ClaudeWithout::Unknown, "{name}");
            let alone = Marks::new([name.clone()]);
            assert_eq!(without(&name, &alone), ClaudeWithout::Asks, "nothing else is marked: {name}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_look_that_hangs_holds_up_no_answer() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let said = in_time(3, Duration::from_millis(300), move |at| {
            if at == 1 {
                let _ = wait.recv();
            }
            at
        });
        assert_eq!(said, [Some(0), None, None]);
        drop(go);
    }

    #[test]
    fn a_folder_is_spelled_as_the_cli_spells_it() {
        #[cfg(windows)]
        for (given, name) in [
            (r"e:\Projects\App", "e:/Projects/App"),
            (r"E:\Projects\App\", "E:/Projects/App"),
            ("E:/Projects/App", "E:/Projects/App"),
            (r"C:\", "C:/"),
        ] {
            assert_eq!(spelled(given), name);
        }
        #[cfg(not(windows))]
        for (given, name) in [("/projects/app/", "/projects/app"), ("/", "/")] {
            assert_eq!(spelled(given), name);
        }
    }
}
