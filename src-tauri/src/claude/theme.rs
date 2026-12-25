//! Claude Code on This PC under Windows in Luna's light or dark. With `theme`
//! at `auto` the CLI asks the terminal for its background, a query the ConPTY
//! keeps to itself, and so it is dark whatever Luna shows. What it does
//! follow while it runs is a custom theme's file (docs/cli-compatibility.md),
//! so Luna keeps one of its own in the account, `themes/luna.json`, naming
//! nothing but the CLI's own light or dark, and a chat's `--settings` names
//! that theme (ADR-0030's amendment of 2026-12-24).
//!
//! Only where the account's theme is `auto`, or this very theme, which Enter
//! in the CLI's `/theme` list writes there: any other is the person's choice,
//! and so is what they pick with `/theme` in the chat, which the CLI puts
//! before the file. Written before a chat starts and as Luna turns from light
//! to dark or back, for the accounts whose chats were given it; never through
//! a link, and never over a file of that name that is not Luna's (`is_ours`).
//! The file stays when it is no longer used: a chat still running may be
//! drawn by it.

use crate::applied::{Applied, Item};
use crate::held::Dir;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

const FOLDER: &str = "themes";
const FILE: &str = "luna.json";

/// The theme of `FILE`, as Claude Code's `theme` setting names it.
pub(crate) const THEME: &str = "custom:luna";

/// Far above the file Luna writes: a larger one is not Luna's.
const FILE_MAX: u64 = 4096;

/// What `FILE` holds: a name for the CLI's list and one of its own two
/// themes, no color of Luna's.
fn contents(dark: bool) -> Value {
    json!({ "name": "Luna", "base": if dark { "dark" } else { "light" }, "overrides": {} })
}

/// Which of its two contents a file of Luna's holds; None for any other,
/// one the person made or changed.
fn is_ours(bytes: &[u8]) -> Option<bool> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    [false, true].into_iter().find(|&dark| value == contents(dark))
}

/// Whether the account's own theme is `auto` or Luna's, by its exact name,
/// and a chat in `folder` (none: "") gets it: no project's or managed file
/// says another. The CLI keeps the theme in `settings.json`; an older one
/// kept it in `.claude.json`, which counts where `settings.json` has none.
/// Err where one of them cannot be read now, and so may say anything.
fn follows(account_path: &str, folder: &str, managed: &Path) -> Result<bool, String> {
    use super::defaults::{read_settings_checked, settings_of};
    let unread = || "a settings file it goes by cannot be read now".to_owned();
    let ours = |t: &str| t == "auto" || t == THEME;
    let theme = |v: &Value| v.get("theme").and_then(Value::as_str).map(str::to_owned);
    let files = settings_of(account_path, folder, managed).ok_or_else(unread)?;
    let settings = read_settings_checked(&Path::new(account_path).join("settings.json")).map_err(|()| unread())?;
    let own = match settings.as_ref().and_then(theme) {
        Some(own) => Some(own),
        None => {
            let older = super::config::read_for_write(&super::config::config_file(account_path)?)?;
            older.and_then(|m| m.get("theme").and_then(Value::as_str).map(str::to_owned))
        }
    };
    let in_force = files.iter().rev().find_map(theme);
    Ok(own.as_deref().is_some_and(ours) && in_force.as_deref().is_none_or(ours))
}

/// Luna's file in the account as `dark` has it, written where it says
/// another; with None, only looked at. Err, and nothing written, where
/// `themes` or the file is a link or no plain entry, the file is not Luna's,
/// or the write failed, the file then being as it was. The folder is held
/// open meanwhile (held.rs), so nothing put in its place is written into.
fn put(account_path: &str, dark: Option<bool>) -> Result<(), String> {
    put_by(account_path, dark, write)
}

/// `put` with its `write`. On Windows the CLI reading the file, or another
/// chat's start writing it, can refuse a write or a look for a moment: tried
/// again after `AT_ONCE`, and at the end the file is looked at once more, as
/// the other writer may have made it right.
fn put_by(account_path: &str, dark: Option<bool>, write: impl Fn(&Dir, bool) -> Result<(), String>) -> Result<(), String> {
    let said = |e: std::io::Error| e.to_string();
    let account = Dir::open_itself(Path::new(account_path)).map_err(said)?;
    let Some(themes) = account.child_dir(FOLDER, dark.is_some()).map_err(said)? else { return Ok(()) };
    let mut refused = String::new();
    for last in [false, false, true] {
        match (look(&themes), dark) {
            (Ok(there), _) if dark.is_none() || there == dark => return Ok(()),
            (Ok(_), Some(dark)) if !last => match write(&themes, dark) {
                Ok(()) => return Ok(()),
                Err(e) => refused = e,
            },
            (Ok(_), _) => {}
            (Err(e), _) => refused = e,
        }
        if !last {
            std::thread::sleep(AT_ONCE);
        }
    }
    Err(refused)
}

const AT_ONCE: Duration = Duration::from_millis(50);

/// What the file in `themes` says; None where there is none, Err where it is
/// not Luna's.
fn look(themes: &Dir) -> Result<Option<bool>, String> {
    let said = |e: std::io::Error| e.to_string();
    let Some(file) = themes.open_file(FILE).map_err(said)? else { return Ok(None) };
    let mut bytes = Vec::new();
    file.take(FILE_MAX + 1).read_to_end(&mut bytes).map_err(said)?;
    let whole = Some(&bytes).filter(|b| b.len() as u64 <= FILE_MAX);
    whole.and_then(|b| is_ours(b)).map(Some).ok_or_else(|| format!("{FOLDER}/{FILE} is not Luna's: left alone"))
}

/// Puts a new file in the old one's place. It has the folder's access, as
/// what the CLI makes there. A temp file left by a Luna stopped in the middle
/// goes first, once it is old enough to be nobody's.
fn write(themes: &Dir, dark: bool) -> Result<(), String> {
    let said = |e: std::io::Error| e.to_string();
    let _ = themes.sweep_temps(FILE);
    let temp = format!("{FILE}.{}.luna-tmp", crate::secret::random_hex(8));
    let mut file = themes.create_new(&temp, false).map_err(said)?;
    // Synced: a file cut short by a power loss would read as not Luna's.
    let wrote = file.write_all(contents(dark).to_string().as_bytes()).and_then(|()| file.sync_all());
    wrote.and_then(|()| themes.rename(themes, &file, &temp, FILE, true)).map_err(|e| {
        themes.remove_file(&file, &temp);
        said(e)
    })
}

/// What the window shows, and the accounts whose chats were given Luna's
/// theme since this core began.
struct Follow {
    /// 0 until the window has said, else `code`.
    shown: AtomicU8,
    given: Mutex<BTreeSet<String>>,
}

fn code(dark: bool) -> u8 {
    1 + u8::from(dark)
}

impl Follow {
    const fn new() -> Self {
        Self { shown: AtomicU8::new(0), given: Mutex::new(BTreeSet::new()) }
    }

    /// The account's file as the window is now. Looked at again after each
    /// write: of a chat's start and a change of theme writing at once,
    /// whichever writes last has the theme of now.
    fn bring(&self, account_path: &str) -> Result<(), String> {
        loop {
            let shown = self.shown.load(Ordering::SeqCst);
            put(account_path, (shown != 0).then_some(shown == code(true)))?;
            if self.shown.load(Ordering::SeqCst) == shown {
                return Ok(());
            }
        }
    }

    /// `before_chat`, None where the theme is not Luna's to follow. The
    /// account is among the `given` before the window's theme is read, so a
    /// change this misses finds it there; also where its settings cannot be
    /// read now, as they may name Luna's theme themselves.
    fn before_chat(&self, account_path: &str, folder: &str, managed: &Path) -> Option<Result<(), String>> {
        let follows = follows(account_path, folder, managed);
        if follows == Ok(false) {
            return None;
        }
        self.given.lock().unwrap_or_else(|e| e.into_inner()).insert(account_path.to_owned());
        Some(follows.and_then(|_| self.bring(account_path)))
    }

    /// Takes what the window shows; whether that is news.
    fn turn(&self, dark: bool) -> bool {
        self.shown.swap(code(dark), Ordering::SeqCst) != code(dark)
    }

    fn given(&self) -> BTreeSet<String> {
        self.given.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The file of one of the `given`, while a CLI runs on the account
    /// (`in_use`) and its theme is still one to follow. What cannot be read
    /// or written now is tried again after each of `waits`, then given up
    /// with a line in the log. A newer change ends it, having its own.
    fn rewrite(&self, account_path: &str, in_use: impl Fn(&str) -> bool, managed: &Path, waits: &[Duration]) {
        let shown = self.shown.load(Ordering::SeqCst);
        let mut waits = waits.iter();
        while in_use(account_path) {
            let done = follows(account_path, "", managed).and_then(|yes| if yes { self.bring(account_path) } else { Ok(()) });
            let Err(e) = done else { return };
            if self.shown.load(Ordering::SeqCst) != shown {
                return;
            }
            let Some(wait) = waits.next() else {
                return crate::log::warn("claude-theme", &format!("{account_path}: its chats keep the colors they have: {e}"));
            };
            std::thread::sleep(*wait);
        }
    }
}

/// How long after a change what refused it may still let go.
const LATER: [Duration; 4] = [Duration::from_millis(250), Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(10)];

/// The longest a chat's start waits for the account's folder, which may be
/// on a drive that does not answer.
const START_WAIT: Duration = Duration::from_secs(2);

/// What `work` gives within `wait`, on a thread of its own that goes on
/// after it; None where it is late.
fn within<T: Send + 'static>(wait: Duration, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || tell.send(work()));
    told.recv_timeout(wait).ok()
}

static HERE: Follow = Follow::new();

/// `follow_theme`: the window shows light or dark, said as a core comes up
/// and at each change. Comes in order with the keystrokes, on their thread,
/// so the files are written on others, one an account: none waits for a
/// folder that does not answer but its own.
pub(crate) fn follow_theme(dark: bool) {
    if cfg!(windows) && HERE.turn(dark) {
        for account_path in HERE.given() {
            let in_use = |a: &str| crate::pty::manager().account_in_use(a);
            std::thread::spawn(move || HERE.rewrite(&account_path, in_use, &super::defaults::managed_dir(), &LATER));
        }
    }
}

/// Before a Claude Code chat starts in `folder`: Luna's theme file made
/// right, and whether the chat's `--settings` is to name it (`THEME`), with
/// what to say of it in the ledger. Neither where the theme is not Luna's to
/// follow; not named, with why, where the file could not be had, or not
/// within `START_WAIT`. The chat starts all the same. Before the window has
/// said what it shows, nothing is written, and the file comes as soon as it
/// has: the CLI takes it up then.
pub(crate) fn before_chat(account_path: &str, folder: &str) -> (bool, Option<Applied>) {
    if !cfg!(windows) {
        return (false, None);
    }
    let (account, folder) = (account_path.to_owned(), folder.to_owned());
    told(account_path, within(START_WAIT, move || HERE.before_chat(&account, &folder, &super::defaults::managed_dir())))
}

/// `before_chat`'s answer for what came of `Follow::before_chat`, itself None
/// where it was late.
fn told(account_path: &str, had: Option<Option<Result<(), String>>>) -> (bool, Option<Applied>) {
    let late = || Some(Err(format!("the account's folder did not answer within {} s", START_WAIT.as_secs())));
    match had.unwrap_or_else(late) {
        None => (false, None),
        Some(Ok(())) => {
            (true, Some(Item::ClaudeTheme.with(format!("theme: {THEME} in --settings, kept in {FOLDER}/{FILE} of the account"))))
        }
        Some(Err(e)) => {
            crate::log::warn("claude-theme", &format!("{account_path}: the chat starts without Luna's theme: {e}"));
            (false, Some(Item::ClaudeTheme.with(format!("not given: {e}"))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct Account(PathBuf);

    impl Account {
        /// An account whose theme is `auto`, and no managed settings.
        fn new(tag: &str) -> Account {
            let d = std::env::temp_dir().join(format!("luna-claude-theme-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("acc")).unwrap();
            let account = Account(d);
            account.settings(r#"{"theme":"auto"}"#);
            account
        }
        fn dir(&self) -> PathBuf {
            self.0.join("acc")
        }
        fn path(&self) -> String {
            self.dir().to_string_lossy().into_owned()
        }
        fn file(&self) -> PathBuf {
            self.dir().join(FOLDER).join(FILE)
        }
        fn settings(&self, text: &str) {
            fs::write(self.dir().join("settings.json"), text).unwrap();
        }
        fn managed(&self) -> PathBuf {
            self.0.join("managed")
        }
        fn starts(&self, follow: &Follow) -> Option<Result<(), String>> {
            follow.before_chat(&self.path(), "", &self.managed())
        }
        /// What a change of theme does for the account while a chat runs.
        fn turned(&self, follow: &Follow) {
            follow.rewrite(&self.path(), |_| true, &self.managed(), &[]);
        }
        /// The base the file names; None where there is no file.
        fn base(&self) -> Option<String> {
            let v: Value = serde_json::from_slice(&fs::read(self.file()).ok()?).unwrap();
            Some(v["base"].as_str().unwrap().to_owned())
        }
        /// Everything in `themes`, so no temp file is left unseen.
        fn themes(&self) -> Vec<String> {
            let Ok(entries) = fs::read_dir(self.dir().join(FOLDER)) else { return vec![] };
            entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
        }
    }

    impl Drop for Account {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn showing(dark: bool) -> Follow {
        let follow = Follow::new();
        assert!(follow.turn(dark));
        follow
    }

    /// A link to the folder `to`: a junction on Windows, which needs no right.
    fn link_dir(to: &Path, at: &Path) {
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, at).unwrap();
    }

    #[test]
    fn a_start_writes_the_theme_shown_and_each_change_after_it() {
        let a = Account::new("turns");
        let follow = showing(false);
        assert_eq!(a.starts(&follow), Some(Ok(())));
        assert_eq!(a.base().as_deref(), Some("light"));
        for (dark, base) in [(true, "dark"), (false, "light")] {
            assert!(follow.turn(dark));
            a.turned(&follow);
            assert_eq!(a.base().as_deref(), Some(base));
        }
        assert!(!follow.turn(false), "the same again is no change");
        assert_eq!(a.themes(), [FILE], "no temp file left");
        // No chat of it runs any more.
        follow.turn(true);
        follow.rewrite(&a.path(), |_| false, &a.managed(), &[]);
        assert_eq!(a.base().as_deref(), Some("light"));
    }

    #[test]
    fn before_the_window_has_said_nothing_is_written_and_the_file_comes_after() {
        let a = Account::new("untold");
        let follow = Follow::new();
        assert_eq!(a.starts(&follow), Some(Ok(())));
        assert!(!a.dir().join(FOLDER).exists());
        assert!(follow.given().contains(&a.path()));
        follow.turn(false);
        a.turned(&follow);
        assert_eq!(a.base().as_deref(), Some("light"));
    }

    /// Only the account's own `auto` or Luna's theme, and only where nothing
    /// above it says another; an account that never named one is at neither.
    #[test]
    fn only_an_account_at_auto_or_lunas_theme_gets_the_file() {
        let a = Account::new("auto");
        let follow = showing(false);
        for theme in ["dark", "custom:luna2", "custom:Luna", "custom:luna ", "luna", "Auto"] {
            a.settings(&json!({ "theme": theme }).to_string());
            assert_eq!(a.starts(&follow), None, "{theme}");
        }
        for text in [r#"{"theme":true}"#, "{}"] {
            a.settings(text);
            assert_eq!(a.starts(&follow), None, "{text}");
        }
        assert!(follow.given().is_empty());
        // The older place, and settings.json over it.
        fs::write(a.dir().join(".claude.json"), r#"{"theme":"auto"}"#).unwrap();
        a.settings(r#"{"theme":"light"}"#);
        assert_eq!(a.starts(&follow), None);
        assert!(!a.dir().join(FOLDER).exists());
        a.settings("{}");
        assert_eq!(a.starts(&follow), Some(Ok(())));
        assert_eq!(a.base().as_deref(), Some("light"));
        // A project's own theme, and a managed one.
        let project = a.0.join("project");
        fs::create_dir_all(project.join(".claude")).unwrap();
        fs::write(project.join(".claude").join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(follow.before_chat(&a.path(), &project.to_string_lossy(), &a.managed()), None);
        fs::create_dir_all(a.managed()).unwrap();
        fs::write(a.managed().join("managed-settings.json"), r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(a.starts(&follow), None);
        // Luna's own above the account's is no other theme.
        fs::write(a.managed().join("managed-settings.json"), r#"{"theme":"custom:luna"}"#).unwrap();
        assert_eq!(a.starts(&follow), Some(Ok(())));
    }

    /// Enter on Luna's theme in the CLI's `/theme` list writes its name into
    /// settings.json: the account's chats follow on, those to come too.
    #[test]
    fn an_account_at_lunas_theme_follows_too() {
        let a = Account::new("named");
        let follow = showing(false);
        assert_eq!(a.starts(&follow), Some(Ok(())));
        a.settings(r#"{"theme":"custom:luna"}"#);
        follow.turn(true);
        a.turned(&follow);
        assert_eq!(a.base().as_deref(), Some("dark"));
        follow.turn(false);
        assert_eq!(a.starts(&follow), Some(Ok(())));
        assert_eq!(a.base().as_deref(), Some("light"));
    }

    /// Settings caught as something writes them may say anything: a start
    /// goes without the theme, a change is made once they read.
    #[test]
    fn settings_that_do_not_read_now_are_read_again() {
        let a = Account::new("unread");
        let follow = showing(false);
        for (file, text) in [("settings.json", "{ not json"), (".claude.json", "{ not json")] {
            a.settings("{}");
            fs::write(a.dir().join(file), text).unwrap();
            assert!(a.starts(&follow).unwrap().is_err(), "{file}");
        }
        assert!(!a.dir().join(FOLDER).exists());
        assert!(follow.given().contains(&a.path()));
        a.settings("{ not json");
        std::thread::scope(|s| {
            s.spawn(|| follow.rewrite(&a.path(), |_| true, &a.managed(), &[Duration::from_millis(20); 500]));
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(a.base(), None);
            a.settings(r#"{"theme":"auto"}"#);
        });
        assert_eq!(a.base().as_deref(), Some("light"));
    }

    /// What the person picks with `/theme` is written into settings.json: the
    /// file is left from then on, not taken away from the chats drawn by it.
    #[test]
    fn once_another_theme_is_picked_the_file_stays_as_it_is() {
        let a = Account::new("picked");
        let follow = showing(false);
        assert_eq!(a.starts(&follow), Some(Ok(())));
        a.settings(r#"{"theme":"light-daltonized"}"#);
        follow.turn(true);
        a.turned(&follow);
        assert_eq!(a.base().as_deref(), Some("light"));
    }

    #[test]
    fn a_file_that_is_not_lunas_is_left_alone_and_not_named() {
        let a = Account::new("foreign");
        fs::create_dir_all(a.dir().join(FOLDER)).unwrap();
        let own = r##"{"name":"Luna","base":"dark","overrides":{"text":"#fff"}}"##;
        let long = format!("{}{}", contents(true), " ".repeat(FILE_MAX as usize));
        for text in [own, "", "{", "[]", &format!("{long}x")] {
            fs::write(a.file(), text).unwrap();
            let follow = showing(false);
            assert!(a.starts(&follow).unwrap().is_err(), "{text:.40}");
            follow.turn(true);
            a.turned(&follow);
            assert_eq!(fs::read_to_string(a.file()).unwrap(), text);
            assert_eq!(a.themes(), [FILE]);
        }
    }

    /// `themes` led elsewhere: refused, told or not yet, and nothing is made
    /// or changed where it leads.
    #[test]
    fn a_linked_themes_folder_is_not_written_through() {
        let a = Account::new("link-dir");
        let elsewhere = a.0.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        link_dir(&elsewhere, &a.dir().join(FOLDER));
        assert!(a.starts(&Follow::new()).unwrap().is_err());
        assert!(a.starts(&showing(false)).unwrap().is_err());
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        // Even Luna's own file there.
        fs::write(elsewhere.join(FILE), contents(true).to_string()).unwrap();
        assert!(a.starts(&showing(false)).unwrap().is_err());
        assert_eq!(fs::read_to_string(elsewhere.join(FILE)).unwrap(), contents(true).to_string());
        // The account itself a link: no account of Luna's.
        let at = a.0.join("linked-account");
        link_dir(&a.dir(), &at);
        assert!(put(&at.to_string_lossy(), Some(false)).is_err());
    }

    /// Something other than a plain file at the name; a link, where the
    /// machine lets the test make one.
    #[test]
    fn a_link_or_a_folder_at_the_files_name_is_refused() {
        let a = Account::new("link-file");
        fs::create_dir_all(a.file()).unwrap();
        assert!(a.starts(&showing(false)).unwrap().is_err());
        assert!(a.file().is_dir());
        fs::remove_dir(a.file()).unwrap();
        let target = a.0.join("target.json");
        fs::write(&target, contents(true).to_string()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, a.file()).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(&target, a.file()).is_err() {
            return;
        }
        assert!(a.starts(&showing(false)).unwrap().is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), contents(true).to_string());
        assert!(crate::boundary::is_link(&fs::symlink_metadata(a.file()).unwrap()));
    }

    /// A write refused leaves the file as it was and no temp file, and is an
    /// error the start goes on without; an account that is gone is not made
    /// again.
    #[test]
    fn a_failed_write_leaves_everything_as_it_was() {
        let a = Account::new("refused");
        assert_eq!(a.starts(&showing(true)), Some(Ok(())));
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Held as another program may hold it: read, not replaced.
            let held = fs::OpenOptions::new().read(true).share_mode(1).open(a.file()).unwrap();
            assert!(a.starts(&showing(false)).unwrap().is_err());
            assert_eq!(a.themes(), [FILE]);
            assert_eq!(a.base().as_deref(), Some("dark"));
            // Let go in time, a change is still made.
            let follow = showing(false);
            std::thread::scope(|s| {
                s.spawn(|| follow.rewrite(&a.path(), |_| true, &a.managed(), &[Duration::from_millis(20); 500]));
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!(a.base().as_deref(), Some("dark"));
                drop(held);
            });
            assert_eq!(a.themes(), [FILE]);
            assert_eq!(a.base().as_deref(), Some("light"));
        }
        fs::remove_dir_all(a.dir()).unwrap();
        assert!(put(&a.path(), Some(false)).is_err());
        assert!(!a.dir().exists());
    }

    /// A write refused is tried again, and is no failure where another writer
    /// has made the file right meanwhile.
    #[test]
    fn a_refused_write_is_done_where_the_file_is_right_after_it() {
        let a = Account::new("again");
        let tries = std::cell::Cell::new(0);
        let by = |works_at: u32, other: Option<bool>| {
            tries.set(0);
            put_by(&a.path(), Some(false), |themes, dark| {
                tries.set(tries.get() + 1);
                if let Some(other) = other {
                    write(themes, other).unwrap();
                }
                if tries.get() == works_at {
                    write(themes, dark)
                } else {
                    Err("refused".into())
                }
            })
        };
        assert!(by(0, None).is_err());
        assert_eq!((tries.get(), a.base()), (2, None));
        assert!(by(0, Some(true)).is_err(), "made another");
        assert_eq!(by(0, Some(false)), Ok(()));
        assert_eq!(tries.get(), 1);
        fs::remove_file(a.file()).unwrap();
        assert_eq!(by(2, None), Ok(()));
        assert_eq!(a.base().as_deref(), Some("light"));
    }

    /// A temp file of a Luna stopped in the middle goes with the next write;
    /// one that may still be written, and anything else, stays.
    #[test]
    fn an_old_temp_file_goes_with_the_next_write() {
        let a = Account::new("temps");
        let themes = a.dir().join(FOLDER);
        fs::create_dir_all(&themes).unwrap();
        let (old, new, other) = ("luna.json.0123456789abcdef.luna-tmp", "luna.json.fedcba9876543210.luna-tmp", "mine.json");
        let aged = fs::FileTimes::new().set_modified(std::time::SystemTime::now() - Duration::from_secs(3600));
        for (name, aged) in [(old, Some(aged)), (new, None), (other, Some(aged))] {
            let file = fs::File::create(themes.join(name)).unwrap();
            if let Some(aged) = aged {
                file.set_times(aged).unwrap();
            }
        }
        assert_eq!(a.starts(&showing(false)), Some(Ok(())));
        let mut there = a.themes();
        there.sort();
        assert_eq!(there, [FILE, new, other]);
    }

    /// A folder that does not answer holds a start up for the limit alone.
    #[test]
    fn a_start_does_not_wait_for_a_folder_that_does_not_answer() {
        let (answer, never) = mpsc::channel::<()>();
        let had = within(Duration::from_millis(50), move || {
            let _ = never.recv();
            Some(Ok(()))
        });
        assert_eq!(had, None);
        drop(answer);
        let (named, said) = told("acc", had);
        assert!(!named);
        assert_eq!(said.unwrap().value, "not given: the account's folder did not answer within 2 s");
        assert!(told("acc", within(Duration::from_secs(10), || Some(Ok(())))).0);
        assert_eq!(within(Duration::from_secs(10), || None::<Result<(), String>>), Some(None));
    }

    /// The whole way on Windows: the window's word, on a thread of its own,
    /// for an account one of Luna's CLIs runs on.
    #[cfg(windows)]
    #[test]
    fn the_windows_word_reaches_an_account_in_use() {
        let a = Account::new("word");
        assert!(before_chat(&a.path(), "").0);
        let running = crate::account_use::running_on(&a.path());
        for (dark, base) in [(true, "dark"), (false, "light"), (true, "dark")] {
            follow_theme(dark);
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while a.base().as_deref() != Some(base) {
                assert!(std::time::Instant::now() < until, "never {base}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        drop(running);
    }

    /// A chat's start and changes of theme at once: the file ends as the
    /// window does.
    #[test]
    fn writers_at_once_end_with_the_theme_of_now() {
        let a = Account::new("race");
        let follow = showing(false);
        assert_eq!(a.starts(&follow), Some(Ok(())));
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    for _ in 0..10 {
                        // One refused by another's rename is not the last.
                        while a.starts(&follow).unwrap().is_err() {}
                    }
                });
            }
            for i in 0..15 {
                follow.turn(i % 2 == 0);
                a.turned(&follow);
            }
        });
        assert_eq!(a.starts(&follow), Some(Ok(())));
        assert_eq!(a.base().as_deref(), Some("dark"));
        assert_eq!(a.themes(), [FILE]);
    }
}
