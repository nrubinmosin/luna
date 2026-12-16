//! A bounded page of directory names on the selected guest core.

use crate::boundary::{AbsPath, OrEmpty};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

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
pub(super) fn page(volume: &Path, path: &str, cursor: Option<&str>) -> Result<Value, String> {
    use crate::held::Dir;
    use serde_json::json;

    let start = volume.join("projects");
    let path = if path.is_empty() { start } else { crate::boundary::absolute(path)? };
    let suffix = path.strip_prefix(volume).map_err(|_| "The browser cannot leave the environment volume")?;
    let mut held = Dir::viewer_root(volume).map_err(|e| e.to_string())?;
    for (depth, part) in suffix.iter().enumerate() {
        let name = part.to_str().ok_or("The folder path is not UTF-8")?;
        let child = held.browser_child(name).map_err(|e| e.to_string())?;
        if !held.same_mount(&child).map_err(|e| e.to_string())? && !(depth == 0 && name == "projects") {
            return Err("The browser cannot cross to another filesystem".into());
        }
        held = child;
    }
    let mut names = held.browser_children(MAX_SCAN).map_err(|e| e.to_string())?;
    names.sort_unstable();
    let parent = if path != volume { path.parent() } else { None };
    let mut entries = Vec::new();
    // Reserve room for punctuation and the largest (possibly escaped)
    // cursor. Account for the exact JSON size of each entry's name.
    let response = |entries: &[String], next: Option<&str>| json!({"path": path, "parent": parent, "entries": entries, "next": next});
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
