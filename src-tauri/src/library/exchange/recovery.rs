//! A write to the Library that was cut short: finished, or given up with the
//! previous version back in its place, before anything else goes by what the
//! folder holds. Where neither goes, account layout waits (`unfinished`): an
//! item the write set aside is not one that went, and a pass would take its
//! copies out of the accounts.
use super::*;
use std::sync::Mutex;

/// Why the last try at a write failed and what helps, by the write's backup.
/// Kept only for what the person is told: a restart starts it afresh.
static WHY: Mutex<BTreeMap<String, (String, &'static str)>> = Mutex::new(BTreeMap::new());

pub(super) fn backup_name(op: &WriteIntent) -> String {
    format!(".luna-{}.old", op.backup)
}

/// Whether anything has the name, as a disk that folds case takes it.
pub(super) fn taken(dir: &Dir, name: &str) -> Result<bool> {
    Ok(dir.entries()?.iter().any(|(there, _)| there.to_uppercase() == name.to_uppercase()))
}

/// Where a write set the previous version aside.
struct Aside {
    group: Dir,
    /// A system text's own folder.
    sub: Option<Dir>,
    /// The item's name there.
    leaf: String,
}

impl Aside {
    /// None where the write has nothing of this Library's set aside: it had
    /// nothing to replace, had not come that far, or was done with it.
    fn of(root: &Dir, op: &WriteIntent) -> Result<Option<Self>> {
        let (kind, name) = item(&op.key)?;
        let Some(group) = folder(root, category(&op.key)?, false)? else { return Ok(None) };
        let (sub, leaf) = if kind == Kind::System {
            let Some(sub) = folder(&group, name, false)? else { return Ok(None) };
            (Some(sub), "TEXT.md")
        } else {
            (None, name)
        };
        let found = Self { group, sub, leaf: leaf.into() };
        let backup = backup_name(op);
        Ok(found.dir().entries()?.iter().any(|(name, _)| *name == backup).then_some(found))
    }

    fn dir(&self) -> &Dir {
        self.sub.as_ref().unwrap_or(&self.group)
    }

    /// The name the previous version had.
    fn original<'a>(&'a self, op: &'a WriteIntent) -> Result<&'a str> {
        op.from.as_deref().map_or(Ok(self.leaf.as_str()), |from| Ok(item(from)?.1))
    }

    /// Why what the person has put at the item's name can't be read as one,
    /// and so can't be told from what the write leaves.
    fn in_the_way(&self, op: &WriteIntent) -> Result<Option<String>> {
        if self.dir().entries()?.iter().any(|(name, kind)| *name == self.leaf && *kind == EntryKind::Link) {
            return Ok(Some("Item is a link.".into()));
        }
        let mut budget = Budget::default();
        Ok(budget.one(&self.group, &op.key).err().map(|error| budget.reason.map_or_else(|| error.to_string(), str::to_owned)))
    }
}

/// Drops a write that has nothing set aside: the Library is as it was, or has
/// the new version, and the edit is still in Review to decide.
pub(super) fn abandon(root: &Dir, vault: &Vault, intent: &str, op: &WriteIntent) -> Result<bool> {
    if Aside::of(root, op)?.is_some() {
        return Ok(false);
    }
    vault.put(intent, &None::<WriteIntent>)?;
    Ok(true)
}

/// Gives a write up: what it set aside goes back under its name, while
/// nothing has that name or the new one. Whether nothing is left aside.
fn put_back(root: &Dir, vault: &Vault, intent: &str, op: &WriteIntent) -> Result<bool> {
    if let Some(aside) = Aside::of(root, op)? {
        let (dir, original, backup) = (aside.dir(), aside.original(op)?, backup_name(op));
        if taken(dir, original)? || taken(dir, &aside.leaf)? {
            return Ok(false);
        }
        if item(&op.key)?.0 == Kind::Skill {
            let id = folder(dir, &backup, false)?.ok_or(CHANGED)?.id()?;
            dir.rename_child_dir(&backup, original, &id)?;
        } else {
            dir.move_file(&backup, dir, original)?;
        }
        sync(dir)?;
    }
    abandon(root, vault, intent, op)
}

/// What the person can do about `error`, by what it is.
fn remedy(error: &(dyn std::error::Error + Send + Sync + 'static)) -> &'static str {
    use std::io::ErrorKind::{PermissionDenied, StorageFull};
    match error.downcast_ref::<std::io::Error>() {
        Some(e) if e.kind() == StorageFull => "Free some disk space",
        // A sharing or lock violation has no kind of its own.
        Some(e) if e.kind() == PermissionDenied || cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) => {
            "Close what has the library folder open and check that you can change its files"
        }
        _ => "Check that Luna can change the library folder",
    }
}

/// Finishes a write that was cut short, or gives it up. An error is a write
/// that is still unfinished. Under the Library lock, with the root the ledger
/// is bound to; it never makes one of the Library's own folders, whose
/// absence is the inventory's to report.
pub(super) fn recover(dirs: &Dirs, root: &Dir, vault: &Vault) -> Result<()> {
    for intent in [INTENT, ENVIRONMENT_INTENT] {
        let Some(op) = vault.get::<Option<WriteIntent>>(intent)? else { continue };
        if op.source != incarnation(dirs, root)? || intent == ENVIRONMENT_INTENT && op.key != ENVIRONMENT_TEXT_KEY {
            return Err(CHANGED.into());
        }
        if folder(root, category(&op.key)?, false)?.is_none() {
            // What it set aside, if anything, comes back with the folder.
            if op.old.is_empty() {
                vault.put(intent, &None::<WriteIntent>)?;
            }
            continue;
        }
        let known = || WHY.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let failed = failing(&FAIL_RECOVERY, "Injected recovery failure");
        #[cfg(not(test))]
        let failed = Result::Ok(());
        let stuck = failed.is_err();
        let Err(error) = failed.and_then(|()| finish(root, vault, intent, &op)) else {
            known().remove(&op.backup);
            continue;
        };
        // `finish` drops the write itself where something newer is there.
        if vault.get::<Option<WriteIntent>>(intent)?.is_none() || !stuck && put_back(root, vault, intent, &op).unwrap_or(false) {
            known().remove(&op.backup);
            let key = host::escaped(&op.key);
            crate::log::warn("library", &format!("Gave up writing {key} to the Library, which keeps the version it has: {error}"));
            continue;
        }
        known().insert(op.backup.clone(), (error.to_string(), remedy(error.as_ref())));
        return Err(error);
    }
    Ok(())
}

/// Why account layout has to wait, which item for, and what the person can do
/// about it.
pub(super) fn unfinished(dirs: &Dirs) -> Option<String> {
    const WAITS: &str = "Layout is paused and the copies in accounts stay as they are.";
    let folder = dirs.data.join("library-conflicts");
    if std::fs::symlink_metadata(&folder).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return None;
    }
    // Without its folder nothing is laid out, and layout says why.
    let root = dirs.open_root().ok()?;
    let look = || -> Result<Option<String>> {
        let Some(vault) = Vault::existing(dirs)? else { return Ok(None) };
        let source = incarnation(dirs, &root)?;
        for intent in [INTENT, ENVIRONMENT_INTENT] {
            let op = match vault.get::<Option<WriteIntent>>(intent) {
                Ok(op) => op.filter(|op| op.source == source),
                Err(error) => {
                    return Ok(Some(format!(
                        "Luna cannot read {}, its record of a write to the Library. {} {WAITS} Move that file to another folder, then \
                         choose Try again. An item missing from the library folder is still there under a name that starts with .luna- \
                         and ends with .old.",
                        folder.join(intent).to_string_lossy(),
                        sentence(&error.to_string())
                    )));
                }
            };
            let Some(op) = op else { continue };
            if let Some(aside) = Aside::of(&root, &op)? {
                let what = format!("Luna has not finished writing {} to the Library. {WAITS}", host::escaped(&op.key));
                return Ok(Some(format!("{what} {}", advice(dirs, &op, &aside)?)));
            }
        }
        Ok(None)
    };
    look().unwrap_or_else(|error| {
        Some(format!(
            "Luna cannot tell whether a write to the Library was cut short. {} {WAITS} Check that Luna can open the library folder and \
             {}, then choose Try again.",
            sentence(&error.to_string()),
            folder.to_string_lossy()
        ))
    })
}

fn advice(dirs: &Dirs, op: &WriteIntent, aside: &Aside) -> Result<String> {
    let mut within = dirs.root.join(category(&op.key)?);
    if aside.sub.is_some() {
        within.push(host::escaped(item(&op.key)?.1));
    }
    let at = |name: &str| within.join(host::escaped(name)).to_string_lossy().into_owned();
    let previous = at(&backup_name(op));
    if let Some(reason) = aside.in_the_way(op)? {
        return Ok(format!(
            "{} is in the way. {} Move it out of the library folder or repair it, then choose Try again. The previous version is at \
             {previous}.",
            at(&aside.leaf),
            sentence(&reason)
        ));
    }
    let why = WHY.lock().unwrap_or_else(|e| e.into_inner()).get(&op.backup).cloned();
    let next = match why {
        Some((why, remedy)) => format!("{} {remedy}, then choose Try again.", sentence(&why)),
        None => "Choose Try again to finish it.".into(),
    };
    Ok(format!("{next} The previous version is at {previous}. Renaming it back to {} also ends the pause.", aside.original(op)?))
}

pub(super) fn sentence(text: &str) -> String {
    if text.ends_with('.') {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}
