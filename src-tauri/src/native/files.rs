//! Local text files for the window's viewer. The terminal has no launcher.

use crate::boundary::{self, AbsPath};
use crate::held::Dir;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
#[cfg(any(test, windows))]
use std::path::Path;
use std::path::{Component, PathBuf};

const DISPLAY_MAX: u64 = 2 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileArgs {
    path: AbsPath,
}

fn file_path(args: Value) -> Result<String, String> {
    serde_json::from_value::<FileArgs>(args).map(|a| a.path.into()).map_err(|e| format!("bad file path: {e}"))
}

pub(super) fn check_file_link(args: Value) -> Result<Value, String> {
    let path = file_path(args)?;
    without_drive_dialogs(|| text_bytes(&path))?;
    Ok(Value::Null)
}

pub(super) fn read_text_file(args: Value) -> Result<Value, String> {
    let path = file_path(args)?;
    let (bytes, modified, encoding) = without_drive_dialogs(|| text_bytes(&path))?;
    let (text, encoding_note) = match encoding {
        TextEncoding::Utf16 { little_endian } => {
            let text = char::decode_utf16(utf16_words(&bytes[2..], little_endian))
                .collect::<Result<String, _>>()
                .map_err(|_| "not a text file")?;
            let note = if little_endian { "Decoded as UTF-16 LE." } else { "Decoded as UTF-16 BE." };
            (text, Some(note))
        }
        TextEncoding::Bytes => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            match std::str::from_utf8(bytes) {
                Ok(text) => (text.to_owned(), None),
                Err(_) => (
                    encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned(),
                    Some("The file is not UTF-8. It is displayed as Windows-1252."),
                ),
            }
        }
    };
    Ok(json!({
        "lineCount": text.lines().count(),
        "text": text,
        "modified": modified.to_string(),
        "encodingNote": encoding_note,
    }))
}

enum TextEncoding {
    Bytes,
    Utf16 { little_endian: bool },
}

fn utf16_words(bytes: &[u8], little_endian: bool) -> impl Iterator<Item = u16> + '_ {
    bytes.as_chunks::<2>().0.iter().map(move |&pair| if little_endian { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) })
}

fn text_encoding(bytes: &[u8]) -> Result<TextEncoding, String> {
    if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
        let little_endian = bytes[0] == 0xff;
        let payload = &bytes[2..];
        if !payload.len().is_multiple_of(2)
            || char::decode_utf16(utf16_words(payload, little_endian)).any(|ch| ch.is_err() || ch == Ok('\0'))
        {
            return Err("not a text file".into());
        }
        return Ok(TextEncoding::Utf16 { little_endian });
    }
    if bytes.contains(&0) {
        return Err("not a text file".into());
    }
    Ok(TextEncoding::Bytes)
}

fn text_bytes(raw: &str) -> Result<(Vec<u8>, jiff::Timestamp, TextEncoding), String> {
    let file = hold_file(raw)?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let too_large = |size| format!("the file is {size} bytes, above the {DISPLAY_MAX}-byte display limit");
    if meta.len() > DISPLAY_MAX {
        return Err(too_large(meta.len()));
    }
    let modified = jiff::Timestamp::try_from(meta.modified().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let mut reader = file.take(DISPLAY_MAX + 1);
    let mut chunk = [0; 16 * 1024];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.to_string()),
        };
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    if bytes.len() as u64 > DISPLAY_MAX {
        return Err(too_large(reader.get_ref().metadata().map_or(DISPLAY_MAX + 1, |m| m.len().max(DISPLAY_MAX + 1))));
    }
    let encoding = text_encoding(&bytes)?;
    Ok((bytes, modified, encoding))
}

/// Validate the entire spelling before any drive or filesystem lookup.
fn checked_path(raw: &str) -> Result<PathBuf, String> {
    let path = boundary::absolute(raw)?;
    if boundary::on_a_share(raw) || raw.starts_with("//") {
        return Err("network paths are not accepted".into());
    }
    #[cfg(unix)]
    if path
        .components()
        .nth(1)
        .and_then(|part| part.as_os_str().to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("net") || name.eq_ignore_ascii_case("Network"))
    {
        return Err("automount paths are not accepted".into());
    }
    if raw.ends_with(std::path::is_separator) {
        return Err("not a regular file".into());
    }
    if raw.len() > 4096 || path.components().count() > 256 {
        return Err("the file path is too long".into());
    }
    for part in path.components() {
        if let Component::Normal(name) = part {
            plain_name(name.to_str().ok_or("invalid path component")?)?;
        }
    }
    Ok(path)
}

fn hold_file(raw: &str) -> Result<File, String> {
    let path = checked_path(raw)?;
    let name = path.file_name().and_then(|p| p.to_str()).ok_or("not a regular file")?;
    let parent = path.parent().ok_or("not a regular file")?;
    let mut parts = parent.components().peekable();
    let mut root = PathBuf::new();
    while matches!(parts.peek(), Some(Component::RootDir | Component::Prefix(_))) {
        root.push(parts.next().unwrap());
    }
    #[cfg(windows)]
    local_drive(&root)?;
    let bad_file = |e| format!("not a regular local file: {e}");
    let mut dir = Dir::viewer_root(&root).map_err(bad_file)?;
    for part in parts {
        let part = part.as_os_str().to_str().ok_or("invalid path component")?;
        dir = dir.viewer_child(part).map_err(bad_file)?;
    }
    dir.viewer_file(name).map_err(bad_file)?.ok_or("file does not exist".into())
}

fn plain_name(name: &str) -> Result<(), String> {
    if cfg!(windows) {
        // Win32 ignores trailing dots and spaces and recognizes legacy device
        // names even with an extension.
        if name.ends_with([' ', '.']) {
            return Err("a path component ends in a space or period".into());
        }
        let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || port.is_some_and(|p| matches!(p, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
        {
            return Err("a path component names a device".into());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn with_fixed_drive<T>(kind: u32, walk: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if kind != 3 {
        return Err("the file viewer needs a fixed local drive".into());
    }
    walk()
}

#[cfg(windows)]
fn direct_disk_target(target: &[u16]) -> bool {
    let name = target.split(|&ch| ch == 0).next().unwrap_or_default();
    let Ok(name) = String::from_utf16(name) else { return false };
    name.strip_prefix(r"\Device\HarddiskVolume").is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(windows)]
fn local_drive(root: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, QueryDosDeviceW};

    let root: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
    // A drive alias can hide a share or a path through a junction. Inspect
    // the DOS name mapping before asking for the drive type or opening it.
    let drive = [root[0], root[1], 0];
    let mut target = [0; 1024];
    // SAFETY: drive/root are NUL-terminated and target is writable.
    let length = unsafe { QueryDosDeviceW(PCWSTR(drive.as_ptr()), Some(&mut target)) };
    if length == 0 || !direct_disk_target(&target) {
        return Err("the file viewer needs a fixed local drive".into());
    }
    // SAFETY: root is NUL-terminated.
    with_fixed_drive(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, || Ok(()))
}

#[cfg(windows)]
fn without_drive_dialogs<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    use windows::Win32::System::Diagnostics::Debug::{GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE};

    // SAFETY: error mode is local to this worker. Restore it on normal return.
    unsafe {
        let old = THREAD_ERROR_MODE(GetThreadErrorMode());
        SetThreadErrorMode(old | SEM_FAILCRITICALERRORS, None).map_err(|e| e.to_string())?;
        let result = work();
        let _ = SetThreadErrorMode(old, None);
        result
    }
}

#[cfg(not(windows))]
fn without_drive_dialogs<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    work()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> Result<Value, String> {
        super::super::dispatch("read_text_file", json!({ "path": path }))
    }

    fn check(path: &Path) -> bool {
        check_file_link(json!({"path": path})).is_ok()
    }

    #[test]
    fn file_viewer_bounds_reads_and_preserves_non_utf8_bytes() {
        // The Windows runner executes from its staging folder. The Linux
        // runner's source tree can be read-only, with temp inside the image.
        #[cfg(not(windows))]
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        #[cfg(windows)]
        let dir = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        #[cfg(windows)]
        let dir = Path::new(dir.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
        let root = dir.join(format!("luna-read-text-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("notes.txt");
        {
            std::fs::write(&file, b"one\r\ntw\x80").unwrap();
            let reply = read(&file).unwrap();
            assert_eq!(reply["text"], "one\r\ntw\u{20ac}");
            assert_eq!(reply["lineCount"], 2);
            assert!(reply["modified"].as_str().unwrap().parse::<jiff::Timestamp>().is_ok());
            assert!(reply["encodingNote"].as_str().unwrap().contains("Windows-1252"));
            for (bytes, text, note) in [
                (b"\xef\xbb\xbfhi".as_slice(), "hi", None),
                (b"\xff\xfeh\0i\0".as_slice(), "hi", Some("Decoded as UTF-16 LE.")),
                (b"\xfe\xff\0h\0i".as_slice(), "hi", Some("Decoded as UTF-16 BE.")),
            ] {
                std::fs::write(&file, bytes).unwrap();
                assert!(check(&file));
                let reply = read(&file).unwrap();
                assert_eq!(reply["text"], text);
                assert_eq!(reply["encodingNote"], json!(note));
            }
            for malformed in [b"\xff\xfe\x01".as_slice(), b"\xff\xfe\x00\xd8", b"\xfe\xff\x00\x00"] {
                std::fs::write(&file, malformed).unwrap();
                assert!(!check(&file));
                assert_eq!(read(&file).unwrap_err(), "not a text file");
            }
            std::fs::write(&file, b"one\0two").unwrap();
            assert!(!check(&file));
            assert_eq!(read(&file).unwrap_err(), "not a text file");
            File::create(&file).unwrap().set_len(3 << 20).unwrap();
            assert!(read(&file).unwrap_err().contains("3145728 bytes"));
            assert!(read(&root).is_err());
            assert!(read(Path::new("notes.txt")).is_err());
            assert!(!check(&root.join("absent.txt")));
            assert!(!check(&file));
            assert!(!check(&root));
            std::fs::write(&file, b"plain text").unwrap();
            assert!(check(&file));
            let link = root.join("linked");
            #[cfg(unix)]
            std::os::unix::fs::symlink(&root, &link).unwrap();
            #[cfg(windows)]
            assert!(std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(&root)
                .output()
                .unwrap()
                .status
                .success());
            assert!(read(&link.join("notes.txt")).is_err());
            assert!(!check(&link.join("notes.txt")));
            #[cfg(windows)]
            std::fs::remove_dir(&link).unwrap();
            #[cfg(unix)]
            std::fs::remove_file(&link).unwrap();

            let folder = root.join("before");
            let moved = root.join("after");
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("before.txt"), b"original").unwrap();
            let dir = Dir::viewer_root(&root).unwrap().viewer_child("before").unwrap();
            let mut retained = dir.viewer_file("before.txt").unwrap().unwrap();
            std::fs::rename(folder.join("before.txt"), folder.join("after.txt")).unwrap();
            let mut text = String::new();
            retained.read_to_string(&mut text).unwrap();
            assert_eq!(text, "original");
            drop(retained);
            std::fs::rename(&folder, &moved).unwrap();
            assert!(dir.viewer_file("after.txt").unwrap().is_some());
            drop(dir);
            std::fs::remove_file(moved.join("after.txt")).unwrap();
            std::fs::remove_dir(&moved).unwrap();
        }
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn file_viewer_refuses_devices_and_network_names() {
        #[cfg(windows)]
        for path in [
            r"\\.\PhysicalDrive0",
            r"\\.\NUL",
            r"\\server\share\notes.txt",
            r"\\?\UNC\server\share\notes.txt",
            r"C:\notes.txt:stream",
            r"C:\NUL.txt",
            r"C:\CON.txt",
            r"C:\notes.txt.",
            r"C:\folder.\notes.txt",
        ] {
            assert!(checked_path(path).is_err(), "{path} reached the filesystem");
            assert!(read(Path::new(path)).is_err(), "{path}");
        }
        #[cfg(windows)]
        for kind in [2, 4, 5, 6] {
            assert!(with_fixed_drive(kind, || -> Result<(), String> { panic!("a nonfixed drive was walked") }).is_err());
        }
        #[cfg(windows)]
        for target in [r"\Device\Mup\server\share", r"\Device\LanmanRedirector\server\share", r"\??\Z:\project"] {
            assert!(!direct_disk_target(&target.encode_utf16().collect::<Vec<_>>()));
        }
        #[cfg(unix)]
        {
            assert!(read(Path::new("/dev/null")).is_err());
            for path in ["/net/host/notes.txt", "/Network/host/notes.txt", "/network/host/notes.txt", "//server/share/notes.txt"] {
                assert!(checked_path(path).is_err(), "{path} reached the filesystem");
            }
        }
        assert!(super::super::dispatch("open_file", json!({})).unwrap_err().contains("no command"));
    }
}
