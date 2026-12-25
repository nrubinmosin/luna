//! The Library's hooks at a session's start: what is owed to its account's
//! files, and Codex's trust for just what is approved and there (docs/adr/0049).

use super::*;
use crate::account_settings::hook_files::{HookFiles, Own};
use crate::codex::project_hooks::{GrantSet, SkippedShared};
use luna_window::account_hooks::{HookFile, Place};
use std::time::{Duration, UNIX_EPOCH};

/// How long a start waits for another change of the accounts' files. Past it
/// the session starts on what is there.
const WAIT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct StartHooks {
    /// What Codex is told to run in this process, and no other.
    pub grants: GrantSet,
    pub skipped: Vec<SkippedShared>,
    pub applied: Option<crate::applied::Applied>,
}

/// Before a session starts on the account that `reserved` counts it on. After
/// the Library's pass, whose lock is let go: this takes the accounts' first.
/// Nothing here stops a start.
pub(crate) fn hooks_before_start(provider: Provider, account_path: &str, reserved: &crate::account_use::Running) -> StartHooks {
    let checked = || {
        let store = Store::of(&Dirs::current());
        if store.index()?.is_empty() {
            return Ok(StartHooks::default());
        }
        let desk = Desk::here(false)?;
        let at = crate::paths::path_key_loose(account_path);
        let mut accounts = desk.accounts.iter().filter(|a| a.provider == provider);
        let Some(account) = accounts.find(|a| crate::paths::path_key_loose(&a.path) == at) else { return Ok(StartHooks::default()) };
        let passed = crate::account_settings::editing_within(WAIT).and_then(|_editing| desk.pass(account, |_| reserved.alone()));
        if let Err(e) = passed {
            crate::log::warn("library", &format!("the hooks of {}, before a session starts: {e}", account.name));
        }
        let started = desk.started(&store.index()?, account)?;
        for skipped in &started.skipped {
            let (hook, detail) = (skipped.hook.as_deref().unwrap_or_default(), skipped.detail.as_deref().unwrap_or(skipped.reason));
            crate::log::warn("library", &format!("the hook {hook} does not run in a session on {}: {detail}", account.name));
        }
        Ok(started)
    };
    checked().unwrap_or_else(|e: String| {
        crate::log::warn("library", &format!("the Library's hooks were not checked before a session starts: {e}"));
        let reason = "the Library's hooks could not be checked";
        StartHooks { skipped: vec![SkippedShared { hook: None, reason, detail: Some(e) }], ..StartHooks::default() }
    })
}

/// Each account in turn, one that no CLI runs on kept free meanwhile.
pub(in crate::library) fn hooks_everywhere() {
    let pass = || {
        if Store::of(&Dirs::current()).index()?.is_empty() {
            return Ok(());
        }
        let desk = Desk::here(false)?;
        for account in &desk.accounts {
            let held = crate::account_use::hold(std::slice::from_ref(&account.path)).ok();
            let _editing = crate::account_settings::editing()?;
            if let Err(e) = desk.pass(account, |_| held.is_some()) {
                crate::log::warn("library", &format!("the hooks of {}: {e}", account.name));
            }
        }
        Ok(())
    };
    if let Err(e) = pass() {
        let e: String = e;
        crate::log::warn("library", &format!("laying the Library's hooks out: {e}"));
    }
}

impl Desk {
    /// All of one account's hooks, and the versions whose time is up. `adds`:
    /// `How::adds` of each hook. The caller holds the lock on the accounts'
    /// settings. Returns the hooks that could not be settled.
    pub(super) fn pass(&self, account: &AccountInfo, adds: impl Fn(&str) -> bool) -> Result<BTreeSet<String>, String> {
        if (self.blocked)(&account.path) {
            return Err("a previous helper's exit is unconfirmed".into());
        }
        let mut index = self.store.index()?;
        let before = index.clone();
        let mut failed = BTreeSet::new();
        for name in index.names_on(&account_key(account.provider, &account.name)) {
            let why = match self.settle(&mut index, account, &name, How { adds: adds(&name), ..How::default() }) {
                Err(why) | Ok(Some(Standing::Failed { why })) => why,
                Ok(_) => continue,
            };
            crate::log::warn("library", &format!("the hook {} on {}: {why}", index.called(&name), account.name));
            failed.insert(name);
        }
        if let Err(e) = self.sweep(&mut index) {
            crate::log::warn("library", &format!("the hooks' old versions: {e}"));
        }
        if index != before {
            self.store.save(&index)?;
        }
        Ok(failed)
    }

    pub(super) fn sweep(&self, index: &mut Index) -> Result<(), String> {
        let held = |key: &str, last: u64| {
            let account = self.account(key).ok();
            let since = account.and_then(|a| crate::account_use::running_since(&a.path));
            since.is_some_and(|since| since <= UNIX_EPOCH + Duration::from_secs(last))
        };
        index.roots.retain(|root| *root == self.accounts_root || !gone(root));
        let mut roots = index.roots.clone();
        roots.insert(self.accounts_root.clone());
        // Read only once a version's time is up.
        let named = std::cell::OnceCell::new();
        let named = |digest: &str| {
            let named: &Result<BTreeSet<String>, String> = named.get_or_init(|| digests_in(&roots));
            named.as_ref().map(|named| named.contains(digest)).map_err(Clone::clone)
        };
        self.store.sweep(index, self.now, held, named).map(drop)
    }

    /// What a session that starts now on the account runs, from the files as
    /// they are read here.
    pub(super) fn started(&self, index: &Index, account: &AccountInfo) -> Result<StartHooks, String> {
        let key = account_key(account.provider, &account.name);
        let ticked: Vec<_> = index.hooks.iter().filter(|(_, item)| item.accounts.contains(&key)).collect();
        if ticked.is_empty() {
            return Ok(StartHooks::default());
        }
        let files = HookFiles::read(&self.accounts_root, account.provider, &account.name)?;
        let mut out = StartHooks::default();
        let mut run = Vec::new();
        for (name, item) in ticked {
            let granted = self.runs(account.provider, &index.laid(&key, name), &files, item).and_then(|(earlier, grant)| {
                if let Some((key, hash)) = grant {
                    out.grants.grant(key, hash)?;
                }
                Ok(earlier)
            });
            let name = index.called(name).to_owned();
            match granted {
                Ok(earlier) => run.push(format!("{name}{}", if earlier { " (the version before)" } else { "" })),
                Err(Not { reason, detail }) => out.skipped.push(SkippedShared { hook: Some(name), reason, detail }),
            }
        }
        let run = if run.is_empty() { "none".into() } else { run.join(", ") };
        let skipped: String =
            out.skipped.iter().map(|s| format!("; not {}: {}", s.hook.as_deref().unwrap_or_default(), s.reason)).collect();
        out.applied = Some(crate::applied::Item::LibraryHooks.with(format!("{run}{skipped}")));
        Ok(out)
    }

    /// Whether the CLI runs the hook in a session that starts now, in the
    /// version before the approved one if so, and with which key and hash Codex
    /// has to be told to.
    fn runs(&self, provider: Provider, laid: &Laid, files: &HookFiles, item: &Item) -> Result<(bool, Option<(String, String)>), Not> {
        let (earlier, own, (file, at)) = match self.stands(provider, laid, files, &item.digest, &item.program) {
            Ok((own, at)) => (false, own, at),
            // An approved version that waits to be written leaves the one before
            // in the account. That had its yes too, and without it the session
            // would have neither.
            Err(not) => {
                let before = [&laid.now, &laid.next].into_iter().flatten();
                let before = before.filter(|entry| (&entry.digest, &entry.program) != (&item.digest, &item.program));
                let mut stands = before.filter_map(|entry| self.stands(provider, laid, files, &entry.digest, &entry.program).ok());
                stands.next().map(|(own, at)| (true, own, at)).ok_or(not)?
            }
        };
        if files.off() {
            return Err("all hooks are off in the account".into());
        }
        if provider == Provider::Claude {
            return Ok((earlier, None));
        }
        let place = files.key(file, &at).map_err(|why| Not { reason: "Codex does not load it", detail: Some(why) })?;
        let state = files.state(file, &at).map_err(|why| Not { reason: "Codex does not load it", detail: Some(why) });
        let (off, trusted) = state?;
        if off {
            return Err("it is switched off in Codex".into());
        }
        let hash = trust_hash(&own).ok_or("Codex would not run it")?;
        if trusted.as_ref() == Some(&hash) {
            return Ok((earlier, None));
        }
        if !self.trusts {
            return Err("Luna is set not to approve hooks for Codex".into());
        }
        Ok((earlier, Some((place, hash))))
    }

    /// The entry of one yes, noted, found once and just as written, with the
    /// bytes of its script held to the digest again.
    fn stands(
        &self,
        provider: Provider,
        laid: &Laid,
        files: &HookFiles,
        digest: &str,
        program: &str,
    ) -> Result<(Own, (HookFile, Place)), Not> {
        let not = |reason| move |detail: String| Not { reason, detail: Some(detail) };
        let version = self.store.version(digest).map_err(|bad| not("its approved copy in Luna's data cannot be used")(bad.into()))?;
        let own = self.own(provider, &version, digest, program).map_err(not("Luna does not write it for this CLI"))?;
        if let Some(why) = self.machine.missing(provider).filter(|_| provider == Provider::Codex) {
            return Err(not("this PC lacks what Codex needs to run it")(why));
        }
        if !runs(Path::new(program)) {
            return Err(not("its interpreter is no longer there")(format!("{program} is no longer there")));
        }
        let noted = [&laid.now, &laid.next].into_iter().flatten().any(|entry| entry.own == own);
        match files.find(&own).as_slice() {
            [at] if noted => Ok((own, at.clone())),
            _ => Err("the account's settings do not have it as it was approved".into()),
        }
    }
}

/// Why a ticked hook does not run: `reason` for everyone, and with paths in
/// `detail` for the window and the log.
pub(super) struct Not {
    reason: &'static str,
    detail: Option<String>,
}

impl From<&'static str> for Not {
    fn from(reason: &'static str) -> Self {
        Self { reason, detail: None }
    }
}

/// An accounts folder that was deleted, and not one on a drive that is away.
pub(super) fn gone(root: &Path) -> bool {
    matches!(root.try_exists(), Ok(false)) && root.parent().is_some_and(Path::is_dir)
}

/// The versions named in the files of every account under these folders. An
/// error: one of them cannot be read.
pub(super) fn digests_in(roots: &BTreeSet<PathBuf>) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    for root in roots {
        std::fs::metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
        for provider in [Provider::Claude, Provider::Codex] {
            for account in crate::accounts::list_in(&root.join(provider.accounts_dir()), provider)? {
                found.extend(HookFiles::read(root, provider, &account.name)?.digests()?);
            }
        }
    }
    Ok(found)
}
