//! A process that has never read its `settings.json`. `get` answers with the
//! defaults then, which are nobody's choice: no account blocked, no skill
//! kept from a role, the accounts looked for in the default folder. So
//! nothing starts (`crate::starts`), no account is listed or resolved
//! (`accounts::accounts_root`) and the library writes nothing (`library`
//! `lock_or`) until the file reads.
//!
//! One read is enough for the life of the process: a file that breaks or goes
//! later leaves what was read last in force. No file at the first look is a
//! first run, read as the defaults. One that did not read and then went is
//! not: what it said was never known, so the defaults wait for the person's
//! word (`start_with_defaults`), in the next process too, which a marker beside
//! the file tells (`mark`). `settings.rs` `look` keeps what is known.

use super::{absent, cached, file, look, Seen, Settings};
pub use luna_window::dto::SettingsUnread as Unread;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What everything refused over it says first.
pub const UNREAD: &str = "Luna's settings cannot be read";

/// The file and why it does not read, sent each time that changes; null once
/// it reads.
const EVENT: &str = "settings://unread";

/// How long a core waits for the file as it starts: another program may be
/// in the middle of writing it, which is no news for anybody.
const FIRST_READ: Duration = Duration::from_millis(1500);
const AGAIN: Duration = Duration::from_millis(100);
/// How often it is read again from then on.
const LOOK: Duration = Duration::from_secs(1);

/// Why the settings were never read by this process, the file named; None once
/// they were. Reads the file until then, so a repaired one counts at once.
/// Takes the settings cache's lock and no other of Luna's state, so it may be
/// asked under any lock.
pub fn unread() -> Option<String> {
    // A test with no file of its own shares one with every other, which one of
    // them may be replacing as this reads.
    #[cfg(test)]
    crate::library::test_data_dir()?;
    let mut c = cached();
    if c.2 == Seen::Read {
        return None;
    }
    look(&mut c, &file()).err()
}

/// Why a file that did not read and is not there any more is not a first run.
pub(super) fn gone(path: &Path) -> String {
    format!("{} could not be read, and now it is gone. Put it back, or choose Start with the defaults in Luna's window", path.display())
}

/// Beside a settings file that did not read, until it does or the person starts
/// with the defaults: the next process, finding no file, knows by it that this
/// is no first run.
const MARKER: &str = "settings.unread";
const MARKER_SAYS: &str = "Luna could not read settings.json, which was beside this file. Luna removes this file once it reads the \
                           settings, or once you choose Start with the defaults.\n";

fn marker() -> Option<PathBuf> {
    // As in `unread`: a folder the tests share says nothing about one of them.
    #[cfg(test)]
    crate::library::test_data_dir()?;
    Some(file().with_file_name(MARKER))
}

/// Whether the marker is there; one that cannot be looked at is.
pub(super) fn marked() -> bool {
    marker().is_some_and(|m| !absent(&m))
}

/// Leaves the marker. Without it, only the next process misses out: this one
/// knows, and tries again at its next look.
pub(super) fn mark() {
    if let Some(m) = marker().filter(|m| absent(m)) {
        told_once(crate::secret::write_private_synced(&m, MARKER_SAYS.as_bytes()), &m);
    }
}

/// Takes the marker away. One that stays closes nothing here: it counts only
/// where there is no file, and there the person is asked again.
pub(super) fn unmark() {
    if let Some(m) = marker().filter(|m| !absent(m)) {
        told_once(std::fs::remove_file(&m), &m);
    }
}

fn told_once(done: std::io::Result<()>, marker: &Path) {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if let Err(e) = done {
        if !TOLD.swap(true, Ordering::Relaxed) {
            crate::log::warn("settings", &format!("cannot change {}: {e}", marker.display()));
        }
    }
}

/// `get`, for what the defaults must not stand in for: an error in a process
/// that has never read the file.
pub fn known() -> Result<Settings, String> {
    match unread() {
        None => Ok(super::get()),
        Some(why) => Err(format!("{UNREAD}. {why}")),
    }
}

/// The window's question, and its Try again.
pub fn settings_unread() -> Option<Unread> {
    let path = file();
    unread().map(|why| Unread { gone: absent(&path), path: path.to_string_lossy().into_owned(), why })
}

/// The person's word, from the window, that a file which did not read and is
/// gone counts as none: the defaults from here on. Refused while there is a
/// file, which may say something still.
pub fn start_with_defaults() -> Result<(), String> {
    let path = file();
    let mut c = cached();
    if c.2 == Seen::Read {
        return Ok(());
    }
    if !absent(&path) {
        return Err(format!("{} is there again", path.display()));
    }
    crate::log::warn("settings", &format!("{} is gone unread; starting with the defaults, as the person chose", path.display()));
    unmark();
    c.2 = Seen::Read;
    Ok(())
}

/// As the core starts, before anything of the last one is taken up: whether the
/// settings read within `FIRST_READ`.
pub(crate) fn first_read() -> bool {
    // A program that saves by deleting the file and renaming another into its
    // place leaves none for a moment, which is no first run.
    if absent(&file()) {
        std::thread::sleep(AGAIN);
    }
    settled(FIRST_READ, AGAIN)
}

fn settled(within: Duration, again: Duration) -> bool {
    let until = Instant::now() + within;
    while unread().is_some() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(again);
    }
    true
}

/// Looks until the file reads, on a thread of its own: tells the window, then
/// runs `then`, what the core left undone as it started.
pub(crate) fn watch(then: impl FnOnce() + Send + 'static) {
    let tell = |now: Option<&Unread>| crate::emit::to_ui(EVENT, now);
    let spawned = std::thread::Builder::new().name("luna-settings".into()).spawn(move || watching(LOOK, tell, then));
    if let Err(e) = spawned {
        crate::log::error("settings", &format!("cannot watch the settings file: {e}"));
    }
}

fn watching(every: Duration, tell: impl Fn(Option<&Unread>), then: impl FnOnce()) {
    let mut last = None;
    while let Some(now) = settings_unread() {
        if last.as_ref() != Some(&now) {
            crate::log::error("settings", &format!("{UNREAD}, so nothing starts. {}", now.why));
            tell(Some(&now));
            last = Some(now);
        }
        std::thread::sleep(every);
    }
    crate::log::info("settings", "the settings are known now; starting work again");
    tell(None);
    then();
}

/// Settings of a test's own, in a data folder of its thread's until dropped,
/// never read by it so far.
#[cfg(test)]
pub(crate) struct OwnSettings {
    pub dir: PathBuf,
    _data: crate::library::TestData,
}

#[cfg(test)]
impl OwnSettings {
    /// What is left of a file whose write was cut short.
    pub const CUT: &'static str = r#"{"maxHelpers": 3, "agentBlockedAccounts": ["claude/clo"#;

    /// `text` in the file, or no file.
    pub fn new(name: &str, text: Option<&str>) -> OwnSettings {
        let dir = std::env::temp_dir().join(format!("luna-unread-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let own = OwnSettings { _data: crate::library::TestData::at(&dir), dir };
        super::forget_for_test();
        if let Some(text) = text {
            own.write(text);
        }
        own
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn write(&self, text: &str) {
        crate::secret::write_private(&self.path(), text.as_bytes()).unwrap();
    }

    pub fn remove(&self) {
        std::fs::remove_file(self.path()).unwrap();
    }
}

#[cfg(test)]
impl Drop for OwnSettings {
    fn drop(&mut self) {
        super::forget_for_test();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{get, get_checked, snapshot};

    #[test]
    fn a_file_never_read_is_unread_until_it_is_repaired() {
        let own = OwnSettings::new("repaired", Some(OwnSettings::CUT));
        let said = settings_unread().expect("unread");
        assert_eq!(said.path, own.path().to_string_lossy());
        assert!(said.why.contains("settings.json") && said.why.contains("EOF"), "{}", said.why);
        let why = known().err().unwrap();
        assert!(why.starts_with(UNREAD) && why.contains(&said.why), "{why}");
        // A word only a newer Luna knows, and a file cut to nothing.
        for text in [r#"{"copyOnSelect": "sometimes"}"#, ""] {
            own.write(text);
            assert!(unread().is_some(), "{text:?}");
        }
        own.write(r#"{"maxHelpers": 3}"#);
        assert_eq!(unread(), None);
        assert_eq!(known().unwrap().max_helpers, 3);
    }

    #[test]
    fn a_file_that_breaks_after_a_read_leaves_what_was_read() {
        let own = OwnSettings::new("broken-later", Some(r#"{"maxHelpers": 3}"#));
        get_checked().unwrap();
        own.write("{");
        assert_eq!(unread(), None);
        assert_eq!(known().unwrap().max_helpers, 3);
        assert!(crate::starts::open("broken-later"));
    }

    /// Never the defaults over what was read: with the file gone, the last
    /// values stand, for a look, a change and a broken file after it.
    #[test]
    fn a_file_gone_after_a_read_leaves_what_was_read() {
        let own = OwnSettings::new("gone-later", Some(r#"{"maxHelpers": 3, "agentBlockedAccounts": ["claude/closed"]}"#));
        assert_eq!(unread(), None);
        own.remove();
        for text in [None, Some(OwnSettings::CUT)] {
            if let Some(text) = text {
                own.write(text);
            }
            assert_eq!(unread(), None);
            assert_eq!((get().max_helpers, known().unwrap().agent_blocked_accounts), (3, vec!["claude/closed".to_owned()]));
        }
        own.remove();
        assert_eq!(get_checked().unwrap().max_helpers, 3);
        crate::settings::update(|s| s.keep_awake = false).unwrap();
        let written = std::fs::read_to_string(own.path()).unwrap();
        assert!(written.contains("claude/closed") && written.contains("\"maxHelpers\": 3"), "{written}");
    }

    /// A file moved away to be repaired is no first run, and neither is what
    /// comes back still broken: only a file that reads, or the person's word
    /// while there is none, opens the gate.
    #[test]
    fn a_broken_file_that_goes_is_no_first_run() {
        let own = OwnSettings::new("moved-away", Some(OwnSettings::CUT));
        assert!(!settings_unread().unwrap().gone);
        assert!(start_with_defaults().is_err(), "there is a file");
        own.remove();
        let said = settings_unread().expect("unread still");
        assert!(said.gone && said.why.contains("Start with the defaults"), "{said:?}");
        assert!(!crate::starts::open("moved-away") && get_checked().is_err());
        assert!(crate::settings::update(|s| s.keep_awake = false).is_err() && absent(&own.path()), "no defaults written");
        own.write(OwnSettings::CUT);
        assert!(!settings_unread().unwrap().gone && !crate::starts::open("moved-away"));
        own.write(r#"{"maxHelpers": 3}"#);
        assert_eq!(known().unwrap().max_helpers, 3);
    }

    #[test]
    fn the_defaults_are_started_with_on_the_persons_word() {
        let own = OwnSettings::new("defaults", Some(OwnSettings::CUT));
        assert!(unread().is_some());
        own.remove();
        start_with_defaults().unwrap();
        assert!(unread().is_none() && crate::starts::open("defaults"));
        assert_eq!(known().unwrap().max_helpers, Settings::default().max_helpers);
        // The file brought back counts from then on.
        own.write(r#"{"maxHelpers": 3}"#);
        assert_eq!(known().unwrap().max_helpers, 3);
    }

    /// Moved away unread, the file is no first run to the next core either; the
    /// person's word is, and holds for the core after it.
    #[test]
    fn the_next_core_knows_that_a_gone_file_was_never_read() {
        let own = OwnSettings::new("next-core", Some(OwnSettings::CUT));
        let next_core = crate::settings::forget_for_test;
        assert!(unread().is_some());
        own.remove();
        for _ in 0..2 {
            next_core();
            assert!(settings_unread().expect("unread still").gone && !crate::starts::open("next-core"));
            assert!(snapshot().is_err());
        }
        // Back but broken, and gone again.
        own.write(OwnSettings::CUT);
        next_core();
        assert!(!settings_unread().unwrap().gone);
        own.remove();
        next_core();
        start_with_defaults().unwrap();
        assert!(crate::starts::open("next-core") && !own.dir.join(MARKER).exists());
        next_core();
        assert_eq!(unread(), None, "the word was given");
    }

    /// A good read takes the marker away; a file that breaks under a core that
    /// read it leaves one for the next.
    #[test]
    fn a_good_read_ends_the_marker_and_a_later_break_leaves_one() {
        let own = OwnSettings::new("marker", Some(OwnSettings::CUT));
        let marker = own.dir.join(MARKER);
        assert!(unread().is_some() && marker.is_file());
        own.write(r#"{"maxHelpers": 3}"#);
        assert!(unread().is_none() && !marker.exists());
        own.write(OwnSettings::CUT);
        assert_eq!(get().max_helpers, 3);
        own.remove();
        assert_eq!((get().max_helpers, unread()), (3, None), "this core goes on with what it read");
        assert!(marker.is_file());
        crate::settings::forget_for_test();
        assert!(settings_unread().unwrap().gone);
        // A change under a core that knows them writes them whole.
        own.write("{}");
        assert_eq!(unread(), None);
        own.write(OwnSettings::CUT);
        assert!(get_checked().is_err());
        own.remove();
        crate::settings::update(|s| s.max_helpers = 5).unwrap();
        assert!(!marker.exists());
    }

    /// A marker that will not go neither stops Luna nor opens the gate: here a
    /// folder with something in it.
    #[test]
    fn a_marker_that_stays_asks_again_and_no_more() {
        let own = OwnSettings::new("marker-stays", None);
        std::fs::create_dir_all(own.dir.join(MARKER).join("inside")).unwrap();
        assert!(settings_unread().unwrap().gone);
        start_with_defaults().unwrap();
        assert!(crate::starts::open("marker-stays"));
        crate::settings::forget_for_test();
        assert!(!crate::starts::open("marker-stays"));
        own.write(r#"{"maxHelpers": 3}"#);
        assert_eq!(known().unwrap().max_helpers, 3);
    }

    /// A link whose target is away says nothing about the settings.
    #[test]
    fn a_link_to_no_file_is_no_first_run() {
        let own = OwnSettings::new("dangling", None);
        let target = own.dir.join("elsewhere.json");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, own.path()).unwrap();
        // Needs a right not every Windows account has.
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(&target, own.path()).is_err() {
            return;
        }
        let said = settings_unread().expect("unread");
        assert!(!said.gone && said.why.contains("link"), "{said:?}");
        assert!(start_with_defaults().is_err());
        std::fs::write(&target, r#"{"maxHelpers": 3}"#).unwrap();
        assert_eq!(known().unwrap().max_helpers, 3);
    }

    /// The mark Notepad and PowerShell may put before the text.
    #[test]
    fn a_byte_order_mark_is_read_past() {
        let _own = OwnSettings::new("bom", Some("\u{feff}{\"maxHelpers\": 3}"));
        assert_eq!(known().unwrap().max_helpers, 3);
        assert_eq!(snapshot().unwrap().max_helpers, 3);
    }

    /// An environment is sent what the file says or said, never the defaults
    /// for one that did not read.
    #[test]
    fn an_environment_gets_no_defaults_for_unread_settings() {
        let own = OwnSettings::new("environments", Some(OwnSettings::CUT));
        assert!(snapshot().is_err() && unread().is_some());
        own.remove();
        assert!(snapshot().is_err(), "gone unread");
        own.write(r#"{"maxHelpers": 3}"#);
        assert_eq!(known().unwrap().max_helpers, 3);
        own.remove();
        assert_eq!(snapshot().unwrap().max_helpers, 3, "gone after a read");
    }

    /// Each change is told once, and what was left undone runs once, after
    /// the file reads: broken, moved away, back but broken, repaired.
    #[test]
    fn the_watch_tells_each_change_and_goes_on_once() {
        let own = OwnSettings::new("watched", Some(OwnSettings::CUT));
        assert!(!settled(Duration::ZERO, Duration::ZERO));
        let told = std::cell::RefCell::new(Vec::new());
        let went_on = std::cell::Cell::new(0);
        watching(
            Duration::from_millis(1),
            |now| {
                assert_eq!(went_on.get(), 0);
                told.borrow_mut().push(now.map(|u| u.gone));
                match told.borrow().len() {
                    1 => own.remove(),
                    2 => own.write(OwnSettings::CUT),
                    3 => own.write("{}"),
                    _ => {}
                }
            },
            || {
                assert!(crate::starts::open("watched"));
                went_on.set(went_on.get() + 1);
            },
        );
        assert_eq!(*told.borrow(), [Some(false), Some(true), Some(false), None]);
        assert_eq!(went_on.get(), 1);
    }

    #[test]
    fn no_file_is_a_first_run() {
        let _own = OwnSettings::new("first-run", None);
        assert_eq!(unread(), None);
        assert_eq!(known().unwrap().max_helpers, Settings::default().max_helpers);
        assert!(crate::starts::open("first-run") && crate::starts::open_to_all());
    }

    /// Another program's write under way as the core starts: waited for, up to
    /// the bound.
    #[test]
    fn a_write_under_way_is_waited_for() {
        let own = OwnSettings::new("being-written", Some(""));
        assert!(!settled(Duration::from_millis(30), Duration::from_millis(5)));
        let path = own.path();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            std::fs::write(path, "{}").unwrap();
        });
        assert!(settled(Duration::from_secs(20), Duration::from_millis(5)));
        writer.join().unwrap();
    }

    /// Where the accounts and the library are is not known either: the default
    /// folders do not stand in for them.
    #[test]
    fn no_account_or_library_folder_is_taken_for_the_persons() {
        let own = OwnSettings::new("folders", Some(OwnSettings::CUT));
        for why in [
            crate::accounts::accounts_root().err(),
            crate::accounts::list_accounts().err(),
            crate::library::library_new_skill("made-meanwhile".into()).err(),
            crate::library::exchange::list().err(),
            crate::account_settings::sync_settings_now(crate::provider::Provider::Claude).err(),
        ] {
            assert!(why.as_ref().is_some_and(|w| w.starts_with(UNREAD) && w.contains("settings.json")), "{why:?}");
        }
        assert!(!own.dir.join("library").exists(), "nothing written in the default library");
    }
}
