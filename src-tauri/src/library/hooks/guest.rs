//! The Library's hooks inside an environment. What is approved and ticked is
//! This PC's to say; the versions, the index and the entries are the
//! environment's own, kept as This PC keeps its own (docs/adr/0049, 7).

use super::*;
use crate::account_settings::hook_files::HookFiles;
use luna_window::account_hooks::{CLAUDE_EVENTS, CODEX_EVENTS};
use std::time::{Duration, Instant};

/// How long all that one message has to wait for may take: another message, a
/// change of the accounts' files, a hold on an account. The rest of the time
/// that This PC gives an answer is for reading and writing.
#[cfg(target_os = "linux")]
const WAITS: Duration = Duration::from_secs(6);
#[cfg(target_os = "linux")]
const _: () = assert!(2 * WAITS.as_secs() <= HOOKS_ANSWER.as_secs());

/// What came of This PC's messages while this core runs.
pub(super) struct Guest {
    connection: u64,
    list: Option<HookList>,
    /// By account, the hooks (`Item::id`) that This PC changed and that did
    /// not get there yet: clicked there, they wait for no session to end.
    clicked: BTreeMap<String, BTreeSet<String>>,
}

/// `Desk::here`, or a test's.
pub(super) type Desks<'a> = &'a dyn Fn(bool) -> Result<Desk, String>;

#[cfg(target_os = "linux")]
static GUEST: Mutex<Guest> = Mutex::new(Guest::new());

#[cfg(target_os = "linux")]
fn guest(until: Instant) -> Option<std::sync::MutexGuard<'static, Guest>> {
    loop {
        match GUEST.try_lock() {
            Ok(guest) => return Some(guest),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if Instant::now() >= until => return None,
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// The list that came with the start, before anything runs: what is no longer
/// ticked is out before the first session. A failure stops no start, and past
/// `until` it waits for nothing.
#[cfg(target_os = "linux")]
pub(crate) fn hooks_seeded(list: HookList, until: Instant) {
    if let Some(mut guest) = guest(until) {
        guest.seeded(&Desk::here, list, until);
    }
}

/// One message of This PC's. None: it could not be done, or is not one.
#[cfg(target_os = "linux")]
pub(crate) fn hooks_respond(body: &[u8], connection: u64) -> Option<Vec<u8>> {
    let until = Instant::now() + WAITS;
    guest(until)?.respond(&Desk::here, body, connection, until)
}

fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}

impl Guest {
    pub const fn new() -> Self {
        Self { connection: 0, list: None, clicked: BTreeMap::new() }
    }

    pub fn seeded(&mut self, desks: Desks<'_>, list: HookList, until: Instant) {
        if !list.valid() {
            crate::log::warn("library", "This PC's list of hooks is not one: nothing of them was changed at the start");
            return;
        }
        if let Err(e) = self.lay(desks, &list, until) {
            crate::log::warn("library", &format!("the hooks of This PC, at the start: {e}"));
        }
        self.list = Some(list);
    }

    pub fn respond(&mut self, desks: Desks<'_>, body: &[u8], connection: u64, until: Instant) -> Option<Vec<u8>> {
        if connection < self.connection {
            return None;
        }
        self.connection = connection;
        let done = serde_json::from_slice(body).map_err(|e| e.to_string()).and_then(|offer| {
            let list = match offer {
                Offer::List(list) if list.valid() => list,
                Offer::List(_) => return Err("the list is not one".into()),
                Offer::Script { digest, header, text } => {
                    let list = self.list.clone().ok_or("a script came before the list")?;
                    // The answer still names it as missing, and says how all
                    // the rest stands.
                    if let Err(e) = keep_script(desks, &list, &digest, &header, text, until) {
                        crate::log::warn("library", &format!("a hook's script from This PC was not kept: {e}"));
                    }
                    list
                }
            };
            let report = self.lay(desks, &list, until);
            self.list = Some(list);
            report
        });
        match done.map(|report| serde_json::to_vec(&report).expect("a report is plain JSON")) {
            Ok(bytes) if bytes.len() <= HOOKS_WIRE => Some(bytes),
            Ok(_) => None,
            Err(e) => {
                crate::log::warn("library", &format!("the hooks of This PC: {e}"));
                None
            }
        }
    }

    /// Brings the accounts to what the list says, as far as the time goes:
    /// what is left waits for the next message or session.
    fn lay(&mut self, desks: Desks<'_>, list: &HookList, until: Instant) -> Result<Report, String> {
        let _admission = crate::environments::update::guest_command()?;
        let (desk, look) = (desks(false)?, desks(true)?);
        if list.0.is_empty() && desk.store.index()?.is_empty() {
            return look.report(list);
        }
        {
            let _editing = crate::account_settings::editing_within(left(until))?;
            let changed = desk.listed(list)?;
            let mut late = std::mem::take(&mut self.clicked);
            for account in &desk.accounts {
                let key = account_key(account.provider, &account.name);
                let ids: BTreeSet<_> = late.remove(&key).unwrap_or_default().union(&changed).cloned().collect();
                if !ids.is_empty() {
                    self.clicked.insert(key, ids);
                }
            }
        }
        for account in &desk.accounts {
            let key = account_key(account.provider, &account.name);
            let clicked = self.clicked.get(&key).cloned().unwrap_or_default();
            // A quiet look takes no hold: a session that starts waits for none.
            if clicked.is_empty() && !look.owes(account) {
                continue;
            }
            if left(until).is_zero() {
                break;
            }
            let held = crate::account_use::hold_within(std::slice::from_ref(&account.path), left(until)).ok();
            let passed = crate::account_settings::editing_within(left(until))
                .and_then(|_editing| desk.pass(account, |id| held.is_some() || clicked.contains(id)));
            match passed {
                // Clicked still, for what could not be done now.
                Ok(failed) => match &clicked & &failed {
                    left if left.is_empty() => drop(self.clicked.remove(&key)),
                    left => drop(self.clicked.insert(key, left)),
                },
                Err(e) => crate::log::warn("library", &format!("the hooks of {}: {e}", account.name)),
            }
        }
        look.report(list)
    }
}

/// A version that came, kept once it is just what the list names.
fn keep_script(desks: Desks<'_>, list: &HookList, digest: &str, header: &str, text: String, until: Instant) -> Result<(), String> {
    let version = checked(list, digest, header, text)?;
    let _editing = crate::account_settings::editing_within(left(until))?;
    // None is saved in an environment that a stop or an update has sealed.
    let _admission = crate::environments::update::guest_command()?;
    desks(false)?.store.put(&version).map(drop)
}

/// What Luna wrote on one account, each entry under the hook that it is of by
/// the new list, for all of them at once: two can have changed places. An
/// entry is of the hook whose version it is, else of the one that it was
/// written for. Any other is left of a hook that the list does not have, and
/// comes out: under its own id, or beside what that hook has now (`LEFT`).
fn followed(laid: BTreeMap<String, Laid>, list: &HookList) -> BTreeMap<String, Laid> {
    let mut parts = Vec::new();
    for (hook, Laid { now, next }) in laid {
        let version = |entry: &Option<LaidEntry>| {
            let of = |entry: &LaidEntry| list.0.iter().find(|listed| listed.digest == entry.digest);
            entry.as_ref().and_then(of).map(|listed| &listed.id)
        };
        let id = list.get(&hook).map(|listed| &listed.id);
        let (one, other) = (version(&now), version(&next));
        // A write that broke off left two, and they can be two hooks' by now.
        if now.is_some() && next.is_some() && one.or(id) != other.or(id) {
            parts.push((one.is_none(), one.or(id), hook.clone(), Laid { now, next: None }));
            parts.push((other.is_none(), other.or(id), hook, Laid { now: next, next: None }));
        } else {
            let of = one.or(other);
            parts.push((of.is_none(), of.or(id), hook, Laid { now, next }));
        }
    }
    // A hook's own version is before the one that it had until now.
    parts.sort_by_key(|(earlier, ..)| *earlier);
    let mut out: BTreeMap<String, Laid> = BTreeMap::new();
    for (_, of, from, laid) in parts {
        let entries = |laid: &Laid| [laid.now.clone(), laid.next.clone()].into_iter().flatten().collect::<Vec<_>>();
        let there: Vec<_> = out.values().flat_map(entries).map(|entry| entry.own).collect();
        // A second note of one entry: its copies go with the first.
        if entries(&laid).iter().all(|entry| there.contains(&entry.own)) {
            continue;
        }
        let free = of.filter(|id| !out.contains_key(*id)).cloned();
        let mut key = free.unwrap_or_else(|| match list.get(&from) {
            None => from.clone(),
            Some(_) => format!("{from}{LEFT}"),
        });
        while out.contains_key(&key) {
            key.push(LEFT);
        }
        out.insert(key, laid);
    }
    out
}

impl Desk {
    /// The index made to say what the list does. A version that is not here
    /// yet leaves the one before to the accounts that had it, and no other.
    /// Returns the hooks (`Item::id`) that are another than they were.
    pub(super) fn listed(&self, list: &HookList) -> Result<BTreeSet<String>, String> {
        let mut index = self.store.index()?;
        let before = index.clone();
        self.found_again(&mut index);
        let was = std::mem::take(&mut index.hooks);
        for laid in index.laid.values_mut() {
            *laid = followed(std::mem::take(laid), list);
        }
        index.laid.retain(|_, hooks| !hooks.is_empty());
        let mut changed = BTreeSet::new();
        for listed in &list.0 {
            let old = was.get(&listed.id);
            let item = match self.store.version(&listed.digest) {
                Ok(version) => {
                    let program = was.values().find(|item| item.digest == listed.digest).map(|item| item.program.clone());
                    Some(self.item(listed, &version, program))
                }
                Err(_) => {
                    // One that is another hook's by now is not this one's before.
                    let others = |old: &&Item| list.0.iter().any(|other| other.id != listed.id && other.digest == old.digest);
                    old.filter(|old| !others(old)).map(|old| Item { accounts: &old.accounts & &listed.accounts, ..old.clone() })
                }
            };
            if item.as_ref() != old {
                changed.insert(listed.id.clone());
            }
            index.hooks.extend(item.map(|item| (listed.id.clone(), item)));
            index.names.insert(listed.id.clone(), listed.name.clone());
        }
        let left: BTreeSet<_> = index.laid.values().flat_map(BTreeMap::keys).map(|hook| hook.trim_end_matches(LEFT).to_owned()).collect();
        index.names.retain(|id, _| left.contains(id) || list.get(id).is_some());
        if index != before {
            self.store.save(&index)?;
        }
        Ok(changed)
    }

    /// Notes each entry that is Luna's to the letter and that no note is of:
    /// an earlier Luna lost it, or the account was renamed without this one.
    /// Under its version, for `followed` to say whose it is.
    fn found_again(&self, index: &mut Index) {
        for account in &self.accounts {
            let Ok(files) = HookFiles::read(&self.accounts_root, account.provider, &account.name) else { continue };
            let Ok(digests) = files.digests() else { continue };
            let key = account_key(account.provider, &account.name);
            let noted: Vec<_> = index.others(&key, "").map(|entry| entry.own.clone()).collect();
            for digest in digests.into_iter().collect::<BTreeSet<_>>() {
                let Ok(version) = self.store.version(&digest) else { continue };
                let had = index.hooks.values().filter(|item| item.digest == digest).map(|item| item.program.clone());
                let programs: Vec<_> = had.chain(self.machine.find(version.form.interpreter)).collect();
                let entry = programs.into_iter().find_map(|program| {
                    let own = self.own(account.provider, &version, &digest, &program).ok().filter(|own| !noted.contains(own))?;
                    let file = files.find(&own).first()?.0;
                    Some(LaidEntry { file, digest: digest.clone(), program, own })
                });
                if entry.is_some() && index.laid(&key, &digest) == Laid::default() {
                    index.set_laid(&key, &digest, Laid { now: entry, next: None });
                }
            }
        }
    }

    /// The interpreter is the environment's own, by the path it was found at
    /// for as long as it is there (`before`).
    fn item(&self, listed: &Listed, version: &Version, before: Option<String>) -> Item {
        let interpreter = version.form.interpreter;
        let program = before.clone().filter(|program| runs(Path::new(program))).or_else(|| self.machine.find(interpreter)).or(before);
        // Not there: nothing is written until it is.
        let program = program.unwrap_or_else(|| format!("/usr/bin/{}", interpreter.name()));
        let Listed { id, digest, accounts, .. } = listed.clone();
        Item { id, digest, program, accounts, replaces: None, environments: BTreeMap::new() }
    }

    /// Whether something is to be written on the account, by a desk that only
    /// looks. Nothing of a hook that is noted there: its entry is gone, and the
    /// note is to go.
    fn owes(&self, account: &AccountInfo) -> bool {
        let Ok(mut index) = self.store.index() else { return false };
        let names = index.names_on(&account_key(account.provider, &account.name));
        let mut settled = names.iter().map(|name| self.settle(&mut index, account, name, How::default()));
        settled.any(|settled| matches!(settled, Ok(None | Some(Standing::Waits { .. }))))
    }

    /// How each hook stands on each account. Writes nothing.
    pub(super) fn report(&self, list: &HookList) -> Result<Report, String> {
        let mut index = self.store.index()?;
        // Before the first hook there is no folder to read one from.
        let none = matches!(self.store.root.try_exists(), Ok(false));
        let lacks = |listed: &&Listed| none || matches!(self.store.version(&listed.digest), Err(Bad::Wrong(_)));
        let missing: BTreeSet<_> = list.0.iter().filter(lacks).map(|listed| listed.digest.clone()).collect();
        let accounts: BTreeSet<_> = self.accounts.iter().map(|a| account_key(a.provider, &a.name)).collect();
        let mut hooks: BTreeMap<String, BTreeMap<String, Code>> = BTreeMap::new();
        for account in &self.accounts {
            let key = account_key(account.provider, &account.name);
            let refused: BTreeSet<_> = match account.provider {
                Provider::Codex => self.started(&index, account).unwrap_or_default().skipped.into_iter().filter_map(|s| s.hook).collect(),
                Provider::Claude => BTreeSet::new(),
            };
            let ticked = list.0.iter().filter(|listed| listed.accounts.contains(&key)).map(|listed| listed.id.clone());
            let ids: BTreeSet<_> = index.names_on(&key).into_iter().chain(ticked).collect();
            for id in ids {
                let listed = list.get(&id).filter(|listed| listed.accounts.contains(&key));
                let standing = self.settle(&mut index, account, &id, How::default());
                let refused = listed.is_some_and(|listed| refused.contains(&listed.name));
                if let Some(code) = self.code(&index, account, &id, listed, standing, refused, &missing) {
                    let on = hooks.entry(id.trim_end_matches(LEFT).to_owned()).or_default();
                    let code = on.get(&key).map_or(code, |own| beside(*own, code));
                    on.insert(key.clone(), code);
                }
            }
        }
        for listed in &list.0 {
            for key in listed.accounts.difference(&accounts) {
                hooks.entry(listed.id.clone()).or_default().insert(key.clone(), Code::NoAccount);
            }
        }
        Ok(Report { accounts, missing, hooks })
    }

    #[allow(clippy::too_many_arguments)]
    fn code(
        &self,
        index: &Index,
        account: &AccountInfo,
        id: &str,
        listed: Option<&Listed>,
        standing: Result<Option<Standing>, String>,
        refused: bool,
        missing: &BTreeSet<String>,
    ) -> Option<Code> {
        let item = index.hooks.get(id);
        let there = item.is_some_and(|item| runs(Path::new(&item.program)));
        let files = || HookFiles::read(&self.accounts_root, account.provider, &account.name).ok();
        let laid = index.laid(&account_key(account.provider, &account.name), id);
        let failed = Code::Failed { now: if laid == Laid::default() { Now::Nothing } else { Now::Entry } };
        // Not in the version of the list: that is on its way, or cannot be read.
        let late = |listed: &Listed, now| match missing.contains(&listed.digest) {
            true => Code::Missing { now },
            false => Code::Failed { now },
        };
        let code = match standing {
            Err(e) => {
                crate::log::warn("library", &format!("the hook {} on {}: {e}", index.called(id), account.name));
                failed
            }
            Ok(None) => return listed.map(|listed| late(listed, Now::Nothing)),
            Ok(Some(standing)) => match standing {
                Standing::Runs | Standing::Asks { .. } | Standing::Off if !there => {
                    Code::Lacks { what: Lack::Interpreter, now: Now::Entry }
                }
                Standing::Runs if refused => Code::Asks,
                Standing::Runs => Code::Runs,
                Standing::Asks { .. } => Code::Asks,
                Standing::Off => Code::Off,
                Standing::AllOff => Code::AllOff,
                Standing::NotLoaded { .. } => Code::NotLoaded,
                // Not before the block ends, whatever sessions start.
                Standing::Waits { now, out: None } if (self.blocked)(&account.path) => Code::Failed { now },
                Standing::Waits { now, out: None } if listed.is_some() => Code::Waits { now },
                Standing::Waits { now, out: None } => Code::Leaves { now },
                Standing::Waits { now, .. } | Standing::Never { now, .. } => {
                    Code::Lacks { what: item.map_or(Lack::Other, |item| self.lack(account.provider, item)), now }
                }
                Standing::Changed { file, .. } => Code::Changed { file },
                Standing::Moves { now, .. } => {
                    let file = laid.now.or(laid.next).map(|entry| entry.file).or_else(|| files().map(|files| files.for_new()));
                    file.map_or(failed, |file| Code::Moves { file, now })
                }
                Standing::Own { .. } => match files().zip(item).and_then(|(files, item)| self.twin(&files, &item.digest)) {
                    Some(file) => Code::Twin { file },
                    None => failed,
                },
                Standing::Failed { .. } | Standing::Away { .. } => failed,
            },
        };
        // What stands there is the version before, whatever it does.
        let before = |listed: &&Listed| missing.contains(&listed.digest) || item.is_none_or(|item| item.digest != listed.digest);
        Some(listed.filter(before).map_or(code, |listed| late(listed, code.now())))
    }

    fn lack(&self, provider: Provider, item: &Item) -> Lack {
        let events: &[&str] = match provider {
            Provider::Claude => &CLAUDE_EVENTS,
            Provider::Codex => &CODEX_EVENTS,
        };
        let has = |version: Version| events.contains(&version.form.event.as_str());
        match self.store.read(&item.digest, false).map(has) {
            Ok(false) => Lack::Event,
            _ if self.machine.too_old(provider).or_else(|| self.machine.missing(provider)).is_some() => Lack::Cli,
            _ if !runs(Path::new(&item.program)) => Lack::Interpreter,
            _ => Lack::Other,
        }
    }
}

/// What is said of a hook on an account that has an entry `left` beside its
/// `own`: never just that it runs, while there is more.
fn beside(own: Code, left: Code) -> Code {
    match (left, own) {
        (Code::Leaves { .. }, Code::Changed { .. } | Code::Moves { .. } | Code::Failed { .. } | Code::Leaves { .. }) => own,
        (Code::Leaves { now }, _) => Code::Waits { now },
        _ => left,
    }
}

/// The version that a message brings, if the list waits for it and it is that.
pub(super) fn checked(list: &HookList, digest: &str, header: &str, text: String) -> Result<Version, String> {
    let version = Version::read(Version::header_of(header.as_bytes())?, text.into_bytes())?;
    if !list.0.iter().any(|listed| listed.digest == digest) || version.digest() != digest {
        return Err("a script came that the list does not name".into());
    }
    Ok(version)
}
