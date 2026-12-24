//! Whether the script a hook's command names is gone. Only a command that
//! names one outright, by an absolute path in a place only a file to run can
//! stand, is looked at. Everything else gets no verdict: the shell that will
//! read the command is the CLI's to choose, and nothing here runs it.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a listing waits for its paths. One on a drive that does not
/// answer by then gets no verdict.
const PATIENCE: Duration = Duration::from_secs(1);
/// Lookups under way at once, those a dead drive still holds included.
const LOOKUPS: usize = 16;

/// What a script or a program goes by. Windows finds a program without its
/// extension, and Node a module, so a path without one of these proves nothing there.
const SCRIPTS: [&str; 17] =
    ["exe", "cmd", "bat", "com", "ps1", "sh", "bash", "py", "js", "mjs", "cjs", "ts", "mts", "cts", "rb", "pl", "php"];

/// The paths `command` cannot work without, in the order it needs them.
/// `args` is Claude Code's exec form, where no shell reads either.
pub(super) fn named(command: &str, args: Option<&[&str]>) -> Vec<String> {
    let mut words = match args {
        Some(args) => Words::Given(std::iter::once(command).chain(args.iter().copied()).collect::<Vec<_>>().into_iter()),
        None => {
            let command = command.trim_start();
            // PowerShell's call operator, before a quoted path.
            let call = command.strip_prefix('&').filter(|rest| rest.starts_with([' ', '\t']));
            Words::Shell(call.unwrap_or(command))
        }
    };
    let mut found = Vec::new();
    let Some(program) = words.next() else { return found };
    if usable(&program) && (cfg!(not(windows)) || has_script_extension(&program)) {
        found.push(program.clone());
    } else if program.contains(['/', '\\']) && !usable(&program) {
        return found;
    }
    found.extend(script_of(&program, &mut words).filter(|s| usable(s)));
    found
}

/// Luna's own look at a path goes no further than this: absolute and plain,
/// and on no network share, where Windows would offer the host the user's credentials.
fn usable(path: &str) -> bool {
    crate::boundary::absolute(path).is_ok() && !crate::boundary::on_a_share(path)
}

fn has_script_extension(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| SCRIPTS.iter().any(|s| e.eq_ignore_ascii_case(s)))
}

/// The file an interpreter is handed, past the options known to take no value.
fn script_of(program: &str, words: &mut Words<'_>) -> Option<String> {
    let name = program.rsplit(std::path::is_separator).next().unwrap_or(program).to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if matches!(name, "pwsh" | "powershell") {
        loop {
            match words.next()?.to_ascii_lowercase().as_str() {
                "-noprofile" | "-nologo" | "-noninteractive" => {}
                "-executionpolicy" | "-ep" | "-windowstyle" => drop(words.next()?),
                "-file" => return words.next(),
                _ => return None,
            }
        }
    }
    let python = name.strip_prefix("python").is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
    let flag = |word: &str| {
        let Some(letters) = word.strip_prefix('-').filter(|l| !l.is_empty()) else { return false };
        match name {
            "sh" | "bash" | "dash" | "zsh" | "ksh" => letters.bytes().all(|b| b"eulx".contains(&b)),
            "py" if letters.bytes().all(|b| b.is_ascii_digit() || b == b'.') => true,
            _ if python || name == "py" => letters.bytes().all(|b| b"uBEsSIO".contains(&b)),
            _ => false,
        }
    };
    let modules = matches!(name, "node" | "bun");
    if !(python || modules || matches!(name, "sh" | "bash" | "dash" | "zsh" | "ksh" | "py" | "ruby" | "perl" | "php")) {
        return None;
    }
    let mut word = words.next()?;
    while flag(&word) {
        word = words.next()?;
    }
    (!modules || has_script_extension(&word)).then_some(word)
}

/// A command that is one program, its options and one file by its full path,
/// with nothing before, behind or between that a shell would act on.
pub(super) struct Alone {
    pub program: String,
    pub options: Vec<String>,
    pub script: String,
}

pub(super) fn alone(command: &str, args: Option<&[&str]>) -> Option<Alone> {
    let mut words = match args {
        Some(args) => Words::Given(std::iter::once(command).chain(args.iter().copied()).collect::<Vec<_>>().into_iter()),
        None => {
            let command = command.trim_start();
            let call = command.strip_prefix('&').filter(|rest| rest.starts_with([' ', '\t']));
            Words::Shell(call.unwrap_or(command))
        }
    };
    let program = words.next()?;
    let mut options = Vec::new();
    while !words.over() {
        options.push(words.next()?);
    }
    let script = options.pop().filter(|script| usable(script))?;
    Some(Alone { program, options, script })
}

/// Whether `path` in double quotes is that path to every shell.
pub(super) fn quotable(path: &str) -> bool {
    !path.contains('"') && !path.contains(char::is_control) && plain(path, Some('"'))
}

/// The bytes of the script at `path`, at most `max` of them, by the rules of
/// `missing`: from no share, and on Windows from a local drive and through no
/// link. The path may have come with settings from elsewhere.
pub(super) fn read(path: &str, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let refused = |why: &str| format!("{path}: {why}");
    if !usable(path) {
        return Err(refused("only a script on a drive of this computer can be shared"));
    }
    let at = Path::new(path);
    #[cfg(windows)]
    {
        if !crate::desktop::volume::local_drive(at) {
            return Err(refused("only a script on a drive of this computer can be shared"));
        }
        for part in at.ancestors().filter(|part| part.parent().is_some()) {
            let meta = std::fs::symlink_metadata(part).map_err(|e| refused(&e.to_string()))?;
            if crate::boundary::is_link(&meta) {
                return Err(refused("a link or a junction leads to it"));
            }
        }
    }
    let file = crate::boundary::open_no_follow(at).map_err(|e| refused(&e.to_string()))?;
    let meta = file.metadata().map_err(|e| refused(&e.to_string()))?;
    if !meta.is_file() || crate::boundary::is_link(&meta) {
        return Err(refused("it is not a file"));
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes).map_err(|e| refused(&e.to_string()))?;
    if bytes.len() > max {
        return Err(refused(&format!("a script is at most {} KiB", max / 1024)));
    }
    Ok(bytes)
}

enum Words<'a> {
    Given(std::vec::IntoIter<&'a str>),
    Shell(&'a str),
}

impl Words<'_> {
    fn over(&self) -> bool {
        match self {
            Self::Given(words) => words.len() == 0,
            Self::Shell(rest) => rest.trim_matches([' ', '\t']).is_empty(),
        }
    }

    /// The next word, where every shell would read the same one. None at the
    /// command's end and at anything a shell might expand or take for an escape.
    fn next(&mut self) -> Option<String> {
        let rest = match self {
            Self::Given(words) => return words.next().filter(|w| !w.contains(['$', '%'])).map(str::to_owned),
            Self::Shell(rest) => rest,
        };
        let text = rest.trim_start_matches([' ', '\t']);
        let ends = |c: char| matches!(c, ' ' | '\t' | ';' | '|' | '&' | '<' | '>');
        // A word is in quotes whole or not at all. What follows a closing one
        // is the same quote doubled, or a second part shells differ on.
        let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (word, after) = match quote {
            Some(quote) => text[1..].split_once(quote).filter(|(_, after)| after.is_empty() || after.starts_with(ends))?,
            None => text.split_at(text.find(ends).unwrap_or(text.len())),
        };
        *rest = after;
        (!word.is_empty() && plain(word, quote)).then(|| word.to_owned())
    }
}

/// Whether every shell takes `word`, without its quotes, for just what it says.
fn plain(word: &str, quote: Option<char>) -> bool {
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        let certain = match c {
            // The last ones are quotes to PowerShell.
            '$' | '`' | '%' | '!' | '\n' | '\r' | '\u{2018}'..='\u{201f}' => false,
            // On Windows it parts folders, unless it may escape what is next.
            '\\' if cfg!(windows) => chars.peek().is_some_and(|next| !matches!(next, '\\' | ' ' | '\t' | '"' | '\'')),
            '\\' => quote == Some('\''),
            '"' | '\'' | '~' | '*' | '?' | '[' | ']' | '{' | '}' | '(' | ')' | '^' | '#' | '=' | ',' | '@' => quote.is_some(),
            _ => true,
        };
        if !certain {
            return false;
        }
    }
    true
}

/// Those of `paths` that are known not to exist, within `PATIENCE`.
pub(super) fn missing(paths: BTreeSet<String>) -> BTreeSet<String> {
    missing_by(paths, PATIENCE, gone)
}

fn missing_by(paths: BTreeSet<String>, patience: Duration, gone: fn(&Path) -> bool) -> BTreeSet<String> {
    static UNDER_WAY: AtomicUsize = AtomicUsize::new(0);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            UNDER_WAY.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let deadline = Instant::now() + patience;
    let mut left = paths.into_iter();
    let mut found = BTreeSet::new();
    let mut waiting = 0;
    let (tell, told) = mpsc::channel();
    loop {
        while waiting < LOOKUPS {
            if UNDER_WAY.fetch_add(1, Ordering::Relaxed) >= LOOKUPS {
                drop(Slot);
                break;
            }
            let slot = Slot;
            let Some(path) = left.next() else { break };
            let tell = tell.clone();
            // The thread outlives a listing that gave up on it, and its slot with it.
            let started = std::thread::Builder::new().name("hook-script".into()).spawn(move || {
                let _slot = slot;
                let gone = gone(Path::new(&path));
                let _ = tell.send(gone.then_some(path));
            });
            if started.is_err() {
                break;
            }
            waiting += 1;
        }
        if waiting == 0 {
            return found;
        }
        match told.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(gone) => {
                waiting -= 1;
                found.extend(gone);
            }
            Err(_) => return found,
        }
    }
}

/// A mapped drive is a share, and a link on the way may lead to one, so
/// neither is followed. A drive that is not there may only be disconnected.
#[cfg(windows)]
fn gone(path: &Path) -> bool {
    gone_on(path, crate::desktop::volume::local_drive)
}

#[cfg(windows)]
fn gone_on(path: &Path, local: fn(&Path) -> bool) -> bool {
    if !local(path) {
        return false;
    }
    let mut parts: Vec<_> = path.ancestors().collect();
    parts.reverse();
    for (depth, part) in parts.into_iter().enumerate() {
        match std::fs::symlink_metadata(part) {
            Ok(meta) if !crate::boundary::is_link(&meta) => {}
            Ok(_) => return false,
            Err(e) => return depth > 0 && absent(&e),
        }
    }
    false
}

#[cfg(not(windows))]
fn gone(path: &Path) -> bool {
    std::fs::metadata(path).is_err_and(|e| absent(&e))
}

fn absent(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(command: &str) -> Option<String> {
        let named = named(command, None);
        assert!(named.len() <= 1, "{command}: {named:?}");
        named.into_iter().next()
    }

    /// The same path in this platform's spelling.
    fn at(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{path}")
        } else {
            path.into()
        }
    }

    #[test]
    fn a_script_named_outright_is_found_wherever_its_command_puts_it() {
        let script = at("/hooks/a b.sh");
        for command in [
            format!("\"{script}\""),
            format!("'{script}' --quiet | tee log"),
            format!("& \"{script}\" one"),
            format!("bash \"{script}\""),
            format!("bash -eu '{script}'; true"),
            format!("python3 -u \"{script}\" $HOME"),
            format!("pwsh -NoProfile -ExecutionPolicy Bypass -File \"{script}\""),
        ] {
            assert_eq!(one(&command).as_ref(), Some(&script), "{command}");
        }
        let (python, script) = (at("/bin/python3.exe"), at("/hooks/a.py"));
        assert_eq!(named(&format!("{python} {script}"), None), [python.clone(), script.clone()]);
        assert_eq!(named(&python, Some(&[&script, "$HOME"])), [python, script]);
        assert_eq!(named("node", Some(&[&at("/hooks/it's (1).js")])), [at("/hooks/it's (1).js")]);
    }

    #[test]
    fn a_command_that_names_no_script_outright_gets_no_verdict() {
        let script = at("/hooks/a.sh");
        for command in [
            String::new(),
            "echo done".into(),
            "./hooks/a.sh".into(),
            "hooks/a.sh".into(),
            "~/hooks/a.sh".into(),
            "\"$CLAUDE_PROJECT_DIR\"/a.sh".into(),
            "\"${CLAUDE_PLUGIN_ROOT}/a.sh\"".into(),
            "%USERPROFILE%/a.cmd".into(),
            format!("FOO=1 {script}"),
            format!("cat {script}"),
            format!("bash -c '{script}'"),
            format!("bash -o pipefail {script}"),
            format!("python3 -m {script}"),
            format!("powershell {script}"),
            format!("node --test {script}"),
            format!("node {}", at("/hooks/module")),
            format!("npx {script}"),
            format!("\"{script}"),
            format!("{script}$X"),
            // PowerShell's own quote, doubled, and parts that a shell may join.
            format!("& '{}'", at("/hooks/O''Brien/a.ps1")),
            format!("& \"{}\"", at("/hooks/O\"\"Brien/a.ps1")),
            format!("'{}'b.sh", at("/hooks/a")),
            format!("{}\"b.sh\"", at("/hooks/a")),
            format!("bash \"{}\"", at("/hooks/it\u{2019}s/a.sh")),
            format!("bash \"{}\"", at("/hooks/`a`.sh")),
            format!("bash \"{}\"", at("/hooks/a!b.sh")),
            format!("bash {}", at(r"/my\ hooks/a.sh")),
            format!("bash \"{}\"", at(r"/my\\hooks/a.sh")),
            at("/hooks/*.sh"),
            at("/hooks/../a.sh"),
            format!("test -f {script} && {script}"),
        ] {
            assert_eq!(named(&command, None), [] as [String; 0], "{command}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_read_in_either_spelling_and_never_on_a_share() {
        assert_eq!(one(r"C:\hooks\a.cmd arg").as_deref(), Some(r"C:\hooks\a.cmd"));
        assert_eq!(one(r#"bash "C:\hooks\a""#).as_deref(), Some(r"C:\hooks\a"));
        for command in [
            r"\\server\share\a.cmd",
            r"//server/share/a.cmd",
            r"bash \\server\share\a.sh",
            r"\\?\C:\hooks\a.cmd",
            r"\\.\pipe\a.cmd",
            r"C:\hooks\tool",
            "/c/hooks/a.sh",
        ] {
            assert_eq!(named(command, None), [] as [String; 0], "{command}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn a_backslash_a_posix_shell_reads_gives_no_verdict() {
        assert_eq!(one(r"/hooks/a\ b.sh"), None);
        assert_eq!(one(r#""/hooks/a\\b.sh""#), None);
        assert_eq!(one("/hooks/tool"), Some("/hooks/tool".into()));
    }

    #[test]
    fn only_a_path_that_is_not_there_is_missing() {
        let dir = super::super::super::dir("hook-script");
        let dir = dir.canonicalize().unwrap();
        let dir = Path::new(dir.to_str().unwrap().trim_start_matches(r"\\?\"));
        std::fs::write(dir.join("here.sh"), "").unwrap();
        let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
        let asked = ["here.sh", "gone.sh", "no-folder/gone.sh", "here.sh/under"].map(path);
        let found = missing_by(asked.iter().cloned().collect(), Duration::from_secs(20), gone);
        assert_eq!(found, asked[1..].iter().cloned().collect());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_backslash_that_may_be_an_escape_gives_no_verdict() {
        assert_eq!(one(r#"bash "C:\my hooks\guard.sh""#).as_deref(), Some(r"C:\my hooks\guard.sh"));
        for command in [
            r"bash C:/Users/me/my\ hooks/guard.sh",
            r"bash C:\Users\me\my\ hooks\guard.sh",
            r#"bash "C:\\hooks\\guard.sh""#,
            r#"bash "C:\hooks\" guard.sh"#,
            r#"bash "C:\hooks\"guard.sh""#,
            r"bash C:\hooks\'guard.sh",
            r"C:\hooks\",
        ] {
            assert_eq!(named(command, None), [] as [String; 0], "{command}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_that_is_no_local_disk_gives_no_verdict() {
        let dir = super::super::super::dir("hook-drive");
        assert!(gone_on(&dir.join("gone.sh"), |_| true));
        assert!(!gone_on(&dir.join("gone.sh"), |_| false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_on_the_way_and_a_drive_that_is_not_there_give_no_verdict() {
        let dir = super::super::super::dir("hook-junction");
        std::fs::create_dir_all(dir.join("target")).unwrap();
        let made =
            std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).args([dir.join("link"), dir.join("target")]).output();
        assert!(made.unwrap().status.success());
        assert!(!gone(&dir.join("link").join("gone.sh")));
        assert!(gone(&dir.join("target").join("gone.sh")));
        let free = (b'D'..=b'Z').rev().map(|l| format!("{}:\\", l as char)).find(|d| !Path::new(d).exists()).unwrap();
        assert!(!gone(&Path::new(&free).join("gone.sh")));
        std::fs::remove_dir(dir.join("link")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_path_that_does_not_answer_holds_the_listing_only_so_long() {
        fn silent(path: &Path) -> bool {
            if path.ends_with("dead.sh") {
                std::thread::sleep(Duration::from_secs(3));
            }
            true
        }
        let start = Instant::now();
        let asked = [at("/dead.sh"), at("/quick.sh")];
        let found = missing_by(asked.iter().cloned().collect(), Duration::from_millis(400), silent);
        assert_eq!(found, [asked[1].clone()].into());
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
