//! Local text files for the window's viewer. The terminal has no launcher.

mod editor;

use crate::boundary::{self, AbsPath};
use crate::held::Dir;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const DISPLAY_MAX: u64 = luna_window::FILE_MAX;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileArgs {
    path: AbsPath,
}

fn file_path(args: Value) -> Result<String, String> {
    serde_json::from_value::<FileArgs>(args).map(|a| a.path.into()).map_err(|e| format!("bad file path: {e}"))
}

pub(super) fn read_text_file(args: Value) -> Result<Value, String> {
    read_watched(&file_path(args)?).map(|read| read.contents)
}

/// What the viewer shows of a file, and the folder and name it was read by.
fn read_held(raw: &str) -> Result<(Value, Dir, String), String> {
    let path = checked_path(raw, true)?;
    let name = path.file_name().and_then(|p| p.to_str()).ok_or("not a regular file")?.to_owned();
    let (dir, bytes, modified, encoding) = without_drive_dialogs(|| {
        let (dir, file) = hold_file(&path, &name)?;
        let (bytes, modified, encoding) = text_bytes(file)?;
        Ok::<_, String>((dir, bytes, modified, encoding))
    })?;
    let size = bytes.len();
    let (text, encoding, encoding_note) = match encoding {
        TextEncoding::Utf16 { little_endian } => {
            let text = char::decode_utf16(utf16_words(&bytes[2..], little_endian))
                .collect::<Result<String, _>>()
                .map_err(|_| "not a text file")?;
            let (encoding, note) =
                if little_endian { ("UTF-16 LE", "Decoded as UTF-16 LE.") } else { ("UTF-16 BE", "Decoded as UTF-16 BE.") };
            (text, encoding, Some(note))
        }
        TextEncoding::Bytes => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            match std::str::from_utf8(bytes) {
                Ok(text) => (text.to_owned(), "UTF-8", None),
                Err(_) => (
                    encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned(),
                    "Windows-1252",
                    Some("The file is not UTF-8. It is displayed as Windows-1252."),
                ),
            }
        }
    };
    let contents = json!({
        "lineCount": text.lines().count(),
        "text": text,
        "modified": modified.to_string(),
        "size": size,
        "encoding": encoding,
        "encodingNote": encoding_note,
    });
    Ok((contents, dir, name))
}

/// `read_watched` without the check, for the core of an environment: the
/// window that asks holds nothing open there between its questions.
pub(crate) fn read_contents(raw: &str) -> Result<Value, String> {
    read_held(raw).map(|(contents, _, _)| contents)
}

/// When a file the viewer may read was modified, None when it may not or the
/// file is gone.
pub(crate) fn modified(raw: &str) -> Option<String> {
    let path = checked_path(raw, true).ok()?;
    let name = path.file_name()?.to_str()?;
    let (_, file) = without_drive_dialogs(|| hold_file(&path, name)).ok()?;
    modified_time(&file.metadata().ok()?).ok().map(|time| time.to_string())
}

pub(super) fn read_watched(raw: &str) -> Result<luna_window::FileRead, String> {
    let (contents, dir, name) = read_held(raw)?;
    // The viewer owns this check. It can only reopen the admitted leaf inside
    // this parent, and dropping it releases the handle once any check ends.
    let dir = std::sync::Arc::new(dir);
    let modified = Box::new(move || {
        let dir = dir.clone();
        let name = name.clone();
        super::off_thread("file modification check", move || {
            without_drive_dialogs(|| {
                let file = viewer_file(&dir, &name)?;
                let modified = modified_time(&file.metadata().map_err(|e| e.to_string())?)?;
                Ok(json!(modified.to_string()))
            })
        })
    });
    Ok(luna_window::FileRead { contents, modified: Some(modified) })
}

pub(super) fn open_text_file_folder(args: Value) -> Result<Value, String> {
    open_folder(args, crate::desktop::open_directory)?;
    Ok(Value::Null)
}

pub(super) fn open_text_file_editor(args: Value) -> Result<Value, String> {
    let raw = file_path(args)?;
    // Settings writes off-thread. Use the saved command only once all
    // edits already handed to the writer have been attempted.
    super::panels::prefs_writer().flush(super::panels::PREFS_DRAIN)?;
    open_editor(&raw, |path| editor::launch(&editor::saved_command(&super::settings_file())?, path))?;
    Ok(Value::Null)
}

fn open_editor(raw: &str, launch: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let path = checked_path(raw, true)?;
    let name = path.file_name().and_then(|p| p.to_str()).ok_or("not a regular file")?;
    let _held = without_drive_dialogs(|| hold_file(&path, name))?;
    // The editor resolves the pathname again; the held file cannot be
    // passed instead because the command needs a pathname argument.
    launch(&path)
}

fn open_folder(args: Value, launch: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let path = checked_path(&file_path(args)?, true)?;
    let (parent, _held) = without_drive_dialogs(|| hold_parent(&path))?;
    // The launcher needs a pathname. The file manager resolves that name
    // again, independently of the held directory we checked.
    launch(parent)
}

fn modified_time(meta: &std::fs::Metadata) -> Result<jiff::Timestamp, String> {
    jiff::Timestamp::try_from(meta.modified().map_err(|e| e.to_string())?).map_err(|e| e.to_string())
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

fn text_bytes(file: File) -> Result<(Vec<u8>, jiff::Timestamp, TextEncoding), String> {
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let too_large = |size| format!("the file is {size} bytes, above the {DISPLAY_MAX}-byte display limit");
    if meta.len() > DISPLAY_MAX {
        return Err(too_large(meta.len()));
    }
    let modified = modified_time(&meta)?;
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
fn checked_path(raw: &str, file: bool) -> Result<PathBuf, String> {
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
    if file && raw.ends_with(std::path::is_separator) {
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

fn viewer_file(dir: &Dir, name: &str) -> Result<File, String> {
    dir.viewer_file(name).map_err(bad_file)?.ok_or("file does not exist".into())
}

fn bad_file(error: std::io::Error) -> String {
    format!("not a regular local file: {error}")
}

fn hold_parent(path: &Path) -> Result<(&Path, Dir), String> {
    let parent = path.parent().ok_or("not a regular file")?;
    Ok((parent, hold_directory(parent)?))
}

fn hold_file(path: &Path, name: &str) -> Result<(Dir, File), String> {
    let (_, dir) = hold_parent(path)?;
    let file = viewer_file(&dir, name)?;
    Ok((dir, file))
}

fn hold_directory(path: &Path) -> Result<Dir, String> {
    let mut parts = path.components().peekable();
    let mut root = PathBuf::new();
    while matches!(parts.peek(), Some(Component::RootDir | Component::Prefix(_))) {
        root.push(parts.next().unwrap());
    }
    #[cfg(windows)]
    if !crate::desktop::volume::local_drive(&root) {
        return Err("the file viewer needs a fixed local drive".into());
    }
    let bad_dir = |e| format!("not a plain local folder: {e}");
    let mut dir = Dir::viewer_root(&root).map_err(bad_dir)?;
    for part in parts {
        let part = part.as_os_str().to_str().ok_or("invalid path component")?;
        dir = dir.viewer_child(part).map_err(bad_dir)?;
    }
    Ok(dir)
}

pub(super) fn open_session_folder(args: Value) -> Result<Value, String> {
    let path = file_path(args)?;
    without_drive_dialogs(|| {
        let path = checked_path(&path, false)?;
        let _dir = hold_directory(&path)?;
        crate::desktop::open_directory(&path)?;
        Ok(Value::Null)
    })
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
        read_text_file(json!({"path": path})).is_ok()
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
            assert_eq!(reply["size"], 8);
            assert_eq!(reply["encoding"], "Windows-1252");
            assert_eq!(reply["lineCount"], 2);
            assert!(reply["modified"].as_str().unwrap().parse::<jiff::Timestamp>().is_ok());
            let watch = read_watched(file.to_str().unwrap()).unwrap().modified.unwrap();
            assert_eq!(futures::executor::block_on(watch()).unwrap(), reply["modified"]);
            drop(watch);
            open_folder(json!({ "path": root.join("missing.md") }), |parent| {
                assert_eq!(parent, root);
                Ok(())
            })
            .unwrap();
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
            let mut launched = false;
            open_editor(file.to_str().unwrap(), |admitted| {
                assert_eq!(admitted, file);
                launched = true;
                Ok(())
            })
            .unwrap();
            assert!(launched, "binary files still reach the editor launcher");
            File::create(&file).unwrap().set_len(3 << 20).unwrap();
            assert!(read(&file).unwrap_err().contains("3145728 bytes"));
            assert!(read(&root).is_err());
            assert!(read(Path::new("notes.txt")).is_err());
            assert!(!check(&root.join("absent.txt")));
            assert!(!check(&file));
            assert!(!check(&root));
            std::fs::write(&file, b"plain text").unwrap();
            assert!(check(&file));
            for path in [&root, &root.join("missing.md")] {
                assert!(open_editor(path.to_str().unwrap(), |_| panic!("a non-file reached the editor")).is_err());
            }
            assert!(open_session_folder(json!({"path": file})).is_err(), "a file cannot reach the folder opener");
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
            let folder_under_link = root.join("child");
            std::fs::create_dir(&folder_under_link).unwrap();
            assert!(open_session_folder(json!({"path": link.join("child")})).is_err(), "an ancestor link cannot reach the folder opener");
            std::fs::remove_dir(&folder_under_link).unwrap();
            assert!(open_folder(json!({ "path": link.join("notes.txt") }), |_| panic!("a reparse path reached the launcher")).is_err());
            assert!(open_editor(link.join("notes.txt").to_str().unwrap(), |_| panic!("a linked path reached the editor")).is_err());
            #[cfg(windows)]
            std::fs::remove_dir(&link).unwrap();
            #[cfg(unix)]
            std::fs::remove_file(&link).unwrap();

            let folder = root.join("before");
            let moved = root.join("after");
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("before.txt"), b"original").unwrap();
            let watched = folder.join("before.txt");
            let watch = read_watched(watched.to_str().unwrap()).unwrap().modified.unwrap();
            let dir = Dir::viewer_root(&root).unwrap().viewer_child("before").unwrap();
            let mut retained = dir.viewer_file("before.txt").unwrap().unwrap();
            std::fs::rename(folder.join("before.txt"), folder.join("after.txt")).unwrap();
            let mut text = String::new();
            retained.read_to_string(&mut text).unwrap();
            assert_eq!(text, "original");
            drop(retained);
            std::fs::rename(&folder, &moved).unwrap();
            assert!(dir.viewer_file("after.txt").unwrap().is_some());
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(&watched, b"replacement folder").unwrap();
            assert_eq!(futures::executor::block_on(watch()).unwrap_err(), "file does not exist");
            std::fs::rename(moved.join("after.txt"), moved.join("before.txt")).unwrap();
            let modified = modified_time(&std::fs::metadata(moved.join("before.txt")).unwrap()).unwrap();
            assert_eq!(futures::executor::block_on(watch()).unwrap(), modified.to_string());
            drop(watch);
            drop(dir);
            std::fs::remove_file(watched).unwrap();
            std::fs::remove_dir(&folder).unwrap();
            std::fs::remove_file(moved.join("before.txt")).unwrap();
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
            assert!(checked_path(path, true).is_err(), "{path} reached the filesystem");
            assert!(open_session_folder(json!({ "path": path })).is_err(), "{path} reached the file manager");
            assert!(read(Path::new(path)).is_err(), "{path}");
            assert!(open_folder(json!({ "path": path }), |_| panic!("a device or network path reached the launcher")).is_err());
            assert!(open_editor(path, |_| panic!("a device or network path reached the editor")).is_err());
        }
        #[cfg(unix)]
        {
            assert!(read(Path::new("/dev/null")).is_err());
            for path in ["/net/host/notes.txt", "/Network/host/notes.txt", "/network/host/notes.txt", "//server/share/notes.txt"] {
                assert!(checked_path(path, true).is_err(), "{path} reached the filesystem");
                assert!(open_session_folder(json!({ "path": path })).is_err(), "{path} reached the file manager");
                assert!(open_editor(path, |_| panic!("a network path reached the editor")).is_err());
            }
        }
        assert!(super::super::dispatch("open_file", json!({})).unwrap_err().contains("no command"));
    }
}
