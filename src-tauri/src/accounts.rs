//! An account is a folder: `<root>/anthropic/<name>` for Claude Code (its
//! `CLAUDE_CONFIG_DIR`) and `<root>/openai/<name>` for Codex (its
//! `CODEX_HOME`). Creation is mkdir, deletion is rm -rf, the list is readdir —
//! no database of its own, so moving the root is moving folders.

use crate::provider::Provider;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub(crate) mod guest_sync;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub provider: Provider,
    pub name: String,
    pub path: String,
}

/// The folder the user picked in settings, or the default (`default_root`).
/// Unknown while the settings were never read: the default folder's accounts
/// are not the ones the person uses.
pub fn accounts_root() -> Result<PathBuf, String> {
    accounts_root_for(crate::settings::known()?.accounts_root.as_deref(), crate::core_volume::root(), default_accounts_root)
}

pub(crate) fn default_accounts_root() -> Result<PathBuf, String> {
    if let Some(volume) = crate::core_volume::root() {
        return guest_accounts_root(volume);
    }
    default_root(crate::paths::is_test(), &crate::paths::data_dir(), dirs::document_dir())
}

pub(crate) fn accounts_root_for(
    configured: Option<&str>,
    volume: Option<&Path>,
    native_default: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    if let Some(volume) = volume {
        return guest_accounts_root(volume);
    }
    configured.map_or_else(native_default, |p| Ok(PathBuf::from(p)))
}

fn guest_accounts_root(volume: &Path) -> Result<PathBuf, String> {
    let path = volume.join(".luna/accounts");
    if fs::canonicalize(&path).is_ok_and(|real| real == path) && fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
        Ok(path)
    } else {
        Err("The environment's accounts folder is missing or is not a plain folder in its volume".into())
    }
}

/// `Documents/luna-accounts`, or for the test build `accounts` in its own data
/// dir (`test-build/accounts`): a test build left on its default must never
/// reach the real accounts, whose credentials and quota its helpers would spend.
fn default_root(test: bool, data_dir: &Path, documents: Option<PathBuf>) -> Result<PathBuf, String> {
    if test {
        return Ok(data_dir.join("accounts"));
    }
    let docs = documents.ok_or("Documents directory not found")?;
    Ok(docs.join("luna-accounts"))
}

pub(crate) fn provider_root(provider: Provider) -> Result<PathBuf, String> {
    Ok(accounts_root()?.join(provider.accounts_dir()))
}

pub(crate) fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("Account name must be 1..64 characters".into());
    }
    if name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        return Err("Account name contains invalid characters".into());
    }
    if name == "." || name == ".." {
        return Err("Invalid account name".into());
    }
    // Windows drops a trailing dot or space from a folder's name, so the
    // folder made would not be the one named; refused on every OS, so that
    // an account's name means the same folder wherever its root is.
    if name.ends_with(['.', ' ']) {
        return Err("Account name cannot end in a dot or a space".into());
    }
    Ok(())
}

/// The accounts, by provider and name. A provider's folder that is not there
/// is no accounts; one that cannot be read (denied, a share that dropped, a
/// root that is a file) is an error: an empty list would stop the page's and
/// the window's retries and leave every chat without an account to start on.
pub fn list_accounts() -> Result<Vec<AccountInfo>, String> {
    let snapshot = crate::settings::known()?;
    let volume = crate::core_volume::root();
    let root = accounts_root_for(snapshot.accounts_root.as_deref(), volume, default_accounts_root)?;
    let root_id = (!snapshot.provider_account_health.is_empty()).then(|| folder_identity(&root.to_string_lossy())).flatten();
    let mut out = vec![];
    for provider in Provider::ALL {
        #[cfg(target_os = "linux")]
        if let Some(volume) = volume {
            out.extend(guest_accounts(volume, provider)?);
            continue;
        }
        out.extend(list_in(&root.join(provider.accounts_dir()), provider)?);
    }
    // An unavailable root says nothing about accounts on it.
    if let Some(id) = root_id.filter(|id| folder_identity(&root.to_string_lossy()).as_ref() == Some(id)) {
        crate::account_blocks::prune(&id, &out, &snapshot);
    }
    out.sort_by(|a, b| a.provider.index().cmp(&b.provider.index()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

#[cfg(target_os = "linux")]
fn guest_accounts(volume: &Path, provider: Provider) -> Result<Vec<AccountInfo>, String> {
    let Some(tree) = guest_provider(volume, provider)? else { return Ok(vec![]) };
    tree.accounts(|info, account| account.map(|_| info))?.into_iter().collect()
}

#[cfg(target_os = "linux")]
pub(crate) struct GuestProvider {
    dir: crate::held::Dir,
    path: PathBuf,
    provider: Provider,
}

#[cfg(target_os = "linux")]
fn guest_child(parent: &crate::held::Dir, name: &str) -> Result<Option<crate::held::Dir>, String> {
    let child = parent.read_child(name).map_err(|e| format!("{name}: {e}"))?;
    if let Some(dir) = &child {
        if !parent.same_mount(dir).map_err(|e| e.to_string())? {
            return Err(format!("{name} is on another filesystem"));
        }
    }
    Ok(child)
}

#[cfg(target_os = "linux")]
pub(crate) fn guest_provider(volume: &Path, provider: Provider) -> Result<Option<GuestProvider>, String> {
    use crate::held::Dir;
    let root = Dir::open_itself(volume).map_err(|e| e.to_string())?;
    let data = guest_child(&root, ".luna")?.ok_or("The environment's data folder is missing")?;
    let accounts = guest_child(&data, "accounts")?.ok_or("The environment's accounts folder is missing")?;
    let provider_name = provider.accounts_dir();
    let path = volume.join(".luna/accounts").join(provider_name);
    Ok(guest_child(&accounts, provider_name)?.map(|dir| GuestProvider { dir, path, provider }))
}

#[cfg(target_os = "linux")]
impl GuestProvider {
    fn accounts<T>(&self, mut visit: impl FnMut(AccountInfo, Result<crate::held::Dir, String>) -> T) -> Result<Vec<T>, String> {
        let names = self
            .dir
            .named_directories(|name| !name.ends_with(".lock") && validate_name(name).is_ok())
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        let mut out = vec![];
        for name in names {
            let account = match guest_child(&self.dir, &name) {
                Ok(None) => continue,
                Ok(Some(dir)) => Ok(dir),
                Err(e) => Err(e),
            };
            let info = AccountInfo { provider: self.provider, path: self.path.join(&name).to_string_lossy().into_owned(), name };
            out.push(visit(info, account));
        }
        Ok(out)
    }
}

/// The account folders in `root`, none where it is not there.
pub(crate) fn list_in(root: &Path, provider: Provider) -> Result<Vec<AccountInfo>, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("{}: {e}", root.display())),
    };
    let mut out = vec![];
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", root.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // `<name>.lock` beside an account is Claude Code's token-refresh
        // lock (Luna takes it too) — there for a second, never an account.
        if name.ends_with(".lock") {
            continue;
        }
        if entry.file_type().map_err(|e| format!("{}: {e}", entry.path().display()))?.is_dir() {
            out.push(AccountInfo { provider, name, path: entry.path().to_string_lossy().into_owned() });
        }
    }
    Ok(out)
}

/// An account just made, with its folder's identity on its drive: the
/// sign-in that follows is bound to that folder (`still_the_account`), so a
/// root retargeted or a folder put in its place meanwhile gets no login.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CreatedAccount {
    #[serde(flatten)]
    pub account: AccountInfo,
    pub id: String,
}

pub fn create_account(provider: Provider, name: String) -> Result<CreatedAccount, String> {
    validate_name(&name)?;
    let root = accounts_root()?;
    #[cfg(target_os = "linux")]
    if crate::core_volume::root().is_some() {
        let made = guest_sync::create(&root, provider, name)?;
        // Its copies come with the next pass: now, not within a minute.
        crate::library::exchange::save_point();
        return Ok(made);
    }
    let _editing = crate::account_settings::editing()?;
    if !root.join(provider.accounts_dir()).join(&name).exists() {
        crate::library::forget_account(provider, &name)?;
    }
    create_in(&root, provider, name)
}

fn create_in(root: &Path, provider: Provider, name: String) -> Result<CreatedAccount, String> {
    let dir = root.join(provider.accounts_dir()).join(&name);
    if dir.exists() {
        return Err(format!("Account \"{name}\" already exists"));
    }
    // Nothing written into it: what Luna needs of a CLI on it (its own
    // updates kept off, say) goes with each start (codex/launch.rs
    // `NO_UPDATE_CHECK`). The root and the provider's folder made as they
    // were; the account's through the handles its identity is read from, so
    // the identity is the folder's made here.
    fs::create_dir_all(root.join(provider.accounts_dir())).map_err(|e| e.to_string())?;
    let (held, _) = held_parent(root, &dir)?;
    let held = held.ok_or_else(|| format!("{} is not there", root.display()))?;
    let made = held.child_dir(&name, true).map_err(|e| format!("{}: {e}", dir.display()))?;
    let id = made.ok_or_else(|| format!("{} is not there", dir.display()))?.id().map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.to_string_lossy().into_owned();
    Ok(CreatedAccount { account: AccountInfo { provider, name, path }, id })
}

/// Whether the account folder at `account_path` is still the one `id` named
/// (`CreatedAccount`), under the accounts root in use: refused where the root
/// now leads elsewhere, or another folder took the name. What a session
/// bound to a folder (a new account's first sign-in) is started on.
pub fn still_the_account(account_path: &str, id: &str) -> Result<(), String> {
    still_in(&accounts_root()?, account_path, id)
}

/// The identity on its drive of the folder `path` leads to, links followed:
/// what a session's account folder was as it started (`pty::spawn`), in the
/// form `CreatedAccount::id` has. None where it cannot be opened.
pub fn folder_identity(path: &str) -> Option<String> {
    crate::held::Dir::open_followed(Path::new(path)).and_then(|d| d.id()).ok()
}

fn still_in(root: &Path, account_path: &str, id: &str) -> Result<(), String> {
    let dir = crate::boundary::account_in(account_path, root)?;
    if identity_in(root, &dir)? != id {
        return Err(format!("{account_path} is no longer the account folder Luna made; nothing was started on it"));
    }
    Ok(())
}

/// Renames the account's folder, which is all an account's name is. Not while
/// a session runs on it: the CLI holds files in the folder (Windows refuses the
/// rename), and a running session would lose its config under it. Only a
/// native rename can move shared selectors in this transaction.
pub(crate) fn rename_account(
    provider: Provider,
    name: String,
    to: String,
    path: String,
    id: String,
    selectors: Option<crate::library::SelectorChoice>,
) -> Result<AccountInfo, String> {
    if crate::core_volume::root().is_some() && selectors.is_some() {
        return Err("Shared account settings belong to This PC.".into());
    }
    let _editing = crate::account_settings::editing()?;
    validate_name(&name)?;
    let to = to.trim().to_string();
    validate_name(&to)?;
    let root = accounts_root()?;
    let from = root.join(provider.accounts_dir()).join(&name);
    if Path::new(&path) != from {
        return Err("The accounts folder has changed. Nothing was renamed.".into());
    }
    let in_use = || match crate::pty::manager().account_in_use(&from.to_string_lossy()) {
        true => Err("Chats are running on this account — stop them first".to_string()),
        false => Ok(()),
    };
    in_use()?;
    let (old_key, new_key) = (format!("{}/{name}", provider.as_str()), format!("{}/{to}", provider.as_str()));
    // Settings that cannot be written leave the chats on the old name: the
    // folder goes back under it rather than leave them pointing at nothing.
    let dest = crate::library::rename_account_held(
        provider,
        &from,
        &name,
        &to,
        // Asked again under the library's lock: a start that waited for it
        // counts its account from before (`library::lay_out_for`).
        || {
            in_use()?;
            if crate::core_volume::root().is_none() {
                // Refuse stale consent before moving anything. The writer
                // checks again under the settings lock.
                crate::library::check_selector_choice(&crate::settings::get_checked()?, &old_key, &new_key, selectors.as_ref())?;
            }
            rename_in(&root, &from, &to, &id)
        },
        |library| {
            // Guest folder rules follow the local account in the same
            // transaction. The shared selectors still belong to This PC.
            if crate::core_volume::root().is_some() {
                return crate::settings::update(|s| crate::library::rename_folder_account(&mut s.library, &old_key, &new_key));
            }
            crate::settings::update_checked(|s| {
                crate::library::apply_selector_choice(s, &old_key, &new_key, selectors.as_ref(), library)?;
                let parent = match provider {
                    Provider::Claude => &mut s.settings_parents.claude,
                    Provider::Codex => &mut s.settings_parents.codex,
                };
                if parent.as_deref() == Some(name.as_str()) {
                    *parent = Some(to.clone());
                }
                Ok(())
            })
        },
    )?;
    drop(_editing);
    crate::log::info("accounts", &format!("renamed {old_key} to {new_key}"));
    Ok(AccountInfo { provider, name: to, path: dest.to_string_lossy().into_owned() })
}

/// The move is bound to the identity selected before the rename was entered.
fn rename_in(root: &Path, from: &Path, to: &str, id: &str) -> Result<PathBuf, String> {
    validate_name(to)?;
    let (parent, name) = held_parent(root, from)?;
    let parent = parent.ok_or_else(|| format!("Account \"{name}\" is not there any more"))?;
    #[cfg(target_os = "linux")]
    guest_sync::invalidate(root);
    parent.rename_child_dir(name, to, id).map_err(|e| format!("Could not rename the folder: {e}"))?;
    Ok(from.with_file_name(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_account_listing_ignores_non_account_names() {
        use std::os::unix::ffi::OsStrExt;
        let volume = std::env::temp_dir().join(format!("luna-guest-names-{}", crate::secret::random_hex(8)));
        let tree = volume.join(".luna/accounts/anthropic");
        fs::create_dir_all(tree.join("work")).unwrap();
        fs::create_dir(tree.join(std::ffi::OsStr::from_bytes(b"invalid-\xff"))).unwrap();
        fs::create_dir(tree.join("work.lock")).unwrap();
        fs::write(tree.join("ordinary-file"), []).unwrap();
        assert_eq!(guest_accounts(&volume, Provider::Claude).unwrap().into_iter().map(|a| a.name).collect::<Vec<_>>(), ["work"]);
        fs::remove_dir_all(volume).unwrap();
    }

    /// A junction on Windows (no privilege needed), a symlink elsewhere.
    fn link_dir(link: &Path, target: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success()));
    }

    /// A deletion bound to the folder the question named: one made again at
    /// its name between the question and the answer is refused and nothing
    /// goes; the folder named goes, with nothing past a link inside it and a
    /// read-only file in it.
    #[test]
    fn a_deletion_takes_only_the_folder_asked_about() {
        let base = std::env::temp_dir().join(format!("luna-accounts-id-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, elsewhere) = (base.join("root"), base.join("elsewhere"));
        let provider = root.join(Provider::Claude.accounts_dir());
        let dir = provider.join("work");
        fs::create_dir_all(dir.join("plugins")).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("keep.json"), "{}").unwrap();
        link_dir(&dir.join("plugins").join("link"), &elsewhere);
        let ro = dir.join("plugins").join("pack.idx");
        fs::write(&ro, "x").unwrap();
        let mut perms = fs::metadata(&ro).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro, perms).unwrap();
        let id = identity_in(&root, &dir).unwrap();
        assert_eq!(identity_in(&root, &dir).unwrap(), id);
        // Kept by another folder while the name is made again, so the drive
        // cannot hand the same id out twice.
        fs::rename(&dir, base.join("aside")).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("new.json"), "{}").unwrap();
        assert_ne!(identity_in(&root, &dir).unwrap(), id);
        assert!(remove_account_dir(&dir, &root, Some(&id)).unwrap_err().contains("replaced"));
        assert!(dir.join("new.json").is_file());
        fs::remove_dir_all(&dir).unwrap();
        fs::rename(base.join("aside"), &dir).unwrap();
        remove_account_dir(&dir, &root, Some(&id)).unwrap();
        assert!(!dir.exists());
        assert!(elsewhere.join("keep.json").is_file());
        let _ = fs::remove_dir_all(&base);
    }

    /// A new account's identity is its folder's: the same folder is still
    /// the account; another folder put at its name, or the root led
    /// elsewhere, is not.
    #[test]
    fn a_new_account_is_bound_to_the_folder_made() {
        let base = std::env::temp_dir().join(format!("luna-accounts-made-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (real, other, root) = (base.join("real"), base.join("other"), base.join("root"));
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(other.join(Provider::Codex.accounts_dir()).join("new")).unwrap();
        link_dir(&root, &real);
        let made = create_in(&root, Provider::Codex, "new".into()).unwrap();
        let path = made.account.path.clone();
        assert_eq!(Path::new(&path), root.join(Provider::Codex.accounts_dir()).join("new"));
        still_in(&root, &path, &made.id).unwrap();
        assert!(create_in(&root, Provider::Codex, "new".into()).unwrap_err().contains("already exists"));
        // Another folder of the same name in its place.
        let dir = real.join(Provider::Codex.accounts_dir()).join("new");
        fs::rename(&dir, base.join("aside")).unwrap();
        fs::create_dir_all(&dir).unwrap();
        assert!(still_in(&root, &path, &made.id).unwrap_err().contains("no longer"));
        fs::remove_dir_all(&dir).unwrap();
        fs::rename(base.join("aside"), &dir).unwrap();
        still_in(&root, &path, &made.id).unwrap();
        // The root, a link, led to another tree with a folder of that name.
        let _ = fs::remove_dir(&root).or_else(|_| fs::remove_file(&root));
        link_dir(&root, &other);
        assert!(still_in(&root, &path, &made.id).is_err());
        let _ = fs::remove_dir(&root).or_else(|_| fs::remove_file(&root));
        let _ = fs::remove_dir_all(&base);
    }

    /// A name Windows would make another folder of is refused on every OS.
    #[test]
    fn a_name_ending_in_a_dot_or_a_space_is_refused() {
        for name in ["new.", "new ", "a. ", "..."] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
        for name in ["new", "a.b", ".hidden", "with space"] {
            assert!(validate_name(name).is_ok(), "{name:?}");
        }
    }

    /// The provider's folder or the account's a link to a folder elsewhere:
    /// the deletion is refused and nothing there goes.
    #[test]
    fn a_deletion_goes_through_no_link() {
        let base = std::env::temp_dir().join(format!("luna-accounts-delete-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, elsewhere) = (base.join("root"), base.join("elsewhere"));
        fs::create_dir_all(elsewhere.join("work")).unwrap();
        fs::write(elsewhere.join("work").join("keep.json"), "{}").unwrap();
        fs::create_dir_all(&root).unwrap();
        // The provider's folder a junction to another tree.
        let provider = root.join(Provider::Claude.accounts_dir());
        link_dir(&provider, &elsewhere);
        assert!(remove_account_dir(&provider.join("work"), &root, None).is_err());
        assert!(elsewhere.join("work").join("keep.json").is_file());
        let _ = fs::remove_dir(&provider).or_else(|_| fs::remove_file(&provider));
        // The account's folder a link out of the root.
        fs::create_dir_all(&provider).unwrap();
        link_dir(&provider.join("work"), &elsewhere.join("work"));
        assert!(remove_account_dir(&provider.join("work"), &root, None).is_err());
        assert!(elsewhere.join("work").join("keep.json").is_file());
        let _ = fs::remove_dir(provider.join("work")).or_else(|_| fs::remove_file(provider.join("work")));
        // A plain one goes; nothing there is nothing to do.
        fs::create_dir_all(provider.join("work")).unwrap();
        remove_account_dir(&provider.join("work"), &root, None).unwrap();
        assert!(!provider.join("work").exists());
        remove_account_dir(&provider.join("work"), &root, None).unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    /// The accounts root moved (in Settings) between the question and the
    /// deletion, seen under the lock: nothing is deleted, in the root asked
    /// about or the one it is now.
    #[test]
    fn a_root_changed_under_the_lock_deletes_nothing() {
        let base = std::env::temp_dir().join(format!("luna-accounts-root-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, moved) = (base.join("root"), base.join("moved"));
        let work = |r: &Path| r.join(Provider::Claude.accounts_dir()).join("work");
        for r in [&root, &moved] {
            fs::create_dir_all(work(r)).unwrap();
            fs::write(work(r).join("a.json"), "{}").unwrap();
        }
        let e = remove_under_root(moved.clone(), &root, &work(&root), None).unwrap_err();
        assert!(e.contains("changed in Settings"), "{e}");
        assert!(work(&root).join("a.json").is_file() && work(&moved).join("a.json").is_file());
        // Unchanged, it goes, and only the one in the root asked about.
        remove_under_root(root.clone(), &root, &work(&root), None).unwrap();
        assert!(!work(&root).exists() && work(&moved).join("a.json").is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_test_build_defaults_to_accounts_of_its_own() {
        let data = Path::new("/x/test-build");
        let docs = Some(PathBuf::from("/home/me/Documents"));
        assert_eq!(default_root(true, data, docs.clone()).unwrap(), data.join("accounts"));
        // Even with no Documents folder to fall back on.
        assert_eq!(default_root(true, data, None).unwrap(), data.join("accounts"));
        assert_eq!(default_root(false, data, docs).unwrap(), PathBuf::from("/home/me/Documents").join("luna-accounts"));
        assert!(default_root(false, data, None).is_err());
    }

    /// A root that is not there lists no accounts; one that is there and
    /// cannot be read is an error, so that the callers ask again instead of
    /// taking an empty list for the answer.
    #[test]
    fn a_root_that_cannot_be_read_is_an_error_not_an_empty_list() {
        let root = std::env::temp_dir().join(format!("luna-list-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(list_in(&root.join("anthropic"), Provider::Claude).unwrap().is_empty(), "not there: none");
        fs::create_dir_all(root.join("anthropic").join("work")).unwrap();
        fs::create_dir_all(root.join("anthropic").join("work.lock")).unwrap();
        fs::write(root.join("anthropic").join("note.txt"), "x").unwrap();
        let listed = list_in(&root.join("anthropic"), Provider::Claude).unwrap();
        assert_eq!(listed.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["work"]);
        // A file where the folder should be: there, and not readable as one.
        let err = list_in(&root.join("anthropic").join("note.txt"), Provider::Claude).err().unwrap();
        assert!(err.contains("note.txt"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rename_moves_the_folder_and_refuses_what_it_should() {
        let root = std::env::temp_dir().join(format!("luna-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let provider = root.join(Provider::Claude.accounts_dir());
        let work = provider.join("work");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(provider.join("home")).unwrap();
        fs::write(work.join("settings.json"), "{}").unwrap();
        let id = identity_in(&root, &work).unwrap();

        assert!(rename_in(&root, &work, "home", &id).is_err());
        assert!(rename_in(&root, &work, "a/b", &id).is_err());
        assert!(rename_in(&root, &provider.join("gone"), "x", &id).is_err());
        assert!(rename_in(&root, &work, "x", "different-id").unwrap_err().contains("changed"));
        assert!(!provider.join("x").exists());
        fs::rename(&work, provider.join("previous")).unwrap();
        fs::create_dir(&work).unwrap();
        assert!(rename_in(&root, &work, "x", &id).unwrap_err().contains("changed"));
        fs::remove_dir(&work).unwrap();
        fs::rename(provider.join("previous"), &work).unwrap();

        let dest = rename_in(&root, &work, "office", &id).unwrap();
        assert!(dest.join("settings.json").is_file());
        assert!(!work.exists());
        // Only the case changes: still a rename.
        rename_in(&root, &dest, "Office", &id).unwrap();
        assert!(provider.join("Office").join("settings.json").is_file());
        assert!(fs::read_dir(&provider).unwrap().any(|entry| entry.unwrap().file_name() == "Office"));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn account_editor_checks_the_held_volume_of_a_root_junction() {
        let base = std::env::temp_dir().join(format!("luna-editor-root-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let target = base.join("target");
        let root = base.join("junction");
        let account = Path::new(Provider::Claude.accounts_dir()).join("work");
        fs::create_dir_all(target.join(&account)).unwrap();
        link_dir(&root, &target);
        assert_eq!(
            held_local_account(&root, &root.join(&account)).unwrap().id().unwrap(),
            held_local_account(&target, &target.join(&account)).unwrap().id().unwrap(),
        );
        fs::remove_dir(root).unwrap();
        fs::remove_dir_all(base).unwrap();
    }
}

/// An account's folder as the native window's Delete... question names it:
/// its path, held to `boundary::account_in`, and the folder's identity on
/// its drive (`held::Dir::id`, reached as the deletion reaches it), to which
/// the answer is bound (`delete_account_checked`).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountIdentity {
    pub path: String,
    pub id: String,
}

pub fn account_identity(provider: Provider, name: String) -> Result<AccountIdentity, String> {
    validate_name(&name)?;
    let root = accounts_root()?;
    let dir = root.join(provider.accounts_dir()).join(&name);
    crate::boundary::account_in(&dir.to_string_lossy(), &root)?;
    Ok(AccountIdentity { path: dir.to_string_lossy().into_owned(), id: identity_in(&root, &dir)? })
}

/// The identity of the account folder `dir` under `root`, reached through
/// handles from the root down as `remove_held` reaches it.
fn identity_in(root: &Path, dir: &Path) -> Result<String, String> {
    held_account(root, dir)?.id().map_err(|e| format!("{}: {e}", dir.display()))
}

fn held_account(root: &Path, dir: &Path) -> Result<crate::held::Dir, String> {
    held_account_at(root, dir, crate::held::Dir::open_followed(root))
}

/// The editor alone requires a local root. The held walk starts at the same
/// root handle on which the volume was checked.
pub(crate) fn held_local_account(root: &Path, dir: &Path) -> Result<crate::held::Dir, String> {
    let held = held_account_at(root, dir, crate::held::Dir::open_local_root(root))?;
    #[cfg(windows)]
    if dir.file_name().and_then(|name| name.to_str())
        != Some(held.local_opened_name().map_err(|e| format!("{}: {e}", dir.display()))?.as_str())
    {
        return Err("Not an account folder of Luna's (another spelling of it)".into());
    }
    Ok(held)
}

fn held_account_at(root: &Path, dir: &Path, opened: std::io::Result<crate::held::Dir>) -> Result<crate::held::Dir, String> {
    let (provider, name) = held_parent_at(root, dir, opened)?;
    let provider = provider.ok_or_else(|| format!("{} is not there", dir.display()))?;
    let account = provider
        .child_dir(name, false)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .ok_or_else(|| format!("{} is not there", dir.display()))?;
    if !provider.same_mount(&account).map_err(|e| format!("{}: {e}", dir.display()))? {
        return Err(format!("{} is another drive mounted in the accounts folder", dir.display()));
    }
    Ok(account)
}

/// Deletes the account only if its folder is still the one the question
/// named: the same path under the accounts root in use, and the same folder
/// on its drive (`id`), held to it through the handle its contents are
/// removed by (`remove_held`), under the library's lock. A folder already
/// gone only has its Luna settings cleaned up.
pub fn delete_account_checked(provider: Provider, name: String, path: String, id: String) -> Result<(), String> {
    let _editing = crate::account_settings::editing()?;
    validate_name(&name)?;
    let root = accounts_root()?;
    let dir = root.join(provider.accounts_dir()).join(&name);
    if Path::new(&path) != dir {
        return Err(format!("The accounts folder is not where it was asked about ({path}); nothing was deleted."));
    }
    // A folder gone already still has what Luna keeps of it cleaned up: a
    // deletion that failed after the folder went is finished by another.
    crate::library::delete_account_held(
        provider,
        &dir,
        &name,
        // The root sampled above, looked at again under the lock the deletion
        // goes under: Settings may have moved it meanwhile.
        || remove_under_root(accounts_root()?, &root, &dir, Some(&id)),
        |library| {
            crate::settings::update(|s| {
                if crate::core_volume::root().is_none() {
                    library(&mut s.library);
                }
                s.provider_account_health.remove(&id);
            })
        },
    )
}

/// `remove_account_dir`, where `now` (the accounts root as it is looked up
/// under the lock) is still the `root` the question was asked under; else
/// nothing is deleted.
fn remove_under_root(now: PathBuf, root: &Path, dir: &Path, id: Option<&str>) -> Result<(), String> {
    if now != root {
        return Err("The accounts folder was changed in Settings meanwhile; nothing was deleted.".into());
    }
    #[cfg(target_os = "linux")]
    guest_sync::invalidate(root);
    remove_account_dir(dir, root, id)
}

/// The provider's folder of the account folder `dir` under `root`, held:
/// the root opened as it leads (a link of the person's choosing), the
/// provider's folder in it as itself (a link, a junction or any other
/// reparse point there refused) and, on Unix, on the root's device. None
/// where it is not there; with the account's name.
fn held_parent<'a>(root: &Path, dir: &'a Path) -> Result<(Option<crate::held::Dir>, &'a str), String> {
    held_parent_at(root, dir, crate::held::Dir::open_followed(root))
}

fn held_parent_at<'a>(
    root: &Path,
    dir: &'a Path,
    opened: std::io::Result<crate::held::Dir>,
) -> Result<(Option<crate::held::Dir>, &'a str), String> {
    let refuse = || format!("{} is not an account folder of Luna's", dir.display());
    let name = dir.file_name().and_then(|n| n.to_str()).ok_or_else(refuse)?;
    let provider = dir.parent().ok_or_else(refuse)?;
    if provider.parent() != Some(root) {
        return Err(refuse());
    }
    let provider_name = provider.file_name().and_then(|n| n.to_str()).ok_or_else(refuse)?;
    let root_dir = match opened {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((None, name)),
        Err(e) => return Err(format!("{}: {e}", root.display())),
    };
    let held = root_dir.child_dir(provider_name, false).map_err(|e| format!("{}: {e}", provider.display()))?;
    if let Some(held) = &held {
        if !root_dir.same_mount(held).map_err(|e| format!("{}: {e}", provider.display()))? {
            return Err(format!("{} is another drive mounted in the accounts folder — Luna deletes nothing there", provider.display()));
        }
    }
    Ok((held, name))
}

/// An account's folder removed, checked first as an account folder of Luna's
/// (`boundary::account_in`): neither the provider's folder nor the account's
/// a link or a junction, and the folder inside the accounts root once both
/// are resolved. Then removed through handles (`held::Dir::remove_tree`):
/// the provider's folder and the account's opened as themselves (any
/// reparse point refused), the account's held to `id` where one is given
/// and on the provider's device, and emptied relative to its own handle, a
/// link inside removed as itself and a mount inside refused before anything
/// goes. Nothing at the name is nothing to remove.
fn remove_account_dir(dir: &Path, root: &Path, id: Option<&str>) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_ok() {
        crate::boundary::account_in(&dir.to_string_lossy(), root)?;
    }
    let (provider, name) = held_parent(root, dir)?;
    let Some(provider) = provider else { return Ok(()) };
    provider.remove_tree(name, id).map(|_| ()).map_err(|e| format!("{}: {e}. Nothing more was deleted.", dir.display()))
}
