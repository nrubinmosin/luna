//! This PC and an environment, both made up, and the messages between them.

use super::*;
use guest::Guest;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// An environment with stores and accounts of its own, and with the code that
/// answers in a real one.
struct Pair {
    pc: Bench,
    env: Bench,
    id: String,
    contact: Rc<Cell<Contact>>,
    guest: RefCell<Guest>,
    /// What becomes of a message that has a script.
    scripts: Cell<Way>,
    /// Whether the environment must leave its accounts alone.
    blocked: Rc<Cell<bool>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Through,
    /// It never gets there, and the environment says that it could not do it.
    Refused,
    /// It is done, and the answer is lost with the connection.
    Unanswered,
}

/// Long enough for the lock that other tests take too.
fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

impl Pair {
    fn new(tag: &str) -> Self {
        let pair = Self {
            pc: Bench::new(&format!("{tag}-pc")),
            env: Bench::new(&format!("{tag}-env")),
            id: crate::secret::random_hex(16),
            contact: Rc::new(Cell::new(Contact::Here)),
            guest: RefCell::new(Guest::new()),
            scripts: Cell::new(Way::Through),
            blocked: Rc::default(),
        };
        // What it has is told with its first answer.
        drop(pair.turn());
        pair
    }

    fn desk(&self) -> Desk {
        let (id, contact) = (self.id.clone(), self.contact.clone());
        let environments =
            move || vec![Environment { id: id.clone(), name: "dev-box".into(), contact: contact.get(), accounts: Vec::new() }];
        Desk { environments: Box::new(environments), ..self.pc.desk() }
    }

    fn guest(&self, look: bool) -> Desk {
        let blocked = self.blocked.clone();
        Desk { guest: true, look, blocked: Box::new(move |_| blocked.get()), ..self.env.desk() }
    }

    fn respond_by(&self, body: &[u8], until: Instant) -> Option<Vec<u8>> {
        self.guest.borrow_mut().respond(&|look| Ok(self.guest(look)), body, 1, until)
    }

    fn respond(&self, body: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let script = matches!(serde_json::from_slice(body).unwrap(), Offer::Script { .. });
        match self.scripts.get() {
            Way::Refused if script => Ok(None),
            Way::Unanswered if script => {
                self.respond_by(body, soon()).unwrap();
                Err("gone".into())
            }
            _ => Ok(self.respond_by(body, soon())),
        }
    }

    /// One turn on a connection that goes on, and those after it where it ran
    /// out of time (`TURN`): the lock that other tests take too can last longer.
    fn turn(&self) -> HookLink {
        let mut link = HookLink::new(&self.id);
        for _ in 0..20 {
            link.turn_in(&self.desk().store, |body| self.respond(body)).unwrap();
            if !link.unfinished() {
                return link;
            }
        }
        panic!("the scripts did not all get there");
    }

    /// The environment starts, in a core of its own, with the list that This
    /// PC gives it.
    fn start(&self) {
        *self.guest.borrow_mut() = Guest::new();
        let list = hooks_for_start_in(&self.desk().store, &self.id).unwrap();
        self.guest.borrow_mut().seeded(&|look| Ok(self.guest(look)), list, soon());
        self.contact.set(Contact::Here);
    }

    fn tick(&self, tick: &[&str], untick: &[&str]) -> Result<Listing, String> {
        self.desk().tick_away("guard", &self.id, &keys(tick), &keys(untick))
    }

    fn listing(&self) -> Listing {
        self.desk().listing(self.pc.index(), "", BTreeMap::new())
    }

    fn there(&self, account: &str) -> Option<There> {
        self.there_of("guard", account)
    }

    fn there_of(&self, name: &str, account: &str) -> Option<There> {
        self.listing().hooks.iter().find(|h| h.name == name)?.away.iter().find(|on| on.account == account).map(|on| on.there)
    }

    fn approve(&self, form: &Form) -> Listing {
        self.approve_as("guard", form)
    }

    fn approve_as(&self, name: &str, form: &Form) -> Listing {
        let view = self.desk().view(name, form.clone(), vec![], None).unwrap();
        let new = !self.pc.index().hooks.contains_key(name);
        self.desk().approve(name, form.clone(), &view.digest, &view.program.unwrap(), vec![], None, new, &view.covers).unwrap()
    }

    fn delete(&self, name: &str) -> Listing {
        let covers = self.desk().without(&self.pc.index(), name).1;
        self.desk().delete(name, &covers).unwrap()
    }

    /// How often the account runs the script of a hook's approved version.
    fn copies(&self, name: &str, account: &str) -> usize {
        copies(&self.env.text(account), &self.pc.index().hooks[name].digest)
    }
}

fn copies(text: &str, digest: &str) -> usize {
    text.matches(digest).count()
}

fn text_of(text: &str) -> Form {
    Form { text: text.into(), ..form() }
}

fn asleep(code: Option<Code>, same: bool, open: bool) -> Option<There> {
    Some(There::Asleep { last: Last { code, same, open } })
}

fn sending(code: Option<Code>, same: bool, open: bool) -> Option<There> {
    Some(There::Sending { last: Last { code, same, open } })
}

const TOLD: Option<There> = Some(There::Told { code: Code::Runs });
const SENDING: Option<There> = Some(There::Sending { last: Last { code: None, same: false, open: false } });

/// Two hooks, `guard` and `watch`, that run in the environment, and then what
/// `change` makes of them while it runs or is stopped.
fn crossed(tag: &str, stopped: bool, change: impl Fn(&Pair)) -> (Pair, HookLink) {
    let pair = Pair::new(&format!("{tag}-{stopped}"));
    for (name, text) in [("guard", "exit 0\n"), ("watch", "exit 1\n")] {
        pair.approve_as(name, &text_of(text));
        pair.desk().tick_away(name, &pair.id, &keys(&[WORK]), &[]).unwrap();
    }
    drop(pair.turn());
    assert_eq!((pair.copies("guard", WORK), pair.copies("watch", WORK)), (1, 1));
    if stopped {
        pair.contact.set(Contact::Stopped);
    }
    change(&pair);
    if stopped {
        pair.start();
    }
    let link = pair.turn();
    (pair, link)
}

#[test]
fn a_hook_that_takes_a_deleted_ones_name_takes_nothing_else_of_it() {
    for stopped in [false, true] {
        let (pair, _link) = crossed("crossed-freed", stopped, |pair| {
            let gone = pair.pc.index().hooks["guard"].digest.clone();
            pair.delete("guard");
            pair.desk().rename("watch", "guard").unwrap();
            // Until the environment has answered, the old one is still told of.
            let there = pair.there("claude/work").unwrap();
            assert!(!matches!(there, There::Told { .. }) && there.code().unwrap().now() == Now::Runs, "{there:?}");
            assert_eq!(copies(&pair.env.text(WORK), &gone), 1);
        });
        assert_eq!((pair.copies("guard", WORK), pair.there(WORK)), (1, TOLD));
        assert_eq!(pair.env.text(WORK).matches("guard.sh").count(), 1, "the deleted one is out");
        pair.tick(&[], &[WORK]).unwrap();
        let _link = pair.turn();
        assert_eq!((pair.env.text(WORK).contains("guard.sh"), pair.there(WORK)), (false, None));
    }
}

#[test]
fn two_hooks_that_swap_their_names_keep_their_entries() {
    for stopped in [false, true] {
        let (pair, _link) = crossed("crossed-swap", stopped, |pair| {
            for (from, to) in [("guard", "other"), ("watch", "guard"), ("other", "watch")] {
                pair.desk().rename(from, to).unwrap();
            }
        });
        assert_eq!((pair.copies("guard", WORK), pair.copies("watch", WORK)), (1, 1));
        assert_eq!((pair.there(WORK), pair.there_of("watch", WORK)), (TOLD, TOLD));
        pair.tick(&[], &[WORK]).unwrap();
        let _link = pair.turn();
        assert_eq!((pair.copies("guard", WORK), pair.copies("watch", WORK)), (0, 1), "each goes by itself");
    }
}

#[test]
fn two_hooks_that_swap_their_scripts_run_each_once() {
    for stopped in [false, true] {
        let (pair, _link) = crossed("crossed-scripts", stopped, |pair| {
            for (name, text) in [("guard", "exit 3\n"), ("watch", "exit 0\n"), ("guard", "exit 1\n")] {
                pair.approve_as(name, &text_of(text));
            }
        });
        assert_eq!((pair.copies("guard", WORK), pair.copies("watch", WORK)), (1, 1));
        assert_eq!(pair.env.text(WORK).matches("guard.sh").count(), 2);
        assert_eq!((pair.there(WORK), pair.there_of("watch", WORK)), (TOLD, TOLD));
    }
}

#[test]
fn a_renamed_hook_with_a_new_version_goes_on_until_that_is_there() {
    for stopped in [false, true] {
        let before = RefCell::new(String::new());
        let (pair, link) = crossed("crossed-version", stopped, |pair| {
            before.replace(pair.env.text(WORK));
            pair.desk().rename("guard", "keeper").unwrap();
            pair.approve_as("keeper", &text_of("exit 2\n"));
            pair.scripts.set(Way::Refused);
        });
        assert_eq!(pair.env.text(WORK), *before.borrow(), "the version before stays");
        let there = pair.there_of("keeper", WORK).unwrap();
        assert!(!matches!(there, There::Told { .. }) && there.code() == Some(Code::Missing { now: Now::Runs }), "{there:?}");
        drop(link);
        pair.scripts.set(Way::Through);
        let _link = pair.turn();
        assert_eq!((pair.copies("keeper", WORK), pair.env.text(WORK).matches("guard.sh").count()), (1, 2));
        assert_eq!((pair.there_of("keeper", WORK), pair.there_of("watch", WORK)), (TOLD, TOLD));
    }
}

/// What a write that broke off, a list that broke off or an earlier Luna left:
/// the same entry twice, and notes that are of no hook of the list.
#[test]
fn every_copy_comes_out_whatever_left_it() {
    for stopped in [false, true] {
        for (listed, noted) in [(true, true), (true, false), (false, true), (false, false)] {
            let (pair, _link) = crossed(&format!("crossed-copies-{listed}-{noted}"), stopped, |pair| {
                let mut file: Value = serde_json::from_str(&pair.env.text(WORK)).unwrap();
                let groups = file["hooks"][EVENT].as_array_mut().unwrap();
                groups.extend(groups.clone());
                pair.env.write(WORK, &file.to_string());
                // The note is under a name, and one more is of nothing listed.
                let mut index = pair.env.index();
                let id = pair.pc.index().hooks["guard"].id.clone();
                let laid = index.laid(WORK, &id);
                index.set_laid(WORK, &id, Laid::default());
                index.set_laid(WORK, "guard", Laid { now: None, next: laid.now });
                if !noted {
                    index.laid.clear();
                }
                pair.guest(false).store.save(&index).unwrap();
                if !listed {
                    pair.tick(&[], &[WORK]).unwrap();
                    pair.desk().tick_away("watch", &pair.id, &[], &keys(&[WORK])).unwrap();
                }
            });
            let once = usize::from(listed);
            assert_eq!((pair.copies("guard", WORK), pair.copies("watch", WORK)), (once, once), "{listed} {noted} {stopped}");
            assert_eq!(pair.there(WORK), if listed { TOLD } else { None });
            assert!(listed || pair.env.index().laid.is_empty());
        }
    }
}

/// The start of a removal is on the disk, and the rest is not.
#[test]
fn a_removal_that_broke_off_is_finished() {
    for stopped in [false, true] {
        for written in [true, false] {
            let (pair, _link) = crossed(&format!("crossed-broken-{written}"), stopped, |pair| {
                let (guard, mut index) = (pair.pc.index().hooks["guard"].clone(), pair.env.index());
                pair.delete("guard");
                pair.desk().rename("watch", "guard").unwrap();
                // Luna ended with the note made, before or after the write.
                index.hooks.remove(&guard.id);
                pair.guest(false).store.save(&index).unwrap();
                if written {
                    let mut file: Value = serde_json::from_str(&pair.env.text(WORK)).unwrap();
                    let groups = file["hooks"][EVENT].as_array_mut().unwrap();
                    groups.retain(|group| !group.to_string().contains(&guard.digest));
                    pair.env.write(WORK, &file.to_string());
                }
            });
            assert_eq!((pair.copies("guard", WORK), pair.there(WORK)), (1, TOLD));
            assert_eq!(pair.env.text(WORK).matches("guard.sh").count(), 1, "{written}");
            assert_eq!(pair.env.index().laid[WORK].len(), 1);
        }
    }
}

#[test]
fn it_runs_only_while_the_newest_answer_says_so() {
    let pair = Pair::new("places-newest");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    for lost in [Ok(None), Ok(Some(b"{}".to_vec())), Err("gone".to_owned())] {
        let link = pair.turn();
        assert_eq!(pair.there(WORK), TOLD);
        let mut next = HookLink::new(&pair.id);
        assert_eq!(next.turn_in(&pair.desk().store, |_| lost.clone()).is_err(), lost.is_err());
        assert_eq!(pair.there(WORK), asleep(Some(Code::Runs), true, false), "{lost:?}");
        drop((link, next));
    }
    // A script that was refused after the list was answered is the newest too.
    pair.approve(&text_of("exit 2\n"));
    pair.scripts.set(Way::Refused);
    let _link = pair.turn();
    assert_eq!(pair.there(WORK), asleep(Some(Code::Missing { now: Now::Runs }), true, true));
}

/// Whatever was sent and not answered may have been done, so it is told of and
/// a deletion names it.
#[test]
fn what_may_have_got_there_stays_on_the_page() {
    let named = |pair: &Pair| {
        let covers = pair.desk().without(&pair.pc.index(), "guard").1;
        covers.into_iter().map(|c| c.account).collect::<Vec<_>>()
    };
    // The script came and was written, and the answer never did.
    let pair = Pair::new("places-unanswered");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    pair.scripts.set(Way::Unanswered);
    assert!(HookLink::new(&pair.id).turn_in(&pair.desk().store, |body| pair.respond(body)).is_err());
    assert_eq!(pair.copies("guard", WORK), 1);
    pair.contact.set(Contact::Silent);
    pair.tick(&[], &[WORK]).unwrap();
    assert_eq!(pair.there(WORK), asleep(Some(Code::Missing { now: Now::Nothing }), false, true));
    assert_eq!(named(&pair), [WORK]);
    assert!(pair.delete("guard").hooks[0].deleted, "it goes on being listed");
    pair.scripts.set(Way::Through);
    pair.contact.set(Contact::Here);
    let _link = pair.turn();
    assert_eq!((pair.listing().hooks, pair.env.text(WORK).contains("guard.sh")), (vec![], false));

    // The list came with a start, for a version that was there already.
    let pair = Pair::new("places-started");
    pair.approve(&form());
    pair.tick(&[HOME], &[]).unwrap();
    drop(pair.turn());
    pair.contact.set(Contact::Stopped);
    pair.tick(&[WORK], &[]).unwrap();
    pair.start();
    assert_eq!(pair.copies("guard", WORK), 1);
    pair.contact.set(Contact::Silent);
    pair.tick(&[], &[WORK]).unwrap();
    assert_eq!(pair.there(WORK), asleep(None, true, true));
    assert_eq!(named(&pair), [HOME, WORK]);

    // One that was still to be written when it last answered.
    let pair = Pair::new("places-later");
    pair.approve(&form());
    pair.env.write(WORK, "{ not JSON");
    pair.tick(&[WORK], &[]).unwrap();
    let link = pair.turn();
    assert_eq!(pair.there(WORK), Some(There::Told { code: Code::Failed { now: Now::Nothing } }));
    drop(link);
    pair.contact.set(Contact::Silent);
    pair.tick(&[], &[WORK]).unwrap();
    assert_eq!((pair.there(WORK).is_some(), named(&pair)), (true, keys(&[WORK])));
}

#[test]
fn an_entry_in_a_file_that_cannot_be_read_is_still_told_of() {
    let pair = Pair::new("places-unread");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    let text = pair.env.text(WORK);
    pair.env.write(WORK, "{ not JSON");
    pair.tick(&[], &[WORK]).unwrap();
    let link = pair.turn();
    let failed = Code::Failed { now: Now::Entry };
    assert_eq!(pair.there(WORK), Some(There::Told { code: failed }));
    drop(link);
    for contact in [Contact::Stopped, Contact::Silent] {
        pair.contact.set(contact);
        assert_eq!(pair.there(WORK), asleep(Some(failed), true, false), "{contact:?}");
        let covers = pair.desk().without(&pair.pc.index(), "guard").1;
        assert_eq!((covers.len(), covers[0].stays), (1, Some(Stays::Unread)));
    }
    pair.contact.set(Contact::Here);
    pair.env.write(WORK, &text);
    let _link = pair.turn();
    assert_eq!((pair.there(WORK), pair.env.text(WORK).contains("guard.sh")), (None, false));
}

/// Of a version whose folder cannot be read it is not said that the script is
/// still to come: sending it again would change nothing.
#[cfg(unix)]
#[test]
fn a_version_that_cannot_be_read_there_is_not_asked_for_again() {
    use std::os::unix::fs::PermissionsExt;
    let pair = Pair::new("places-folder");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    let text = pair.env.text(WORK);
    let digest = pair.pc.index().hooks["guard"].digest.clone();
    let folder = pair.guest(false).store.root.join(&digest);
    let mode = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    if std::fs::read_dir(&folder).is_ok() {
        return; // Root reads it all the same.
    }
    let link = pair.turn();
    let there = pair.there(WORK);
    mode(0o700);
    assert_eq!(there, Some(There::Told { code: Code::Failed { now: Now::Entry } }));
    assert_eq!(pair.env.text(WORK), text);
    drop(link);
    let _link = pair.turn();
    assert_eq!(pair.there(WORK), TOLD);
}

/// Each code that a person has to act on is kept word for word while the
/// environment cannot be asked, and the deletion goes by it.
#[test]
fn what_was_said_last_is_kept_for_one_that_is_stopped_or_silent() {
    let pair = Pair::new("places-kept");
    pair.approve(&form());
    pair.tick(&[WORK, HOME], &[]).unwrap();
    drop(pair.turn());
    let changed = pair.env.text(WORK).replace(MATCHER, "Bash");
    pair.env.write(WORK, &changed);
    pair.tick(&[], &[WORK]).unwrap();
    drop(pair.turn());
    let code = Code::Changed { file: HookFile::Settings };
    for (contact, stays) in
        [(Contact::Stopped, Stays::Changed), (Contact::Silent, Stays::Changed), (Contact::Old, Stays::Old), (Contact::Here, Stays::Changed)]
    {
        pair.contact.set(contact);
        assert_eq!(pair.there(WORK).unwrap().code(), Some(code), "{contact:?}");
        let covers = pair.desk().without(&pair.pc.index(), "guard").1;
        let stayed: Vec<_> = covers.iter().map(|c| (c.account.as_str(), c.stays)).collect();
        assert_eq!(stayed, [(HOME, (contact == Contact::Old).then_some(Stays::Old)), (WORK, Some(stays))], "{contact:?}");
    }
    // The start does not take it out either.
    pair.start();
    assert_eq!(pair.env.text(WORK), changed);
}

#[test]
fn a_box_is_cleared_whatever_luna_the_environment_has_and_a_yes_names_the_ticked() {
    let pair = Pair::new("places-older");
    pair.approve(&form());
    pair.tick(&[WORK, HOME], &[]).unwrap();
    drop(pair.turn());
    pair.contact.set(Contact::Old);
    pair.tick(&[], &[WORK]).unwrap();
    assert_eq!(pair.pc.index().hooks["guard"].environments[&pair.id], [HOME.to_owned()].into());
    assert_eq!(pair.there(WORK), asleep(Some(Code::Runs), false, false));
    let next = text_of("exit 2\n");
    let view = pair.desk().view("guard", next, vec![], None).unwrap();
    assert_eq!(view.covers.iter().map(|c| c.account.as_str()).collect::<Vec<_>>(), [HOME], "nothing comes to the other");
    pair.tick(&[], &[HOME]).unwrap();
    pair.contact.set(Contact::Here);
    let _link = pair.turn();
    assert!(!pair.env.text(WORK).contains("guard.sh") && !pair.env.text(HOME).contains("guard.sh"));
}

/// A click waits for no session to end. One that the time ran out on is not
/// forgotten, and nothing waits past the time.
#[test]
fn a_click_that_the_time_ran_out_on_is_done_with_the_next_message() {
    let pair = Pair::new("places-late");
    pair.approve(&form());
    pair.tick(&[WORK, CODEX], &[]).unwrap();
    pair.scripts.set(Way::Refused);
    drop(pair.turn());
    pair.scripts.set(Way::Through);
    let paths: Vec<_> = pair.env.0.accounts.iter().map(|a| a.path.clone()).collect();
    let running: Vec<_> = paths.iter().map(|path| crate::account_use::running_on(path)).collect();
    let version = pair.desk().store.version(&pair.pc.index().hooks["guard"].digest).unwrap();
    pair.guest(false).store.put(&version).unwrap();
    let list = Offer::List(HookList::of(&pair.pc.index(), &pair.id)).bytes();
    // Taken in, with no time left for the accounts. Another test can have the
    // lock, and then not even that was done.
    let until = soon();
    loop {
        let started = Instant::now();
        let answer = pair.respond_by(&list, started);
        assert!(started.elapsed() < Duration::from_secs(5));
        if answer.is_some() {
            break;
        }
        assert!(Instant::now() < until);
    }
    assert_eq!((pair.copies("guard", WORK), pair.copies("guard", CODEX)), (0, 0));
    pair.respond_by(&list, soon()).unwrap();
    assert_eq!((pair.copies("guard", WORK), pair.copies("guard", CODEX)), (1, 1), "written under the sessions that go on");
    drop(running);
}

/// A helper there may not have ended: nothing is written, and nothing is
/// promised.
#[test]
fn an_account_that_must_be_left_alone_promises_nothing_and_is_done_once_it_is_free() {
    for account in [WORK, CODEX] {
        for tick in [true, false] {
            let pair = Pair::new(&format!("places-blocked-{tick}"));
            pair.approve(&form());
            if !tick {
                pair.tick(&[account], &[]).unwrap();
                let _link = pair.turn();
                assert_eq!(pair.there(account), TOLD);
            }
            let before = pair.env.text(account);
            pair.blocked.set(true);
            let (on, off): (&[&str], &[&str]) = if tick { (&[account], &[]) } else { (&[], &[account]) };
            pair.tick(on, off).unwrap();
            let now = if tick { Now::Nothing } else { Now::Runs };
            drop(pair.turn());
            let link = pair.turn();
            assert_eq!(pair.there(account), Some(There::Told { code: Code::Failed { now } }), "{account} {tick}");
            assert_eq!(pair.env.text(account), before);
            let (_, covers) = pair.desk().without(&pair.pc.index(), "guard");
            let stays: Vec<_> = covers.iter().map(|c| (c.account.as_str(), c.stays)).collect();
            assert_eq!(stays, [(account, Some(Stays::Unread))], "{tick}");
            drop(link);
            // Under a session that goes on: the click still counts.
            let path = pair.env.0.accounts.iter().find(|a| account_key(a.provider, &a.name) == account).unwrap().path.clone();
            let running = crate::account_use::running_on(&path);
            pair.blocked.set(false);
            let _link = pair.turn();
            assert_eq!((pair.there(account), pair.copies("guard", account) > 0), (if tick { TOLD } else { None }, tick), "{account}");
            drop(running);
        }
    }
}

#[test]
fn a_click_on_a_hook_that_could_not_be_written_stays_one() {
    let pair = Pair::new("places-failed-click");
    pair.approve(&form());
    let path = pair.env.0.accounts.iter().find(|a| account_key(a.provider, &a.name) == WORK).unwrap().path.clone();
    let running = crate::account_use::running_on(&path);
    pair.env.write(WORK, "{ not json");
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    assert_eq!((pair.there(WORK).unwrap().code().unwrap().now(), pair.copies("guard", WORK)), (Now::Nothing, 0));
    pair.env.write(WORK, "{}");
    let _link = pair.turn();
    assert_eq!((pair.there(WORK), pair.copies("guard", WORK)), (TOLD, 1), "written under the session that goes on");
    drop(running);
}

/// A click counts once: what comes later by itself waits for the sessions.
#[test]
fn an_account_in_use_gets_only_what_was_clicked() {
    let pair = Pair::new("places-in-use");
    pair.approve(&form());
    let path = pair.env.0.accounts.iter().find(|a| account_key(a.provider, &a.name) == WORK).unwrap().path.clone();
    let running = crate::account_use::running_on(&path);
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    assert_eq!(pair.copies("guard", WORK), 1);
    pair.env.write(WORK, "{}");
    let link = pair.turn();
    assert!(!matches!(pair.there(WORK), TOLD) && pair.env.text(WORK) == "{}", "it is written once nothing runs there");
    drop((running, link));
    let _link = pair.turn();
    assert_eq!((pair.there(WORK), pair.copies("guard", WORK)), (TOLD, 1));
}

#[test]
fn the_longest_list_fits_into_its_share_of_a_start() {
    let hex = |i: usize, n: usize| format!("{i:0n$x}");
    let accounts: BTreeSet<_> = (0..MAX_TICKED).map(|i| format!("claude/{i:0>64}")).collect();
    let of = |i| Listed { name: format!("{i:0>64}"), id: hex(i, 32), digest: hex(i, 64), accounts: accounts.clone() };
    let list = HookList((0..MAX_LISTED).map(of).collect());
    assert!(list.valid());
    let bytes = Offer::List(list).bytes().len();
    assert!(bytes < HOOKS_SHARE.min(HOOKS_WIRE), "{bytes}");
}

#[test]
fn a_tick_in_an_environment_runs_only_by_its_own_word() {
    let pair = Pair::new("places-word");
    let listing = pair.approve(&form());
    assert_eq!(listing.hooks[0].away, [], "every environment starts unticked");
    assert_eq!(
        listing.environments[0].accounts,
        [WORK, HOME, CODEX].map(String::from).into_iter().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
    );
    pair.tick(&[WORK, CODEX], &[]).unwrap();
    assert_eq!((pair.there(WORK), pair.there(CODEX)), (SENDING, SENDING));
    let link = pair.turn();
    assert_eq!((pair.there(WORK), pair.there(CODEX), pair.there(HOME)), (TOLD, TOLD, None));
    assert!(pair.env.text(WORK).contains("guard") && !pair.pc.text(WORK).contains("guard"));
    // Another tick says nothing against what was told of this one.
    pair.tick(&[HOME], &[]).unwrap();
    assert_eq!((pair.there(WORK), pair.there(HOME)), (TOLD, SENDING));
    // With the connection goes its word.
    drop(link);
    assert_eq!(pair.there(WORK), sending(Some(Code::Runs), true, false));
    pair.contact.set(Contact::Stopped);
    assert_eq!((pair.there(WORK), pair.there(HOME)), (asleep(Some(Code::Runs), true, false), asleep(None, false, false)));
}

#[test]
fn a_script_that_does_not_get_there_leaves_the_version_before() {
    let pair = Pair::new("places-lost");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    // This PC cannot read its own copy, so there is nothing to send.
    let script = pair.desk().store.script(&pair.pc.index().hooks["guard"].digest, "guard.sh");
    let kept = std::fs::read(&script).unwrap();
    std::fs::write(&script, "exit 9\n").unwrap();
    let link = pair.turn();
    assert_eq!(pair.there(WORK), Some(There::Unsent { now: Now::Nothing }));
    drop(link);
    std::fs::write(&script, kept).unwrap();
    let link = pair.turn();
    assert_eq!(pair.there(WORK), TOLD);
    let before = pair.env.text(WORK);
    drop(link);
    pair.approve(&text_of("exit 2\n"));
    pair.tick(&[HOME], &[]).unwrap();
    pair.scripts.set(Way::Refused);
    let link = pair.turn();
    let missing = |now| asleep(Some(Code::Missing { now }), true, true);
    assert_eq!(pair.there(WORK), missing(Now::Runs), "the one before goes on");
    assert_eq!(pair.there(HOME), missing(Now::Nothing), "and goes to nobody new");
    assert_eq!((pair.env.text(WORK), pair.env.text(HOME).contains("guard")), (before.clone(), false));
    drop(link);
    pair.scripts.set(Way::Through);
    let _link = pair.turn();
    assert_eq!((pair.there(WORK), pair.there(HOME)), (TOLD, TOLD));
    assert_ne!(pair.env.text(WORK), before);
}

#[test]
fn a_connection_that_breaks_never_leaves_a_word_that_it_runs() {
    let pair = Pair::new("places-broken");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    let mut link = HookLink::new(&pair.id);
    let sent = Cell::new(0);
    let broken = link.turn_in(&pair.desk().store, |body| {
        sent.set(sent.get() + 1);
        if sent.get() == 1 {
            pair.respond(body)
        } else {
            Err("gone".into())
        }
    });
    assert_eq!(broken, Err("gone".into()));
    let missing = asleep(Some(Code::Missing { now: Now::Nothing }), true, true);
    assert_eq!(pair.there(WORK), missing);
    drop(link);
    pair.contact.set(Contact::Silent);
    assert_eq!(pair.there(WORK), missing);
}

#[test]
fn what_is_unticked_or_deleted_comes_out_and_is_listed_until_then() {
    let pair = Pair::new("places-out");
    pair.approve(&form());
    pair.tick(&[WORK, HOME], &[]).unwrap();
    drop(pair.turn());
    pair.contact.set(Contact::Stopped);
    pair.tick(&[], &[WORK]).unwrap();
    assert_eq!(pair.there(WORK), asleep(Some(Code::Runs), false, false), "still there until it starts");
    let (_, covers) = pair.desk().without(&pair.pc.index(), "guard");
    let named: Vec<_> = covers.iter().map(|c| (c.environment.as_deref(), c.account.as_str())).collect();
    assert_eq!(named, [(Some("dev-box"), HOME), (Some("dev-box"), WORK)]);
    let listing = pair.desk().delete("guard", &covers).unwrap();
    assert!(listing.hooks[0].deleted, "it is still in the environment");
    pair.contact.set(Contact::Here);
    let _link = pair.turn();
    assert_eq!(pair.desk().listing(pair.pc.index(), "", BTreeMap::new()).hooks, []);
    assert!(!pair.env.text(WORK).contains("guard") && !pair.env.text(HOME).contains("guard"));
}

#[test]
fn a_yes_or_a_deletion_that_another_environment_joined_is_refused() {
    let pair = Pair::new("places-covers");
    pair.approve(&form());
    let (_, covers) = pair.desk().without(&pair.pc.index(), "guard");
    let next = Form { text: "exit 2\n".into(), ..form() };
    let view = pair.desk().view("guard", next.clone(), vec![], None).unwrap();
    pair.tick(&[WORK], &[]).unwrap();
    assert!(pair.desk().delete("guard", &covers).is_err());
    let yes = pair.desk().approve("guard", next, &view.digest, &view.program.unwrap(), vec![], None, false, &view.covers);
    assert!(yes.is_err());
}

#[test]
fn an_environment_that_is_too_old_or_has_no_such_account_takes_no_tick() {
    let pair = Pair::new("places-old");
    pair.approve(&form());
    assert!(pair.tick(&["claude/nobody"], &[]).unwrap_err().contains("no account"));
    pair.contact.set(Contact::Old);
    assert!(pair.tick(&[WORK], &[]).unwrap_err().starts_with("Update dev-box first"));
    assert!(pair.desk().tick_away("guard", "another", &keys(&[WORK]), &[]).is_err());
    assert!(pair.pc.index().hooks["guard"].environments.is_empty());
}

#[test]
fn a_rename_on_this_pc_keeps_the_entry_there() {
    let pair = Pair::new("places-renamed");
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    let before = pair.env.text(WORK);
    pair.desk().rename("guard", "watch").unwrap();
    let _link = pair.turn();
    assert_eq!(pair.env.text(WORK), before);
    let listing = pair.desk().listing(pair.pc.index(), "", BTreeMap::new());
    assert_eq!(listing.hooks.len(), 1);
    assert_eq!((listing.hooks[0].name.as_str(), listing.hooks[0].away[0].there), ("watch", There::Told { code: Code::Runs }));
}

#[test]
fn an_account_renamed_inside_loses_the_hook_and_the_page_says_where_it_was() {
    // By that Luna, and behind its back.
    [true, false].into_iter().for_each(renamed_inside);
}

fn renamed_inside(told: bool) {
    let pair = Pair::new(&format!("places-inside-{told}"));
    pair.approve(&form());
    pair.tick(&[WORK], &[]).unwrap();
    drop(pair.turn());
    let accounts = pair.env.0.base.join("accounts").join(Provider::Claude.accounts_dir());
    std::fs::rename(accounts.join("work"), accounts.join("office")).unwrap();
    if told {
        follow_account(&pair.env.0.dirs, Provider::Claude, "work", Some("office")).unwrap();
    }
    let mut env = Bench(pair.env.0);
    env.0.accounts.iter_mut().filter(|a| a.name == "work").for_each(|a| {
        a.path = a.path.replace("work", "office");
        a.name = "office".into();
    });
    let pair = Pair { env, ..pair };
    let _link = pair.turn();
    assert_eq!(pair.there(WORK), Some(There::Told { code: Code::NoAccount }));
    assert_eq!(pair.there("claude/office"), None, "nothing is left there, and it is not ticked");
    assert!(!std::fs::read_to_string(accounts.join("office").join("settings.json")).unwrap().contains("guard"));
    // Out of reach, it promises nothing for an account that is gone.
    for contact in [Contact::Stopped, Contact::Silent, Contact::Old] {
        pair.contact.set(contact);
        assert_eq!(pair.there(WORK), asleep(Some(Code::NoAccount), true, false));
    }
}

#[test]
fn a_changed_entry_and_an_equal_own_hook_are_told_with_their_file() {
    let pair = Pair::new("places-changed");
    pair.approve(&form());
    let own = pair.env.0.base.join("own.sh");
    write_file(&own, form().text.as_bytes()).unwrap();
    let handler = json!({ "type": "command", "command": "bash", "args": [own.to_str().unwrap()] });
    pair.env.write(HOME, &json!({ "hooks": { EVENT: [{ "matcher": form().matcher, "hooks": [handler] }] } }).to_string());
    pair.tick(&[WORK, HOME], &[]).unwrap();
    drop(pair.turn());
    let text = pair.env.text(WORK);
    let changed = text.replace(MATCHER, "Bash");
    assert_ne!(text, changed);
    pair.env.write(WORK, &changed);
    let _link = pair.turn();
    assert_eq!(pair.there(WORK), Some(There::Told { code: Code::Changed { file: HookFile::Settings } }));
    assert_eq!(pair.there(HOME), Some(There::Told { code: Code::Twin { file: HookFile::Settings } }));
    assert_eq!(pair.env.text(WORK), changed, "it is the person's to settle there");
}

#[test]
fn a_script_altered_inside_gets_no_grant_and_is_sent_again() {
    let pair = Pair::new("places-altered");
    pair.approve(&form());
    pair.tick(&[CODEX], &[]).unwrap();
    drop(pair.turn());
    let desk = pair.guest(false);
    let granted = |desk: &Desk| {
        let started = desk.started(&pair.env.index(), desk.account(CODEX).unwrap()).unwrap();
        (!started.grants.launch_state().is_empty(), started.skipped.len())
    };
    assert_eq!(granted(&desk), (true, 0));
    let digest = &pair.pc.index().hooks["guard"].digest;
    std::fs::write(desk.store.script(digest, &form().script), "exit 0\n").unwrap();
    assert_eq!(granted(&desk), (false, 1));
    let _link = pair.turn();
    assert_eq!((pair.there(CODEX), granted(&pair.guest(false))), (TOLD, (true, 0)));
}

#[test]
fn an_environment_without_the_interpreter_says_so() {
    let pair = Pair::new("places-lacks");
    // The machine that runs this can have a shell of its own.
    pair.approve(&Form { interpreter: Interpreter::Node, script: "guard.js".into(), ..form() });
    pair.tick(&[WORK], &[]).unwrap();
    std::fs::remove_dir_all(pair.env.0.base.join("programs")).unwrap();
    let _link = pair.turn();
    assert_eq!(pair.there(WORK), Some(There::Told { code: Code::Lacks { what: Lack::Interpreter, now: Now::Nothing } }));
}

#[test]
fn neither_side_takes_what_was_not_asked_for() {
    let list =
        HookList(vec![Listed { name: "guard".into(), id: "1".repeat(32), digest: "a".repeat(64), accounts: [WORK.to_owned()].into() }]);
    assert!(list.valid());
    let bad = |change: &dyn Fn(&mut Listed)| {
        let mut list = list.clone();
        change(&mut list.0[0]);
        !list.valid()
    };
    assert!(bad(&|l| l.name = "../guard".into()) && bad(&|l| l.digest = "../x".into()));
    assert!(bad(&|l| l.id = "../x".into()) && bad(&|l| l.id = String::new()));
    assert!(bad(&|l| l.accounts = ["claude/../x".to_owned()].into()) && bad(&|l| l.accounts = ["gemini/x".to_owned()].into()));
    assert!(!HookList(vec![list.0[0].clone(), list.0[0].clone()]).valid());

    let version = Version::new(form()).unwrap();
    let header = String::from_utf8(version.stored()).unwrap();
    assert!(guest::checked(&list, &version.digest(), &header, form().text).is_err(), "a version that the list does not name");
    let mut named = list.clone();
    named.0[0].digest = version.digest();
    assert!(guest::checked(&named, &version.digest(), &header, form().text).is_ok());
    assert!(guest::checked(&named, &version.digest(), &header, "exit 0\n".into()).is_err(), "another script under its name");

    let read = |report: Value, known: bool| Report::read(report.to_string().as_bytes(), &list, |_| known);
    let (ours, other) = ("1".repeat(32), "2".repeat(32));
    let on = |id: &str, account: &str, code: Value| json!({ "accounts": [], "missing": [], "hooks": { id: { account: code } } });
    let runs = || json!({ "is": "runs" });
    assert_eq!(read(on(&ours, WORK, runs()), false).unwrap().hooks.len(), 1);
    assert_eq!(read(on(&other, WORK, runs()), false).unwrap().hooks.len(), 0, "a hook This PC never sent");
    assert_eq!(read(on(&other, WORK, runs()), true).unwrap().hooks.len(), 1);
    assert!(read(on(&ours, "claude/a\u{1b}[2J", runs()), false).is_none());
    let told = read(on(&ours, WORK, json!({ "is": "runs", "why": "text" })), false).unwrap();
    assert!(!serde_json::to_string(&told).unwrap().contains("text"), "no text of its own is kept");
    assert!(read(on(&ours, WORK, json!({ "is": "text" })), false).is_none());
    assert!(read(json!({ "accounts": [], "missing": ["b".repeat(64)], "hooks": {} }), false).is_none());
}
