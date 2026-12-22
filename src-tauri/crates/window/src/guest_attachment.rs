//! The attachment protocol on the guest UI link. A caller supplies file
//! descriptions and bytes. A reply can name only the batch it just staged.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const COMMAND: &str = "guest_attachment";
pub const MAX_FILE: u64 = 32 << 20;
pub const MAX_FILES: usize = 20;
pub const MAX_BATCH: u64 = 100 << 20;
pub const CHUNK: usize = 64 << 10;
pub const BEGIN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const MAX_NAME: usize = 120;
const ROOT: &str = "/home/agent/.luna/attachments";
pub const PASTED: &str = "pasted";
pub const PASTED_ROOT: &str = "/home/agent/pasted";
pub const INVALID_REQUEST: &str = "Invalid attachment request.";
pub const UNUSABLE_PASTED: &str = "The environment's pasted folder must be a private directory on the home volume.";

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub name: String,
    pub size: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Begin { chat: String, generation: u64, files: Vec<Item>, ticket: String, remaining_ms: u64 },
    BeginShort { chat: String, generation: u64, files: Vec<Item>, ticket: String, remaining_ms: u64 },
    Chunk { ticket: String, index: usize, data: String },
    Publish { ticket: String },
    Cancel { ticket: String },
}

#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Reply {
    Begun { ticket: String },
    Published { paths: Vec<String> },
    Done,
}

pub fn valid_reply(value: &Value) -> bool {
    match Reply::deserialize(value) {
        Ok(Reply::Begun { ticket }) => valid_ticket(&ticket),
        Ok(Reply::Published { paths }) => {
            !paths.is_empty()
                && paths.len() <= MAX_FILES
                && paths.iter().all(|p| p.len() <= 400 && (beneath(p, ROOT).is_some() || beneath(p, PASTED_ROOT).is_some()))
        }
        Ok(Reply::Done) => true,
        Err(_) => false,
    }
}

pub fn valid_chat(chat: &str) -> bool {
    !chat.is_empty() && chat.len() <= 128 && chat.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn valid_ticket(ticket: &str) -> bool {
    ticket.len() == 32 && ticket.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn clean_name(name: &str) -> String {
    let clean = |c: char| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' };
    let clean: String = name.chars().map(clean).collect();
    let name = clean.trim_matches(['.', ' ']);
    if name.is_empty() {
        return "file".into();
    }
    if name.len() <= MAX_NAME {
        return name.into();
    }
    if let Some((stem, ext)) = name.rsplit_once('.')
        && ext.len() <= 16
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        let stem = stem[..MAX_NAME - ext.len() - 1].trim_end_matches(['.', ' ']);
        return format!("{stem}.{ext}");
    }
    name[..MAX_NAME].trim_end_matches(['.', ' ']).into()
}

pub fn file_name(index: usize, name: &str) -> String {
    format!("{}-{name}", index + 1)
}

pub fn short_name(name: &str) -> String {
    let mut clean = String::new();
    let mut separator = false;
    for c in name.chars() {
        if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
            if separator && !clean.is_empty() && !clean.ends_with('-') && !matches!(c, '.' | '-') {
                clean.push('-');
            }
            clean.push(c);
            separator = false;
        } else {
            separator = true;
        }
    }
    if name.rfind('.').is_some_and(|dot| dot != 0)
        && let Some((stem, ext)) = clean.rsplit_once('.')
        && stem.trim_matches(['.', '-']).is_empty()
        && !ext.trim_matches(['.', '-']).is_empty()
    {
        clean = format!("file.{ext}");
    }
    let name = clean.trim_matches(['.', '-']);
    if name.is_empty() {
        return "file".into();
    }
    if name.len() <= MAX_NAME {
        return name.into();
    }
    if let Some((stem, ext)) = name.rsplit_once('.')
        && ext.len() <= 32
    {
        let stem = stem[..stem.floor_char_boundary(MAX_NAME - ext.len() - 1)].trim_end_matches(['.', '-']);
        return format!("{stem}.{ext}");
    }
    name[..name.floor_char_boundary(MAX_NAME)].trim_end_matches(['.', '-']).into()
}

pub fn short_names(files: &[Item]) -> Vec<String> {
    let reserved: BTreeSet<_> = files.iter().map(|file| file.name.as_str()).collect();
    let mut used = BTreeSet::new();
    files
        .iter()
        .map(|file| {
            if used.insert(file.name.clone()) {
                return file.name.clone();
            }
            let (stem, extension) = file.name.rfind('.').map_or((file.name.as_str(), ""), |dot| file.name.split_at(dot));
            for index in 2.. {
                let name = format!("{stem}-{index}{extension}");
                if !reserved.contains(name.as_str()) && used.insert(name.clone()) {
                    return name;
                }
            }
            unreachable!("a bounded batch cannot exhaust the duplicate names")
        })
        .collect()
}

/// A batch can try several short names. The ticket gives both sides the
/// same candidates and the core claims one without replacing an entry.
pub fn short_ids(ticket: &str) -> impl Iterator<Item = &str> {
    let candidates = if valid_ticket(ticket) { 0..5 } else { 0..0 };
    candidates.map(move |i| &ticket[i * 6..(i + 1) * 6])
}

pub fn valid_short_id(name: &str) -> bool {
    name.len() == 6 && name.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn short_paths(folder: &str, files: &[Item]) -> Vec<String> {
    short_names(files).iter().map(|name| format!("{PASTED_ROOT}/{folder}/{name}")).collect()
}

fn beneath<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    path.strip_prefix(root)?.strip_prefix('/')
}

pub fn verify_short_paths(ticket: &str, files: &[Item], reply: &Reply) -> bool {
    let Reply::Published { paths } = reply else { return false };
    let Some((folder, _)) = paths.first().and_then(|path| beneath(path, PASTED_ROOT)).and_then(|tail| tail.split_once('/')) else {
        return false;
    };
    short_ids(ticket).any(|id| id == folder) && *paths == short_paths(folder, files)
}

pub fn checked_size(files: &[Item]) -> Result<u64, &'static str> {
    if files.is_empty() || files.len() > MAX_FILES {
        return Err("Paste or drop up to 20 files at a time.");
    }
    if files.iter().any(|f| f.size > MAX_FILE) {
        return Err("Each attachment must be 32 MiB or smaller.");
    }
    let size = files.iter().map(|f| f.size).sum();
    if size > MAX_BATCH {
        return Err("Attachments must total 100 MiB or less.");
    }
    Ok(size)
}

pub fn paths(chat: &str, ticket: &str, files: &[Item]) -> Vec<String> {
    files.iter().enumerate().map(|(index, file)| format!("{ROOT}/{chat}/{ticket}/{}", file_name(index, &file.name))).collect()
}

/// Separate paste events let CLIs recognize each image path by itself.
pub fn paste_text(paths: &[String], bracketed: bool) -> Option<String> {
    use crate::term::paste::{Quoting, quote};
    let quoted = paths.iter().map(|p| quote(std::path::Path::new(p), Quoting::Posix)).collect::<Option<Vec<_>>>()?;
    if bracketed { Some(quoted.iter().map(|p| format!("\x1b[200~{p}\x1b[201~ ")).collect()) } else { Some(quoted.join(" ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_file_names_are_sanitized_idempotently() {
        let alphabet = [' ', '.', '\\', '/', '\n', '\x1b', '\0', 'a', '9', '_', '-', '🖼', 'é'];
        let mut seed = 41_u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as usize
        };
        let names = (0..4096).map(|_| (0..random() % 256).map(|_| alphabet[random() % alphabet.len()]).collect());
        for odd in ["v1.2 notes for the release".into(), format!("a.{}b", " ".repeat(128))].into_iter().chain(names) {
            let clean = clean_name(&odd);
            assert_eq!(clean_name(&clean), clean, "{odd:?}");
            assert!(!clean.is_empty() && clean.len() <= MAX_NAME);
            assert!(clean.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_ ".contains(&b)));
        }
    }

    #[test]
    fn legacy_core_paths_keep_their_indexed_names() {
        let files = [Item { name: clean_name("a/\x1b[201~.png"), size: 1 }, Item { name: "b.png".into(), size: 1 }];
        assert_eq!(files[0].name, "a___201_.png");
        let ticket = "1".repeat(32);
        let expected = [format!("{ROOT}/chat-1/{ticket}/1-a___201_.png"), format!("{ROOT}/chat-1/{ticket}/2-b.png")];
        assert_eq!(paths("chat-1", &ticket, &files), expected);
        assert!(!valid_chat("../chat"));
        assert!(!valid_reply(&serde_json::json!({"paths": [], "clipboard": true})));
    }

    #[test]
    fn short_names_keep_letters_and_extensions_and_number_only_duplicates() {
        let names = [
            ("New Text Document (2).txt", "New-Text-Document-2.txt"),
            ("Новый документ.png", "Новый-документ.png"), // lang-check: allow
            ("---'a \"b\"'\n.txt", "a-b.txt"),
            ("..", "file"),
            (".published", "published"),
            ("📷.png", "file.png"),
            ("CON.txt", "CON.txt"),
        ];
        for (original, expected) in names {
            let name = short_name(original);
            assert_eq!(name, expected);
            assert_eq!(short_name(&name), name);
        }
        let long = short_name(&format!("{}.png", "ж".repeat(200))); // lang-check: allow
        assert_eq!(long.len(), MAX_NAME);
        assert!(long.ends_with(".png"));
        let files = ["a b.txt", "a-b.txt", "a-b-2.txt", "a b.txt"].map(|name| Item { name: short_name(name), size: 0 });
        assert_eq!(short_names(&files), ["a-b.txt", "a-b-3.txt", "a-b-2.txt", "a-b-4.txt"]);
    }

    #[test]
    fn short_paths_match_only_ordered_names_in_a_folder_from_the_ticket() {
        let ticket = "0123456789abcdef0123456789abcdef";
        let files = [Item { name: "photo.png".into(), size: 1 }, Item { name: "notes.txt".into(), size: 1 }];
        let good = short_paths("6789ab", &files);
        assert_eq!(paste_text(&good, false).unwrap(), "/home/agent/pasted/6789ab/photo.png /home/agent/pasted/6789ab/notes.txt");
        assert!(verify_short_paths(ticket, &files, &Reply::Published { paths: good.clone() }));
        for paths in [
            short_paths("abcdef", &files),
            vec![good[1].clone(), good[0].clone()],
            vec![good[0].replace("/pasted/", "/pasted/../projects/"), good[1].clone()],
            vec![good[0].clone(), good[1].replace("6789ab", "012345")],
        ] {
            assert!(!verify_short_paths(ticket, &files, &Reply::Published { paths }));
        }
    }

    #[test]
    fn limits_include_totals_and_empty_files() {
        let item = |size| Item { name: "file".into(), size };
        assert_eq!(checked_size(&[item(0)]), Ok(0));
        assert!(checked_size(&[item(MAX_FILE + 1)]).is_err());
        assert!(checked_size(&[item(MAX_FILE), item(MAX_FILE), item(MAX_FILE), item(5 << 20)]).is_err());
        assert!(checked_size(&(0..21).map(|_| item(0)).collect::<Vec<_>>()).is_err());
    }
}
