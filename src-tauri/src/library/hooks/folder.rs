//! `<library>/hooks/<name>`: the hook as the person keeps it, in a repository
//! perhaps. Anything may write there, so it is only read to compare and to
//! show, and nothing in it runs.

use super::*;
use crate::held::{Dir, EntryKind};

const DIR: &str = "hooks";

fn path_of(dirs: &Dirs, name: &str) -> PathBuf {
    dirs.root.join(DIR).join(name)
}

fn open(dirs: &Dirs) -> Result<Option<Dir>, String> {
    let at = |e: std::io::Error| format!("{}: {e}", dirs.root.join(DIR).display());
    // The default Library is not there before the first entry.
    let Some(root) = open_source(dirs, dirs.is_default)? else { return Ok(None) };
    root.child_dir(DIR, false).map_err(at)
}

/// The names of the hooks in the Library's folder.
pub(super) fn kept_names(dirs: &Dirs) -> Result<Vec<String>, String> {
    let Some(hooks) = open(dirs)? else { return Ok(Vec::new()) };
    let entries = hooks.entries().map_err(|e| format!("{}: {e}", dirs.root.join(DIR).display()))?;
    Ok(entries.into_iter().filter(|(name, kind)| *kind == EntryKind::Directory && check_name(name).is_ok()).map(|(name, _)| name).collect())
}

/// The hook `name` as the folder has it now; None where it is not there.
pub(super) fn read_folder(dirs: &Dirs, name: &str) -> Result<Option<Form>, String> {
    check_name(name)?;
    let at = |e: String| format!("{}: {e}", path_of(dirs, name).display());
    let Some(hooks) = open(dirs)? else { return Ok(None) };
    let Some(folder) = hooks.child_dir(name, false).map_err(|e| at(e.to_string()))? else { return Ok(None) };
    let read = |name: &str, max| read_held(&folder, name, max).map_err(|e| at(e.to_string()));
    let kept = Kept::read(&read(HOOK_FILE, HOOK_FILE_MAX)?).map_err(at)?;
    let text = read(&kept.script, MAX_SCRIPT as u64)?;
    kept.with(text).map(Some).map_err(at)
}

/// Writes `form` as the hook `name`, what other text is there going to the
/// backups first. `was` is the form there before by Luna's own hand, whose
/// script goes where the new one has another name.
pub(super) fn write_folder(dirs: &Dirs, name: &str, form: &Form, was: Option<&Form>) -> Result<(), String> {
    check_name(name)?;
    let _guard = lock_or("The hook was not saved")?;
    if open_source(dirs, dirs.is_default)?.is_none() {
        dirs.make_root().map_err(|e| format!("{}: {e}", dirs.root.display()))?;
    }
    let there = read_folder(dirs, name);
    if there.as_ref().is_ok_and(|there| there.as_ref() == Some(form)) {
        return Ok(());
    }
    let dir = path_of(dirs, name);
    no_link_between(&dirs.root, &dir.join(HOOK_FILE))?;
    if !there.is_ok_and(|there| there.is_none() || there.as_ref() == was) {
        back_up(dirs, &dir, &read_dir_files_all(&dir)?)?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    dirs.write(&dir.join(&form.script), form.text.as_bytes())?;
    dirs.write(&dir.join(HOOK_FILE), &Kept::of(form).bytes())?;
    if let Some(old) = was.map(|was| &was.script).filter(|old| !old.eq_ignore_ascii_case(&form.script)) {
        let _ = std::fs::remove_file(dir.join(old));
    }
    Ok(())
}

/// The hook's folder under another name; false where it has none.
pub(super) fn rename_folder(dirs: &Dirs, from: &str, to: &str) -> Result<bool, String> {
    check_name(from)?;
    check_name(to)?;
    let _guard = lock_or("The hook was not renamed")?;
    let (old, new) = (path_of(dirs, from), path_of(dirs, to));
    let refused = |why: String| format!("The hook was not renamed: {why}");
    open_source(dirs, dirs.is_default).map_err(refused)?;
    no_link_between(&dirs.root, &old)?;
    match std::fs::symlink_metadata(&new) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(refused(format!("{}: {e}", new.display()))),
        Ok(_) => return Err(refused(format!("{} is there already.", new.display()))),
    }
    match std::fs::symlink_metadata(&old) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(refused(format!("{}: {e}", old.display()))),
        Ok(meta) if crate::boundary::is_link(&meta) || !meta.is_dir() => {
            Err(refused(format!("{} is not a folder of its own.", old.display())))
        }
        Ok(_) => rename_no_replace(&old, &new).map(|()| true).map_err(|e| refused(format!("{}: {e}", old.display()))),
    }
}

/// The hook's folder into the backups and gone.
pub(super) fn delete_folder(dirs: &Dirs, name: &str) -> Result<(), String> {
    check_name(name)?;
    let _guard = lock_or("The hook was not deleted")?;
    let dir = path_of(dirs, name);
    let refused = |why: &str| format!("The hook was not deleted: {} {why}", dir.display());
    no_link_between(&dirs.root, &dir)?;
    match std::fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(refused(&format!("cannot be read ({e})"))),
        Ok(meta) if crate::boundary::is_link(&meta) || !meta.is_dir() => Err(refused("is not a folder of its own")),
        Ok(_) => {
            back_up(dirs, &dir, &read_dir_files_all(&dir)?)?;
            std::fs::remove_dir_all(&dir).map_err(|e| refused(&format!("could not be removed ({e})")))
        }
    }
}
