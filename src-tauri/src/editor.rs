//! The editor of Settings › General: its command as a program and arguments,
//! for Open in editor (native/files/editor.rs) and for the CLIs' own Ctrl+G,
//! which opens the prompt in the editor `VISUAL` names (`for_chat`).

use crate::provider::Provider;
use std::path::{Path, PathBuf};

/// What a blank setting stands for.
pub(crate) const BLANK: Option<&str> = if cfg!(windows) { Some("notepad") } else { None };

/// Both CLIs read `VISUAL`, then `EDITOR`. Luna sets the first alone: in the
/// shell a Codex agent runs its commands in (`TERM=dumb`) git goes by `EDITOR`
/// but not by `VISUAL`, so a `git commit` with no message says so at once
/// rather than wait on an editor window the agent cannot see. In a Claude Code
/// one `GIT_EDITOR` is `true` (docs/cli-compatibility.md).
const VISUAL: &str = "VISUAL";
const NAMES: [&str; 2] = [VISUAL, "EDITOR"];

/// `VISUAL` for a chat of the person's on This PC, from `setting` as the
/// window sent it. None where a variable of the two is already in the
/// environment or in the settings the CLI lays over it, and where the setting
/// names no program Luna can find.
pub(crate) fn for_chat(setting: Option<&str>, provider: Provider, account: &str, folder: &str) -> Option<(&'static str, String)> {
    let setting = setting.filter(|_| crate::core_volume::root().is_none())?;
    let set = NAMES.iter().any(|name| std::env::var_os(name).is_some())
        || provider == Provider::Claude && in_claude_settings(account, folder, &crate::claude::defaults::managed_dir());
    match (!set).then(|| command_line(setting, resolve))?? {
        Ok(line) => Some((VISUAL, line)),
        Err(why) => {
            crate::log::warn("editor", &format!("a chat starts with no editor for Ctrl+G: {why}"));
            None
        }
    }
}

/// Whether a settings file's `env` names an editor, or may: one of them will
/// not read. What Claude Code finds there it lays over its environment, but
/// `VISUAL` goes before an `EDITOR` wherever that came from.
fn in_claude_settings(account: &str, folder: &str, managed: &Path) -> bool {
    let Some(files) = crate::claude::defaults::settings_of(account, folder, managed) else { return true };
    files.iter().any(|settings| {
        let env = settings.get("env");
        NAMES.iter().any(|name| env.is_some_and(|env| env.get(name).is_some()))
    })
}

/// `setting` as both CLIs split it into words again: the program by its full
/// path, so that neither looks for it in the chat's folder. None: no editor.
fn command_line(setting: &str, resolve: impl FnOnce(&Path) -> Result<PathBuf, String>) -> Option<Result<String, String>> {
    let setting = Some(setting.trim()).filter(|s| !s.is_empty()).or(BLANK)?;
    let line = || {
        if setting.contains(['\0', '\r', '\n']) {
            return Err("the editor command contains an invalid character".to_owned());
        }
        let mut words = arguments(setting)?;
        let program = words.first().filter(|p| !p.is_empty()).ok_or("the editor command needs a program")?;
        words[0] = resolve(Path::new(program))?.into_os_string().into_string().map_err(|_| "its path is not Unicode")?;
        joined(&words)
    };
    Some(line())
}

#[cfg(unix)]
fn joined(words: &[String]) -> Result<String, String> {
    Ok(shell_words::join(words))
}

/// Codex splits the line as a program does its own arguments, Claude Code
/// through cmd: a word in quotes is one word to both.
#[cfg(windows)]
fn joined(words: &[String]) -> Result<String, String> {
    if words.iter().any(|w| w.contains('"')) {
        return Err("an argument of the editor command has a quote in it".into());
    }
    let plain = |w: &String| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || r"\/:._-+=@~".contains(c));
    let quoted = |w: &String| {
        // A backslash before the closing quote would take it for a letter.
        let slashes = w.len() - w.trim_end_matches('\\').len();
        format!("\"{w}{}\"", "\\".repeat(slashes))
    };
    Ok(words.iter().map(|w| if plain(w) { w.clone() } else { quoted(w) }).collect::<Vec<_>>().join(" "))
}

#[cfg(unix)]
pub(crate) fn arguments(setting: &str) -> Result<Vec<String>, String> {
    shell_words::split(setting).map_err(|_| "Check the quotes in the editor command.".into())
}

#[cfg(windows)]
pub(crate) fn arguments(setting: &str) -> Result<Vec<String>, String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    let mut count = 0;
    let setting = HSTRING::from(setting);
    // SAFETY: setting is NUL terminated. A successful call yields count
    // pointers to NUL-terminated strings in one LocalFree allocation.
    unsafe {
        let argv = CommandLineToArgvW(&setting, &mut count);
        if argv.is_null() {
            return Err("Could not read the editor command.".into());
        }
        let words = std::slice::from_raw_parts(argv, count as usize).iter().map(|arg| arg.to_string()).collect::<Result<_, _>>();
        let _ = LocalFree(Some(HLOCAL(argv.cast())));
        words.map_err(|_| "The editor command contains an invalid character.".into())
    }
}

pub(crate) fn resolve(program: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    if ["notepad", "notepad.exe"].iter().any(|name| program.as_os_str().eq_ignore_ascii_case(name)) {
        return windows_program(&system_notepad()?);
    }
    let resolved = if program.is_absolute() {
        program.to_owned()
    } else {
        if program.file_name() != Some(program.as_os_str()) {
            return Err("Use an editor name on PATH or the full path to its program.".into());
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        on_path(program, &path).ok_or("The editor program was not found on PATH.")?
    };
    #[cfg(windows)]
    let resolved = windows_program(&resolved)?;
    Ok(resolved)
}

#[cfg(windows)]
pub(crate) fn system_notepad() -> Result<PathBuf, String> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = vec![0; 260];
    // SAFETY: the API writes at most the length of the supplied buffer.
    let mut len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    if len >= buffer.len() {
        buffer.resize(len, 0);
        // SAFETY: same buffer contract as above.
        len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    }
    if len == 0 || len >= buffer.len() {
        return Err("The Windows system directory could not be found.".into());
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..len])).join("notepad.exe"))
}

#[cfg(windows)]
pub(crate) fn windows_program(program: &Path) -> Result<PathBuf, String> {
    let program = std::path::absolute(program).map_err(|err| err.to_string())?;
    let spelling = program.as_os_str().to_string_lossy();
    // Rust tests the suffix, including a file named just ".cmd" or ".bat".
    let batch = spelling.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    // The pinned standard library escapes argv, but not these characters
    // in the batch launcher's own pathname.
    if batch && spelling.contains(['%', '^']) {
        return Err("The batch editor's path cannot contain % or ^.".into());
    }
    Ok(program)
}

#[cfg(unix)]
fn on_path(program: &Path, path: &std::ffi::OsStr) -> Option<PathBuf> {
    use nix::unistd::{access, AccessFlags};

    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file() && access(candidate.as_path(), AccessFlags::X_OK).is_ok())
}

#[cfg(windows)]
fn on_path(program: &Path, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    on_windows_path(program, path, &extensions)
}

#[cfg(windows)]
pub(crate) fn on_windows_path(program: &Path, path: &std::ffi::OsStr, extensions: &str) -> Option<PathBuf> {
    let names = if program.extension().is_some() {
        vec![program.to_owned()]
    } else {
        extensions
            .split(';')
            .map(str::trim)
            .filter(|ext| [".exe", ".cmd", ".bat", ".com"].iter().any(|known| ext.eq_ignore_ascii_case(known)))
            .map(|ext| program.with_extension(&ext[1..]))
            .collect()
    };
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here(program: &Path) -> Result<PathBuf, String> {
        Ok(program.to_owned())
    }

    #[test]
    fn a_blank_editor_is_notepad_on_windows_and_none_elsewhere() {
        for setting in ["", "  "] {
            let line = command_line(setting, resolve);
            #[cfg(windows)]
            assert_eq!(line.unwrap().unwrap(), system_notepad().unwrap().to_str().unwrap());
            #[cfg(not(windows))]
            assert_eq!(line, None);
        }
    }

    #[test]
    fn a_command_goes_by_its_full_path_and_splits_into_the_same_words_again() {
        #[cfg(windows)]
        let (found, setting) = (r"C:\Program Files\Editor (x86)\code.cmd", r#"code --wait --profile "My profile" "C:\a b\\""#);
        #[cfg(not(windows))]
        let (found, setting) = ("/opt/my editor/code", r#"code --wait --profile "My profile" "/a b/""#);
        let line = command_line(setting, |_| Ok(found.into())).unwrap().unwrap();
        let mut want = arguments(setting).unwrap();
        want[0] = found.into();
        assert_eq!(arguments(&line).unwrap(), want, "{line}");
        assert_eq!(command_line("code --wait", here).unwrap().unwrap(), "code --wait", "no quotes where none are needed");
        assert!(command_line("no-such-editor-of-luna", resolve).unwrap().is_err());
        assert!(command_line("code\n--wait", here).unwrap().is_err());
    }

    #[test]
    fn an_editor_in_claude_codes_settings_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let dir = root.path().join(name);
            std::fs::create_dir_all(dir.join(".claude")).unwrap();
            dir
        };
        let (account, folder, managed) = (dir("account"), dir("project"), dir("managed"));
        let named = || in_claude_settings(account.to_str().unwrap(), folder.to_str().unwrap(), &managed);
        assert!(!named());
        for file in [
            account.join("settings.json"),
            folder.join(".claude").join("settings.json"),
            folder.join(".claude").join("settings.local.json"),
            managed.join("managed-settings.json"),
        ] {
            for name in NAMES {
                std::fs::write(&file, format!(r#"{{ "env": {{ "{name}": "vim" }} }}"#)).unwrap();
                assert!(named(), "{name} in {file:?}");
            }
            std::fs::write(&file, "{ not json").unwrap();
            assert!(named(), "{file:?} may name one");
            std::fs::write(&file, r#"{ "env": { "PAGER": "less" } }"#).unwrap();
            assert!(!named());
        }
    }
}
