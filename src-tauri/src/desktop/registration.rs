//! Which Luna an update's setup goes to, and whether that is this copy. The
//! setup finds the installed Luna by Windows' records of it, whichever copy ran
//! it: from another one it would close, replace and start again a Luna the
//! person was not updating.

use std::path::{Path, PathBuf};

/// What Windows has on record of the installed Luna, all copies' alike.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
struct Records {
    /// The folder the last setup went to.
    folder: Option<PathBuf>,
    /// The uninstall entry, where there is one.
    entry: Option<Entry>,
    /// `%LOCALAPPDATA%`, where the default folders are.
    local: Option<PathBuf>,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
struct Entry {
    folder: Option<PathBuf>,
    version: Option<String>,
    /// Whether it says how to uninstall: without that the setup refuses an
    /// update.
    uninstalls: bool,
}

/// Why this copy does not update itself, where it is not the one the setup
/// would update, or the setup would refuse its folder's drive. Asked before a download, so before any session is stopped
/// for it.
#[cfg(windows)]
pub fn update_refusal() -> Option<String> {
    let id = crate::identity::RELEASE.identifier;
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{id}");
    let folder = |s: String| PathBuf::from(s.trim_matches('"'));
    let records = Records {
        folder: read_string(&format!(r"Software\{id}"), "").map(folder),
        entry: key_exists(&key).then(|| Entry {
            folder: read_string(&key, "InstallLocation").map(folder),
            version: read_string(&key, "DisplayVersion"),
            uninstalls: read_string(&key, "UninstallString").is_some(),
        }),
        local: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
    };
    let here = crate::paths::exe_dir()?;
    refusal(&here, &records, lunas_version).or_else(|| {
        (!super::volume::tells_places(&here)).then(|| {
            format!(
                "Luna cannot be updated in {}: its drive does not tell where a folder on it is. Move Luna to another drive with the new \
                 version's setup.",
                here.display()
            )
        })
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
fn refusal(here: &Path, records: &Records, version_of: impl Fn(&Path) -> Option<String>) -> Option<String> {
    let goes_to = records.entry.as_ref().filter(|e| e.uninstalls).and_then(|_| destination(records, version_of));
    match goes_to {
        Some(installed) if crate::paths::same_folder(here, &installed) => None,
        Some(installed) => Some(format!(
            "This copy of Luna, in {}, cannot update itself: the installed Luna is in {}. Update that one.",
            here.display(),
            installed.display()
        )),
        None => Some(format!(
            "This copy of Luna, in {}, cannot update itself: Windows has no installed Luna on record. Download the new version's setup \
             and run it.",
            here.display()
        )),
    }
}

/// The install an update's setup goes to, as the setup picks it
/// (windows/installer.nsi `LunaSelectInstallDir`, windows/hooks.nsh
/// `LunaHasAutomaticInstall`): the first of these folders with a Luna in it, no
/// link on the way, that the uninstall entry names or whose version it has.
#[cfg_attr(not(windows), allow(dead_code))]
fn destination(records: &Records, version_of: impl Fn(&Path) -> Option<String>) -> Option<PathBuf> {
    let entry = records.entry.as_ref();
    let named = entry.and_then(|e| e.folder.clone());
    let local = |name: &str| records.local.as_ref().map(|l| l.join(name));
    let is_file = |p: PathBuf| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    let accepted = |dir: &PathBuf| {
        let is_named = named.as_ref().is_some_and(|n| crate::paths::same_folder(n, dir));
        let linked = dir.ancestors().any(|a| std::fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink()));
        if linked || !is_file(dir.join(EXE)) || !(is_named || is_file(dir.join("uninstall.exe"))) {
            return false;
        }
        version_of(&dir.join(EXE)).is_some_and(|v| is_named || entry.is_none_or(|e| e.version.as_ref() == Some(&v)))
    };
    [records.folder.clone(), named.clone(), local("rm-luna"), local("Luna")].into_iter().flatten().find(accepted)
}

/// The installed exe's name (installer.nsi `MAINBINARYNAME`).
#[cfg_attr(not(windows), allow(dead_code))]
const EXE: &str = "rm-luna.exe";

/// The version of the Luna in the file `exe`, None where it is none
/// (windows/version.nsh `LunaExeVersionStrings`).
#[cfg(windows)]
fn lunas_version(exe: &Path) -> Option<String> {
    let release = &crate::identity::RELEASE;
    let [version, product, company] = version_strings(exe, ["ProductVersion", "ProductName", "CompanyName"])?;
    (!version.is_empty() && product == release.product && company == release.publisher).then_some(version)
}

/// These strings of a file's version resource, in its first translation; one it
/// lacks is empty.
#[cfg(windows)]
fn version_strings<const N: usize>(file: &Path, names: [&str; N]) -> Option<[String; N]> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let file = HSTRING::from(file.as_os_str());
    // SAFETY: a string that outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(&file, None) };
    // Of u32, for the alignment the resource's numbers have.
    let mut info = vec![0u32; (size as usize).div_ceil(4)];
    if size == 0 {
        return None;
    }
    // SAFETY: `info` holds `size` bytes.
    unsafe { GetFileVersionInfoW(&file, None, size, info.as_mut_ptr().cast()) }.ok()?;
    let units = |path: &str| -> Option<Vec<u16>> {
        let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
        // SAFETY: `info` is what the call above filled, and stays as it is while
        // what `at` points to in it is read.
        if !unsafe { VerQueryValueW(info.as_ptr().cast(), &HSTRING::from(path), &mut at, &mut len) }.as_bool() || at.is_null() {
            return None;
        }
        // The translation's length is in bytes, a string's in units.
        let len = if path.ends_with("Translation") { len / 2 } else { len };
        Some(unsafe { std::slice::from_raw_parts(at.cast::<u16>(), len as usize) }.to_vec())
    };
    let translation = units(r"\VarFileInfo\Translation").filter(|t| t.len() >= 2)?;
    Some(names.map(|name| {
        let value = units(&format!(r"\StringFileInfo\{:04x}{:04x}\{name}", translation[0], translation[1])).unwrap_or_default();
        String::from_utf16_lossy(value.split(|&c| c == 0).next().unwrap_or_default())
    }))
}

#[cfg(windows)]
fn key_exists(key: &str) -> bool {
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE};
    let mut opened = HKEY::default();
    // SAFETY: the name outlives the call, and what it opened is closed once.
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &windows::core::HSTRING::from(key), None, KEY_QUERY_VALUE, &mut opened) };
    if status.is_ok() {
        // SAFETY: as above.
        let _ = unsafe { RegCloseKey(opened) };
    }
    status != ERROR_FILE_NOT_FOUND
}

/// A string value under HKCU, None where there is none or it is empty.
#[cfg(windows)]
fn read_string(key: &str, value: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    // More than the setup can write (NSIS_MAX_STRLEN).
    let mut text = [0u16; 4096];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: both names outlive the call, which writes no more than `bytes`
    // says the buffer holds.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    let end = text.iter().position(|&c| c == 0)?;
    (status == ERROR_SUCCESS && end > 0).then(|| String::from_utf16_lossy(&text[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file's text stands for its version; an empty one is no Luna's.
    fn version(exe: &Path) -> Option<String> {
        std::fs::read_to_string(exe).ok().filter(|v| !v.is_empty())
    }

    #[test]
    fn only_the_installed_copy_updates_itself() {
        let root = std::env::temp_dir().join(format!("luna-registration-{}", std::process::id()));
        // Without the links a temp folder may be reached through.
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let folder = |name: &str, version: &str, uninstaller: bool| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(EXE), version).unwrap();
            if uninstaller {
                std::fs::write(dir.join("uninstall.exe"), "").unwrap();
            }
            dir
        };
        let old = folder("old", "1.0.0", true);
        let new = folder("new", "2.0.0", true);
        let bare = folder("bare", "2.0.0", false);
        let foreign = folder("foreign", "", true);
        let gone = root.join("gone");
        let records = |record: Option<&Path>, entry: Option<&Path>| Records {
            folder: record.map(Path::to_owned),
            entry: Some(Entry { folder: entry.map(Path::to_owned), version: Some("2.0.0".into()), uninstalls: true }),
            local: Some(root.join("local")),
        };
        let refused = |here: &Path, records: &Records| refusal(here, records, version);
        // The installed one, its record of the folder missing, stale, or of a
        // folder the setup passes over: no uninstaller, no Luna, another
        // version than the entry's.
        for record in [Some(&new), None, Some(&gone), Some(&bare), Some(&foreign), Some(&old)] {
            assert_eq!(refused(&new, &records(record.map(PathBuf::as_path), Some(&new))), None, "{record:?}");
        }
        // The entry's folder missing or stale, the record good.
        for entry in [None, Some(gone.as_path())] {
            assert_eq!(refused(&new, &records(Some(&new), entry)), None, "{entry:?}");
        }
        // One that lost its uninstaller, or whose version the entry does not
        // have: the entry names it.
        for here in [&bare, &old] {
            assert_eq!(refused(here, &records(Some(here), Some(here))), None);
        }
        // Another copy is told where the installed one is.
        for (record, entry) in [(&new, &new), (&new, &old), (&gone, &new)] {
            let why = refused(&old, &records(Some(record), Some(entry))).expect("refused");
            assert!(why.contains(&format!("the installed Luna is in {}.", new.display())), "{why}");
        }
        // Both stale: the default folders, the older first.
        let stale = records(Some(&gone), Some(&gone));
        assert!(refused(&new, &stale).is_some_and(|why| why.contains("no installed Luna on record")));
        let default = folder("local/Luna", "2.0.0", true);
        assert_eq!(refused(&default, &stale), None);
        let former = folder("local/rm-luna", "2.0.0", true);
        assert_eq!(refused(&former, &stale), None);
        assert!(refused(&default, &stale).is_some_and(|why| why.contains(&former.display().to_string())));
        // What the setup refuses to update.
        let mut unlisted = records(Some(&new), Some(&new));
        unlisted.entry.as_mut().unwrap().uninstalls = false;
        for records in [unlisted, Records { folder: Some(new.clone()), ..Default::default() }] {
            let why = refused(&new, &records).expect("the setup would refuse the update");
            assert!(why.contains("no installed Luna on record") && why.contains(&new.display().to_string()), "{why}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The setup's own names and order, which `destination` follows.
    #[test]
    fn the_installed_copy_is_found_as_the_setup_finds_it() {
        let nsi = include_str!("../../windows/installer.nsi");
        for name in [
            format!("!define MAINBINARYNAME \"{}\"", EXE.trim_end_matches(".exe")),
            "!define PREVIOUSINSTALLDIR \"rm-luna\"".into(),
            "!define DEFAULTINSTALLDIR \"Luna\"".into(),
        ] {
            assert!(nsi.contains(&name), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_files_version_strings_are_read() {
        let file = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\kernel32.dll");
        let [version, company, none] = version_strings(&file, ["ProductVersion", "CompanyName", "NoSuchName"]).unwrap();
        assert!(version.starts_with("10.") && company == "Microsoft Corporation" && none.is_empty(), "{version} {company} {none}");
        assert_eq!(lunas_version(&file), None);
        assert!(version_strings(Path::new(r"Q:\none.exe"), ["ProductVersion"]).is_none());
    }
}
