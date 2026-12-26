//! The environments that a hook of the Library's is ticked for, on This PC:
//! what each is sent, what it answered, and what the page says of it. That a
//! hook runs there is only ever its own word, the newest, of just the version
//! and the tick that stand now (docs/adr/0049, 7). What was sent and not
//! answered may have been done all the same, so it counts as there.

use super::*;
use std::time::{Duration, Instant};

/// The last answer of each environment, in a file by its id: what is said of
/// one that is stopped.
const FOLDER: &str = "environments";
/// How often one is asked again with nothing new to send.
const AGAIN: Duration = Duration::from_secs(20);
/// How long one turn may go on sending scripts: the same connection has the
/// heartbeat to carry.
const TURN: Duration = Duration::from_secs(5);

/// What an environment said, and of which list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Answer {
    list: HookList,
    /// The accounts it has.
    accounts: BTreeSet<String>,
    /// By `Item::id`.
    hooks: BTreeMap<String, Had>,
}

/// What is known of one hook in an environment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Had {
    /// What it was called here last, for one that is deleted since.
    name: String,
    /// Its own words, by account.
    codes: BTreeMap<String, Code>,
    /// The accounts that a message with no answer yet may have brought it to.
    #[serde(default)]
    open: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Told {
    answer: Answer,
    /// The connection it was told on, while that lasts.
    link: Option<u64>,
    went: Went,
}

/// What came of the messages of the last turn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Went {
    #[default]
    Through,
    /// A script did not get there.
    Short,
    /// The newest got no answer, or none that it was done.
    Lost,
}

/// What one environment told. None: not read yet.
type Place = std::sync::Arc<Mutex<Option<Told>>>;

/// Each has a lock of its own, as its answers are saved under it: a disk that
/// is slow over one holds up no other.
static TOLD: Mutex<BTreeMap<String, Place>> = Mutex::new(BTreeMap::new());

fn place(id: &str) -> Place {
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).entry(id.into()).or_default().clone()
}

/// `run` while what `id` told is another's to change.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn hooks_held_for_test(id: &str, run: impl FnOnce()) {
    let place = place(id);
    let _held = place.lock().unwrap();
    run();
}

/// Looks at what came of the last list, of any connection and any run of
/// Luna, and changes it.
fn tell<T>(store: &Store, id: &str, change: impl FnOnce(&mut Told) -> T) -> T {
    let place = place(id);
    let mut held = place.lock().unwrap_or_else(|e| e.into_inner());
    let told = held.get_or_insert_with(|| Told { answer: store.answer(id).unwrap_or_default(), ..Told::default() });
    let before = told.clone();
    let out = change(told);
    if told.answer != before.answer {
        // Under the lock, so that an older one is never written over it.
        if let Err(e) = store.save_answer(id, &told.answer) {
            crate::log::warn("library", &format!("what an environment said of the hooks was not kept: {e}"));
        }
    }
    let changed = *told != before;
    drop(held);
    if changed {
        crate::emit::to_ui("library://hooks", serde_json::json!({ "id": id }));
    }
    out
}

fn told(store: &Store, id: &str) -> Told {
    tell(store, id, |told| told.clone())
}

/// Before anything goes out that can write an entry: noted first, so that no
/// lost answer and no end of Luna leaves one of which nothing is said.
fn may_be_there<'a>(told: &mut Told, hooks: impl Iterator<Item = &'a Listed>) {
    for listed in hooks {
        let had = told.answer.hooks.entry(listed.id.clone()).or_default();
        had.name.clone_from(&listed.name);
        had.open.extend(listed.accounts.iter().cloned());
    }
}

/// A list on its way. The one that was answered brings nothing new.
fn sends(store: &Store, id: &str, list: &HookList) {
    tell(store, id, |told| {
        if told.answer.list != *list {
            may_be_there(told, list.0.iter());
        }
    });
}

impl Store {
    fn answer_file(&self, id: &str) -> PathBuf {
        self.root.join(FOLDER).join(format!("{id}.json"))
    }

    fn answer(&self, id: &str) -> Option<Answer> {
        let bytes = crate::secret::read_private(&self.answer_file(id), 4 * HOOKS_WIRE as u64).ok()??;
        serde_json::from_slice(&bytes).ok()
    }

    fn save_answer(&self, id: &str, answer: &Answer) -> Result<(), String> {
        let file = self.answer_file(id);
        let failed = |e: std::io::Error| format!("{}: {e}", file.display());
        crate::secret::private_dir(&self.root).map_err(failed)?;
        crate::secret::private_dir(&self.root.join(FOLDER)).map_err(failed)?;
        let bytes = serde_json::to_vec(answer).expect("an answer is plain JSON");
        crate::secret::write_private_synced_as(&file, &bytes, TMP_SUFFIX).map_err(failed)
    }
}

/// The list for an environment that starts. None: it cannot be told now, so
/// the environment goes on with the one it has.
pub(crate) fn hooks_for_start(id: &str) -> Option<HookList> {
    hooks_for_start_in(&Store::of(&Dirs::current()), id)
}

pub(super) fn hooks_for_start_in(store: &Store, id: &str) -> Option<HookList> {
    let index = store.index().inspect_err(|why| crate::log::warn("library", why)).ok()?;
    let list = HookList::of(&index, id);
    sends(store, id, &list);
    Some(list)
}

/// One connection to an environment, for its hooks. With the last of it goes
/// what was told on it.
pub(crate) struct HookLink {
    id: String,
    number: u64,
    sent: Option<HookList>,
    at: Instant,
    /// It had a turn, so something may be told on it.
    used: bool,
}

impl HookLink {
    pub(crate) fn new(id: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self { id: id.into(), number, sent: None, at: Instant::now(), used: false }
    }

    /// The last turn ran out of time: the scripts left go with the next.
    #[cfg(test)]
    pub(super) fn unfinished(&self) -> bool {
        self.sent.is_none()
    }

    /// One turn: the list where it is another or it is time, and then the
    /// scripts that are missing. `send` returns None where the environment
    /// could not do it, and an error where the connection is gone.
    pub(crate) fn turn(&mut self, send: impl FnMut(&[u8]) -> Result<Option<Vec<u8>>, String>) -> Result<(), String> {
        self.turn_in(&Store::of(&Dirs::current()), send)
    }

    pub(super) fn turn_in(&mut self, store: &Store, mut send: impl FnMut(&[u8]) -> Result<Option<Vec<u8>>, String>) -> Result<(), String> {
        // Unreadable, it says nothing of what is ticked. The page says why.
        let Ok(index) = store.index() else { return Ok(()) };
        let list = HookList::of(&index, &self.id);
        if self.sent.as_ref() == Some(&list) && self.at.elapsed() < AGAIN {
            return Ok(());
        }
        self.used = true;
        sends(store, &self.id, &list);
        let last = told(store, &self.id).answer;
        // Of one that This PC sent, and that may have something left there.
        let known = |id: &str| last.hooks.contains_key(id);
        let mut ask = |bytes: &[u8]| send(bytes).map(|answer| answer.and_then(|answer| Report::read(&answer, &list, known)));
        let (id, number) = (self.id.clone(), self.number);
        // `open`: the versions on their way.
        let note = |report: &Report, went: Went, open: &BTreeSet<String>| {
            tell(store, &id, |told| {
                let of = |(id, codes): (&String, &BTreeMap<String, Code>)| {
                    let name = list.get(id).map(|listed| &listed.name).or_else(|| last.hooks.get(id).map(|had| &had.name));
                    (id.clone(), Had { name: name.cloned().unwrap_or_default(), codes: codes.clone(), open: BTreeSet::new() })
                };
                let hooks = report.hooks.iter().map(of).collect();
                *told = Told { answer: Answer { list: list.clone(), accounts: report.accounts.clone(), hooks }, link: Some(number), went };
                may_be_there(told, list.0.iter().filter(|listed| open.contains(&listed.digest)));
            });
        };
        let lost = || tell(store, &id, |told| told.went = Went::Lost);
        let until = Instant::now() + TURN;
        (self.sent, self.at) = (Some(list.clone()), Instant::now());
        let Some(mut report) = ask(&Offer::List(list.clone()).bytes()).inspect_err(|_| lost())? else {
            lost();
            return Ok(());
        };
        let (mut went, mut short) = (Went::Through, false);
        let mut scripts = Vec::new();
        for digest in report.missing.clone() {
            let offer = store.version(&digest).ok().map(|version| Offer::script(&digest, &version).bytes());
            match offer.filter(|bytes| bytes.len() <= HOOKS_WIRE) {
                Some(bytes) => scripts.push((digest, bytes)),
                None => short = true,
            }
        }
        let mut open: BTreeSet<_> = scripts.iter().map(|(digest, _)| digest.clone()).collect();
        note(&report, went, &open);
        for (digest, bytes) in scripts {
            if Instant::now() > until {
                // The rest with the next turn.
                self.sent = None;
                break;
            }
            match ask(&bytes).inspect_err(|_| lost())? {
                Some(new) => {
                    short |= new.missing.contains(&digest);
                    (report, went) = (new, Went::Through);
                }
                None => went = Went::Lost,
            }
        }
        // An answer tells of all that was done before it.
        if went != Went::Lost {
            open.clear();
            went = if short { Went::Short } else { went };
        }
        note(&report, went, &open);
        Ok(())
    }
}

impl Drop for HookLink {
    fn drop(&mut self) {
        // The observer's own never has a turn, and waits for no lock here.
        if !self.used {
            return;
        }
        let place = place(&self.id);
        let mut held = place.lock().unwrap_or_else(|e| e.into_inner());
        let mine = held.as_mut().filter(|told| told.link == Some(self.number)).map(|told| told.link = None);
        drop(held);
        if mine.is_some() {
            crate::emit::to_ui("library://hooks", serde_json::json!({ "id": self.id }));
        }
    }
}

/// An environment that was removed: nothing is ticked there any more.
pub(crate) fn hooks_environment_gone(id: &str) {
    let gone = || {
        let _editing = crate::account_settings::editing()?;
        let store = Store::of(&Dirs::current());
        let mut index = store.index()?;
        let before = index.clone();
        index.hooks.values_mut().for_each(|item| drop(item.environments.remove(id)));
        if index != before {
            store.save(&index)?;
        }
        let place = place(id);
        let mut held = place.lock().unwrap_or_else(|e| e.into_inner());
        *held = None;
        let removed = std::fs::remove_file(store.answer_file(id));
        drop(held);
        TOLD.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        match removed {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    };
    if let Err(e) = gone() {
        let e: String = e;
        crate::log::warn("library", &format!("the hooks' ticks for a removed environment: {e}"));
    }
}

/// The environments as the page has them, each with what it told last.
pub(super) struct Places(Vec<(Environment, Told)>);

impl Desk {
    pub(super) fn places(&self) -> Places {
        let with = |mut environment: Environment| {
            let told = told(&self.store, &environment.id);
            environment.accounts = told.answer.accounts.iter().cloned().collect();
            (environment, told)
        };
        Places((self.environments)().into_iter().map(with).collect())
    }

    /// The accounts of one environment whose tick the person set or cleared.
    pub(super) fn tick_away(self, name: &str, id: &str, tick: &[String], untick: &[String]) -> Result<Listing, String> {
        let places = self.places();
        let (environment, _) =
            places.0.iter().find(|(environment, _)| environment.id == id).ok_or("There is no such environment any more.")?;
        // An untick is This PC's own note, for the Luna that comes there.
        if environment.contact == Contact::Old && !tick.is_empty() {
            return Err(format!("Update {} first: its Luna takes no hooks.", environment.name));
        }
        if let Some(key) = tick.iter().find(|key| !environment.accounts.contains(key)) {
            return Err(format!("{} has no account {key}.", environment.name));
        }
        let mut index = self.store.index()?;
        let listed = index.hooks.iter().filter(|(other, item)| *other != name && item.environments.contains_key(id)).count();
        let item = index.hooks.get_mut(name).ok_or_else(|| no_hook(name))?;
        let on = item.environments.entry(id.into()).or_default();
        on.extend(tick.iter().cloned());
        on.retain(|key| !untick.contains(key));
        if !tick.is_empty() && (listed >= MAX_LISTED || on.len() > MAX_TICKED) {
            return Err(format!("An environment takes at most {MAX_LISTED} hooks, each for {MAX_TICKED} accounts."));
        }
        item.environments.retain(|_, on| !on.is_empty());
        self.store.save(&index)?;
        Ok(self.listing(index, "", BTreeMap::new()))
    }
}

impl Places {
    pub fn environments(&self) -> Vec<Environment> {
        self.0.iter().map(|(environment, _)| environment.clone()).collect()
    }

    /// The names of deleted hooks that may have something left in an
    /// environment.
    pub fn names(&self, index: &Index) -> BTreeSet<String> {
        let left = |told: &Told| {
            let of = |(id, had): &(&String, &Had)| !has(index, id) && !had.there(id, told).is_empty();
            told.answer.hooks.iter().filter(of).map(|(_, had)| had.name.clone()).collect::<Vec<_>>()
        };
        self.0.iter().flat_map(|(_, told)| left(told)).collect()
    }

    /// A hook on every account that is ticked for it, or may have something of
    /// it. `item`: the hook of that name now. One of the same name that was
    /// deleted is told of with it, as is all that its deletion reaches.
    pub fn of(&self, index: &Index, name: &str, item: Option<&Item>) -> Vec<OnAway> {
        let mut out = Vec::new();
        for (environment, told) in &self.0 {
            let mut on: BTreeMap<String, OnAway> = BTreeMap::new();
            let ticked = item.and_then(|item| item.environments.get(&environment.id)).cloned().unwrap_or_default();
            let none = Had::default();
            if let Some(item) = item {
                let had = told.answer.hooks.get(&item.id).unwrap_or(&none);
                for account in ticked.iter().chain(&had.there(&item.id, told)) {
                    let digest = ticked.contains(account).then_some(item.digest.as_str());
                    let there = had.stands(&item.id, told, environment.contact, account, digest);
                    let environment = environment.id.clone();
                    on.insert(account.clone(), OnAway { environment, ticked: digest.is_some(), account: account.clone(), there });
                }
            }
            let gone =
                told.answer.hooks.iter().filter(|(id, had)| had.name == name && !has(index, id) && item.is_none_or(|i| i.id != **id));
            for (id, had) in gone {
                for account in had.there(id, told) {
                    let left = had.stands(id, told, environment.contact, &account, None);
                    let environment = environment.id.clone();
                    on.entry(account.clone()).and_modify(|own| own.there = with_left(own.there, left)).or_insert(OnAway {
                        environment,
                        ticked: false,
                        account,
                        there: left,
                    });
                }
            }
            out.extend(on.into_values());
        }
        out
    }

    /// The same for a yes or a deletion, which names each. `ticked`: those
    /// alone.
    pub fn covered(&self, index: &Index, name: &str, item: Option<&Item>, ticked: bool) -> Vec<Covered> {
        let of = |id: &str| self.0.iter().map(|(environment, _)| environment).find(|environment| environment.id == id);
        let covered = |on: OnAway| Covered {
            environment: of(&on.environment).map(|environment| environment.name.clone()),
            stays: of(&on.environment).and_then(|environment| on.stays(environment.contact)),
            account: on.account,
            running: false,
            standing: None,
            replaces: false,
            beside: Vec::new(),
        };
        self.of(index, name, item).into_iter().filter(|on| on.ticked || !ticked).map(covered).collect()
    }
}

/// Whether This PC has a hook of this id.
fn has(index: &Index, id: &str) -> bool {
    index.hooks.values().any(|item| item.id == id)
}

impl Had {
    /// Something of it is there on the account by the environment's last word,
    /// or may have come since.
    fn open(&self, id: &str, told: &Told, account: &str) -> bool {
        let listed = told.answer.list.get(id).is_some_and(|listed| listed.accounts.contains(account));
        // By that list it writes the entry whenever it can, and says so only
        // with the next answer.
        let later = |code: Option<&Code>| code.is_none_or(|code| *code != Code::NoAccount && code.now() == Now::Nothing);
        self.open.contains(account) || listed && later(self.codes.get(account))
    }

    /// The accounts where something of it is or may be.
    fn there(&self, id: &str, told: &Told) -> BTreeSet<String> {
        let listed = told.answer.list.get(id).into_iter().flat_map(|listed| &listed.accounts);
        let may =
            |account: &&String| self.codes.get(*account).is_some_and(|code| code.now() != Now::Nothing) || self.open(id, told, account);
        self.codes.keys().chain(&self.open).chain(listed).filter(may).cloned().collect()
    }

    /// `digest`: the version ticked for the account, if it is.
    fn stands(&self, id: &str, told: &Told, contact: Contact, account: &str, digest: Option<&str>) -> There {
        let listed = told.answer.list.get(id).filter(|listed| listed.accounts.contains(account));
        // The answer was to this version and this tick, whatever else changed.
        let same = listed.map(|listed| listed.digest.as_str()) == digest;
        let last = Last { code: self.codes.get(account).copied(), same, open: self.open(id, told, account) };
        if contact != Contact::Here || told.went == Went::Lost {
            return There::Asleep { last };
        }
        match last.code.filter(|_| same && told.link.is_some()) {
            None => There::Sending { last },
            Some(Code::Missing { now }) if told.went == Went::Short => There::Unsent { now },
            Some(Code::Missing { .. }) => There::Sending { last },
            Some(code) => There::Told { code },
        }
    }
}

/// What is said of a hook where one that was deleted, and had its name, has
/// something left: never that it runs, before the environment took that out.
fn with_left(own: There, left: There) -> There {
    let code = match left.code() {
        Some(code @ (Code::Changed { .. } | Code::Moves { .. } | Code::Failed { .. })) => code,
        code => Code::Missing { now: code.map_or(Now::Nothing, Code::now) },
    };
    let last = Last { code: Some(code), same: false, open: true };
    match (own, left) {
        (There::Asleep { .. }, _) | (_, There::Asleep { .. }) => There::Asleep { last },
        _ => There::Sending { last },
    }
}

/// A hook under another name: it goes by the new one after a deletion too.
pub(super) fn renamed_away(desk: &Desk, id: &str, to: &str) {
    for (environment, _) in desk.places().0 {
        tell(&desk.store, &environment.id, |told| {
            if let Some(had) = told.answer.hooks.get_mut(id) {
                had.name = to.into();
            }
        });
    }
}
