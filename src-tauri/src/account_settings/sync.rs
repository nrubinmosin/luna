//! A parent account per provider whose file the others get an exact copy of:
//! credentials, logins and Codex's trusted projects never travel.

use super::editor::hook_files::{with_kept, without};
use super::*;

/// The parent's file as text, checked to parse: a broken file is not spread
/// onto every account. A parent without one has nothing to copy.
fn parent_text(provider: Provider, parent: &str) -> Result<String, String> {
    let path = config_file(provider, parent)?;
    // A plain file within the cap, a link to one followed: a FIFO there would
    // hold the sync, and the window's Sync now, for good.
    let read = || match crate::boundary::read_settings_file(&path, crate::boundary::SETTINGS_MAX) {
        Ok(Some(bytes)) => String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text", path.display())),
        Ok(None) => Err(format!("{} does not exist", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    };
    checked_parent(provider, &path.display().to_string(), read)
}

fn checked_parent(provider: Provider, path: &str, read: impl Fn() -> Result<String, String>) -> Result<String, String> {
    // An editor saving a file may empty it first, so a blank one is looked at
    // again. Still blank, that is what the parent says: a Codex config may
    // hold nothing, as one does once a fix has taken its only key, and the
    // others follow it. Blank is no JSON, which stops Claude Code's below.
    let mut text = read()?;
    for _ in 0..4 {
        if !text.trim().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        text = read()?;
    }
    check_config(provider, &text).map_err(|e| format!("{path}: {e}"))?;
    Ok(text)
}

/// Top-level tables of a Codex config that hold the account's own state, not
/// taste: the folders it trusts, which Codex and Luna write per account.
const CODEX_KEEP: &[&str] = &["projects"];

/// Tables under a top-level one that are the account's own state:
/// `hooks.state`, the hooks this account's person reviewed and trusted, each
/// by its source and the hash of what was trusted (0.169.0, codex-rs/hooks
/// `config_rules.rs`). The parent's would trust, in every other account,
/// hooks nobody there reviewed; the child's own stay.
const CODEX_KEEP_UNDER: &[(&str, &str)] = &[("hooks", "state")];

/// The parent's config with its own `CODEX_KEEP` and `CODEX_KEEP_UNDER`
/// tables taken out and the child's put at the end. Rendered apart and joined
/// as text: tables moved between documents keep their old positions and would
/// land among the parent's. The child's kept tables go under an implicit
/// parent table, so the parent's own `[hooks]` is not defined twice; the
/// result is parsed before it is written.
pub(super) fn codex_copy(parent: &str, child: &DocumentMut) -> Result<String, String> {
    let mut doc: DocumentMut =
        parent.parse().map_err(|e| format!("the parent's config {}", crate::codex::config::toml_unparsed(parent, &e)))?;
    let mut kept = DocumentMut::new();
    for k in CODEX_KEEP {
        doc.remove(k);
        if let Some(item) = child.get(k) {
            kept.insert(k, headed(item.clone()));
        }
    }
    for (top, k) in CODEX_KEEP_UNDER {
        if let Some(t) = doc.get_mut(top).and_then(|t| t.as_table_like_mut()) {
            t.remove(k);
        }
        let Some(item) = child.get(top).and_then(|t| t.get(k)) else { continue };
        // A parent's `hooks = { … }` is closed where it stands: the child's
        // `[hooks.state.…]` after it would define the table twice. It goes
        // under a header of its own, keys and all.
        if doc.get(top).is_some_and(toml_edit::Item::is_inline_table) {
            if let Some(inline) = doc.remove(top) {
                doc.insert(top, headed(inline));
            }
        }
        let mut under = toml_edit::Table::new();
        under.set_implicit(true);
        under.insert(k, headed(item.clone()));
        kept.insert(top, toml_edit::Item::Table(under));
    }
    let (text, kept) = (doc.to_string(), kept.to_string());
    let text = match (text.trim_end(), kept.trim()) {
        (_, "") => text,
        ("", _) => kept,
        (text, _) => format!("{text}\n\n{}", kept.trim_start()),
    };
    check_config(Provider::Codex, &text)?;
    Ok(text)
}

/// A kept table as one under a `[header]` of its own, whatever form the child
/// wrote it in: an inline table or dotted keys at the end of the copy would
/// land in whatever table the parent's text ends with.
fn headed(item: toml_edit::Item) -> toml_edit::Item {
    match item {
        toml_edit::Item::Value(toml_edit::Value::InlineTable(t)) => headed(toml_edit::Item::Table(t.into_table())),
        toml_edit::Item::Table(mut t) => {
            t.set_dotted(false);
            for (_, v) in t.iter_mut() {
                if v.is_table() {
                    *v = headed(std::mem::take(v));
                }
            }
            toml_edit::Item::Table(t)
        }
        other => other,
    }
}

/// Makes the child's file the parent's. Claude Code's `settings.json` holds no
/// login or state and is copied as is; Codex's `config.toml` keeps the child's
/// trusted folders. The Library's hooks stay out of the copy, and the child's
/// stay in. A file already the same is not written.
pub(crate) fn sync_one(provider: Provider, parent: &str, child: &str) -> Result<(), String> {
    sync_one_seeing(provider, parent, child, || ())
}

/// `sync_one`, calling `read` once the parent has been read. Under the lock
/// from before that read: a parent read ahead of it could be written over the
/// child after a change to both had gone through in between.
fn sync_one_seeing(provider: Provider, parent: &str, child: &str, read: impl FnOnce()) -> Result<(), String> {
    let _editing = editing()?;
    let from = parent_text(provider, parent)?;
    read();
    // The Library's hooks are ticked account by account (docs/adr/0049).
    let from = without(provider, &from)?;
    let path = config_file(provider, child)?;
    let text = match provider {
        Provider::Claude => from,
        Provider::Codex => codex_copy(&from, &crate::codex::config::read(&path)?)?,
    };
    let before = crate::boundary::read_settings_file(&path, crate::boundary::SETTINGS_MAX).ok().flatten();
    let had = before.as_deref().and_then(|b| std::str::from_utf8(b).ok()).unwrap_or_default();
    let text = with_kept(provider, text, had)?;
    if before.as_deref() == Some(text.as_bytes()) {
        return Ok(());
    }
    write_text(&path, &text)
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub synced: Vec<String>,
    /// `name: why` for every account that could not be written.
    pub failed: Vec<String>,
}

/// What a sync of this account waits for. Codex rewrites config.toml from what
/// it read, so an account with a Codex process on it keeps its file until it is
/// free. A helper between turns or long finished has none, and its next turn
/// waits out the hold: a retained entry is no reason to skip the account.
pub(crate) fn sync_gate(provider: Provider, account: &str) -> Result<Option<crate::account_use::Held>, String> {
    match provider {
        Provider::Codex => crate::account_use::hold(std::slice::from_ref(&account.to_string())).map(Some),
        Provider::Claude => Ok(None),
    }
}

fn sync(provider: Provider) -> Result<SyncReport, String> {
    let s = crate::settings::get();
    let parent_name = match provider {
        Provider::Claude => s.settings_parents.claude,
        Provider::Codex => s.settings_parents.codex,
    }
    .ok_or("No parent account chosen")?;
    let accounts: Vec<_> = crate::accounts::list_accounts()?.into_iter().filter(|a| a.provider == provider).collect();
    let parent = accounts.iter().find(|a| a.name == parent_name).ok_or_else(|| format!("The parent account \"{parent_name}\" is gone"))?;
    let mut report = SyncReport::default();
    for a in accounts.iter().filter(|a| a.name != parent.name) {
        match sync_gate(provider, &a.path).and_then(|_held| sync_one(provider, &parent.path, &a.path)) {
            Ok(()) => report.synced.push(a.name.clone()),
            Err(e) => report.failed.push(format!("{}: {e}", a.name)),
        }
    }
    report_sync(provider, &parent.name, &report);
    Ok(report)
}

fn report_sync(provider: Provider, parent: &str, report: &SyncReport) {
    let msg = format!(
        "{} settings from \"{}\" copied to {} account(s){}",
        provider.as_str(),
        parent,
        report.synced.len(),
        if report.failed.is_empty() { String::new() } else { format!("; failed: {}", report.failed.join(", ")) }
    );
    if report.failed.is_empty() {
        crate::log::info("settings", &msg)
    } else {
        crate::log::warn("settings", &msg)
    }
}

#[cfg(target_os = "linux")]
fn sync_guest(volume: &Path, provider: Provider, parent_name: &str) -> Result<SyncReport, String> {
    sync_guest_seeing(volume, provider, parent_name, |_| ())
}

#[cfg(target_os = "linux")]
fn sync_guest_seeing(
    volume: &Path,
    provider: Provider,
    parent_name: &str,
    before_copy: impl FnMut(&crate::accounts::AccountInfo),
) -> Result<SyncReport, String> {
    sync_guest_identifying(volume, provider, parent_name, before_copy, crate::accounts::guest_sync::identity)
}

#[cfg(target_os = "linux")]
fn sync_guest_identifying(
    volume: &Path,
    provider: Provider,
    parent_name: &str,
    before_copy: impl FnMut(&crate::accounts::AccountInfo),
    identify: impl Fn(&crate::held::Dir) -> Result<crate::accounts::guest_sync::Identity, String>,
) -> Result<SyncReport, String> {
    sync_guest_watching(volume, provider, parent_name, before_copy, identify, crate::accounts::guest_sync::Watch::new)
}

#[cfg(target_os = "linux")]
fn sync_guest_watching(
    volume: &Path,
    provider: Provider,
    parent_name: &str,
    mut before_copy: impl FnMut(&crate::accounts::AccountInfo),
    identify: impl Fn(&crate::held::Dir) -> Result<crate::accounts::guest_sync::Identity, String>,
    open_watch: impl FnOnce(&crate::held::Dir) -> std::io::Result<crate::accounts::guest_sync::Watch>,
) -> Result<SyncReport, String> {
    use crate::held::Dir;
    use std::io::{Read, Write};

    fn read(dir: &Dir, name: &str) -> Result<Option<String>, String> {
        let Some(file) = dir.open_file(name).map_err(|e| e.to_string())? else { return Ok(None) };
        if !Dir::single_link(&file).map_err(|e| e.to_string())? {
            return Err(format!("{name} has more than one link"));
        }
        let mut bytes = Vec::new();
        let max = crate::boundary::SETTINGS_MAX;
        file.take(max + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > max {
            return Err(format!("{name} is too large"));
        }
        String::from_utf8(bytes).map(Some).map_err(|_| format!("{name} is not UTF-8 text"))
    }

    let gone = || format!("The parent account \"{parent_name}\" is gone");
    let tree = crate::accounts::guest_provider(volume, provider)?.ok_or_else(gone)?;
    let (mut snapshot, accounts) = tree.sync_snapshot(&identify, open_watch, editing().as_ref().map_err(Clone::clone))?;
    let parent = accounts.iter().find(|a| a.info.name == parent_name).ok_or_else(gone)?;
    let source = snapshot.reopen(parent, &identify);
    let name = match provider {
        Provider::Claude => "settings.json",
        Provider::Codex => "config.toml",
    };
    let mut report = SyncReport::default();
    for account in accounts.iter().filter(|a| a.info.name != parent_name) {
        let a = &account.info;
        before_copy(a);
        let mut copy = || -> Result<(), String> {
            if crate::background::blocks_guest_account(&a.path) {
                return Err("A previous helper exit is unconfirmed".into());
            }
            let _held = sync_gate(provider, &a.path)?;
            let _editing = editing()?;
            // Only trust the usage hold after confirming that both names still
            // refer to the accounts enumerated before we took it.
            let source = source.as_ref().map_err(Clone::clone)?;
            drop(snapshot.reopen(parent, &identify)?);
            let child = snapshot.reopen(account, &identify)?;
            snapshot.check_entries()?;
            let from = checked_parent(provider, name, || read(source, name)?.ok_or_else(|| format!("{name} does not exist")))?;
            // As `sync_one_seeing` has it.
            let from = without(provider, &from)?;
            let before = read(&child, name)?;
            let text = match provider {
                Provider::Claude => from,
                Provider::Codex => {
                    let old = before.as_deref().unwrap_or_default();
                    let doc = old.parse().map_err(|e| crate::codex::config::toml_unparsed(old, &e))?;
                    codex_copy(&from, &doc)?
                }
            };
            let text = with_kept(provider, text, before.as_deref().unwrap_or_default())?;
            if before.as_deref() == Some(&text) {
                return Ok(());
            }
            let tmp = format!("{name}.{}.tmp", crate::secret::random_hex(16));
            let mut file = child.create_new(&tmp, true).map_err(|e| e.to_string())?;
            let result = file.write_all(text.as_bytes()).and_then(|()| child.rename(&child, &file, &tmp, name, true));
            if result.is_err() {
                child.remove_file(&file, &tmp);
            }
            result.map_err(|e| e.to_string())
        };
        match copy() {
            Ok(()) => report.synced.push(a.name.clone()),
            Err(e) => report.failed.push(format!("{}: {e}", a.name)),
        }
    }
    report_sync(provider, parent_name, &report);
    Ok(report)
}

pub fn sync_settings_now(provider: Provider) -> Result<SyncReport, String> {
    require_two(provider)?;
    #[cfg(target_os = "linux")]
    if let Some(volume) = crate::core_volume::root() {
        let state = settings_sync_state();
        let name = match provider {
            Provider::Claude => state.claude,
            Provider::Codex => state.codex,
        }
        .ok_or("No parent account chosen")?;
        return sync_guest(volume, provider, &name);
    }
    sync(provider)
}

fn require_two(provider: Provider) -> Result<(), String> {
    if crate::accounts::list_accounts()?.iter().filter(|a| a.provider == provider).count() < 2 {
        return Err("Add a second account of this provider first".into());
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub on_start: bool,
}

pub fn settings_sync_state() -> SyncState {
    let s = crate::settings::get();
    SyncState { claude: s.settings_parents.claude, codex: s.settings_parents.codex, on_start: s.settings_sync_on_start }
}

pub fn set_settings_parent(provider: Provider, parent: Option<String>) -> Result<SyncState, String> {
    if let Some(name) = &parent {
        crate::accounts::validate_name(name)?;
        require_two(provider)?;
        if !crate::accounts::list_accounts()?.iter().any(|a| a.provider == provider && a.name == *name) {
            return Err("The parent account is gone".into());
        }
    }
    crate::settings::update(|s| match provider {
        Provider::Claude => s.settings_parents.claude = parent,
        Provider::Codex => s.settings_parents.codex = parent,
    })?;
    Ok(settings_sync_state())
}

pub fn set_settings_sync_on_start(on: bool) -> Result<SyncState, String> {
    crate::settings::update(|s| s.settings_sync_on_start = on)?;
    Ok(settings_sync_state())
}

/// Once per core, off the startup path: a parent's settings onto the rest,
/// for each provider that has a parent. The core knows which accounts are in use.
pub fn sync_on_start() {
    if !crate::settings::get().settings_sync_on_start {
        return;
    }
    std::thread::spawn(|| {
        let Ok(_admission) = crate::environments::update::guest_command() else { return };
        let s = crate::settings::get();
        for (provider, parent) in [(Provider::Claude, &s.settings_parents.claude), (Provider::Codex, &s.settings_parents.codex)] {
            if parent.is_some() {
                if let Err(e) = sync_settings_now(provider) {
                    crate::log::warn("settings", &format!("{} settings sync skipped: {e}", provider.as_str()));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_refuses_reused_device_and_inode_even_with_the_same_birth_time() {
        use crate::accounts::guest_sync::simulated_identity;
        use std::{cell::Cell, fs};
        for birth_changes in [true, false] {
            let volume = dir("guest-sync-reused-inode");
            let tree = volume.join(".luna/accounts/openai");
            let child = tree.join("child");
            let sibling = tree.join("sibling");
            let parent = tree.join("parent");
            for path in [&parent, &child, &sibling] {
                fs::create_dir_all(path).unwrap();
                fs::write(path.join("config.toml"), "model = 'original'\n").unwrap();
            }
            fs::write(parent.join("config.toml"), "model = 'parent'\n").unwrap();
            let parent_id = crate::held::Dir::open_itself(&parent).unwrap().id().unwrap();
            let sibling_id = crate::held::Dir::open_itself(&sibling).unwrap().id().unwrap();
            let replaced = Cell::new(false);
            let report = sync_guest_identifying(
                &volume,
                Provider::Codex,
                "parent",
                |_| {
                    if !replaced.replace(true) {
                        fs::remove_dir_all(&child).unwrap();
                        fs::create_dir(&child).unwrap();
                        fs::write(child.join("config.toml"), "model = 'replacement'\n").unwrap();
                    }
                },
                |dir| {
                    let id = dir.id().unwrap();
                    let birth = if id == parent_id {
                        0
                    } else if id == sibling_id {
                        1
                    } else if replaced.get() && birth_changes {
                        3
                    } else {
                        2
                    };
                    Ok(simulated_identity(birth))
                },
            )
            .unwrap();
            assert!(report.synced.is_empty());
            assert_eq!(report.failed.len(), 2);
            assert!(report.failed.iter().any(|e| e.contains("provider watch saw an entry removed")), "{:?}", report.failed);
            assert_eq!(fs::read_to_string(child.join("config.toml")).unwrap(), "model = 'replacement'\n");
            assert_eq!(fs::read_to_string(sibling.join("config.toml")).unwrap(), "model = 'original'\n");
            fs::remove_dir_all(volume).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_refuses_a_rename_into_the_provider_with_the_same_identity() {
        use crate::accounts::guest_sync::simulated_identity;
        use std::fs;
        let volume = guest_sync_fixture("guest-sync-incoming-rename", &["child", "sibling"]);
        let root = volume.join(".luna/accounts");
        let child = root.join("anthropic/child");
        let incoming = root.join("import/staged");
        let sentinel = r#"{"model":"replacement"}"#;
        fs::create_dir_all(&incoming).unwrap();
        fs::write(incoming.join("settings.json"), sentinel).unwrap();
        let mut replace = true;
        let report = sync_guest_identifying(
            &volume,
            Provider::Claude,
            "parent",
            |_| {
                if std::mem::take(&mut replace) {
                    // This replaces the empty child in one rename without
                    // deleting it by name or moving it out of the provider.
                    fs::rename(&incoming, &child).unwrap();
                }
            },
            |_| Ok(simulated_identity(0)),
        )
        .unwrap();
        assert!(report.synced.is_empty());
        assert_eq!(report.failed.len(), 2);
        assert!(report.failed.iter().all(|e| e.contains("provider watch saw an entry removed or moved")), "{:?}", report.failed);
        assert_eq!(fs::read_to_string(child.join("settings.json")).unwrap(), sentinel);
        assert!(!root.join("anthropic/sibling/settings.json").exists());
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_refuses_changed_birth_time_with_a_quiet_watch() {
        use crate::accounts::guest_sync::simulated_identity;
        use std::{cell::Cell, fs};
        let volume = guest_sync_fixture("guest-sync-birth-alone", &["child", "sibling"]);
        let tree = volume.join(".luna/accounts/anthropic");
        let child = tree.join("child");
        let child_id = crate::held::Dir::open_itself(&child).unwrap().id().unwrap();
        let changed = Cell::new(false);
        let report = sync_guest_identifying(
            &volume,
            Provider::Claude,
            "parent",
            |_| changed.set(true),
            // Change only the reported birth time. No directory entry
            // changes, so the real provider watch remains quiet.
            |dir| Ok(simulated_identity(i64::from(changed.get() && dir.id().unwrap() == child_id))),
        )
        .unwrap();
        assert_eq!(report.synced, ["sibling"]);
        assert_eq!(report.failed, ["child: The account \"child\" was moved or replaced; nothing was written"]);
        assert!(!child.join("settings.json").exists());
        assert_eq!(fs::read_to_string(tree.join("sibling/settings.json")).unwrap(), "{}");
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_luna_delete_and_create_invalidate_a_pending_pass() {
        use crate::accounts::guest_sync::{create, delete_for_test, simulated_identity};
        use std::fs;
        let volume = dir("guest-sync-epoch");
        let root = volume.join(".luna/accounts");
        let tree = root.join("anthropic");
        let child = tree.join("child");
        fs::create_dir_all(tree.join("parent")).unwrap();
        fs::write(tree.join("parent/settings.json"), "{}").unwrap();
        let old = create(&root, Provider::Claude, "child".into()).unwrap();

        let report = sync_guest_identifying(
            &volume,
            Provider::Claude,
            "parent",
            |_| {
                delete_for_test(&root, &child, &old.id).unwrap();
                create(&root, Provider::Claude, "child".into()).unwrap();
                fs::write(child.join("settings.json"), r#"{"model":"replacement"}"#).unwrap();
            },
            |_| Ok(simulated_identity(0)),
        )
        .unwrap();
        assert!(report.synced.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].contains("Luna changed the accounts"), "{:?}", report.failed);
        assert_eq!(fs::read_to_string(child.join("settings.json")).unwrap(), r#"{"model":"replacement"}"#);
        assert_eq!(sync_guest(&volume, Provider::Claude, "parent").unwrap().synced, ["child"]);
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    fn guest_sync_fixture(tag: &str, children: &[&str]) -> PathBuf {
        use std::fs;
        let volume = dir(tag);
        let tree = volume.join(".luna/accounts/anthropic");
        fs::create_dir_all(tree.join("parent")).unwrap();
        fs::write(tree.join("parent/settings.json"), "{}").unwrap();
        for name in children {
            fs::create_dir(tree.join(name)).unwrap();
        }
        volume
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_luna_mutations_each_invalidate_a_pending_snapshot() {
        use crate::accounts::guest_sync::{create, delete_for_test, rename_for_test};
        use std::fs;
        for operation in ["create", "delete", "rename"] {
            let volume = guest_sync_fixture("guest-sync-single-mutation", &["child"]);
            let root = volume.join(".luna/accounts");
            let other = root.join("openai");
            fs::create_dir(&other).unwrap();
            let old = if operation == "create" { None } else { Some(create(&root, Provider::Codex, "other".into()).unwrap()) };
            // Mutate the other provider, so its watch events cannot account
            // for the refusal. Only this operation's root epoch can do so.
            let report = sync_guest_seeing(&volume, Provider::Claude, "parent", |_| match operation {
                "create" => {
                    create(&root, Provider::Codex, "other".into()).unwrap();
                }
                "delete" => delete_for_test(&root, &other.join("other"), &old.as_ref().unwrap().id).unwrap(),
                "rename" => rename_for_test(&root, &other.join("other"), "renamed", &old.as_ref().unwrap().id).unwrap(),
                _ => unreachable!(),
            })
            .unwrap();
            assert!(report.synced.is_empty(), "{operation}");
            assert_eq!(report.failed.len(), 1, "{operation}");
            assert!(report.failed[0].contains("Luna changed the accounts"), "{operation}: {:?}", report.failed);
            assert!(!root.join("anthropic/child/settings.json").exists(), "{operation}");
            assert_eq!(sync_guest(&volume, Provider::Claude, "parent").unwrap().synced, ["child"]);
            fs::remove_dir_all(volume).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_refuses_equivalent_spelling_removal_with_the_same_identity() {
        use crate::accounts::guest_sync::{simulated_identity, Watch};
        use std::fs;
        for mask in [libc::IN_DELETE, libc::IN_MOVED_FROM] {
            let volume = guest_sync_fixture("guest-sync-casefold", &["child", "sibling"]);
            let tree = volume.join(".luna/accounts/anthropic");
            let child = tree.join("child");
            let mut replace = true;
            let report = sync_guest_watching(
                &volume,
                Provider::Claude,
                "parent",
                |_| {
                    if std::mem::take(&mut replace) {
                        fs::remove_dir(&child).unwrap();
                        fs::create_dir(&child).unwrap();
                        fs::write(child.join("settings.json"), r#"{"model":"replacement"}"#).unwrap();
                    }
                },
                |_| Ok(simulated_identity(0)),
                // Simulate what casefolded ext4 can report, without requiring
                // casefold support in the filesystem running this test.
                |_| Ok(Watch::simulated_event(mask | libc::IN_ISDIR, b"CHILD")),
            )
            .unwrap();
            assert!(report.synced.is_empty());
            assert_eq!(report.failed.len(), 2);
            assert!(report.failed.iter().all(|e| e.contains("provider watch saw an entry removed")), "{:?}", report.failed);
            assert_eq!(fs::read_to_string(child.join("settings.json")).unwrap(), r#"{"model":"replacement"}"#);
            assert!(!tree.join("sibling/settings.json").exists());
            assert_eq!(sync_guest(&volume, Provider::Claude, "parent").unwrap().synced.len(), 2);
            fs::remove_dir_all(volume).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_skips_without_a_working_watch_and_recovers_on_a_fresh_pass() {
        use crate::accounts::guest_sync::{identity, Watch};
        use std::{fs, io};
        for overflow in [false, true] {
            let volume = guest_sync_fixture("guest-sync-watch-failure", &["child", "sibling"]);
            let tree = volume.join(".luna/accounts/anthropic");
            let report = sync_guest_watching(
                &volume,
                Provider::Claude,
                "parent",
                |_| (),
                identity,
                |_| {
                    if overflow {
                        Ok(Watch::simulated_event(libc::IN_Q_OVERFLOW, b""))
                    } else {
                        Err(io::Error::other("injected watch setup failure"))
                    }
                },
            )
            .unwrap();
            let reason = if overflow { "provider watch queue overflowed" } else { "cannot watch the provider folder" };
            assert!(report.synced.is_empty());
            assert_eq!(report.failed.len(), 2);
            assert!(report.failed.iter().all(|e| e.contains(reason)), "{:?}", report.failed);
            for name in ["child", "sibling"] {
                assert!(!tree.join(name).join("settings.json").exists());
            }
            assert_eq!(sync_guest(&volume, Provider::Claude, "parent").unwrap().synced.len(), 2);
            fs::remove_dir_all(volume).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_skips_if_the_snapshot_edit_lock_cannot_open() {
        use std::fs;
        let volume = guest_sync_fixture("guest-sync-lock-failure", &["child", "sibling"]);
        let tree = volume.join(".luna/accounts/anthropic");
        LOCK_AT.with(|lock| *lock.borrow_mut() = Some(volume.join("missing/edit.lock")));
        let report = sync_guest_seeing(&volume, Provider::Claude, "parent", |_| {
            // Even if admission can now lock, the snapshot was not protected.
            LOCK_AT.with(|lock| *lock.borrow_mut() = Some(volume.join("edit.lock")));
        });
        LOCK_AT.with(|lock| *lock.borrow_mut() = None);
        let report = report.unwrap();
        assert!(report.synced.is_empty());
        assert_eq!(report.failed.len(), 2);
        assert!(report.failed.iter().all(|e| e.contains("no lock on") && e.contains("missing")), "{:?}", report.failed);
        for name in ["child", "sibling"] {
            assert!(!tree.join(name).join("settings.json").exists());
        }
        assert_eq!(sync_guest(&volume, Provider::Claude, "parent").unwrap().synced.len(), 2);
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_skips_a_destination_without_birth_time() {
        use crate::accounts::guest_sync::identity;
        use std::fs;
        let volume = dir("guest-sync-missing-birth");
        let tree = volume.join(".luna/accounts/anthropic");
        for name in ["parent", "unknown", "sibling"] {
            fs::create_dir_all(tree.join(name)).unwrap();
        }
        fs::write(tree.join("parent/settings.json"), "{}").unwrap();
        let unknown = tree.join("unknown");
        let unknown_id = crate::held::Dir::open_itself(&unknown).unwrap().id().unwrap();
        let unsupported = "the filesystem does not report account birth time";
        let report = sync_guest_identifying(
            &volume,
            Provider::Claude,
            "parent",
            |_| (),
            |dir| {
                if dir.id().unwrap() == unknown_id {
                    Err(unsupported.into())
                } else {
                    identity(dir)
                }
            },
        )
        .unwrap();
        assert_eq!(report.synced, ["sibling"]);
        assert_eq!(report.failed, [format!("unknown: {unsupported}")]);
        assert!(!unknown.join("settings.json").exists());
        // A missing birth time for the source is also a skipped copy, not a pass error.
        let report = sync_guest_identifying(&volume, Provider::Claude, "parent", |_| (), |_| Err(unsupported.into())).unwrap();
        assert_eq!(report.failed.len(), 2);
        assert!(report.synced.is_empty());
        assert!(!unknown.join("settings.json").exists());
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_refuses_an_account_renamed_during_enumeration() {
        use std::fs;
        let volume = dir("guest-sync-rename");
        let tree = volume.join(".luna/accounts/openai");
        let old = tree.join("child");
        let renamed = tree.join("renamed");
        fs::create_dir_all(tree.join("parent")).unwrap();
        fs::create_dir(&old).unwrap();
        fs::write(tree.join("parent/config.toml"), "model = 'parent'\n").unwrap();
        fs::write(old.join("config.toml"), "model = 'active'\n").unwrap();
        let mut running = None;
        let report = sync_guest_seeing(&volume, Provider::Codex, "parent", |a| {
            assert_eq!(a.name, "child");
            let _editing = editing().unwrap();
            fs::rename(&old, &renamed).unwrap();
            fs::create_dir(&old).unwrap();
            fs::write(old.join("config.toml"), "model = 'replacement'\n").unwrap();
            running = Some(crate::account_use::running_on(renamed.to_str().unwrap()));
        })
        .unwrap();
        assert!(running.is_some() && crate::account_use::running(renamed.to_str().unwrap()));
        assert!(report.synced.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].contains("moved or replaced"), "{:?}", report.failed);
        assert_eq!(fs::read_to_string(renamed.join("config.toml")).unwrap(), "model = 'active'\n");
        assert_eq!(fs::read_to_string(old.join("config.toml")).unwrap(), "model = 'replacement'\n");
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_does_not_keep_destination_descriptors_between_copies() {
        use std::fs;
        let volume = dir("guest-sync-descriptors");
        let tree = volume.join(".luna/accounts/anthropic");
        let parent = tree.join("parent");
        fs::create_dir_all(&parent).unwrap();
        fs::write(parent.join("settings.json"), "{}").unwrap();
        for i in 0..24 {
            fs::create_dir(tree.join(format!("child-{i}"))).unwrap();
        }
        let report = sync_guest_seeing(&volume, Provider::Claude, "parent", |_| {
            let open: Vec<_> = fs::read_dir("/proc/self/fd")
                .unwrap()
                .flatten()
                .filter_map(|entry| fs::read_link(entry.path()).ok())
                .filter(|path| path.parent() == Some(tree.as_path()))
                .collect();
            assert_eq!(open.as_slice(), std::slice::from_ref(&parent), "only the source is held between destinations");
        })
        .unwrap();
        assert_eq!(report.synced.len(), 24);
        assert!(report.failed.is_empty());
        assert_eq!(fs::read_to_string(tree.join("child-23/settings.json")).unwrap(), "{}");
        fs::remove_dir_all(volume).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_sync_never_reads_or_writes_outside_either_provider_tree() {
        use std::{fs, os::unix::fs::symlink};
        for (provider, file, parent, child, sentinel) in [
            (Provider::Claude, "settings.json", r#"{"model":"sonnet"}"#, "{}", r#"{"outside":true}"#),
            (Provider::Codex, "config.toml", "model = 'o3'\n", "", "model = 'outside'\n"),
        ] {
            let volume = dir("guest-sync-volume");
            let outside = dir("guest-sync-outside");
            let accounts = volume.join(".luna/accounts");
            let tree = accounts.join(provider.accounts_dir());
            fs::create_dir_all(&accounts).unwrap();
            fs::create_dir_all(outside.join("parent")).unwrap();
            fs::create_dir(outside.join("child")).unwrap();
            let outside_source = outside.join("parent").join(file);
            let outside_target = outside.join("child").join(file);
            fs::write(&outside_source, sentinel).unwrap();
            fs::write(&outside_target, sentinel).unwrap();
            symlink(&outside, &tree).unwrap();
            assert!(crate::accounts::guest_provider(&volume, provider).is_err());
            assert!(sync_guest(&volume, provider, "parent").is_err());
            fs::remove_file(&tree).unwrap();
            fs::create_dir_all(tree.join("parent")).unwrap();
            fs::create_dir(tree.join("child")).unwrap();
            symlink(outside.join("child"), tree.join("linked-account")).unwrap();
            let local_source = tree.join("parent").join(file);
            let local_target = tree.join("child").join(file);
            symlink(&outside_source, &local_source).unwrap();
            fs::write(&local_target, child).unwrap();
            let report = sync_guest(&volume, provider, "parent").unwrap();
            assert!(report.synced.is_empty());
            assert_eq!(report.failed.len(), 1);
            assert_eq!(fs::read_to_string(&local_target).unwrap(), child);
            // This PC still follows a parent's settings link to a plain file.
            sync_one(provider, tree.join("parent").to_str().unwrap(), tree.join("child").to_str().unwrap()).unwrap();
            assert_eq!(fs::read_to_string(&local_target).unwrap(), sentinel);
            fs::write(&local_target, child).unwrap();
            fs::remove_file(&local_source).unwrap();
            fs::hard_link(&outside_source, &local_source).unwrap();
            assert!(sync_guest(&volume, provider, "parent").unwrap().failed[0].contains("more than one link"));
            assert_eq!(fs::read_to_string(&local_target).unwrap(), child);
            fs::remove_file(&local_source).unwrap();
            fs::write(&local_source, parent).unwrap();
            fs::remove_file(&local_target).unwrap();
            symlink(&outside_target, &local_target).unwrap();
            let report = sync_guest(&volume, provider, "parent").unwrap();
            assert!(report.synced.is_empty());
            assert_eq!(report.failed.len(), 1);
            assert!(fs::symlink_metadata(&local_target).unwrap().is_symlink());
            assert_eq!(fs::read_to_string(&outside_source).unwrap(), sentinel);
            assert_eq!(fs::read_to_string(&outside_target).unwrap(), sentinel);
            fs::remove_file(&local_target).unwrap();
            assert_eq!(sync_guest(&volume, provider, "parent").unwrap().synced, ["child"]);
            assert_eq!(fs::read_to_string(&local_target).unwrap(), parent);
            fs::remove_dir_all(volume).unwrap();
            fs::remove_dir_all(outside).unwrap();
        }
    }

    #[test]
    fn syncing_an_account_makes_its_file_the_parents_and_copies_nothing_private() {
        let parent = dir("sync-parent");
        let child = dir("sync-child");
        // Claude: the file arrives byte for byte, the child's own keys go, its
        // login stays.
        let settings = "{\n  \"tui\": \"fullscreen\",\n  \"env\": { \"A\": \"1\" }\n}\n";
        std::fs::write(parent.join("settings.json"), settings).unwrap();
        std::fs::write(parent.join(".credentials.json"), "parent-secret").unwrap();
        std::fs::write(child.join("settings.json"), r#"{"model":"opus","env":{"B":"2"}}"#).unwrap();
        std::fs::write(child.join(".credentials.json"), "child-secret").unwrap();
        let (p, c) = (parent.to_string_lossy().into_owned(), child.to_string_lossy().into_owned());
        sync_one(Provider::Claude, &p, &c).unwrap();
        assert_eq!(std::fs::read_to_string(child.join("settings.json")).unwrap(), settings);
        assert_eq!(std::fs::read_to_string(child.join(".credentials.json")).unwrap(), "child-secret");

        // A key taken out of the parent goes from the child at the next sync.
        std::fs::write(parent.join("settings.json"), "{}\n").unwrap();
        sync_one(Provider::Claude, &p, &c).unwrap();
        assert_eq!(std::fs::read_to_string(child.join("settings.json")).unwrap(), "{}\n");

        // Codex: the parent's config with its comments, the child's trusted
        // folders in place of the parent's, auth untouched.
        std::fs::write(
            parent.join("config.toml"),
            "# parent\nmodel_reasoning_effort = \"high\"\n[projects.'C:\\\\p']\ntrust_level = \"trusted\"\n[tui]\nshow_tooltips = false\n",
        )
        .unwrap();
        std::fs::write(
            child.join("config.toml"),
            "# mine\nmodel_reasoning_effort = \"low\"\nmine = 1\n[projects.'C:\\\\c']\ntrust_level = \"trusted\"\n",
        )
        .unwrap();
        std::fs::write(child.join("auth.json"), "child-auth").unwrap();
        sync_one(Provider::Codex, &p, &c).unwrap();
        let text = std::fs::read_to_string(child.join("config.toml")).unwrap();
        assert_eq!(text, "# parent\nmodel_reasoning_effort = \"high\"\n[tui]\nshow_tooltips = false\n\n[projects.'C:\\\\c']\ntrust_level = \"trusted\"\n");
        assert_eq!(std::fs::read_to_string(child.join("auth.json")).unwrap(), "child-auth");

        // A second sync with nothing new writes nothing.
        let before = std::fs::metadata(child.join("config.toml")).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        sync_one(Provider::Codex, &p, &c).unwrap();
        assert_eq!(std::fs::metadata(child.join("config.toml")).unwrap().modified().unwrap(), before);

        // A child with no trusted folders gets the parent's file minus its own.
        std::fs::write(child.join("config.toml"), "").unwrap();
        sync_one(Provider::Codex, &p, &c).unwrap();
        assert_eq!(
            std::fs::read_to_string(child.join("config.toml")).unwrap(),
            "# parent\nmodel_reasoning_effort = \"high\"\n[tui]\nshow_tooltips = false\n"
        );
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&child);
    }

    /// Hook trust is the account's own: the parent's never reaches a child,
    /// whose own stays, in whatever form either wrote it, beside the hooks
    /// themselves, which are taste and travel.
    #[test]
    fn a_sync_keeps_each_accounts_own_hook_trust() {
        let (parent, child) = (dir("hooks-parent"), dir("hooks-child"));
        let (p, c) = (parent.to_string_lossy().into_owned(), child.to_string_lossy().into_owned());
        // Each trusted hook's key and hash, however written.
        let state = |text: &str| -> Vec<(String, String)> {
            let doc: DocumentMut = text.parse().unwrap();
            let Some(s) = doc.get("hooks").and_then(|h| h.get("state")).and_then(|s| s.as_table_like()) else { return Vec::new() };
            s.iter().map(|(k, v)| (k.to_string(), v.get("trusted_hash").and_then(|h| h.as_str()).unwrap_or("").to_string())).collect()
        };
        let parents = [
            // As Codex writes it.
            "model = \"m\"\n[hooks]\n[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"notify\"\n\n\
             [hooks.state.\"C:\\\\repo\\\\.codex\\\\config.toml:stop:0:0\"]\ntrusted_hash = \"sha256:parent\"\n[tui]\nx = 1\n",
            // Inline, and dotted.
            "[hooks]\nstate = { \"k:pre:0:0\" = { trusted_hash = \"sha256:parent\" } }\n",
            "hooks.state.\"k:pre:0:0\".trusted_hash = \"sha256:parent\"\n[tui]\nx = 1\n",
            // The hooks themselves as one inline table, its trust in it too.
            "model = \"m\"\nhooks = { Stop = [{ hooks = [{ type = \"command\", command = \"notify\" }] }], state = { \"k:stop:0:0\" = { trusted_hash = \"sha256:parent\" } } }\n[tui]\nx = 1\n",
            "hooks = { Stop = [{ hooks = [{ type = \"command\", command = \"notify\" }] }] }\n",
        ];
        let children = [
            ("", None),
            ("[hooks.state.\"C:\\\\c\\\\.codex\\\\config.toml:stop:0:0\"]\ntrusted_hash = \"sha256:child\"\n", Some("sha256:child")),
            ("[hooks]\nstate.\"c:pre:0:0\".trusted_hash = \"sha256:child\"\n[tui]\ny = 2\n", Some("sha256:child")),
            ("hooks = { state = { \"c:pre:0:0\" = { trusted_hash = \"sha256:child\" } } }\n", Some("sha256:child")),
        ];
        for parent_text in parents {
            for (child_text, own) in children {
                std::fs::write(parent.join("config.toml"), parent_text).unwrap();
                std::fs::write(child.join("config.toml"), child_text).unwrap();
                let before = state(child_text);
                sync_one(Provider::Codex, &p, &c).unwrap();
                let text = std::fs::read_to_string(child.join("config.toml")).unwrap();
                assert!(!text.contains("sha256:parent"), "the parent's trust went over:\n{text}");
                assert_eq!(own.is_some(), text.contains("sha256:child"), "{text}");
                assert_eq!(state(&text), before, "the child's own, as it was:\n{text}");
                if parent_text.contains("notify") {
                    assert!(text.contains("command = \"notify\""), "the hooks themselves travel:\n{text}");
                }
                if parent_text.contains("[tui]") {
                    let doc: DocumentMut = text.parse().unwrap();
                    assert_eq!(
                        doc["tui"].as_table().unwrap().len(),
                        1,
                        "nothing of the child's landed in the parent's last table:\n{text}"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&child);
    }

    /// What Copy now says goes and stays (the window's account_copy.rs), held
    /// to what a copy does: on This PC, and in an environment by its own way.
    #[test]
    fn a_copy_does_what_its_question_says() {
        use luna_window::account_copy::{goes, stays, Own};
        use luna_window::panels::Provider as Cli;
        let library = |c: char| format!("bash /data/library-hooks/{}/guard.sh", c.to_string().repeat(64));
        let claude = |who: &str, library: &str| {
            json!({
                "permissions": { "allow": [format!("Bash({who}-rule)")] },
                "hooks": { "Stop": [
                    { "hooks": [{ "type": "command", "command": format!("{who}-hook") }] },
                    { "hooks": [{ "type": "command", "command": library }] },
                ] },
            })
            .to_string()
        };
        let codex = |who: &str, library: &str| {
            let hook = |command: &str| format!("[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"{command}\"\n\n");
            format!(
                "[projects.'/{who}-folder']\ntrust_level = \"trusted\"\n\n{}{}[hooks.state.\"k:stop:0:0\"]\ntrusted_hash = \"sha256:{who}-approval\"\n",
                hook(&format!("{who}-hook")),
                hook(library),
            )
        };
        // The file each stands in, and what the account and the source have
        // there.
        let of = |file: &'static str, what: &str| (file, format!("child-{what}"), format!("parent-{what}"));
        let (mine, theirs) = (library('a'), library('b'));
        let claude_has = [
            (Own::SignIn, of(".credentials.json", "secret")),
            (Own::Hooks, of("settings.json", "hook")),
            (Own::PermissionRules, of("settings.json", "rule")),
            (Own::LibraryHooks, ("settings.json", mine.clone(), theirs.clone())),
        ];
        let codex_has = [
            (Own::SignIn, of("auth.json", "secret")),
            (Own::Hooks, of("config.toml", "hook")),
            (Own::TrustedProjects, of("config.toml", "folder")),
            (Own::HookApprovals, of("config.toml", "approval")),
            (Own::HooksFile, of("hooks.json", "file-hook")),
            (Own::LibraryHooks, ("config.toml", mine.clone(), theirs.clone())),
        ];
        for (provider, cli, has) in [(Provider::Claude, Cli::Claude, &claude_has[..]), (Provider::Codex, Cli::Codex, &codex_has[..])] {
            let said: Vec<_> = stays(cli).iter().chain(goes(cli)).collect();
            assert_eq!(said.len(), has.len(), "each thing said is one looked at here");
            for guest in [false, true] {
                if guest && !cfg!(target_os = "linux") {
                    continue;
                }
                let volume = dir("copy-as-said");
                let tree = volume.join(".luna/accounts").join(provider.accounts_dir());
                for (who, library) in [("parent", &theirs), ("child", &mine)] {
                    let at = tree.join(who);
                    std::fs::create_dir_all(&at).unwrap();
                    let (file, text) = match provider {
                        Provider::Claude => ("settings.json", claude(who, library)),
                        Provider::Codex => ("config.toml", codex(who, library)),
                    };
                    std::fs::write(at.join(file), text).unwrap();
                    std::fs::write(at.join(has[0].1 .0), format!("{who}-secret")).unwrap();
                    if provider == Provider::Codex {
                        let hook =
                            json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": format!("{who}-file-hook") }] }] } });
                        std::fs::write(at.join("hooks.json"), hook.to_string()).unwrap();
                    }
                }
                if guest {
                    #[cfg(target_os = "linux")]
                    assert_eq!(sync_guest(&volume, provider, "parent").unwrap().synced, ["child"]);
                } else {
                    sync_one(provider, tree.join("parent").to_str().unwrap(), tree.join("child").to_str().unwrap()).unwrap();
                }
                for (own, (file, child, parent)) in has {
                    let text = std::fs::read_to_string(tree.join("child").join(file)).unwrap();
                    let kept = stays(cli).contains(own);
                    assert_ne!(kept, goes(cli).contains(own), "{own:?} does one of the two");
                    assert_eq!((text.contains(child), text.contains(parent)), (kept, !kept), "{own:?}, guest {guest}:\n{text}");
                }
                std::fs::remove_dir_all(volume).unwrap();
            }
        }
    }

    #[test]
    fn a_broken_or_missing_parent_is_not_copied() {
        let parent = dir("sync-bad-parent");
        let child = dir("sync-bad-child");
        let (p, c) = (parent.to_string_lossy().into_owned(), child.to_string_lossy().into_owned());
        std::fs::write(child.join("settings.json"), "{\"model\":\"opus\"}").unwrap();
        assert!(sync_one(Provider::Claude, &p, &c).is_err());
        std::fs::write(parent.join("settings.json"), "{ not json").unwrap();
        assert!(sync_one(Provider::Claude, &p, &c).is_err());
        assert_eq!(std::fs::read_to_string(child.join("settings.json")).unwrap(), "{\"model\":\"opus\"}");
        std::fs::write(child.join("config.toml"), "model = \"x\"\n").unwrap();
        assert!(sync_one(Provider::Codex, &p, &c).is_err(), "no file to copy");
        assert_eq!(std::fs::read_to_string(child.join("config.toml")).unwrap(), "model = \"x\"\n");
        // A broken one says where, and nothing of what is there: it is
        // logged, and may be a link to a file that is no config.
        std::fs::write(parent.join("config.toml"), "model = \"m\"\nsecret-token = ghp_s3cr3t value\n").unwrap();
        let e = sync_one(Provider::Codex, &p, &c).unwrap_err();
        assert!(e.contains("does not parse as TOML (line 2, column 16)") && !e.contains("ghp_") && !e.contains("secret-token"), "{e}");
        assert_eq!(std::fs::read_to_string(child.join("config.toml")).unwrap(), "model = \"x\"\n");
        // Blank is no JSON.
        std::fs::write(parent.join("settings.json"), "\n").unwrap();
        assert!(sync_one(Provider::Claude, &p, &c).is_err());
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&child);
    }

    #[test]
    fn a_sync_under_way_is_not_overtaken_by_a_write_to_parent_and_child() {
        let (parent, child) = (dir("stale-parent"), dir("stale-child"));
        let (p, c) = (parent.to_string_lossy().into_owned(), child.to_string_lossy().into_owned());
        std::fs::write(parent.join("settings.json"), r#"{"disableAllHooks":true}"#).unwrap();
        std::fs::write(child.join("settings.json"), r#"{"disableAllHooks":true}"#).unwrap();

        let (done, came) = std::sync::mpsc::channel();
        let files = [parent.join("settings.json"), child.join("settings.json")];
        let mut change = None;
        // The moment a stale read could go wrong: the parent read, the child
        // not yet written, and a write to both on its way, under the same lock.
        sync_one_seeing(Provider::Claude, &p, &c, || {
            change = Some(std::thread::spawn(move || {
                let _editing = editing()?;
                for file in &files {
                    write_text(file, "{}")?;
                }
                done.send(()).unwrap();
                Ok::<(), String>(())
            }));
            assert!(came.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "it went through in the middle of the sync");
        })
        .unwrap();
        // The sync has written what it read; the write comes after it, whole.
        change.unwrap().join().unwrap().unwrap();
        for d in [&parent, &child] {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap()).unwrap();
            assert_eq!(v, json!({}));
        }
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&child);
    }

    #[test]
    fn a_blank_codex_parent_empties_its_children_but_for_their_own_folders() {
        use std::fs::TryLockError;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        let (parent, child) = (dir("blank-parent"), dir("blank-child"));
        let (p, c) = (parent.to_string_lossy().into_owned(), child.to_string_lossy().into_owned());
        std::fs::write(parent.join("config.toml"), "\n").unwrap();
        std::fs::write(
            child.join("config.toml"),
            "model = \"x\"\n[features]\nhooks = false\n[projects.'C:\\\\c']\ntrust_level = \"trusted\"\n",
        )
        .unwrap();
        sync_one(Provider::Codex, &p, &c).unwrap();
        let doc: DocumentMut = std::fs::read_to_string(child.join("config.toml")).unwrap().parse().unwrap();
        assert!(doc.get("model").is_none() && doc.get("features").is_none(), "{doc}");
        assert!(doc.get("projects").is_some(), "{doc}");

        // An editor's save caught half way: the look that follows gets what it
        // wrote. The sync takes its lock, looks, and finding the file blank
        // looks four more times 100 ms apart, so a save done within 300 ms of
        // the lock last being free comes before its last look. The save waits
        // until the sync holds the lock, a file of this test's own, and lands
        // 50 ms later, past the look that follows the lock at once. A save held
        // up longer, its thread kept waiting on a busy machine, may have missed
        // every look and proves nothing: that round goes again.
        let locks = dir("blank-lock");
        let lock = locks.join("account-settings.lock");
        let probe = Arc::new(std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock).unwrap());
        LOCK_AT.with(|l| *l.borrow_mut() = Some(lock));
        let saved = "model = \"saved\"\n";
        let since = Instant::now();
        loop {
            std::fs::write(parent.join("config.toml"), "").unwrap();
            std::fs::write(child.join("config.toml"), "model = \"x\"\n").unwrap();
            let synced = Arc::new(AtomicBool::new(false));
            let (path, probe, done, mut free) = (parent.join("config.toml"), probe.clone(), synced.clone(), Instant::now());
            let saving = std::thread::spawn(move || {
                loop {
                    let now = Instant::now();
                    match probe.try_lock() {
                        Ok(()) => {
                            probe.unlock().unwrap();
                            free = now;
                        }
                        Err(TryLockError::WouldBlock) => break,
                        Err(TryLockError::Error(e)) => panic!("{e}"),
                    }
                    if done.load(Ordering::SeqCst) {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                std::thread::sleep(Duration::from_millis(50));
                std::fs::write(path, saved).unwrap();
                Some(free.elapsed())
            });
            sync_one(Provider::Codex, &p, &c).unwrap();
            synced.store(true, Ordering::SeqCst);
            if saving.join().unwrap().is_some_and(|after| after < Duration::from_millis(300)) {
                break;
            }
            assert!(since.elapsed() < Duration::from_secs(30), "no save came in time for the sync's looks in 30 s");
        }
        assert_eq!(std::fs::read_to_string(child.join("config.toml")).unwrap(), saved);
        LOCK_AT.with(|l| *l.borrow_mut() = None);
        drop(probe);
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&child);
        let _ = std::fs::remove_dir_all(&locks);
    }
}
