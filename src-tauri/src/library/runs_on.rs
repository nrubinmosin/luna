//! Where a library entry runs: on This PC, in Docker environments (each of
//! them, there now or added later), or both, the default
//! (docs/adr/0047-where-library-entries-run.md).
//!
//! The place comes before every other rule. Each core knows which place it is
//! (`here`) and reads the settings through `LibrarySettings::at` wherever it
//! lays copies out (pass.rs `units`), says what goes where (overview.rs) or
//! starts a session (folders.rs `folder_args`): what runs only elsewhere is
//! then in no reach and no folder's rules, and does not compete for an
//! account's instructions. Its saved reach stays in the settings, for when
//! it runs here again.
//!
//! This PC decides. An environment gets the choice with the shared settings
//! (environments/seed.rs) and holds its own copy to it, but no item that runs
//! only on This PC, nor its reach, reaches it (`exchange`): an environment
//! whose core is older than this setting has nothing to lay out either.

use super::*;
use crate::settings::RunPlaces;

/// The place this core runs its sessions in.
pub(crate) fn here() -> RunPlace {
    #[cfg(test)]
    if let Some(place) = ACT_AS.with(std::cell::Cell::get) {
        return place;
    }
    match crate::core_volume::root() {
        Some(_) => RunPlace::Environments,
        None => RunPlace::ThisPc,
    }
}

#[cfg(test)]
thread_local! {
    static ACT_AS: std::cell::Cell<Option<RunPlace>> = const { std::cell::Cell::new(None) };
}

/// Runs `work` as a core at `place` would.
#[cfg(test)]
pub(crate) fn acting_at<T>(place: RunPlace, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<RunPlace>);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACT_AS.with(|a| a.set(self.0));
        }
    }
    let _reset = Reset(ACT_AS.with(|a| a.replace(Some(place))));
    work()
}

/// Where accounts are, after what is said of them.
pub(super) fn place_words(place: RunPlace) -> &'static str {
    match place {
        RunPlace::ThisPc => " on This PC",
        RunPlace::Environments => " in environments",
    }
}

fn label(runs_on: RunsOn) -> &'static str {
    match runs_on {
        RunsOn::Both => "on This PC and in environments",
        RunsOn::ThisPc => "only on This PC",
        RunsOn::Environments => "only in environments",
    }
}

/// An entry renamed takes its place with it; a place left under the new name
/// by an entry gone goes.
pub(super) fn move_place(places: &mut BTreeMap<String, RunsOn>, from: &str, to: &str) {
    match places.remove(from) {
        Some(runs_on) => places.insert(to.to_string(), runs_on),
        None => places.remove(to),
    };
}

/// Sets where a skill or instructions file runs. Of instructions laid into
/// accounts, two that run in the same places cannot share a selector, and no
/// change may leave any with no account at all: refused, for the person to
/// give one of the two other accounts first. One that runs in both beside one
/// for a single place is neither: it has the other place.
fn set_runs_on(lib: &mut LibrarySettings, skill: bool, name: &str, runs_on: RunsOn) -> Result<(), String> {
    let set = |lib: &mut LibrarySettings| {
        let places = if skill { &mut lib.runs_on.skills } else { &mut lib.runs_on.instructions };
        match runs_on {
            RunsOn::Both => places.remove(name),
            one => places.insert(name.to_string(), one),
        };
    };
    if !skill && laid_into_accounts(lib, name) {
        if lib.runs_on.instructions_on(name) == runs_on {
            return Ok(());
        }
        let mut next = lib.clone();
        set(&mut next);
        let cannot = format!("{name} cannot run {}", label(runs_on));
        if let Some((other, selector)) = tie(&next, name) {
            let accounts = selector_words(&selector);
            return Err(match other {
                Some(other) => format!(
                    "{cannot}: {other} runs there too and already goes into {accounts}, and an account gets one instructions file. \
                     Change {name}'s accounts or the other's first."
                ),
                None => format!("{cannot} while {accounts} is set to get no instructions. Change that or {name}'s accounts first."),
            });
        }
        if let Some(other) = left_with_nobody(lib, &next) {
            let (whose, change) = if other == name { ("it", "its accounts") } else { (other.as_str(), "the accounts of one of them") };
            return Err(format!("{cannot}: {whose} would then go into no account. Change {change} first."));
        }
    }
    set(lib);
    Ok(())
}

/// The instructions laid into accounts, or none (absent, for both places),
/// that run in the same places as `name` and share a selector with it, and
/// that selector.
fn tie(lib: &LibrarySettings, name: &str) -> Option<(Option<String>, String)> {
    let valid = |reach: &Reach| account_instruction_reach(reach).is_ok();
    let reach = lib.instructions.get(name).filter(|r| valid(r))?;
    let on = lib.runs_on.instructions_on(name);
    let shared = |theirs: &Reach| theirs.iter().find(|r| valid(theirs) && reach.contains(r)).cloned();
    let none = (on == RunsOn::Both).then(|| shared(&lib.no_instructions)).flatten().map(|r| (None, r));
    none.or_else(|| {
        lib.instructions
            .iter()
            .filter(|(n, _)| n.as_str() != name && laid_into_accounts(lib, n) && lib.runs_on.instructions_on(n) == on)
            .find_map(|(n, theirs)| Some((Some(n.clone()), shared(theirs)?)))
    })
}

/// Sets where an entry runs, and lays the library out by it at once: copies
/// go in where it runs now and out where it no longer does, the last ones of
/// a kind under the confirmation any such removal needs (overview.rs
/// `confirm_removal`). This PC's alone, as every shared rule is
/// (corecmd.rs `shared_account_command`).
pub fn library_set_runs_on(entry: Entry, runs_on: RunsOn) -> Result<Overview, String> {
    let (skill, name) = match entry {
        Entry::Skill(n) => (true, n),
        Entry::Instructions(n) => (false, n),
        Entry::System(n) => return Err(format!("{n} is a system text: Luna sets where it runs")),
    };
    if skill {
        check_skill_name(&name)?;
    } else {
        check_name(&name)?;
    }
    let ((), overview) = change_with(|s| set_runs_on(&mut s.library, skill, &name, runs_on))?;
    crate::log::info("library", &format!("{} {name}: runs {}", if skill { "skill" } else { "instructions" }, label(runs_on)));
    overview
}

/// The skills whose copies in account `a` the ledger says are Luna's and that
/// are on disk now, by how a file system compares their names (`ident`). None
/// where the ledger will not read: nothing says then whose a copy is.
pub(super) fn laid_here(dirs: &Dirs, a: &AccountInfo) -> Option<BTreeMap<String, String>> {
    let skills = Path::new(&a.path).join("skills");
    let folder = ident(&skills);
    let (_, ledger) = Ledger::read(dirs).ok()?;
    let laid = ledger
        .written
        .iter()
        .filter(|(_, files)| !is_file(files))
        .map(|(path, _)| Path::new(path))
        .filter(|path| path.parent().is_some_and(|parent| ident(parent) == folder))
        .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
        .filter(|name| copy_there(&skills, name))
        .map(|name| (ident(Path::new(&name)), name))
        .collect();
    Some(laid)
}

fn copy_there(skills: &Path, name: &str) -> bool {
    check_skill_name(name).is_ok() && skills.join(name).join(SKILL_FILE).is_file()
}

/// Luna's own copies in account `a` (`laid`, as `laid_here` found them) of
/// skills that do not run here now, each with why, still there because a pass
/// has not taken them out: it waits for the person to confirm removal of the
/// last copies, or could not remove one. A session has each hidden. The ledger
/// says which copies are Luna's: one renamed or deleted since is in the
/// library no more, and `runs_on` says nothing of its old name. A skill the
/// ledger does not note is the person's and stays. A ledger that will not read
/// notes nobody's: each that runs only elsewhere is hidden then. A library
/// that will not read, or that a write is not finished in, says nothing of
/// what is gone from it.
pub(super) fn left_behind(
    dirs: &Dirs,
    saved: &LibrarySettings,
    a: &AccountInfo,
    laid: Option<&BTreeMap<String, String>>,
) -> Vec<(String, &'static str)> {
    let skills = Path::new(&a.path).join("skills");
    let fold = |name: &str| ident(Path::new(name));
    let elsewhere: Vec<&String> = saved.runs_on.skills.iter().filter(|(_, on)| !on.takes(here())).map(|(name, _)| name).collect();
    let runs_elsewhere = match here() {
        RunPlace::ThisPc => "It runs only in environments.",
        RunPlace::Environments => "It runs only on This PC.",
    };
    let Some(laid) = laid else {
        return elsewhere.into_iter().filter(|name| copy_there(&skills, name)).map(|name| (name.clone(), runs_elsewhere)).collect();
    };
    if laid.is_empty() {
        return Vec::new();
    }
    let kept = library_skills(dirs);
    laid.iter()
        .filter_map(|(same, name)| {
            if elsewhere.iter().any(|n| fold(n) == *same) {
                Some((name.clone(), runs_elsewhere))
            } else if kept.as_ref().is_some_and(|names| !names.iter().any(|n| fold(n) == *same)) {
                Some((name.clone(), "It is no longer in the library."))
            } else {
                None
            }
        })
        .collect()
}

/// The names in the library's `skills`, fit to lay out or not; None where the
/// library is not there, will not read, or is not the one layout goes by, or
/// while a write has a skill set aside, which is then not one that is gone.
fn library_skills(dirs: &Dirs) -> Option<Vec<String>> {
    let (root, id) = confirmed_source(dirs)?;
    let names: Vec<String> = root.read_child("skills").ok()??.entries().ok()?.into_iter().map(|(name, _)| name).collect();
    check_source_identity(dirs, &id).ok()?;
    (!names.iter().any(|name| exchange::set_aside(name))).then_some(names)
}

/// The places the exchange with environments goes by, from the settings as
/// the file has them now: an error, rather than what was read before, when it
/// will not read, as an item for This PC alone is not to leave it on a guess.
pub(super) fn places_now() -> Result<RunPlaces, String> {
    #[cfg(test)]
    if let Some(lib) = SAVED.with(|p| p.borrow().clone()) {
        return Ok(lib.runs_on);
    }
    Ok(crate::settings::get_checked()?.library.runs_on)
}

/// An environment's rename of an item, accepted on This PC: the new name runs
/// where the old one does. Before the files move (`done` false), so that no
/// moment has the new name run in both; the old name's goes after.
pub(super) fn carry_place(skill: bool, from: &str, to: &str, done: bool) -> Result<(), String> {
    let carry = |places: &mut RunPlaces| {
        let places = if skill { &mut places.skills } else { &mut places.instructions };
        if done {
            places.remove(from);
        } else if let Some(on) = places.get(from).copied() {
            places.insert(to.to_string(), on);
        } else {
            places.remove(to);
        }
    };
    #[cfg(test)]
    if SAVED.with(|p| p.borrow_mut().as_mut().map(|lib| carry(&mut lib.runs_on))).is_some() {
        return Ok(());
    }
    let now = crate::settings::get_checked()?.library.runs_on;
    let mut next = now.clone();
    carry(&mut next);
    if next == now {
        return Ok(());
    }
    crate::settings::update_checked(|s| {
        carry(&mut s.library.runs_on);
        Ok(())
    })
}

/// An item deleted by an accepted edit: its place, reach, audience and folder
/// rules go, as when it is deleted here, so that a later one of the name
/// starts with none of them.
pub(super) fn forget_entry(skill: bool, name: &str) -> Result<(), String> {
    let forget = |lib: &mut LibrarySettings| if skill { forget_skill(lib, name) } else { forget_instructions(lib, name) };
    #[cfg(test)]
    if SAVED.with(|p| p.borrow_mut().as_mut().map(forget)).is_some() {
        return Ok(());
    }
    let now = crate::settings::get_checked()?.library;
    let mut next = now.clone();
    forget(&mut next);
    let text = |lib: &LibrarySettings| serde_json::to_string(lib).map_err(|e| e.to_string());
    if text(&next)? == text(&now)? {
        return Ok(());
    }
    crate::settings::update_checked(|s| {
        forget(&mut s.library);
        Ok(())
    })
}

#[cfg(test)]
thread_local! {
    static SAVED: std::cell::RefCell<Option<LibrarySettings>> = const { std::cell::RefCell::new(None) };
}

/// The settings a test's exchange goes by from here on, in place of Luna's.
#[cfg(test)]
pub(super) fn set_saved(lib: LibrarySettings) {
    SAVED.with(|p| *p.borrow_mut() = Some(lib));
}

#[cfg(test)]
pub(super) fn saved() -> LibrarySettings {
    SAVED.with(|p| p.borrow().clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PC: RunPlace = RunPlace::ThisPc;
    const ENV: RunPlace = RunPlace::Environments;

    fn on(names: &[(&str, RunsOn)]) -> BTreeMap<String, RunsOn> {
        names.iter().map(|(n, on)| (n.to_string(), *on)).collect()
    }

    fn overview_at(place: RunPlace, f: &Fixture, lib: &LibrarySettings, act: bool) -> Overview {
        fs::create_dir_all(&f.dirs.data).unwrap();
        acting_at(place, || overview_for(&f.dirs, lib.clone(), f.accounts.clone(), act, None).unwrap())
    }

    fn session(f: &Fixture, lib: &LibrarySettings, account: usize, folder: &Path, role: Role) -> SessionSkills {
        folder_args(&f.dirs, lib, &f.accounts[account], &folder.to_string_lossy(), role)
    }

    /// Two files, each for one place, may both be for every account: neither
    /// competes with the other, however closely it names one.
    #[test]
    fn the_place_comes_before_the_choice_of_an_account_s_instructions() {
        let f = Fixture::new("runs-on-winner");
        f.instructions("pc", "On the PC.\n");
        f.instructions("bench", "In a container.\n");
        f.instructions("shared", "Anywhere.\n");
        let mut lib = LibrarySettings {
            instructions: BTreeMap::from([
                ("pc".into(), reach(&["claude/work", "codex"])),
                ("bench".into(), reach(&["claude/work"])),
                ("shared".into(), all()),
            ]),
            ..Default::default()
        };
        lib.runs_on.instructions = on(&[("pc", RunsOn::ThisPc), ("bench", RunsOn::Environments)]);
        for (place, claude, codex) in [(PC, "On the PC.\n", "On the PC.\n"), (ENV, "In a container.\n", "Anywhere.\n")] {
            let o = overview_at(place, &f, &lib, true);
            assert_eq!((f.read(0, "CLAUDE.md").as_str(), f.read(1, "AGENTS.md").as_str()), (claude, codex), "{place:?}");
            assert_eq!(f.read(2, "CLAUDE.md"), "Anywhere.\n");
            assert_eq!(o.instructions_for["claude/work"], if place == PC { "pc" } else { "bench" });
            // The saved reach is shown whatever runs here.
            let bench = o.instructions.iter().find(|i| i.name == "bench").unwrap();
            assert_eq!((bench.accounts.clone(), bench.runs_on), (reach(&["claude/work"]), RunsOn::Environments));
        }
        // A reach that needs repair stops only the place its file runs in.
        lib.instructions.insert("bench".into(), reach(&["claude", "!claude/work"]));
        assert!(frozen_instructions(&lib.at(PC), &f.accounts[0]).is_none());
        assert!(frozen_instructions(&lib.at(ENV), &f.accounts[0]).is_some());
    }

    #[test]
    fn giving_a_file_an_account_takes_it_only_from_files_of_its_place() {
        let mut lib = LibrarySettings::default();
        lib.runs_on.instructions = on(&[("pc", RunsOn::ThisPc), ("bench", RunsOn::Environments)]);
        choose(&mut lib, Some("pc"), "all");
        choose(&mut lib, Some("bench"), "all");
        assert_eq!((&lib.instructions["pc"], &lib.instructions["bench"]), (&all(), &all()));
        choose(&mut lib, Some("shared"), "all");
        assert_eq!(lib.instructions.keys().collect::<Vec<_>>(), ["shared"], "one for both places takes it from both");
        choose(&mut lib, Some("bench"), "all");
        assert_eq!(lib.instructions.keys().collect::<Vec<_>>(), ["bench", "shared"], "and keeps the place no other file takes");
        choose(&mut lib, Some("pc"), "all");
        assert_eq!(lib.instructions.keys().collect::<Vec<_>>(), ["bench", "pc"], "with both places taken it has none left");
        choose(&mut lib, None, "all");
        assert!(lib.instructions.is_empty(), "no instructions is for both places");
        choose(&mut lib, Some("pc"), "all");
        assert_eq!((&lib.no_instructions, &lib.instructions["pc"]), (&all(), &all()), "none stays for the other place");
        assert_eq!((lib.at(PC).no_instructions, lib.at(ENV).no_instructions), (vec![], all()));
        choose(&mut lib, Some("bench"), "all");
        assert!(lib.no_instructions.is_empty());
    }

    /// Splitting one file in two: a file for This PC only, made the choice
    /// of the accounts a file for both has, takes them here alone, at once,
    /// and gives them back when it goes.
    #[test]
    fn a_file_for_one_place_leaves_the_one_for_both_the_other_place() {
        let f = Fixture::new("runs-on-split");
        f.instructions("main", "Everywhere.\n");
        f.instructions("pc-rules", "On the PC.\n");
        let mut lib = LibrarySettings { instructions: BTreeMap::from([("main".into(), all())]), ..Default::default() };
        lib.runs_on.instructions = on(&[("pc-rules", RunsOn::ThisPc)]);
        let laid = |place, lib: &LibrarySettings| {
            overview_at(place, &f, lib, true);
            [f.read(0, "CLAUDE.md"), f.read(1, "AGENTS.md")]
        };
        assert_eq!(laid(PC, &lib), ["Everywhere.\n", "Everywhere.\n"]);
        choose(&mut lib, Some("pc-rules"), "all");
        assert_eq!(lib.instructions["main"], all(), "its reach is kept");
        assert_eq!(laid(PC, &lib), ["On the PC.\n", "On the PC.\n"]);
        assert_eq!(laid(ENV, &lib), ["Everywhere.\n", "Everywhere.\n"]);
        // The closer choice still decides first, whatever it runs on.
        choose(&mut lib, Some("main"), "claude/work");
        assert_eq!(laid(PC, &lib), ["Everywhere.\n", "On the PC.\n"]);
        forget_instructions(&mut lib, "pc-rules");
        assert_eq!(laid(PC, &lib), ["Everywhere.\n", "Everywhere.\n"]);
    }

    /// The commands as the window sends them (its `library_runs_on.rs` and
    /// panel tests): a click in one scope changes that scope alone.
    #[test]
    fn a_choice_in_one_scope_leaves_every_other_scope_alone() {
        let click = |lib: &mut LibrarySettings, args: serde_json::Value| {
            choose_instructions(lib, &serde_json::from_value(args).unwrap()).unwrap();
        };
        let split = || {
            let mut lib = LibrarySettings {
                instructions: BTreeMap::from([("main".into(), all()), ("pc-rules".into(), all())]),
                ..Default::default()
            };
            lib.runs_on.instructions = on(&[("pc-rules", RunsOn::ThisPc)]);
            lib
        };
        let work = |name: serde_json::Value, chosen: bool| serde_json::json!({ "name": name, "scope": "claude/work", "chosen": chosen });
        let won = |lib: &LibrarySettings, place| {
            let at = lib.at(place);
            let one = |name| {
                chosen(&at, |_| true, &AccountInfo { provider: Provider::Claude, name, path: String::new() }).unwrap().map(str::to_owned)
            };
            [one("work".into()), one("home".into())]
        };
        let (main, pc) = (Some("main".to_owned()), Some("pc-rules".to_owned()));

        let mut lib = split();
        click(&mut lib, work("main".into(), true));
        assert_eq!((&lib.instructions["main"], &lib.instructions["pc-rules"]), (&reach(&["all", "claude/work"]), &all()));
        assert_eq!(won(&lib, PC), [main.clone(), pc.clone()]);
        assert_eq!(won(&lib, ENV), [main.clone(), main.clone()]);
        // Inherit there again: as it was, on All too.
        click(&mut lib, work("main".into(), false));
        assert_eq!(lib.instructions, split().instructions);
        assert_eq!(won(&lib, PC), [pc.clone(), pc.clone()]);

        // None, beside a None for every account that pc-rules leaves environments.
        let mut lib = split();
        click(&mut lib, serde_json::json!({ "name": null, "scope": "all", "chosen": true }));
        assert!(lib.instructions.is_empty(), "None at All is for both places");
        click(&mut lib, serde_json::json!({ "name": "pc-rules", "scope": "all", "chosen": true }));
        click(&mut lib, work(serde_json::Value::Null, true));
        assert_eq!((&lib.no_instructions, &lib.instructions["pc-rules"]), (&reach(&["all", "claude/work"]), &all()));
        assert_eq!((won(&lib, PC), won(&lib, ENV)), ([None, pc.clone()], [None, None]));
        click(&mut lib, work(serde_json::Value::Null, false));
        assert_eq!((&lib.no_instructions, &lib.instructions["pc-rules"]), (&all(), &all()));

        // Picked again at All, main takes All back, and only All.
        let mut lib = split();
        click(&mut lib, work("pc-rules".into(), true));
        click(&mut lib, serde_json::json!({ "name": "main", "scope": "all", "chosen": true }));
        assert_eq!((&lib.instructions["main"], &lib.instructions["pc-rules"]), (&all(), &reach(&["claude/work"])));

        // A rename takes the reach along and nothing from another.
        let mut lib = split();
        rename_instructions(&mut lib, "main", "base");
        assert_eq!((&lib.instructions["base"], &lib.instructions["pc-rules"]), (&all(), &all()));
        // Nor does a change of roles.
        lib.audience.instructions.insert("base".into(), Audience::CHATS);
        assert_eq!(every_session_refused(&lib, "base"), None);
    }

    /// One file for everything split in two and put back: each row the
    /// clicks and who has This PC and environments after each. Then every
    /// order of every click there is.
    #[test]
    fn every_order_of_splitting_a_file_in_two_and_undoing_it_goes_through() {
        #[derive(Clone, Copy, Debug)]
        enum Click {
            Pick(Option<&'static str>),
            Inherit(&'static str),
            Runs(&'static str, RunsOn),
        }
        use Click::*;
        use RunsOn::{Both, Environments as Env, ThisPc as Pc};
        let won = |lib: &LibrarySettings| {
            [PC, ENV].map(|place| {
                let at = lib.at(place);
                let account = AccountInfo { provider: Provider::Codex, name: "home".into(), path: String::new() };
                chosen(&at, |_| true, &account).unwrap().unwrap_or("-").to_owned()
            })
        };
        let click = |lib: &mut LibrarySettings, what: Click| match what {
            Pick(name) => {
                choose(lib, name, "all");
                Ok(())
            }
            Inherit(name) => {
                inherit(lib, Some(name), "all");
                Ok(())
            }
            Runs(name, on) => set_runs_on(lib, false, name, on),
        };
        let start = LibrarySettings { instructions: BTreeMap::from([("main".into(), all())]), ..Default::default() };
        let (main, pc) = (Some("main"), Some("pc"));
        let rows: [&[(Click, [&str; 2])]; 9] = [
            // `pc` made for This PC first, as a new file is; `main` narrowed or not.
            &[(Runs("pc", Pc), ["main", "main"]), (Pick(pc), ["pc", "main"]), (Runs("main", Env), ["pc", "main"])],
            &[(Runs("pc", Pc), ["main", "main"]), (Runs("main", Env), ["-", "main"]), (Pick(pc), ["pc", "main"])],
            &[(Runs("main", Env), ["-", "main"]), (Runs("pc", Pc), ["-", "main"]), (Pick(pc), ["pc", "main"])],
            // Picked while it runs in both, `pc` takes both, as said.
            &[(Runs("main", Env), ["-", "main"]), (Pick(pc), ["pc", "pc"]), (Runs("pc", Pc), ["pc", "-"]), (Pick(main), ["pc", "main"])],
            &[(Pick(pc), ["pc", "pc"]), (Runs("pc", Pc), ["pc", "-"]), (Pick(main), ["main", "main"]), (Pick(pc), ["pc", "main"])],
            &[(Pick(pc), ["pc", "pc"]), (Runs("main", Env), ["pc", "pc"]), (Pick(main), ["pc", "main"]), (Runs("pc", Pc), ["pc", "main"])],
            // Undone from there: the place back, then the choice, or the reverse.
            &[
                (Runs("pc", Pc), ["main", "main"]),
                (Pick(pc), ["pc", "main"]),
                (Runs("main", Env), ["pc", "main"]),
                (Runs("main", Both), ["pc", "main"]),
                (Pick(main), ["main", "main"]),
            ],
            &[
                (Runs("pc", Pc), ["main", "main"]),
                (Pick(pc), ["pc", "main"]),
                (Runs("main", Env), ["pc", "main"]),
                (Inherit("pc"), ["-", "main"]),
                (Runs("main", Both), ["main", "main"]),
            ],
            &[
                (Runs("pc", Pc), ["main", "main"]),
                (Pick(pc), ["pc", "main"]),
                (Inherit("pc"), ["main", "main"]),
                (Runs("pc", Both), ["main", "main"]),
            ],
        ];
        for (i, row) in rows.iter().enumerate() {
            let mut lib = start.clone();
            for (what, expected) in *row {
                click(&mut lib, *what).unwrap_or_else(|why| panic!("row {i}, {what:?}: {why}"));
                assert_eq!(won(&lib), *expected, "row {i}, {what:?}");
            }
        }

        // Every state any clicks lead to, with a third file and None: a place
        // is refused for a tie or a file left with nobody and for nothing
        // else, and one that goes through can be taken back.
        let names = ["main", "pc", "bench"];
        let mut clicks: Vec<Click> = names.iter().flat_map(|n| [Pick(Some(n)), Inherit(n)]).chain([Pick(None)]).collect();
        clicks.extend(names.iter().flat_map(|n| [Both, Pc, Env].map(|on| Runs(n, on))));
        let text = |lib: &LibrarySettings| serde_json::to_string(lib).unwrap();
        let (mut seen, mut queue) = (BTreeSet::from([text(&start)]), vec![start]);
        let (mut went, mut refused) = (0, 0);
        while let Some(lib) = queue.pop() {
            for what in &clicks {
                let mut next = lib.clone();
                let done = click(&mut next, *what);
                if let Runs(name, to) = *what {
                    let mut would = lib.clone();
                    would.runs_on.instructions.insert(name.into(), to);
                    let has = |n: &str| lib.instructions.contains_key(n);
                    let same = |n: &&str| *n != name && has(n) && lib.runs_on.instructions_on(n) == to;
                    let tied = has(name) && (names.iter().any(same) || to == Both && !lib.no_instructions.is_empty());
                    let nobody =
                        names.iter().any(|n| has(n) && won(&lib).contains(&n.to_string()) && !won(&would).contains(&n.to_string()));
                    assert_eq!(done.is_err(), lib.runs_on.instructions_on(name) != to && (tied || nobody), "{what:?} on {}", text(&lib));
                    if done.is_ok() {
                        went += 1;
                        click(&mut next, Runs(name, lib.runs_on.instructions_on(name))).unwrap();
                        assert_eq!(text(&next), text(&lib), "{what:?} taken back");
                        click(&mut next, *what).unwrap();
                    } else {
                        refused += 1;
                        assert_eq!(text(&next), text(&lib));
                    }
                }
                if seen.insert(text(&next)) {
                    queue.push(next);
                }
            }
        }
        assert!(seen.len() > 50 && went > 0 && refused > 0, "{} states, {went} places set, {refused} refused", seen.len());
    }

    /// Neither the file whose place changes nor another may be left with no
    /// account, nor two of one place with the same choice.
    #[test]
    fn a_place_that_would_leave_another_file_nobody_is_refused() {
        let mut lib = LibrarySettings::default();
        lib.runs_on.instructions = on(&[("pc", RunsOn::ThisPc), ("bench", RunsOn::Environments)]);
        lib.instructions = BTreeMap::from([("bench".into(), all()), ("pc".into(), reach(&["claude", "codex"]))]);
        let why = set_runs_on(&mut lib, false, "pc", RunsOn::Both).unwrap_err();
        assert!(why.contains("pc cannot run on This PC and in environments: bench would then go into no account"), "{why}");
        assert_eq!(lib.runs_on.instructions_on("pc"), RunsOn::ThisPc);
        // One of its accounts left is enough.
        lib.instructions.insert("pc".into(), reach(&["claude"]));
        set_runs_on(&mut lib, false, "pc", RunsOn::Both).unwrap();

        // A file for both is left a place, then none.
        lib.instructions = BTreeMap::from([("main".into(), all()), ("pc".into(), all()), ("other".into(), all())]);
        lib.runs_on.instructions = on(&[("pc", RunsOn::ThisPc), ("other", RunsOn::Environments)]);
        lib.audience.instructions.insert("other".into(), Audience::CHATS);
        let why = every_session_refused(&lib, "other").unwrap();
        assert!(why.contains("main would then go into no account"), "{why}");
        for same in [RunsOn::ThisPc, RunsOn::Both] {
            let changed = if same == RunsOn::Both { "pc" } else { "main" };
            let why = set_runs_on(&mut lib, false, changed, same).unwrap_err();
            assert!(why.contains("runs there too and already goes into every account"), "{why}");
        }
        set_runs_on(&mut lib, false, "main", RunsOn::Environments).unwrap();
        // None is for both places, and a file for both would tie with it.
        lib.instructions = BTreeMap::from([("pc".into(), all())]);
        lib.no_instructions = all();
        assert!(set_runs_on(&mut lib, false, "pc", RunsOn::Both).unwrap_err().contains("is set to get no instructions"));
    }

    /// No rule of a folder, one that cannot be checked included, gives a
    /// session what does not run here, on either CLI.
    #[test]
    fn no_folder_rule_brings_back_what_does_not_run_here() {
        let f = Fixture::new("runs-on-folder");
        f.skill("deploy", "v1");
        f.skill("notes", "v1");
        let repo = f.base.join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let folder = LibraryFolder {
            path: repo.to_string_lossy().into_owned(),
            skills: BTreeMap::from([("deploy".into(), all()), ("notes".into(), all())]),
            slug: "repo".into(),
        };
        let mut lib = LibrarySettings { folders: vec![folder], ..Default::default() };
        let mut ledger = Ledger::default();
        let given = |s: &SessionSkills| s.plugins.iter().flat_map(|p| p.skills.keys().cloned()).collect::<Vec<_>>();
        let codex_copy = codex_plugin_dir(&f.accounts[1], "repo").join("skills/deploy/SKILL.md");
        f.run(&lib, &mut ledger, true);
        assert!(codex_copy.is_file());
        assert_eq!(given(&session(&f, &lib, 0, &repo, Role::Chat)), ["deploy", "notes"]);

        lib.runs_on.skills = on(&[("deploy", RunsOn::Environments)]);
        // Before a pass takes the Codex copy out, a session has it hidden.
        fs::create_dir_all(&f.dirs.data).unwrap();
        ledger.save(&f.dirs).unwrap();
        let codex = session(&f, &lib, 1, &repo, Role::Chat).args.join(" ");
        assert!(codex.contains("skills/deploy/SKILL.md") || codex.contains(r"skills\\deploy\\SKILL.md"), "{codex}");
        f.run(&lib, &mut ledger, true);
        assert!(!codex_copy.exists() && codex_plugin_dir(&f.accounts[1], "repo").join("skills/notes/SKILL.md").exists());
        assert_eq!(given(&session(&f, &lib, 0, &repo, Role::Chat)), ["notes"]);
        acting_at(ENV, || assert_eq!(given(&session(&f, &lib, 0, &repo, Role::Chat)), ["deploy", "notes"]));

        let _held = folder_scope::hold::path(&repo);
        assert!(given(&session(&f, &lib, 0, &repo, Role::Chat)).is_empty());
        assert!(!f.run(&lib, &mut ledger, false).places.iter().any(|p| p.skill.as_deref() == Some("deploy")));
    }

    #[test]
    fn instructions_for_a_role_go_only_to_sessions_where_they_run() {
        let f = Fixture::new("runs-on-role");
        f.instructions("lead-pc", "PC leads.\n");
        f.instructions("lead-env", "Environment leads.\n");
        let mut lib =
            LibrarySettings { instructions: BTreeMap::from([("lead-pc".into(), all()), ("lead-env".into(), all())]), ..Default::default() };
        for name in ["lead-pc", "lead-env"] {
            lib.audience.instructions.insert(name.into(), Audience::of(&[Role::Lead]));
        }
        lib.runs_on.instructions = on(&[("lead-pc", RunsOn::ThisPc), ("lead-env", RunsOn::Environments)]);
        for (place, name) in [(PC, "lead-pc"), (ENV, "lead-env")] {
            acting_at(place, || {
                for account in [0, 1] {
                    let entries = session(&f, &lib, account, &f.base, Role::Lead).role_entries;
                    assert_eq!(entries.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), [name]);
                    assert!(session(&f, &lib, account, &f.base, Role::Chat).role_entries.is_empty());
                }
            });
        }
    }

    /// The last copies of a kind wait for the confirmation any such removal
    /// needs; until then sessions have them hidden. A skill of the name that
    /// is not Luna's stays, and stays visible.
    #[test]
    fn changing_the_place_moves_copies_at_once_and_asks_before_the_last() {
        let f = Fixture::new("runs-on-change");
        f.skill("deploy", "v1");
        f.skill("notes", "v1");
        let mut lib = LibrarySettings { skills: skills(&["deploy", "notes"]), ..Default::default() };
        overview_at(PC, &f, &lib, true);
        let copy = |i: usize, name: &str| f.account(i).join("skills").join(name).join(SKILL_FILE);
        lib.runs_on.skills = on(&[("deploy", RunsOn::Environments)]);
        let o = overview_at(PC, &f, &lib, true);
        assert!(o.removal_confirmation.is_none() && (0..3).all(|i| !copy(i, "deploy").exists() && copy(i, "notes").exists()));
        assert_eq!(o.skills.iter().find(|s| s.name == "deploy").unwrap().accounts, all(), "its reach is kept");

        lib.runs_on.skills.insert("notes".into(), RunsOn::Environments);
        let o = overview_at(PC, &f, &lib, true);
        let pending = o.removal_confirmation.expect("the last skill copies wait");
        assert!(copy(0, "notes").exists());
        assert_eq!(session(&f, &lib, 0, &f.base, Role::Chat).hidden, ["notes"]);
        assert!(session(&f, &lib, 1, &f.base, Role::Chat).args.join(" ").contains("enabled=false"));
        write_file(&copy(0, "deploy"), b"---\nname: deploy\ndescription: Mine.\n---\n").unwrap();
        assert_eq!(session(&f, &lib, 0, &f.base, Role::Chat).hidden, ["notes"], "a skill of the person's own is not hidden");
        overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, Some(Confirmation::Token(&pending.token))).unwrap();
        assert!(!copy(0, "notes").exists() && copy(0, "deploy").exists());

        lib.runs_on = Default::default();
        overview_at(PC, &f, &lib, true);
        assert!((0..3).all(|i| copy(i, "notes").exists()) && copy(1, "deploy").exists(), "both back where they run again");
    }

    /// While the last copies wait to be confirmed, a copy is hidden for what
    /// the ledger says Luna laid out, whatever became of its name.
    #[test]
    fn a_copy_left_of_a_skill_renamed_or_deleted_is_hidden() {
        for renamed in [true, false] {
            let f = Fixture::new(if renamed { "runs-on-left-renamed" } else { "runs-on-left-deleted" });
            f.skill("notes", "v1");
            let mut lib = LibrarySettings { skills: skills(&["notes"]), ..Default::default() };
            overview_at(PC, &f, &lib, true);
            lib.runs_on.skills = on(&[("notes", RunsOn::Environments)]);
            assert!(overview_at(PC, &f, &lib, true).removal_confirmation.is_some());
            if renamed {
                fs::rename(f.dirs.skills().join("notes"), f.dirs.skills().join("notes2")).unwrap();
                lib.skills = skills(&["notes2"]);
                move_place(&mut lib.runs_on.skills, "notes", "notes2");
            } else {
                fs::remove_dir_all(f.dirs.skills().join("notes")).unwrap();
                forget_skill(&mut lib, "notes");
                assert!(lib.runs_on.is_empty());
            }
            assert!(overview_at(PC, &f, &lib, true).removal_confirmation.is_some());
            assert!(f.account(0).join("skills/notes").join(SKILL_FILE).is_file());
            assert_eq!(session(&f, &lib, 0, &f.base, Role::Chat).hidden, ["notes"]);
            assert!(session(&f, &lib, 1, &f.base, Role::Chat).args.join(" ").contains("enabled=false"));
            // A library that is not there says nothing of what is gone from it,
            // and the settings still give the old name to nobody.
            fs::rename(&f.dirs.root, f.base.join("away")).unwrap();
            assert_eq!(session(&f, &lib, 0, &f.base, Role::Chat).hidden, ["notes"]);
        }
    }

    /// A write cut short sets the skill aside in the library: its copy is as
    /// good as it was, and stays.
    #[test]
    fn a_skill_a_write_has_set_aside_is_not_hidden_as_gone() {
        let f = Fixture::new("runs-on-aside");
        f.skill("notes", "v1");
        f.skill("deploy", "v1");
        let mut lib = LibrarySettings { skills: skills(&["notes", "deploy"]), ..Default::default() };
        overview_at(PC, &f, &lib, true);
        let aside = f.dirs.skills().join(".luna-0123.old");
        fs::rename(f.dirs.skills().join("notes"), &aside).unwrap();
        lib.runs_on.skills = on(&[("deploy", RunsOn::Environments)]);
        let hidden = || session(&f, &lib, 0, &f.base, Role::Chat).hidden;
        assert_eq!(hidden(), ["deploy"], "what runs elsewhere still is");
        fs::remove_dir_all(&aside).unwrap();
        assert_eq!(hidden(), ["deploy", "notes"]);
    }

    /// A file for one place deleted by hand keeps its scope there: the
    /// overview names it, for the window to say why nothing is laid out.
    #[test]
    fn a_missing_file_for_one_place_is_named_in_the_overview() {
        let f = Fixture::new("runs-on-missing");
        f.instructions("main", "Everywhere.\n");
        f.instructions("pc-rules", "On the PC.\n");
        let mut lib =
            LibrarySettings { instructions: BTreeMap::from([("main".into(), all()), ("pc-rules".into(), all())]), ..Default::default() };
        lib.runs_on.instructions = on(&[("pc-rules", RunsOn::ThisPc)]);
        assert!(overview_at(PC, &f, &lib, false).missing_instructions.is_empty());
        fs::remove_file(f.dirs.instructions_file("pc-rules")).unwrap();
        let o = overview_at(PC, &f, &lib, false);
        assert!(o.instructions_for.is_empty(), "nothing is laid out");
        let missing: Vec<_> = o.missing_instructions.iter().map(|i| (i.name.as_str(), i.accounts.clone(), i.runs_on)).collect();
        assert_eq!(missing, [("pc-rules", all(), RunsOn::ThisPc)]);
        choose(&mut lib, Some("main"), "all");
        let o = overview_at(PC, &f, &lib, false);
        assert!(o.missing_instructions.is_empty() && o.instructions_for["claude/work"] == "main");
    }

    #[test]
    fn a_place_that_would_leave_instructions_nobody_is_refused() {
        let mut lib = LibrarySettings::default();
        lib.runs_on.instructions = on(&[("pc", RunsOn::ThisPc), ("bench", RunsOn::Environments)]);
        lib.instructions = BTreeMap::from([("pc".into(), all()), ("bench".into(), all())]);
        let before = lib.runs_on.clone();
        let why = set_runs_on(&mut lib, false, "pc", RunsOn::Environments).unwrap_err();
        assert!(why.starts_with("pc cannot run only in environments: bench runs there too and already goes into every account"), "{why}");
        assert_eq!(lib.runs_on, before, "nothing is changed");
        lib.instructions.insert("pc".into(), reach(&["claude/work"]));
        set_runs_on(&mut lib, false, "pc", RunsOn::Both).unwrap();
        assert_eq!(lib.runs_on.instructions.keys().collect::<Vec<_>>(), ["bench"], "both is not written");
        // Given per session it competes with nothing, until it is made every
        // session's: refused where it would have no place left.
        lib.instructions.insert("pc".into(), all());
        lib.audience.instructions.insert("pc".into(), Audience::CHATS);
        set_runs_on(&mut lib, false, "pc", RunsOn::Environments).unwrap();
        let why = every_session_refused(&lib, "pc").unwrap();
        assert!(why.contains("while bench already goes into every account:"), "{why}");
        for one in [RunsOn::Both, RunsOn::ThisPc] {
            set_runs_on(&mut lib, false, "pc", one).unwrap();
            assert_eq!(every_session_refused(&lib, "pc"), None, "bench leaves it This PC");
        }
        set_runs_on(&mut lib, false, "pc", RunsOn::Both).unwrap();
        lib.instructions.insert("desk".into(), all());
        lib.runs_on.instructions.insert("desk".into(), RunsOn::ThisPc);
        let why = every_session_refused(&lib, "pc").unwrap();
        assert!(
            why.contains("desk already goes into every account on This PC and bench already goes into every account in environments"),
            "{why}"
        );
        set_runs_on(&mut lib, true, "deploy", RunsOn::ThisPc).unwrap();
        assert_eq!(lib.runs_on.skill_on("deploy"), RunsOn::ThisPc);
        assert!(library_set_runs_on(Entry::System(ENVIRONMENT.into()), RunsOn::Both).err().is_some_and(|e| e.contains("system text")));
    }

    #[test]
    fn a_new_name_takes_the_place_along_and_clears_one_left_there() {
        let mut places = on(&[("old", RunsOn::ThisPc), ("stale", RunsOn::Environments)]);
        move_place(&mut places, "old", "new");
        assert_eq!(places, on(&[("new", RunsOn::ThisPc), ("stale", RunsOn::Environments)]));
        move_place(&mut places, "anywhere", "stale");
        assert_eq!(places, on(&[("new", RunsOn::ThisPc)]));
    }
}
