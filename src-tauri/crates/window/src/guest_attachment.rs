//! The attachment protocol on the guest UI link. A caller supplies file
//! descriptions and bytes. A reply can name only the batch it just staged.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const COMMAND: &str = "guest_attachment";
pub const MAX_FILE: u64 = 32 << 20;
pub const MAX_FILES: usize = 20;
pub const MAX_BATCH: u64 = 100 << 20;
pub const CHUNK: usize = 64 << 10;
pub const BEGIN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const MAX_NAME: usize = 120;
const ROOT: &str = "/home/agent/.luna/attachments";

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub name: String,
    pub size: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Begin { chat: String, generation: u64, files: Vec<Item>, ticket: String, expires_ms: u64 },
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
            !paths.is_empty() && paths.len() <= MAX_FILES && paths.iter().all(|p| p.len() <= 400 && p.starts_with(ROOT))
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

pub fn verify_paths(chat: &str, ticket: &str, files: &[Item], reply: &Reply) -> bool {
    matches!(reply, Reply::Published { paths: proposed } if valid_chat(chat) && valid_ticket(ticket) && *proposed == paths(chat, ticket, files))
}

pub fn clock_ms() -> u64 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u64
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
    fn a_guest_must_return_the_exact_ordered_paths() {
        let files = [Item { name: clean_name("a/\x1b[201~.png"), size: 1 }, Item { name: "b.png".into(), size: 1 }];
        assert_eq!(files[0].name, "a___201_.png");
        let ticket = "1".repeat(32);
        let expected = paths("chat-1", &ticket, &files);
        assert!(verify_paths("chat-1", &ticket, &files, &Reply::Published { paths: expected.clone() }));
        for forged in
            ["/tmp/a.png", "/home/agent/.luna/attachments/chat-1/../a.png", "a\x1b[201~", "/home/agent/.luna/attachments/other/a.png"]
        {
            assert!(!verify_paths("chat-1", &ticket, &files, &Reply::Published { paths: vec![forged.into(), expected[1].clone()] }));
        }
        assert!(!valid_chat("../chat"));
        assert!(!valid_reply(&serde_json::json!({"paths": [], "clipboard": true})));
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
