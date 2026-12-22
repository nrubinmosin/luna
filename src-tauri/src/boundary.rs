//! Paths that arrive from the page, checked where they come in. The page is
//! the least trusted thing that can drive the core (a script injected into it
//! would have all of its authority, threat model B1), so a path it names is
//! held to its shape before anything opens, writes or starts a process there:
//! absolute, every part a plain name (no `.`, no `..`, no device or verbatim
//! prefix, no stream suffix), and an account folder must be one Luna lists.
//!
//! A folder is checked on its text. An account folder is also checked on
//! disk: no link or junction between the accounts root and it, and the
//! folder the system resolves it to is that very one under the root as the
//! system resolves the root. What lies under a checked path is the commands'
//! own business.
//! The look on disk comes before the command opens the path again, a race a
//! same-user process could win (threat model R6).
//!
//! A file a less trusted side put somewhere for Luna to read (the library's
//! override of a system text) is opened as itself, never through a link at
//! its name, and without waiting on a FIFO (`open_no_follow`, `is_link`). A
//! CLI's settings file in an account or a project is read as the CLI reads
//! it, through a link, but only a plain file and only so much of one
//! (`read_settings_file`). A
//! folder something is written into, moved out of or given to a CLI is
//! checked from a folder Luna trusts down, each step before the next
//! (`walk_down`, `private_chain`).

use crate::provider::Provider;
use serde::{Deserialize, Deserializer};
use std::path::{Component, Path, PathBuf};

/// Longer than any path Windows or Linux opens.
const MAX_PATH: usize = 32_768;

/// An absolute, normalized path: a project folder, a worktree, a session's
/// folder. Refuses `.` and `..` parts outright rather than resolving them, so
/// what is checked is what gets used.
pub fn absolute(s: &str) -> Result<PathBuf, String> {
    let bad = |why: &str| Err(format!("not a usable path ({why})"));
    if s.is_empty() || s.len() > MAX_PATH {
        return bad("empty or too long");
    }
    if s.chars().any(char::is_control) {
        return bad("control characters");
    }
    let path = Path::new(s);
    if !path.is_absolute() {
        return bad("not absolute");
    }
    // The platform's separators: on Unix `notes\..\draft` is one name.
    for part in s.split(std::path::is_separator) {
        if part == "." || part == ".." {
            return bad("a . or .. part");
        }
    }
    for c in path.components() {
        match c {
            Component::RootDir | Component::Normal(_) => {}
            #[cfg(windows)]
            Component::Prefix(p) => {
                use std::path::Prefix;
                // `\\?\` skips the normalizing the checks here rely on, and
                // `\\.\` names devices, not folders. std reads `//?/…` and
                // `//./…` as shares on a host `?` or `.`; Windows, as those.
                let device_host = |server: &std::ffi::OsStr| matches!(server.to_str(), Some("?" | "."));
                match p.kind() {
                    Prefix::Disk(_) => {}
                    Prefix::UNC(server, _) if !device_host(server) => {}
                    _ => return bad("a device or verbatim prefix"),
                }
            }
            _ => return bad("a . or .. part"),
        }
    }
    // A colon past the drive is an NTFS stream (`folder:name`), not a folder.
    #[cfg(windows)]
    if s.get(2..).is_some_and(|rest| rest.contains(':')) {
        return bad("a stream name");
    }
    Ok(path.to_path_buf())
}

/// The host a path on a network share names, in lower case: `\\server\share`,
/// `\\?\UNC\…` or `\\.\UNC\…`, with either slash. Looking at such a path,
/// Luna connects to that host as the user, and Windows offers it the user's
/// NTLM credentials. Read from the text alone, nothing looked at. Only Windows
/// reads a path as a share.
pub fn share_host(s: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut parts = Path::new(s).components();
        let Some(Component::Prefix(p)) = parts.next() else { return None };
        let unc = |name: &std::ffi::OsStr| name.eq_ignore_ascii_case("UNC");
        let host = match p.kind() {
            // std reads `//?/UNC/host/…` as a share on host `?`; Windows, as
            // `\\?\UNC\host\…`. Either way a share, its host the next name.
            Prefix::UNC(server, share) if matches!(server.to_str(), Some("?" | ".")) && unc(share) => None,
            Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) => Some(server.to_owned()),
            // Windows' object names know no case: `\\?\unc\` is a share too,
            // its host the next name.
            Prefix::Verbatim(name) | Prefix::DeviceNS(name) if unc(name) => None,
            _ => return None,
        };
        // One with no host named yet is a share all the same.
        let host = host
            .or_else(|| {
                parts.find_map(|c| match c {
                    Component::Normal(n) => Some(n.to_owned()),
                    _ => None,
                })
            })
            .unwrap_or_default();
        Some(host.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        let _ = s;
        None
    }
}

/// `share_host` says it names one.
pub fn on_a_share(s: &str) -> bool {
    share_host(s).is_some()
}

/// A path Luna came to from `from` (a repository a worktree's `.git` file
/// names, the folder a session's shell is in) that is on a share `from` is
/// not on: looking at it would connect Luna to a host nobody chose, so it is
/// taken for none before anything there is looked at. One on the host `from`
/// is on already is taken.
pub fn foreign_share(derived: &str, from: &str) -> bool {
    share_host(derived).is_some_and(|host| share_host(from).as_ref() != Some(&host))
}

/// Whether Luna may look at a path it came to itself from `from` (the
/// repository a worktree's `.git` file names, the folder a session's shell
/// is or was in): its text is a plain absolute path (`absolute`, which
/// refuses `\\?\GLOBALROOT\…`, `\\.\…`, `\??\…` and every other device or
/// verbatim form, a relative path and a `.` or `..` part), on no share `from`
/// is not on already (`foreign_share`). Asked before anything there is
/// looked at; one that fails is taken for none.
pub fn derived_ok(derived: &str, from: &str) -> bool {
    absolute(derived).is_ok() && !foreign_share(derived, from)
}

/// A folder an agent names (`luna_session_spawn`'s and `luna_account_get`'s,
/// a spawn started afresh after a restart): no network share (`on_a_share`),
/// then `absolute`. The window's folders, which the person picks, are held to
/// `absolute` alone.
pub fn agent_folder(s: &str) -> Result<AbsPath, String> {
    if on_a_share(s) {
        return Err("a network share (\\\\server\\share) is not taken from an agent, as Luna would connect to the host it names; \
                    map the share to a drive letter and pass that"
            .into());
    }
    AbsPath::try_from(s.to_owned())
}

/// An account folder: `<root>/<provider dir>/<name>` with a valid account
/// name, the folders `list_accounts` lists, which is where the page gets
/// every account path. On disk:
///
/// - neither the provider's folder nor the account's is a link, junction or
///   mount point (`symlink_metadata`, which on Windows opens the path with
///   `FILE_FLAG_OPEN_REPARSE_POINT`; Windows counts any name-surrogate
///   reparse point as a link). The root itself may be one: it is the user's
///   choice in Settings;
/// - the account resolves (`canonicalize`: `GetFinalPathNameByHandleW` on the
///   opened folder on Windows, `realpath` elsewhere) to a folder directly in
///   a provider's folder of the root as it resolves, under the very name
///   given. Another spelling of the same folder (Windows' `name.` or
///   `name `, an 8.3 short name, other case) is refused rather than trusted.
pub fn account_in(s: &str, root: &Path) -> Result<PathBuf, String> {
    let refuse = |why: &str| Err(format!("not an account folder of Luna's ({why})"));
    // `<account>/` has lstat follow a link in the account's place.
    if s.ends_with(['/', '\\']) {
        return refuse("a trailing separator");
    }
    let path = absolute(s)?;
    let (Some(provider), Some(name)) = (path.parent(), path.file_name()) else { return refuse("no name") };
    let key = |p: &Path| crate::paths::path_key(&p.to_string_lossy());
    let in_root = provider.parent().is_some_and(|r| key(r) == key(root));
    let provider_dir = provider.file_name().map(|d| key(Path::new(d))).unwrap_or_default();
    let known = Provider::ALL.iter().any(|p| key(Path::new(p.accounts_dir())) == provider_dir);
    if !in_root || !known || crate::accounts::validate_name(&name.to_string_lossy()).is_err() {
        return refuse("not in a provider's folder of the accounts root");
    }
    for dir in [provider, path.as_path()] {
        match std::fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            Ok(_) => return refuse(&format!("{} is a link or a file", dir.display())),
            Err(e) => return Err(format!("not an account folder of Luna's: {e}")),
        }
    }
    let real = std::fs::canonicalize(&path).map_err(|e| format!("not an account folder of Luna's: {e}"))?;
    let real_root = std::fs::canonicalize(root).map_err(|e| format!("the accounts root: {e}"))?;
    if real.file_name() != Some(name) || real.parent().and_then(Path::parent) != Some(real_root.as_path()) {
        return refuse("another spelling of it, or a folder elsewhere");
    }
    Ok(path)
}

/// `account_in` under the accounts root in use.
pub fn account(s: &str) -> Result<PathBuf, String> {
    account_in(s, &crate::accounts::accounts_root()?)
}

/// A path argument the page sends, checked as it is deserialized: a command
/// that takes one cannot be reached with a path that fails `absolute`.
#[derive(Deserialize, Debug)]
#[serde(try_from = "String")]
pub struct AbsPath(String);

impl TryFrom<String> for AbsPath {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        absolute(&s).map(|_| Self(s))
    }
}

impl From<AbsPath> for String {
    fn from(p: AbsPath) -> String {
        p.0
    }
}

/// An account path argument, checked as `account`.
#[derive(Deserialize, Debug)]
#[serde(try_from = "String")]
pub struct AccountPath(String);

impl TryFrom<String> for AccountPath {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        account(&s).map(|_| Self(s))
    }
}

impl From<AccountPath> for String {
    fn from(p: AccountPath) -> String {
        p.0
    }
}

/// A path argument the page may leave empty, meaning none (no account
/// chosen yet, no folder): `""` passes as itself, anything else is checked
/// as `T`.
#[derive(Debug)]
pub struct OrEmpty<T>(Option<T>);

impl<'de, T: TryFrom<String, Error = String>> Deserialize<'de> for OrEmpty<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s.is_empty() {
            return Ok(Self(None));
        }
        T::try_from(s).map(|t| Self(Some(t))).map_err(serde::de::Error::custom)
    }
}

impl<T: Into<String>> OrEmpty<T> {
    /// The checked path, or `""` where none was given.
    pub fn into_string(self) -> String {
        self.0.map(Into::into).unwrap_or_default()
    }
}

/// A link or a junction, whatever std calls it: Windows counts any reparse
/// point that stands for another name as one.
pub fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// `top` and the folders `below` it, in turn, each handed to `step` (with its
/// depth, `top` 0) before the next is looked at; the innermost. A check of
/// the last folder alone would let a link planted above it lead whatever is
/// done there elsewhere. Each caller brings its own step: `private_chain`'s
/// makes Luna's own folders private, the library's (library/system.rs
/// `inside`) only looks.
pub fn walk_down(top: &Path, below: &[&str], mut step: impl FnMut(&Path, usize) -> Result<(), String>) -> Result<PathBuf, String> {
    let mut dir = top.to_path_buf();
    step(&dir, 0)?;
    for (i, name) in below.iter().enumerate() {
        dir.push(name);
        step(&dir, i + 1)?;
    }
    Ok(dir)
}

/// `top` and the folders `below` it, Luna's own, each made where it is not
/// there yet and checked where it is before anything is made below it: a
/// folder, no link or junction, this user's, private (`secret::private_dir`,
/// which checks the one folder it is given). The innermost.
pub fn private_chain(top: &Path, below: &[&str]) -> Result<PathBuf, String> {
    walk_down(top, below, |d, _| crate::secret::private_dir(d).map_err(|e| format!("{} is no private folder of Luna's: {e}", d.display())))
}
/// The file at `path` itself, for reading a file someone other than Luna put
/// there (the library's override of a system text): a link there opened as
/// the link (and then refused by its
/// metadata, `is_link`) rather than followed. On Unix without waiting: a FIFO
/// put at the name blocks an open for reading until a writer comes, and is
/// then refused by the handle's metadata like any other thing that is not a
/// file. (Windows takes no FIFO at a path `absolute` lets through: its pipes
/// live under `\\.\pipe\`.)
pub fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        o.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    o.open(path)
}

/// Well above any settings file a CLI keeps (a real one is a few KB); a
/// larger one is read as unreadable, as an unparseable one is.
pub const SETTINGS_MAX: u64 = 4 << 20;

/// What a file of a CLI's settings at `path` holds (an account's or a
/// project's, put there by whoever writes that folder), read only where it
/// is a plain file and no further than `max` bytes: None where nothing is
/// there, an error where something else is or the file is larger. A link at
/// the name is followed, as the CLI follows it (a settings file kept with
/// dotfiles is a link), and what it leads to is held to a plain file by the
/// opened handle's own word, so a link earns nothing a file there would not.
/// On Unix the open does not wait: a FIFO at the name, with no writer,
/// would otherwise hold the reading thread for good, and is then refused
/// with any other device. (Windows takes no FIFO at a path; a pipe or a
/// device a link leads to opens without waiting and is refused alike.)
pub fn read_settings_file(path: &Path, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let Some(file) = open_settings_file(path)? else { return Ok(None) };
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(std::io::Error::other(format!("{} is over {max} bytes: not read", path.display())));
    }
    Ok(Some(bytes))
}

/// Open a plain file without waiting on a special file planted in its place.
pub(crate) fn open_settings_file(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    let file = match o.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other(format!("{} is not a plain file: not read", path.display())));
    }
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abs(rel: &str) -> String {
        if cfg!(windows) {
            format!(r"C:\{}", rel.replace('/', r"\"))
        } else {
            format!("/{rel}")
        }
    }

    #[test]
    fn plain_absolute_paths_pass() {
        for p in [abs("p/luna"), abs("p/luna/.claude/worktrees/x"), abs("My Projects/a b")] {
            assert!(absolute(&p).is_ok(), "{p}");
        }
        #[cfg(windows)]
        assert!(absolute(r"\\server\share\p").is_ok());
        // A backslash is no separator on Unix: these are names.
        #[cfg(unix)]
        for p in [r"/home/u/notes\..\draft", r"/home/u/a\.\b", r"/home/u/..\x"] {
            assert!(absolute(p).is_ok(), "{p}");
        }
    }

    /// A share is told by its text, in every spelling Windows reads as one,
    /// and so is its host; a drive letter, a mapped share's too, is none.
    #[test]
    fn a_share_and_its_host_are_told_by_the_text() {
        let shares = [
            (r"\\Host\share\p", "host"),
            ("//host/share/p", "host"),
            (r"\/host/share\p", "host"),
            (r"\\?\UNC\host\share", "host"),
            (r"\\?\unc\Host\share", "host"),
            (r"\\.\UNC\host\share", "host"),
            ("//?/UNC/host/share", "host"),
            ("//./unc/Host/share", "host"),
            // No host named yet: a share all the same.
            (r"\\?\UNC", ""),
            ("//?/UNC", ""),
        ];
        for (s, host) in shares {
            assert_eq!(share_host(s).as_deref(), if cfg!(windows) { Some(host) } else { None }, "{s}");
            #[cfg(windows)]
            assert!(agent_folder(s).is_err(), "{s}");
        }
        for s in [abs("p"), r"Z:\mapped".into(), r"\\?\C:\p".into(), r"\\.\pipe\x".into(), String::new()] {
            assert_eq!(share_host(&s), None, "{s}");
        }
        assert!(agent_folder(&abs("p")).is_ok());
        if cfg!(windows) {
            let why = agent_folder(r"\\host\share").unwrap_err();
            assert!(why.starts_with("a network share") && why.contains("drive letter"), "{why}");
            assert!(foreign_share(r"\\other\share\repo", r"C:\p"), "from a local folder");
            assert!(foreign_share(r"\\other\share\repo", r"\\host\share\p"), "from another host");
            assert!(!foreign_share(r"\\HOST\share\repo", r"\\host\other\p"), "the host already reached");
        }
        assert!(!foreign_share(&abs("repo"), &abs("p")));
    }

    /// A path Luna came to itself is looked at only as a plain absolute path
    /// on no host its origin is not on: every device and verbatim form, the
    /// network through the object namespace among them, a relative path and a
    /// `..` part are none.
    #[test]
    fn a_derived_path_is_looked_at_only_as_a_plain_one() {
        let from = abs("p");
        assert!(derived_ok(&abs("repo"), &from));
        for bad in ["repo".to_string(), abs("p/../repo"), String::new()] {
            assert!(!derived_ok(&bad, &from), "{bad:?}");
        }
        if cfg!(windows) {
            for bad in [
                r"\\?\GLOBALROOT\Device\Mup\host\share\repo",
                r"\\?\GLOBALROOT\Device\HarddiskVolume1\repo",
                r"\\.\UNC\host\share\repo",
                r"\\.\C:\repo",
                r"\\?\C:\repo",
                r"\\?\UNC\host\share\repo",
                r"\??\UNC\host\share\repo",
                "//?/UNC/host/share/repo",
                "//./pipe/repo",
                r"\\other\share\repo",
            ] {
                assert!(!derived_ok(bad, &from), "{bad}");
                assert!(!derived_ok(bad, r"\\host\share\p"), "{bad} from a share");
            }
            assert!(derived_ok(r"\\host\share\repo", r"\\host\share\p"), "the host already reached");
        }
    }

    #[test]
    fn traversal_relative_and_odd_paths_are_refused() {
        let mut bad = vec![
            String::new(),
            "relative/dir".into(),
            "..".into(),
            abs("p/../etc"),
            abs("p/./x"),
            abs("p/.."),
            format!("{}\0x", abs("p")),
            format!("{}\nx", abs("p")),
            "x".repeat(MAX_PATH + 1),
        ];
        if cfg!(windows) {
            bad.extend([r"\\?\C:\p".into(), r"\\.\PhysicalDrive0".into(), r"C:\p\x:stream".into(), r"C:p".into(), r"\p".into()]);
            // std reads these as shares on a host `?` or `.`; Windows, as
            // verbatim and device paths.
            bad.extend([
                "//?/UNC/host/share".into(),
                "//./pipe/x".into(),
                r"\\?\GLOBALROOT\Device\Mup\host\share".into(),
                r"\??\C:\p".into(),
            ]);
        }
        for p in bad {
            assert!(absolute(&p).is_err(), "{p:?} was let through");
        }
    }

    /// A symlink on Unix, a junction on Windows (no privilege needed).
    fn link_dir(link: &Path, target: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success()));
    }

    fn unlink_dir(link: &Path) {
        // Removes the link itself, never what it points at.
        let _ = std::fs::remove_dir(link).or_else(|_| std::fs::remove_file(link));
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    fn scratch(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("luna-boundary-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("accounts").join("anthropic").join("work")).unwrap();
        std::fs::create_dir_all(root.join("elsewhere").join("work")).unwrap();
        root
    }

    #[test]
    fn only_a_listed_account_folder_passes() {
        let root = scratch("listed");
        let accounts = root.join("accounts");
        let anthropic = accounts.join("anthropic");
        std::fs::write(anthropic.join("file"), "").unwrap();

        assert!(account_in(&s(&anthropic.join("work")), &accounts).is_ok());
        let sep = std::path::MAIN_SEPARATOR;
        // Outside the providers' folders, through `..`, a file, one not there,
        // one level too deep, a provider Luna does not know.
        std::fs::create_dir_all(accounts.join("other").join("work")).unwrap();
        for p in [
            s(&root.join("elsewhere").join("work")),
            s(&accounts),
            s(&anthropic),
            format!("{}{sep}..{sep}elsewhere", s(&anthropic.join("work"))),
            s(&anthropic.join("file")),
            s(&anthropic.join("missing")),
            s(&anthropic.join("work").join("deeper")),
            s(&accounts.join("other").join("work")),
        ] {
            assert!(account_in(&p, &accounts).is_err(), "{p} was let through");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_link_in_an_accounts_place_is_refused_with_or_without_a_trailing_separator() {
        let root = scratch("link");
        let accounts = root.join("accounts");
        let link = accounts.join("anthropic").join("linked");
        link_dir(&link, &root.join("elsewhere").join("work"));
        // With the separator, lstat would follow the link to its target.
        for p in [s(&link), format!("{}/", s(&link)), format!("{}{}", s(&link), std::path::MAIN_SEPARATOR)] {
            assert!(account_in(&p, &accounts).is_err(), "{p} was let through");
        }
        // A real account with a trailing separator is refused too.
        assert!(account_in(&format!("{}/", s(&accounts.join("anthropic").join("work"))), &accounts).is_err());
        unlink_dir(&link);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_provider_folder_that_is_a_link_is_refused() {
        // `openai` itself leads elsewhere: an account folder in it passes
        // every check on its own, yet lies outside the root.
        let root = scratch("provider");
        let accounts = root.join("accounts");
        let openai = accounts.join("openai");
        link_dir(&openai, &root.join("elsewhere"));
        let err = account_in(&s(&openai.join("work")), &accounts).unwrap_err();
        assert!(err.contains("link"), "{err}");
        unlink_dir(&openai);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn other_spellings_of_an_account_are_refused() {
        let root = scratch("spelling");
        let accounts = root.join("accounts");
        let anthropic = accounts.join("anthropic");
        let sep = std::path::MAIN_SEPARATOR;
        let tail = format!("{sep}anthropic{sep}work");
        // Windows drops a trailing dot or space and opens the folder itself,
        // and ignores case; elsewhere these name folders that are not there.
        for p in [
            s(&anthropic.join("work.")),
            s(&anthropic.join("work ")),
            s(&anthropic.join("WORK")),
            s(&accounts.join("anthropic.").join("work")),
            format!("{}.{tail}", s(&accounts)),
            format!("{} {tail}", s(&accounts)),
            format!("{}{tail}", s(&root.join("Accounts."))),
        ] {
            assert!(account_in(&p, &accounts).is_err(), "{p} was let through");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn arguments_are_checked_as_they_are_read() {
        assert!(serde_json::from_value::<AbsPath>(serde_json::json!(abs("p"))).is_ok());
        let err = serde_json::from_value::<AbsPath>(serde_json::json!(abs("p/../q"))).unwrap_err().to_string();
        assert!(err.contains("not a usable path"), "{err}");
        let err = serde_json::from_value::<AccountPath>(serde_json::json!(abs("not-an-account"))).unwrap_err().to_string();
        assert!(err.contains("account folder"), "{err}");
        // Empty is none; anything else is held to the type.
        let none = serde_json::from_value::<OrEmpty<AccountPath>>(serde_json::json!("")).unwrap();
        assert_eq!(none.into_string(), "");
        assert!(serde_json::from_value::<OrEmpty<AccountPath>>(serde_json::json!(abs("not-an-account"))).is_err());
        assert!(serde_json::from_value::<OrEmpty<AbsPath>>(serde_json::json!("relative")).is_err());
        assert_eq!(serde_json::from_value::<OrEmpty<AbsPath>>(serde_json::json!(abs("p"))).unwrap().into_string(), abs("p"));
    }

    /// A settings file is read whole up to its cap and not past it; a folder
    /// at its name is no file, and nothing there is none.
    #[test]
    fn a_settings_file_is_read_only_as_a_plain_file_within_its_cap() {
        let root = scratch("settings");
        let file = root.join("settings.json");
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(read_settings_file(&file, 2).unwrap().as_deref(), Some(&b"{}"[..]));
        assert!(read_settings_file(&file, 1).unwrap_err().to_string().contains("over 1 bytes"));
        assert!(read_settings_file(&root.join("elsewhere"), SETTINGS_MAX).is_err(), "a folder");
        assert_eq!(read_settings_file(&root.join("missing.json"), SETTINGS_MAX).unwrap(), None);
        // A link to a plain file is followed, as the CLI follows it; one to
        // a folder is still no file.
        #[cfg(unix)]
        {
            let link = root.join("linked.json");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert_eq!(read_settings_file(&link, SETTINGS_MAX).unwrap().as_deref(), Some(&b"{}"[..]));
            let to_dir = root.join("to-dir.json");
            std::os::unix::fs::symlink(root.join("elsewhere"), &to_dir).unwrap();
            assert!(read_settings_file(&to_dir, SETTINGS_MAX).is_err());
            assert!(read_settings_file(Path::new("/dev/zero"), SETTINGS_MAX).unwrap_err().to_string().contains("not a plain file"));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A FIFO at a settings file's name, with no writer, and a link to one,
    /// are refused at once rather than waited on.
    #[cfg(unix)]
    #[test]
    fn a_fifo_in_a_settings_file_s_place_holds_nothing_up() {
        let root = scratch("settings-fifo");
        let fifo = root.join("settings.json");
        let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let link = root.join("settings.local.json");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let paths = [fifo, link];
        std::thread::spawn(move || {
            let _ = tx.send(paths.iter().map(|p| read_settings_file(p, SETTINGS_MAX).map_err(|e| e.to_string())).collect::<Vec<_>>());
        });
        let read = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("answered without waiting on a FIFO");
        for r in read {
            assert!(r.as_ref().is_err_and(|e| e.contains("not a plain file")), "{r:?}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
