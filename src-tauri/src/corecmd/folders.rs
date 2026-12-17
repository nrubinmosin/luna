//! Browse directories and create project folders on the selected guest core.

use crate::boundary::{AbsPath, OrEmpty};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    parent: AbsPath,
    parent_id: String,
    name: String,
}

pub(super) fn create(args: Value) -> Result<Value, String> {
    let Create { parent, parent_id, name } = super::parse(args)?;
    let parent: String = parent.into();
    if parent.len() > 4096 || parent_id.is_empty() || parent_id.len() > 128 || parent_id.chars().any(char::is_control) {
        return Err("Invalid project folder path or identity".into());
    }
    if name.trim().is_empty()
        || name.len() > 255
        || matches!(name.as_str(), "." | "..")
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return Err("Enter a folder name of at most 255 bytes without slashes, backslashes, or control characters. The names . and .. are reserved.".into());
    }
    let volume = crate::core_volume::root().ok_or("New project folders require a Docker environment")?;
    create_in(volume, Path::new(&parent), &parent_id, &name)?;
    Ok(Value::Null)
}

#[cfg(not(target_os = "linux"))]
fn create_in(_: &Path, _: &Path, _: &str, _: &str) -> Result<(), String> {
    Err("New project folders require a Linux environment".into())
}

#[cfg(target_os = "linux")]
fn create_in(volume: &Path, parent: &Path, parent_id: &str, name: &str) -> Result<(), String> {
    if !parent.starts_with(volume.join("projects")) {
        return Err("New folders can only be created inside ~/projects".into());
    }
    if parent.join(name).as_os_str().len() > 4096 {
        return Err("The new folder path is too long".into());
    }
    let held = open_browsed(volume, parent)?;
    if held.id().map_err(|e| e.to_string())? != parent_id {
        return Err("This folder was replaced. Open it again before creating a folder.".into());
    }
    held.create_directory(name).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "A file or folder with that name already exists".into()
        } else {
            format!("Could not create the folder: {e}")
        }
    })?;
    confirm_created_parent(volume, parent, &held)
}

#[cfg(target_os = "linux")]
fn confirm_created_parent(volume: &Path, parent: &Path, held: &crate::held::Dir) -> Result<(), String> {
    if !open_browsed(volume, parent).is_ok_and(|current| current.same_directory(held)) {
        return Err("The folder was created, but its parent moved. Open the parent again to select it.".into());
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: OrEmpty<AbsPath>,
    cursor: Option<String>,
}

pub(super) fn children(args: Value) -> Result<Value, String> {
    let Args { path, cursor } = super::parse(args)?;
    let path = path.into_string();
    if path.len() > 4096
        || cursor
            .as_deref()
            .is_some_and(|s| s.is_empty() || s.len() > 255 || s.contains('/') || s == "." || s == ".." || s.chars().any(char::is_control))
    {
        return Err("Invalid folder browser path or cursor".into());
    }
    let volume = crate::core_volume::root().ok_or("The folder browser is only available in a Docker environment")?;
    page(volume, &path, cursor.as_deref())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn page(_: &Path, _: &str, _: Option<&str>) -> Result<Value, String> {
    Err("The folder browser requires a Linux environment".into())
}

#[cfg(target_os = "linux")]
pub(super) const MAX_ENTRIES: usize = 128;
#[cfg(target_os = "linux")]
pub(super) const MAX_BYTES: usize = 32 * 1024;
#[cfg(target_os = "linux")]
const MAX_SCAN: usize = 16_384;

#[cfg(target_os = "linux")]
fn open_browsed(volume: &Path, path: &Path) -> Result<crate::held::Dir, String> {
    use crate::held::Dir;

    let suffix = path.strip_prefix(volume).map_err(|_| "The browser cannot leave the environment volume")?;
    let mut held = Dir::viewer_root(Path::new("/")).map_err(|e| e.to_string())?;
    for part in volume.iter().skip(1) {
        let name = part.to_str().ok_or("The environment volume path is not UTF-8")?;
        held = held.browser_child(name).map_err(|e| e.to_string())?;
    }
    for (depth, part) in suffix.iter().enumerate() {
        let name = part.to_str().ok_or("The folder path is not UTF-8")?;
        let child = held.browser_child(name).map_err(|e| e.to_string())?;
        if !held.same_mount(&child).map_err(|e| e.to_string())? && !(depth == 0 && name == "projects") {
            return Err("The browser cannot cross to another filesystem".into());
        }
        held = child;
    }
    Ok(held)
}

#[cfg(target_os = "linux")]
pub(super) fn page(volume: &Path, path: &str, cursor: Option<&str>) -> Result<Value, String> {
    use serde_json::json;

    let path = if path.is_empty() { volume.join("projects") } else { crate::boundary::absolute(path)? };
    let held = open_browsed(volume, &path)?;
    let id = held.id().map_err(|e| e.to_string())?;
    let mut names = held.browser_children(MAX_SCAN).map_err(|e| e.to_string())?;
    names.sort_unstable();
    let parent = if path != volume { path.parent() } else { None };
    let mut entries = Vec::new();
    // Reserve room for punctuation and the largest (possibly escaped)
    // cursor. Account for the exact JSON size of each entry's name.
    let response =
        |entries: &[String], next: Option<&str>| json!({"path": path, "parent": parent, "entries": entries, "next": next, "id": id});
    let size = |v: &Value| serde_json::to_vec(v).map(|s| s.len()).map_err(|e| e.to_string());
    let mut room = MAX_BYTES.saturating_sub(size(&response(&[], Some(&"\"".repeat(255))))?);
    let mut more = false;
    for name in names.into_iter().filter(|name| cursor.is_none_or(|cursor| name.as_str() > cursor)) {
        let cost = size(&json!(name))? + 1;
        if entries.len() == MAX_ENTRIES || cost > room {
            more = true;
            break;
        }
        room -= cost;
        entries.push(name);
    }
    let next = if more { entries.last().map(String::as_str) } else { None };
    Ok(response(&entries, next))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn new_folder_requires_a_guest_ui_call_and_a_single_name() {
        let args = |name: &str| json!({"parent":"/home/agent/projects", "parent_id":"id", "name":name});
        let overlong = "é".repeat(128);
        for name in ["", " ", ".", "..", "some/dir", "some\\dir", "tab\tname", "nul\0name", &overlong] {
            assert!(create(args(name)).unwrap_err().starts_with("Enter a folder name"), "{name:?}");
        }
        assert!(create(json!({"parent":"/home/agent/projects/../.luna","parent_id":"id","name":"new"}))
            .unwrap_err()
            .starts_with("bad arguments"));
        assert_eq!(super::super::lane("project_folder_create"), Some(super::super::Lane::Call));
        assert!(super::super::dispatch("project_folder_create", args("valid")).unwrap_err().contains("window connection"));
    }

    #[test]
    fn project_folder_creation_refuses_links_outside_parents_and_replacements() {
        let home = tempfile::tempdir().unwrap();
        let volume = home.path();
        let projects = volume.join("projects");
        let parent = projects.join("parent");
        let outside = volume.join("outside");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir(&outside).unwrap();
        let id = open_browsed(volume, &parent).unwrap().id().unwrap();
        assert!(create_in(volume, &outside, &id, "new").unwrap_err().contains("inside ~/projects"));
        let link = projects.join("link");
        symlink(&outside, &link).unwrap();
        assert!(create_in(volume, &link, &id, "new").is_err());
        assert!(!outside.join("new").exists());
        create_in(volume, &parent, &id, "new").unwrap();
        assert!(parent.join("new").is_dir());
        assert!(create_in(volume, &parent, &id, "new").unwrap_err().contains("already exists"));
        let moved = projects.join("moved");
        fs::rename(&parent, &moved).unwrap();
        symlink(&outside, &parent).unwrap();
        assert!(create_in(volume, &parent, &id, "second").is_err());
        fs::remove_file(&parent).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(create_in(volume, &parent, &id, "second").unwrap_err().contains("was replaced"));
        for dir in [parent, moved, outside] {
            assert!(!dir.join("second").exists());
        }
    }

    #[test]
    fn a_replacement_link_cannot_redirect_a_mkdir_on_the_held_parent() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("projects");
        let parent = projects.join("parent");
        let moved = projects.join("moved");
        let outside = home.path().join("outside");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir(&outside).unwrap();
        let held = open_browsed(home.path(), &parent).unwrap();
        confirm_created_parent(home.path(), &parent, &held).unwrap();
        fs::rename(&parent, &moved).unwrap();
        symlink(&outside, &parent).unwrap();
        held.create_directory("new").unwrap();
        assert!(moved.join("new").is_dir());
        assert!(!outside.join("new").exists());
        let error = confirm_created_parent(home.path(), &parent, &held).unwrap_err();
        assert!(error.contains("its parent moved"));
    }

    #[test]
    fn the_browser_refuses_to_cross_a_mount_other_than_projects() {
        // /proc is a real mount on the Linux runners. No mounted test fixture is needed.
        let Err(error) = open_browsed(Path::new("/"), Path::new("/proc")) else { panic!("browser crossed into /proc") };
        assert_eq!(error, "The browser cannot cross to another filesystem");
    }
}
