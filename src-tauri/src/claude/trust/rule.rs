//! Which marked folder Claude Code takes for the one it starts in, as 2.1.358
//! was seen to decide it on Windows (the table in docs/cli-compatibility.md).
//! It is not Codex's rule (codex/trust.rs).
//!
//! It compares the names letter by letter, the drive's among them, in its own
//! spelling of the start folder: links resolved, forward slashes, the letters
//! as they were given. From there each folder up counts, to the first that
//! holds a `.git` of any kind; then the main checkout of a linked worktree.
//!
//! Where Luna cannot be sure, the answer is `Cover::Unknown`: a person told
//! that Claude Code will ask must be able to rely on it. What is looked at is
//! put there by whoever writes the project, so every folder on the way is
//! checked to be on this machine before anything below it is.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// The names marked trusted in an account's config.
pub(super) struct Marks {
    all: HashSet<String>,
    folded: HashMap<String, Vec<String>>,
}

/// One folder can have several spellings where case does not tell folders
/// apart, and Claude Code asks or not by the one it is started with.
fn folded(name: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

impl Marks {
    pub(super) fn new(names: impl IntoIterator<Item = String>) -> Marks {
        let all: HashSet<String> = names.into_iter().collect();
        let mut by: HashMap<String, Vec<String>> = HashMap::new();
        for name in &all {
            by.entry(folded(name)).or_default().push(name.clone());
        }
        Marks { all, folded: by }
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.all.contains(name)
    }

    /// No mark but one on `name`, if that.
    pub(super) fn none_but(&self, name: &str) -> bool {
        self.all.iter().all(|mark| mark == name)
    }

    /// A mark on `name` in any spelling, `but` aside.
    fn like(&self, name: &str, but: &str) -> bool {
        self.folded.get(&folded(name)).is_some_and(|marks| marks.iter().any(|mark| mark != but))
    }
}

/// What trusts a folder that has no mark of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Cover {
    Through(String),
    No,
    Unknown,
}

/// What `start` is trusted through, any mark of its own aside. `start` is a
/// folder as `real` spells it.
pub(super) fn cover(start: &str, marks: &Marks) -> Cover {
    if marks.none_but(start) {
        return Cover::No;
    }
    let way = way(start);
    if let Some(through) = way.sure.iter().find(|dir| *dir != start && marks.has(dir)) {
        return Cover::Through(through.clone());
    }
    if way.open || way.sure.iter().chain(&way.maybe).any(|dir| marks.like(dir, start)) {
        return Cover::Unknown;
    }
    Cover::No
}

/// The folders whose mark covers a start folder.
#[derive(Default)]
struct Way {
    /// The nearest first.
    sure: Vec<String>,
    /// Those that may.
    maybe: Vec<String>,
    /// Any other folder may.
    open: bool,
}

fn way(start: &str) -> Way {
    let mut way = Way::default();
    for dir in Path::new(start).ancestors().filter_map(Path::to_str) {
        way.sure.push(dir.to_owned());
        match marker(dir) {
            Marker::None => {}
            Marker::Folder => break,
            Marker::File(text) => {
                main_checkout(dir, &text, &mut way);
                break;
            }
            Marker::Unknown => {
                way.open = true;
                break;
            }
        }
    }
    way
}

enum Marker {
    None,
    Folder,
    File(String),
    Unknown,
}

/// The `.git` in `dir`. An empty folder is one, as is a file of any content;
/// a link that leads nowhere is none.
fn marker(dir: &str) -> Marker {
    let mut at = Path::new(dir).join(".git");
    match fs::symlink_metadata(&at) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Marker::None,
        Err(_) => return Marker::Unknown,
        Ok(meta) if meta.file_type().is_symlink() => match normal(&at).map(|at| real(&at)) {
            Some(Place::At(target)) => at = target.into(),
            Some(Place::Gone) => return Marker::None,
            _ => return Marker::Unknown,
        },
        Ok(_) => {}
    }
    match fs::symlink_metadata(&at) {
        Ok(meta) if meta.is_dir() => Marker::Folder,
        Ok(_) => small_file(&at).ok().flatten().map_or(Marker::Unknown, Marker::File),
        Err(_) => Marker::Unknown,
    }
}

/// Adds the main checkout that the `.git` file of the checkout `root` leads
/// to: for sure where git has the worktree registered there.
fn main_checkout(root: &str, text: &str, way: &mut Way) {
    let Some(pointer) = text.trim().strip_prefix("gitdir:") else { return };
    let Some(gitdir) = normal(&Path::new(root).join(pointer.trim())) else {
        way.open = true;
        return;
    };
    // <the repository's own folder>/worktrees/<name>
    let listed = Path::new(&gitdir).parent().filter(|dir| dir.file_name().is_some_and(|name| name == "worktrees"));
    let listed = listed.and_then(Path::parent).and_then(Path::to_str);
    way.maybe.extend(listed.map(checkout_of));
    let at = match real(&gitdir) {
        Place::At(at) => at,
        Place::Gone => return,
        Place::Unknown => {
            way.open = true;
            return;
        }
    };
    let read = |name: &str| small_file(&Path::new(&at).join(name));
    let (common, back) = match (read("commondir"), read("gitdir")) {
        (Ok(None), Ok(_)) => return,
        (Ok(Some(common)), Ok(back)) => (common, back),
        _ => {
            way.open = true;
            return;
        }
    };
    let Some(common) = normal(&Path::new(&gitdir).join(common.trim())) else {
        way.open = true;
        return;
    };
    let main = checkout_of(&common);
    // Claude Code asks in a worktree of a repository made with
    // `--separate-git-dir`, though not in one of a bare one or a submodule.
    if !common.ends_with("/.git") && !matches!(real(&common), Place::At(common) if names_its_checkout(&common)) {
        way.open = true;
    }
    let back = back.and_then(|back| normal(&Path::new(&at).join(back.trim())));
    let back = back.as_deref().and_then(|back| back.strip_suffix("/.git"));
    let registered = back.is_some_and(|back| matches!(real(back), Place::At(back) if on_drive_of(root, &back) == root));
    if registered && !way.open && pointer.starts_with(' ') && listed == Some(common.as_str()) {
        way.sure.push(on_drive_of(root, &main));
    } else {
        way.maybe.push(main);
    }
}

/// Whether the config of the repository `common`, as `real` spells it, says
/// that it is bare or where its checkout is, as a submodule's does.
fn names_its_checkout(common: &str) -> bool {
    let Ok(Some(config)) = small_file(&Path::new(common).join("config")) else { return false };
    let mut core = false;
    config.lines().map(str::trim).any(|line| {
        if line.starts_with('[') {
            core = line.eq_ignore_ascii_case("[core]");
        }
        let (key, value) = line.split_once('=').map_or((line, "true"), |(key, value)| (key.trim(), value.trim()));
        core && (key.eq_ignore_ascii_case("worktree") || key.eq_ignore_ascii_case("bare") && value.eq_ignore_ascii_case("true"))
    })
}

/// Whether git may keep linked worktrees for the checkout or the bare
/// repository `dir`.
pub(super) fn may_have_worktrees(dir: &str) -> bool {
    [".git/worktrees", "worktrees"].iter().any(|kept| real(&format!("{dir}/{kept}")) != Place::Gone)
}

/// The checkout that a repository's own folder belongs to; a bare one is
/// trusted by its own name.
fn checkout_of(common: &str) -> String {
    common.strip_suffix("/.git").unwrap_or(common).to_owned()
}

/// `path` with `root`'s drive letter where the two differ in its case alone,
/// as Claude Code has a worktree's main checkout.
fn on_drive_of(root: &str, path: &str) -> String {
    match (root.get(..2), path.get(..2)) {
        (Some(drive), Some(own)) if cfg!(windows) && drive.ends_with(':') && own.eq_ignore_ascii_case(drive) => {
            format!("{drive}{}", &path[2..])
        }
        _ => path.to_owned(),
    }
}

/// Where a path leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// As Claude Code spells it.
    At(String),
    Gone,
    /// Not looked at, or not to be told: on another machine, a link there, or
    /// a short name of Windows's (`PROGRA~1`), as whose long one Claude Code
    /// may know the folder.
    Unknown,
}

/// More links in a row than any system follows.
const LINKS: usize = 40;

/// The folder `path` leads to. Only links are resolved: a name in another
/// case, or on a drive letter in another, stays as it is written.
pub(super) fn real(path: &str) -> Place {
    let mut path = path.to_owned();
    'links: for _ in 0..LINKS {
        if !here(&path) || shortened(&path) {
            return Place::Unknown;
        }
        let mut dirs: Vec<&Path> = Path::new(&path).ancestors().collect();
        dirs.reverse();
        for dir in dirs {
            match fs::symlink_metadata(dir) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    let Some(next) = led(dir, Path::new(&path)) else { return Place::Unknown };
                    path = next;
                    continue 'links;
                }
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => return Place::Gone,
                Err(_) => return Place::Unknown,
            }
        }
        return Place::At(path);
    }
    Place::Unknown
}

/// Whether a part of `path` can be a short name that Windows gave a long one:
/// up to 8 characters that end in `~` and a number, and an extension.
fn shortened(path: &str) -> bool {
    cfg!(windows)
        && path.split('/').any(|part| {
            let (stem, ext) = part.split_once('.').unwrap_or((part, ""));
            let number = stem.rsplit_once('~').map(|(_, number)| number);
            stem.chars().count() <= 8
                && ext.chars().count() <= 3
                && number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// `path` past the link at `link`, one of its folders.
fn led(link: &Path, path: &Path) -> Option<String> {
    let target = fs::read_link(link).ok()?;
    // A junction's target can come with a prefix before its drive.
    #[cfg(windows)]
    let target = match target.to_str()?.strip_prefix(r"\\?\") {
        Some(plain) if plain.as_bytes().get(1) == Some(&b':') => PathBuf::from(plain),
        Some(_) => return None,
        None => target,
    };
    normal(&link.parent()?.join(target).join(path.strip_prefix(link).ok()?))
}

/// Whether `path` is a plain one on a disk of this machine, told without
/// looking at anything there.
pub(super) fn here(path: &str) -> bool {
    crate::checkout::pane_path(Path::new(path)).is_some()
}

/// `path` with its `.` and `..` parts worked out and Claude Code's slashes;
/// None for one that is not absolute.
pub(super) fn normal(path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    let text = plain.to_str()?;
    Some(if cfg!(windows) { text.replace('\\', "/") } else { text.to_owned() })
}

/// Far above what git writes into the files read here.
const SMALL: u64 = 64 << 10;

/// A file's text, None where there is none. Anything but a plain file is an
/// error, a link included.
fn small_file(path: &Path) -> Result<Option<String>, ()> {
    use std::io::Read;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() => {}
        _ => return Err(()),
    }
    let file = crate::boundary::open_no_follow(path).map_err(drop)?;
    if !file.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= SMALL) {
        return Err(());
    }
    let mut bytes = Vec::new();
    file.take(SMALL).read_to_end(&mut bytes).map_err(drop)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// A new folder for a test, by its long name: a temp folder can be given by a
/// short one, as on GitHub's Windows runners.
#[cfg(test)]
pub(super) fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("luna-claude-{tag}-{}", crate::secret::random_hex(8)));
    fs::create_dir_all(&dir).unwrap();
    let dir = fs::canonicalize(dir).unwrap();
    dir.to_str().and_then(|dir| dir.strip_prefix(r"\\?\")).map_or(dir.clone(), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::link_dir;

    /// Folders in every shape the real CLI was asked about.
    struct Disk {
        root: String,
    }

    impl Disk {
        fn new() -> Disk {
            let dir = temp("rule");
            let Some(Place::At(root)) = normal(&dir).map(|dir| real(&dir)) else { panic!("{}", dir.display()) };
            let disk = Disk { root };
            for dir in ["p/a/b", "p/empty/.git", "p/empty/in", "p/hung", "p/led", "p/m", "repo/.git/hooks", "repo/sub/below", "target"] {
                disk.dir(dir);
            }
            disk.dir("repo/inner/.git");
            for (dir, text) in [("p/junk", "junk".to_owned()), ("p/nowhere", format!("gitdir: {}", disk.at("gone/.git/worktrees/x")))] {
                disk.write(&format!("{dir}/.git"), &text);
            }
            link_dir(&disk.path("p/hung/.git"), &disk.path("gone"));
            link_dir(&disk.path("p/led/.git"), &disk.path("target"));
            link_dir(&disk.path("p/m/j"), &disk.path("p/a"));
            link_dir(&disk.path("again"), &disk.path(""));
            for (name, common) in [
                ("wt", "repo/.git"),
                ("moved", "repo/.git"),
                ("odd", "repo/.git"),
                ("of-bare", "bare.git"),
                ("of-module", "repo/.git/modules/module"),
                ("of-store", "store.d"),
                ("by-link", "again/repo/.git"),
            ] {
                disk.worktree(name, common);
            }
            disk.write("bare.git/config", "[core]\n\tbare = true\n");
            disk.write("repo/.git/modules/module/config", "[core]\n\tbare = false\n\tworktree = ../../../module\n");
            disk.write("store.d/config", "[core]\n\tbare = false\n[remote \"origin\"]\n\tworktree = x\n");
            disk.write("checkout/.git", &format!("gitdir: {}\n", disk.at("store.d")));
            disk.dir("wt/sub");
            disk.write("repo/.git/worktrees/moved/gitdir", &disk.at("before/.git"));
            disk.write("odd/.git", &format!("gitdir:{}", disk.at("repo/.git/worktrees/odd")));
            disk.worktree("relative", "repo/.git");
            disk.write("relative/.git", "gitdir: ../repo/.git/worktrees/relative\n");
            disk.write("planted/.git", &format!("gitdir: {}", disk.at("repo/.git")));
            disk.write("repo/module/.git", "gitdir: ../.git/modules/module\n");
            disk.dir("repo/.git/modules/module");
            disk
        }

        fn at(&self, rel: &str) -> String {
            if rel.is_empty() {
                self.root.clone()
            } else {
                format!("{}/{rel}", self.root)
            }
        }

        fn path(&self, rel: &str) -> PathBuf {
            // `mklink` takes a forward slash for a switch.
            Path::new(&self.at(rel)).components().collect()
        }

        fn dir(&self, rel: &str) {
            fs::create_dir_all(self.path(rel)).unwrap();
        }

        fn write(&self, rel: &str, text: &str) {
            fs::create_dir_all(self.path(rel).parent().unwrap()).unwrap();
            fs::write(self.path(rel), text).unwrap();
        }

        /// As `git worktree add` leaves one.
        fn worktree(&self, name: &str, common: &str) {
            let admin = format!("{common}/worktrees/{name}");
            self.write(&format!("{name}/.git"), &format!("gitdir: {}\n", self.at(&admin)));
            self.write(&format!("{admin}/commondir"), "../..\n");
            self.write(&format!("{admin}/gitdir"), &format!("{}/.git\n", self.at(name)));
        }

        /// What covers a chat started in `start` with one folder marked.
        fn cover(&self, start: &str, mark: &str) -> Cover {
            let Place::At(start) = real(start) else { panic!("{start}") };
            cover(&start, &Marks::new([mark.to_owned()]))
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// The table of docs/cli-compatibility.md: started here, this marked, and
    /// whether Claude Code 2.1.358 went by it.
    const SEEN: &[(&str, &str, bool)] = &[
        // Outside git, any folder above.
        ("p/a", "p", true),
        ("p/a/b", "p", true),
        ("p", "p/a", false),
        // A `.git` of any kind ends it; one that leads nowhere is none.
        ("p/empty", "p", false),
        ("p/empty/in", "p", false),
        ("p/empty/in", "p/empty", true),
        ("p/junk", "p", false),
        ("p/nowhere", "p", false),
        ("p/led", "p", false),
        ("p/hung", "p", true),
        // In a repository, up to its root.
        ("repo/sub/below", "repo", true),
        ("repo/sub/below", "repo/sub", true),
        ("repo/sub", "", false),
        ("repo/inner", "repo", false),
        ("repo/module", "repo", false),
        ("repo/.git/hooks", "repo", true),
        ("repo/.git/hooks", "", false),
        // A linked worktree: its own, then the main checkout.
        ("wt", "repo", true),
        ("wt/sub", "repo", true),
        ("wt/sub", "wt", true),
        ("wt/sub", "repo/sub", false),
        ("wt", "", false),
        ("relative", "repo", true),
        ("of-bare", "bare.git", true),
        ("of-bare", "", false),
        ("of-module", "repo/.git/modules/module", true),
        // The main checkout goes by the name in the `.git` file.
        ("by-link", "again/repo", true),
        ("by-link", "repo", false),
        // Links on the way are resolved, and the names they had count for
        // nothing.
        ("p/m/j", "p", true),
        ("p/m/j", "p/a", true),
        ("p/m/j", "p/m", false),
        ("p/m/j/b", "p/m/j", false),
        ("again/wt", "repo", true),
    ];

    #[test]
    fn a_mark_covers_what_the_real_cli_took_it_to_cover() {
        let disk = Disk::new();
        for &(start, mark, goes_by_it) in SEEN {
            let mark = disk.at(mark);
            let expected =
                if goes_by_it && real(&disk.at(start)) != Place::At(mark.clone()) { Cover::Through(mark.clone()) } else { Cover::No };
            assert_eq!(disk.cover(&disk.at(start), &mark), expected, "{start} with {mark}");
        }
        // The nearest is named.
        let marks = Marks::new([disk.at("repo"), disk.at("repo/sub")]);
        assert_eq!(cover(&disk.at("repo/sub/below"), &marks), Cover::Through(disk.at("repo/sub")));
    }

    /// The CLI asked in each of these. A worktree that git has not registered
    /// as Luna reads it is one Luna does not vouch for.
    #[test]
    fn what_only_looks_like_a_worktree_is_not_known() {
        let disk = Disk::new();
        for start in ["moved", "odd"] {
            assert_eq!(disk.cover(&disk.at(start), &disk.at("repo")), Cover::Unknown, "{start}");
            assert_eq!(disk.cover(&disk.at(start), &disk.at("p")), Cover::No, "{start}");
        }
        assert_eq!(disk.cover(&disk.at("planted"), &disk.at("repo")), Cover::No, "a pointer alone grants nothing");
    }

    /// The CLI asked with either marked.
    #[test]
    fn a_worktree_of_a_repository_kept_elsewhere_is_not_known() {
        let disk = Disk::new();
        for mark in ["store.d", "checkout"] {
            assert_eq!(disk.cover(&disk.at("of-store"), &disk.at(mark)), Cover::Unknown, "{mark}");
        }
        assert_eq!(disk.cover(&disk.at("of-store"), &disk.at("of-store")), Cover::No, "its own mark, and no other");
    }

    /// Not tried on the CLI: a chat in the one name with the other marked may
    /// be asked or not.
    #[cfg(windows)]
    #[test]
    fn a_short_name_of_windows_is_not_known() {
        for short in ["C:/PROGRA~1/app", "C:/x/LONGNA~2.GIT", "C:/x/A~10", "C:/x/\u{c4}\u{d6}\u{dc}\u{c4}\u{d6}\u{dc}~1.\u{c4}\u{d6}\u{dc}"]
        {
            assert_eq!(real(short), Place::Unknown, "{short}");
        }
        for plain in ["C:/x~/app", "C:/x/~1backup", "C:/x/long-name~1", "C:/x/a~1.json5"] {
            assert!(!shortened(plain), "{plain}");
        }
    }

    /// Claude Code keeps `e:` and `E:`, and `App` and `app`, apart, and which
    /// one a chat starts with is the person's: neither covers the other, and
    /// neither is told to ask.
    #[cfg(windows)]
    #[test]
    fn another_spelling_of_a_marked_folder_is_not_known() {
        let disk = Disk::new();
        let drive = |path: String| {
            let letter = &path[..1];
            let other = if letter == letter.to_uppercase() { letter.to_lowercase() } else { letter.to_uppercase() };
            format!("{other}{}", &path[1..])
        };
        for (start, mark) in [("p/a", "p"), ("wt", "repo"), ("p/a", "p/a")] {
            let (start, mark) = (disk.at(start), disk.at(mark));
            assert_eq!(disk.cover(&drive(start.clone()), &mark), Cover::Unknown, "{start} with {mark}");
            assert_eq!(disk.cover(&start, &drive(mark.clone())), Cover::Unknown, "{start} with {mark}");
            if start != mark {
                // The main checkout takes the start folder's drive letter.
                assert_eq!(disk.cover(&drive(start.clone()), &drive(mark.clone())), Cover::Through(drive(mark)));
            }
        }
        assert_eq!(disk.cover(&disk.at("p/a"), &disk.at("P")), Cover::Unknown);
        assert_eq!(disk.cover(&disk.at("P/a"), &disk.at("P")), Cover::Through(disk.at("P")));
        // A link's target brings the letter it was made with.
        assert_eq!(disk.cover(&drive(disk.at("p/m/j")), &disk.at("p/a")), Cover::No, "its own mark");
        assert_eq!(real(&drive(disk.at("p/m/j"))), Place::At(disk.at("p/a")));
    }

    /// A project can hold a link or a pointer to another machine, where a
    /// look would sign in as the person.
    #[test]
    fn what_leads_to_another_machine_is_not_looked_at() {
        let disk = Disk::new();
        let far = if cfg!(windows) { "//host.invalid/share" } else { "/net/host.invalid" };
        assert_eq!(real(far), Place::Unknown);
        disk.write("far/pointer/.git", &format!("gitdir: {far}/.git/worktrees/x"));
        // A worktree's own folder, on this machine, that names the
        // repository's.
        let of = |name: &str, common: &str| {
            disk.write(&format!("far/{name}/.git"), &format!("gitdir: {}", disk.at(&format!("far/admin/worktrees/{name}"))));
            disk.write(&format!("far/admin/worktrees/{name}/commondir"), common);
        };
        of("common", &format!("{far}/x"));
        of("common-by-link", "../../../hop/x");
        disk.dir("far/link");
        let mut starts = vec!["far/pointer", "far/common"];
        for (link, start) in [("far/link/.git", "far/link"), ("far/hop", "far/common-by-link")] {
            #[cfg(windows)]
            let made = std::os::windows::fs::symlink_dir(far.replace('/', "\\"), disk.path(link));
            #[cfg(not(windows))]
            let made = std::os::unix::fs::symlink(far, disk.path(link));
            match made {
                Ok(()) => starts.push(start),
                Err(e) => eprintln!("skipped the link to a share: {e}"),
            }
        }
        // Names that are not looked at either, and that would open here: the
        // config is read only where they are.
        #[cfg(windows)]
        {
            disk.write("far/KEPT~1/config", "[core]\n\tbare = true\n");
            link_dir(&disk.path("far/near"), &disk.path("far/KEPT~1"));
            of("device", &format!("//./{}", disk.at("bare.git")));
            of("near-by-link", "../../../near");
            starts.extend(["far/device", "far/near-by-link"]);
        }
        let before = std::time::Instant::now();
        for start in starts {
            assert_eq!(disk.cover(&disk.at(start), &disk.at("p")), Cover::Unknown, "{start}");
        }
        assert!(before.elapsed() < std::time::Duration::from_secs(1), "a host was looked for");
    }

    #[test]
    fn links_that_go_round_end() {
        let disk = Disk::new();
        disk.dir("one");
        link_dir(&disk.path("round"), &disk.path("one"));
        fs::remove_dir(disk.path("one")).unwrap();
        assert_eq!(real(&disk.at("round")), Place::Gone);
        link_dir(&disk.path("one"), &disk.path("round"));
        assert_eq!(real(&disk.at("round")), Place::Unknown);
    }
}
