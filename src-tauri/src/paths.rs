#[cfg(windows)]
use crate::secret::acl::{self, Tree};
use std::path::{Path, PathBuf};

/// The folder Luna's data falls back to, in the user's local data folder or
/// the system's temp (`local_dir`, `last_resort_dir`). The Windows
/// uninstaller uses the same fallback (windows/installer.nsi `LOCALDIR`).
pub(crate) const APP_DIR: &str = "rm-luna";

/// The build scripts/test-build.ps1 makes. It runs beside the Luna in use, so it keeps
/// everything — log, attachments, settings, downloaded CLIs — next to its exe
/// in the repo's ignored `test-build/`, and shares none of it.
pub fn is_test() -> bool {
    // build.rs sets the cfg for LUNA_FLAVOR=test; comparing the flavor's
    // text was `"" == "test"` in a release, which clippy refuses.
    cfg!(luna_test)
}

pub(crate) fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// `LOCALAPPDATA\rm-luna` (`Application Support/rm-luna` on macOS): the data dir
/// when the exe's own cannot be. None for the test build, which must not
/// touch the real Luna's.
pub fn local_dir() -> Option<PathBuf> {
    if is_test() {
        return None;
    }
    let base = dirs::data_local_dir().or_else(dirs::cache_dir)?;
    Some(base.join(APP_DIR))
}

static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The window's data dir, handed to the core, which runs from a copy of the
/// exe and would otherwise decide on a folder of its own. Before the first
/// `data_dir`, or it has no effect.
pub fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

/// Where Luna keeps everything of its own: settings, the log, attachments,
/// the WebView's profile, the CLIs it downloads. Beside the exe when that
/// directory is writable — Luna is meant to carry everything on the drive it
/// was installed to, which the installer lets the user choose — and in
/// `local_dir` otherwise, since an app installed into Program Files cannot
/// write there. Never beside the exe on macOS: it sits inside the signed app
/// bundle, which an update replaces whole. Decided once: a directory that
/// flips between the two mid-run would lose track of its own files.
pub fn data_dir() -> PathBuf {
    DATA_DIR
        .get_or_init(|| {
            if let Some(dir) = exe_dir() {
                if is_test() || (!cfg!(target_os = "macos") && writable(&dir)) {
                    return dir;
                }
            }
            local_dir().unwrap_or_else(last_resort_dir)
        })
        .clone()
}

/// The data dir when there is no local data folder (no `HOME` to find one
/// by): the system's temp folder, the one place left. On Windows that is the
/// user's own (`LOCALAPPDATA\Temp`). On Unix it is `/tmp`, shared by every
/// user and predictable, where another could make Luna's folder first and
/// read or plant what Luna keeps there: so it is `rm-luna-<uid>`, made `0700`,
/// and used only if it is a real folder of this user's that nobody else can
/// get into. Otherwise Luna stops with the reason rather than run on a
/// folder someone else holds; a temp folder of one's own is still better
/// than refusing to start where there is no home.
fn last_resort_dir() -> PathBuf {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        let dir = std::env::temp_dir().join(format!("{APP_DIR}-{uid}"));
        if let Err(why) = crate::secret::claim_private(&dir, uid) {
            eprintln!("luna: no data folder: {why}");
            std::process::exit(1);
        }
        dir
    }
    #[cfg(not(unix))]
    std::env::temp_dir().join(APP_DIR)
}

/// What Luna keeps at the top of its data dir, its exe and uninstaller
/// aside: a folder holding only these (and those two) is Luna's own. A file
/// name may also be one being written through a temp file (`<name>.….tmp`).
#[cfg_attr(not(windows), allow(dead_code))]
const OWN_NAMES: &[&str] = &[
    "account-settings-draft.json",
    "account-settings.lock",
    "agents",
    "agents.jsonl",
    "chat-ties.json",
    "claude-cli",
    "claude-config-locks",
    "claude-models-cwd",
    "claude-models.json",
    "codex-cli",
    "core",
    crate::environments::artifact::CACHE,
    crate::environments::DIRECTORY,
    // Kept by 0.19 and no longer written: still Luna's, so a data folder an
    // update leaves it in is Luna's alone as before.
    "handoffs",
    "helpers.json",
    "hooks",
    #[cfg(windows)]
    crate::procs::KEPT_JOBS_DIR,
    "library",
    "library-backups",
    // What the exchange with environments keeps (library/exchange/disk.rs).
    "library-conflicts",
    // 0.19's, taken out at the library's first pass (library/files.rs).
    "library-blobs",
    "library-draft.json",
    // As "library-blobs": 0.20's folder copies, taken out by the library's
    // passes.
    "library-folders",
    // The Library's hooks as the person approved them (library/hooks/store.rs).
    crate::library::HOOKS_DIR,
    "library-state.json",
    "library-state.json.kept",
    "library-state.json.unreadable",
    "library-state.json.lock",
    // As "handoffs" above.
    "library-system.lock",
    "luna.core.run",
    "luna.log",
    "luna.log.1",
    "luna.log.lock",
    "luna.run",
    "luna.window.lock",
    "luna.window.sock",
    "mcp",
    "media",
    // The G-SYNC profile's records and their lock (desktop/gsync.rs).
    "nvidia-profile.json",
    "nvidia-profile.lock",
    "nvidia-setting.json",
    "quota-told.json",
    // Role layers too long for a Codex command line (library/role.rs `Spill`).
    "role-layers",
    // A Claude Code session's folder skills, as a plugin of its own
    // (library/session_plugin.rs).
    "session-skills",
    "settings.json",
    "settings.json.lock",
    // Says that the settings did not read (settings/unread.rs).
    "settings.unread",
    "guest-settings.json",
    // Luna 0.28.x wrote this key for the account template projection.
    TEMPLATE_MARKER,
    // The installer's, beside the exe (windows/installer.nsi). Lowercase:
    // names are compared so.
    "third-party-notices.txt",
    "tied-jobs",
    // What the sessions were stopped for an update with (agents/persist.rs).
    "update-stop.json",
    "updates",
    USED_BY,
    "webview",
    "window",
    "window-state.json",
    "window.json",
];

const TEMPLATE_MARKER: &str = "template-marker.key";

/// In `local_dir`: the folders whose Luna keeps its data there, UTF-16 with a
/// line each. Every copy that cannot write its own folder shares that one, so
/// the uninstaller takes it for its own only where this names its folder and
/// no other (windows/hooks.nsh `un.LunaLocalDataIsOurs`).
const USED_BY: &str = "used-by.txt";

/// Notes this copy in `USED_BY` where its data is in `local_dir`. By the
/// window, as each copy has its own where several may share one core, and once
/// it holds the data folder's single instance, so that no two write at once.
#[cfg(windows)]
pub fn note_local_data_use() {
    let dir = data_dir();
    let Some(exe_dir) = exe_dir().filter(|_| local_dir().is_some_and(|local| local == dir)) else { return };
    // An uninstaller that takes its own copy's line out has the file to itself
    // for that moment.
    let noted = note_use(&dir, &exe_dir).or_else(|_| {
        std::thread::sleep(std::time::Duration::from_secs(1));
        note_use(&dir, &exe_dir)
    });
    if let Err(e) = noted {
        crate::log::warn("app", &format!("could not note in {} that {} keeps its data there: {e}", dir.display(), exe_dir.display()));
    }
}

#[cfg(windows)]
fn note_use(dir: &Path, exe_dir: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    const LINE: u16 = b'\n' as u16;
    let file = dir.join(USED_BY);
    // What a note that does not read said is not known: an empty line stands
    // for it, and with that the note names no one alone.
    let mut noted = match crate::secret::read_private(&file, 64 * 1024) {
        Ok(None) => Vec::new(),
        Ok(Some(bytes)) if bytes.len() % 2 == 0 && bytes.ends_with(&LINE.to_le_bytes()) => {
            bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect()
        }
        Ok(Some(_)) | Err(_) => vec![LINE],
    };
    let before = noted.clone();
    // A copy that is gone would keep the ones that stay from ever being shown
    // to be alone.
    let folder = |line: &[u16]| PathBuf::from(std::ffi::OsString::from_wide(line));
    noted =
        noted.split_inclusive(|&c| c == LINE).filter(|line| !copy_is_gone(&folder(&line[..line.len() - 1]))).flatten().copied().collect();
    if !noted.split(|&c| c == LINE).any(|line| !line.is_empty() && same_folder(&folder(line), exe_dir)) {
        noted.extend(exe_dir.as_os_str().encode_wide().chain([LINE]));
    }
    if noted == before {
        return Ok(());
    }
    crate::secret::write_private_synced(&file, &noted.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>())
}

/// Whether no Luna is in `folder` any more: on a drive that is always there, a
/// folder that is not, or that holds no program (an uninstall may leave it).
/// One that cannot be looked at, or on a stick that may come back, is not
/// taken for gone.
#[cfg(windows)]
fn copy_is_gone(folder: &Path) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_FIXED: u32 = 3;
    let Some(std::path::Component::Prefix(drive)) = folder.components().next() else { return false };
    let root = windows::core::HSTRING::from(format!("{}\\", drive.as_os_str().to_string_lossy()));
    // SAFETY: a string that outlives the call.
    if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED {
        return false;
    }
    match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .map(|e| e.map(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))))
            .all(|program| matches!(program, Ok(false))),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Whether a top-level name in the data dir is Luna's: one of `OWN_NAMES`,
/// one of those being written through a temp file, `exe` or the uninstaller.
#[cfg_attr(not(windows), allow(dead_code))]
fn lunas_own(name: &str, exe: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    #[cfg(windows)]
    if lower.strip_prefix("kept-job-").is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())) {
        return true;
    }
    lower == exe.to_ascii_lowercase()
        || lower == "uninstall.exe"
        || lower.starts_with(".luna-write-probe-")
        || target_editor_draft(&lower)
        || OWN_NAMES.iter().any(|own| lower == *own || (lower.starts_with(&format!("{own}.")) && lower.ends_with(".tmp")))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn target_editor_draft(lower: &str) -> bool {
    ["library-draft-", "account-settings-draft-"].iter().any(|&prefix| {
        lower.strip_prefix(prefix).and_then(|tail| tail.split_once(".json")).is_some_and(|(digest, suffix)| {
            digest.len() == 64
                && digest.bytes().all(|b| b.is_ascii_hexdigit())
                && (suffix.is_empty() || (suffix.starts_with('.') && suffix.ends_with(".tmp")))
        })
    })
}

/// What `protect_data_dir` makes private: the data dir as a whole where it is
/// a folder of Luna's alone, otherwise each of Luna's own things in it, the
/// reason said.
#[cfg_attr(not(windows), allow(dead_code))]
enum Scope {
    Whole,
    Own(Vec<PathBuf>, String),
}

/// The data dir is Luna's alone when it is `local_dir`, which Luna names
/// itself, or an install of Luna's: its exe and uninstaller there, nothing
/// at the top that is not Luna's (`lunas_own`), no drive root, and no link
/// or junction at it or on the way to it. Anything else — a copy run from a
/// shared tools folder, say — keeps everything but Luna's own things as it
/// was: making the whole folder private would take others' files away from
/// them.
#[cfg_attr(not(windows), allow(dead_code))]
fn scope(dir: &Path) -> Scope {
    let own = |why: String| {
        let entries = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect::<Vec<_>>()).unwrap_or_default();
        let items = entries
            .into_iter()
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    OWN_NAMES.iter().any(|own| n.eq_ignore_ascii_case(own))
                        || (n.to_ascii_lowercase().ends_with(".json") && target_editor_draft(&n.to_ascii_lowercase()))
                })
            })
            .collect();
        Scope::Own(items, why)
    };
    if local_dir().is_some_and(|l| same_dir(&l, dir)) {
        #[cfg(windows)]
        if acl::private_directory(dir, true).unwrap_or(false)
            && std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| is_repair_backup(&e.file_name().to_string_lossy())))
        {
            return own("Windows permission repair backups are present".into());
        }
        return Scope::Whole;
    }
    if dir.parent().is_none() {
        return own(format!("{} is the root of a drive", dir.display()));
    }
    if let Some(link) = dir.ancestors().find(|a| std::fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink())) {
        return own(format!("{} is reached through a link or junction", link.display()));
    }
    let exe = std::env::current_exe().ok().and_then(|e| e.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    // The core runs from a copy of the exe (corelink.rs `core_exe`), named
    // for the window's: the exe beside the data is that name.
    let exe = exe.strip_suffix("-core.exe").map(|stem| format!("{stem}.exe")).unwrap_or(exe);
    if !dir.join(&exe).is_file() || !dir.join("uninstall.exe").is_file() {
        return own(format!("{} is not an installed Luna", dir.display()));
    }
    let names: Vec<String> =
        std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    let foreign: Vec<String> = names.into_iter().filter(|n| !lunas_own(n, &exe)).collect();
    if foreign.is_empty() {
        Scope::Whole
    } else {
        own(format!("{} also holds what is not Luna's: {}", dir.display(), foreign.join(", ")))
    }
}

/// The archived log and dated names made by repair-windows-data.ps1. Where
/// the data root is already protected, leave those objects alone.
#[cfg(windows)]
fn is_repair_backup(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name == "luna.log.old" {
        return true;
    }
    let hex = |s: &str, len| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit());
    let (base, suffix) = match name.strip_prefix(".agents-repair-") {
        Some(stage) => ("agents", stage),
        None => match name.split_once(".old-") {
            Some(parts) => parts,
            None => return false,
        },
    };
    let Some((date, id)) = suffix.split_once('-') else { return false };
    matches!(base, "agents" | "claude-cli" | "codex-cli")
        && hex(id, 8)
        && date
            .strip_suffix('z')
            .and_then(|s| s.split_once('t'))
            .is_some_and(|(day, time)| day.len() == 8 && time.len() == 6 && day.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit()))
}

/// Written in the data dir's `core/` once a full pass has verified every
/// target, with the scope it was for; until then each start makes one.
#[cfg(windows)]
const VERIFIED_MARKER: &str = "private-verified";

/// What the last `protect_data_dir` of this run came to: what it found odd,
/// or why it failed.
#[cfg(windows)]
static LAST_PROTECT: std::sync::Mutex<Option<Result<Vec<String>, String>>> = std::sync::Mutex::new(None);

/// Windows: makes the data dir private (secret.rs `acl::protect_tree`), as
/// far as `scope` allows, and checks it held down to the last file. A
/// per-user install keeps everything there, beside the exe, and an install
/// folder outside Program Files takes the ACL of the folder it is in, which
/// on a second drive commonly lets every signed-in user read the sessions'
/// history and replace the exe. The installer protects a folder before it
/// puts anything in (windows/hooks.nsh); this is for a copy installed before
/// that, and for whatever has changed since. Verified at every start, the
/// pass made only where the walk finds something or `VERIFIED_MARKER` is
/// missing (`make_private`). Run as the core starts, by the one that holds
/// `core.lock` (coreproc.rs `hold_data_dir`). Elsewhere nothing to do: Unix has
/// `secret::private_dir`'s folders, and the data dir in the user's home.
pub fn protect_data_dir() -> Result<(), String> {
    #[cfg(windows)]
    {
        let dir = data_dir();
        let (done, label) = match hold(&dir) {
            Ok((held, scope)) => {
                remove_handoff_drafts(&held, &dir);
                pass_over(&held, &dir, scope, keeps_acls(&held))
            }
            Err(e) => (Err(format!("could not make {} private: {e}", dir.display())), String::new()),
        };
        let exposed = provider_storage_problems(&dir);
        let done = if exposed.is_empty() {
            done
        } else {
            let exposed = format!("managed CLI storage still exposed: {}", exposed.join("; "));
            Err(match done {
                Ok(_) => exposed,
                Err(e) => format!("{e}. {exposed}"),
            })
        };
        match &done {
            Ok(Pass::Held) => {}
            Ok(Pass::Done(odd)) => {
                crate::log::info("app", &format!("made {} private to this user, SYSTEM and Administrators ({label})", dir.display()));
                for what in odd {
                    crate::log::warn("app", &format!("data folder: {what}"));
                }
            }
            Err(e) => crate::log::warn(
                "app",
                &format!(
                    "{e}. For the one-time Windows permission repair for {}, see {}/blob/master/docs/user-guide/settings.md#repairing-windows-data-folder-permissions",
                    dir.display(),
                    env!("CARGO_PKG_REPOSITORY")
                ),
            ),
        }
        let result = done.as_ref().map(|_| ()).map_err(String::clone);
        let kept = done.map(|pass| match pass {
            Pass::Held => Vec::new(),
            Pass::Done(odd) => odd,
        });
        *LAST_PROTECT.lock().unwrap_or_else(|e| e.into_inner()) = Some(kept);
        result
    }
    #[cfg(not(windows))]
    Ok(())
}

/// The data dir `dir`, open once for all that is done to it as the core
/// starts, and its scope: whatever `dir` leads to from here on, that is done
/// in this folder, which nobody can move or delete meanwhile. `scope` looks by
/// path: refused where that no longer leads here once it has looked, or where
/// the whole folder is Luna's and a link stands at it.
#[cfg(windows)]
fn hold(dir: &Path) -> std::io::Result<(crate::held::Dir, Scope)> {
    use crate::held::Dir;
    let held = acl::patiently(|| Dir::open_followed(dir))?;
    let scope = scope(dir);
    let now = if matches!(scope, Scope::Whole) { Dir::open_itself(dir)? } else { Dir::open_followed(dir)? };
    if !held.same_directory(&now) {
        return Err(std::io::Error::other("another folder was put in its place"));
    }
    Ok((held, scope))
}

/// Whether the volume `held` is on keeps access lists; one that does not say
/// is taken to.
#[cfg(windows)]
fn keeps_acls(held: &crate::held::Dir) -> bool {
    use crate::desktop::volume;
    volume::final_path(held.handle()).and_then(|path| volume::of(held.handle(), &path)).map_or(true, |on| on.persistent_acls())
}

/// `scope` of the data dir `dir`, open as `held`, made private, and what that
/// was. On a volume that `keeps` no access lists nothing can be: nothing is
/// changed there or gone into, and what is wrong with the first target's own
/// is said once, not again for every file in it.
#[cfg(windows)]
fn pass_over(held: &crate::held::Dir, dir: &Path, scope: Scope, keeps: bool) -> (Result<Pass, String>, String) {
    let (targets, label) = match scope {
        Scope::Whole => (vec![Tree::whole(held, dir)], "whole".to_string()),
        Scope::Own(items, why) => (
            items.iter().filter_map(|p| p.file_name()).map(|name| Tree::inside(held, dir, name)).collect::<Vec<_>>(),
            format!("own: {why}"),
        ),
    };
    if !keeps {
        let wrong = targets.iter().find_map(|t| match t.root_private() {
            Ok(true) => None,
            Ok(false) => Some(format!("still not private: {}: open to others", t.path().display())),
            Err(e) => Some(format!("could not make {} private: {e}", t.path().display())),
        });
        return (wrong.map_or(Ok(Pass::Held), Err), label);
    }
    let done = make_private(held, &targets, &label);
    if done.is_ok() && label == "whole" {
        remove_template_marker(held, dir);
    }
    (done, label)
}

/// The link or junction at `path` or on the way to it.
#[cfg(windows)]
fn link_on_the_way(path: &Path) -> Option<&Path> {
    path.ancestors().find(|a| std::fs::symlink_metadata(a).is_ok_and(|meta| crate::boundary::is_link(&meta)))
}

#[cfg(windows)]
fn remove_template_marker(held: &crate::held::Dir, dir: &Path) {
    if link_on_the_way(dir).is_some() {
        return;
    }
    if let Err(e) = held.remove_single_file(TEMPLATE_MARKER) {
        crate::log::warn("app", &format!("could not remove the obsolete account template key: {e}"));
    }
}

/// The provider's storage may still hold an old, open inherited DACL even
/// when the rest of the privacy pass failed first or accepted inheritance.
#[cfg(windows)]
fn provider_storage_problems(dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    if link_on_the_way(dir).is_some() {
        return problems;
    }
    let mut check = |path: &Path| match acl::private_directory(path, false) {
        Ok(true) => true,
        Ok(false) => {
            problems.push(path.display().to_string());
            false
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            problems.push(format!("{} ({e})", path.display()));
            false
        }
    };
    for name in ["claude-cli", "codex-cli"] {
        let provider = dir.join(name);
        if !check(&provider) {
            continue;
        }
        check(&provider.join("in-use"));
        check(&provider.join("staging"));
        let versions = provider.join("versions");
        if check(&versions) {
            for entry in std::fs::read_dir(versions).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir() || kind.is_symlink()) {
                    check(&entry.path());
                }
            }
        }
    }
    problems
}

/// What `make_private` came to: it held as the last pass left it, or a pass
/// was made now, with what it found odd.
#[cfg(windows)]
enum Pass {
    Held,
    Done(Vec<String>),
}

/// 0.19's handoff drafts folders, `handoffs/<chat>/drafts` (ADR-0030 removed
/// the handoff), gone before the privacy check: Codex's sandbox gave each an
/// access entry of its own, which that check would find at the first start.
/// Nothing writes or reads them since 0.20. Each folder on the way is opened as
/// itself in the one before it and held where it is, and what is removed is
/// what is in that one (`Dir::remove_tree`), so nothing outside `held`, the
/// data dir, goes, whatever is moved or linked there meanwhile. Where a link
/// or junction is at the data dir, above it or on the way down, they are left,
/// said in the log, for the privacy check to name. Luna's copies of the
/// handoffs beside them stay.
#[cfg(windows)]
fn remove_handoff_drafts(held: &crate::held::Dir, dir: &Path) {
    use crate::held::EntryKind;
    let left = |p: &Path, why: &str| {
        crate::log::warn("app", &format!("left 0.19's handoff drafts at {} as they are: {why}", p.display()));
    };
    let at = dir.join("handoffs");
    let handoffs = match held.read_child("handoffs") {
        Ok(Some(handoffs)) => handoffs,
        Ok(None) => return,
        Err(e) => return left(&at, &e.to_string()),
    };
    if let Some(link) = link_on_the_way(dir) {
        return left(&at, &format!("{} is a link or junction", link.display()));
    }
    let chats = match handoffs.entries() {
        Ok(chats) => chats,
        Err(e) => return left(&at, &e.to_string()),
    };
    for (chat, kind) in chats {
        let drafts = at.join(&chat).join("drafts");
        if kind == EntryKind::File {
            continue;
        }
        let gone = match handoffs.read_child(&chat) {
            Ok(Some(chat)) => {
                #[cfg(test)]
                acl::swapped::between(&drafts);
                chat.remove_tree("drafts", None)
            }
            Ok(None) => continue,
            Err(e) => {
                left(&drafts, &e.to_string());
                continue;
            }
        };
        match gone {
            Ok(true) => crate::log::info("app", &format!("removed 0.19's handoff drafts folder {}", drafts.display())),
            Ok(false) => {}
            Err(e) => crate::log::warn("app", &format!("could not remove 0.19's handoff drafts folder {}: {e}", drafts.display())),
        }
    }
}

/// Verifies `targets` down to the last file, every time: the marker only
/// saves the pass that changes things, never the look. A marker can be
/// planted while the folder is open and made the user's by the installer's
/// takeover, and a junction beside it is never gone into by that takeover;
/// only the walk sees it. Where the marker says a pass for `label` held and
/// the walk finds nothing, that is all; otherwise the marker goes, a pass is
/// made (`protect_and_verify`), and the marker is written only after it. The
/// marker is reached from `held`, the data dir, as the targets are.
#[cfg(windows)]
fn make_private(held: &crate::held::Dir, targets: &[Tree], label: &str) -> Result<Pass, String> {
    if marked(held, label) {
        match verify_all(targets) {
            Ok(open) if open.is_empty() => return Ok(Pass::Held),
            Ok(open) => {
                crate::log::warn("app", &format!("data folder was marked private, but: {}; making it private again", the_first(&open)))
            }
            Err(e) => crate::log::warn("app", &format!("{e}; making the data folder private again")),
        }
    }
    if let Ok(Some(core)) = held.read_child("core") {
        let _ = core.remove_single_file(VERIFIED_MARKER);
    }
    let odd = protect_and_verify(targets)?;
    mark(held, label).map_err(|e| format!("could not note the data folder as private: {e}"))?;
    Ok(Pass::Done(odd))
}

/// Whether the marker in `held` says that a pass for `label` held, and is not
/// somebody else's.
#[cfg(windows)]
fn marked(held: &crate::held::Dir, label: &str) -> bool {
    use std::io::Read;
    let Ok(Some(core)) = held.read_child("core") else { return false };
    let Ok(Some(marker)) = core.open_file(VERIFIED_MARKER) else { return false };
    let mut said = Vec::new();
    acl::owner_trusted_by_handle(&marker).unwrap_or(false)
        && marker.take(label.len() as u64 + 1).read_to_end(&mut said).is_ok()
        && said == label.as_bytes()
}

/// Writes the marker for `label`, whole or not at all, in `core/`, which gets
/// a DACL of its own (`secret::private_dir`) that the pass took from it.
#[cfg(windows)]
fn mark(held: &crate::held::Dir, label: &str) -> std::io::Result<()> {
    use std::io::Write;
    // Held where it is, so the name leads to it.
    let core = held.own_child_dir("core")?;
    Tree::inside(held, Path::new(""), "core".as_ref()).protect_root()?;
    let tmp = format!("{VERIFIED_MARKER}.{}.tmp", crate::secret::random_hex(8));
    let mut file = core.create_new(&tmp, true)?;
    let written = file.write_all(label.as_bytes()).and_then(|()| core.rename(&core, &file, &tmp, VERIFIED_MARKER, true));
    if written.is_err() {
        core.remove_file(&file, &tmp);
    }
    written
}

/// What keeps any target from being private, `acl::verify` over each.
#[cfg(windows)]
fn verify_all(targets: &[Tree]) -> Result<Vec<String>, String> {
    let mut open = Vec::new();
    for t in targets {
        open.extend(acl::verify(t).map_err(|e| format!("could not check {}: {e}", t.path().display()))?);
    }
    Ok(open)
}

/// Every target protected, then every one verified: what was odd, or what
/// went wrong or is still open.
#[cfg(windows)]
fn protect_and_verify(targets: &[Tree]) -> Result<Vec<String>, String> {
    let mut odd = Vec::new();
    for t in targets {
        odd.extend(acl::protect_tree(t).map_err(|e| format!("could not make {} private: {e}", t.path().display()))?);
    }
    let open = verify_all(targets)?;
    if open.is_empty() {
        Ok(odd)
    } else {
        Err(format!("still not private: {}", the_first(&open)))
    }
}

/// As many of `open` as a line of the log can bear: a folder an older version
/// left open is so to the last file.
#[cfg(windows)]
fn the_first(open: &[String]) -> String {
    const SAID: usize = 20;
    let said = open[..open.len().min(SAID)].join("; ");
    if open.len() > SAID {
        format!("{said}; and {} more", open.len() - SAID)
    } else {
        said
    }
}

/// `data_dir` for a run that is to leave nothing behind, not even for a moment
/// (`--hooks-left`): by the right to put a file there, with none put.
pub fn data_dir_untouched() -> PathBuf {
    let beside = exe_dir().filter(|dir| is_test() || (!cfg!(target_os = "macos") && takes_files(dir)));
    beside.or_else(local_dir).unwrap_or_else(last_resort_dir)
}

#[cfg(windows)]
fn takes_files(dir: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS};
    let mut open = std::fs::OpenOptions::new();
    open.access_mode(FILE_ADD_FILE.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(dir).is_ok()
}

#[cfg(unix)]
fn takes_files(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(dir) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
    // SAFETY: a C string that outlives the call.
    unsafe { libc::access(dir.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// Whether `dir` takes a file: by making one, under a name nobody knows
/// beforehand and only as a new one (`create_new`, which a file or a link
/// there already refuses), so that nothing of anyone's is opened or emptied.
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".luna-write-probe-{}", crate::secret::random_hex(8)));
    let made = std::fs::File::create_new(&probe).is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

/// Whether two paths name one directory, whatever their spelling: on Windows
/// `LOCALAPPDATA\rm-luna` is `LOCALAPPDATA\RM-Luna`.
pub fn same_dir(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// `same_dir`, or one spelling but for the case and a separator at the end: on a
/// volume that cannot say where a folder is (some RAM disks), only the spelling
/// tells.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    same_spelling(a, b) || same_dir(a, b)
}

/// By code unit but for the case, as NTFS compares names and as the installer
/// does (windows/items.nsh `LunaSameText`).
#[cfg(windows)]
fn same_spelling(a: &Path, b: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
    let units = |p: &Path| {
        let mut units: Vec<u16> = p.as_os_str().encode_wide().map(|c| if c == u16::from(b'/') { u16::from(b'\\') } else { c }).collect();
        while units.len() > 3 && units.ends_with(&[u16::from(b'\\')]) {
            units.pop();
        }
        units
    };
    // SAFETY: both slices outlive the call.
    unsafe { CompareStringOrdinal(&units(a), &units(b), true) == CSTR_EQUAL }
}

#[cfg(not(windows))]
fn same_spelling(a: &Path, b: &Path) -> bool {
    a == b
}

/// What `path_key` leaves between the parts of a path.
pub const KEY_SEP: char = if cfg!(windows) { '\\' } else { '/' };

/// What two spellings of a path compare by where taking them for one place would
/// be the mistake: nothing is deleted on a likeness. Only Windows has them the
/// same in any case and either separator; on Linux `/p/Foo` and `/p/foo` are two
/// folders and a backslash is part of a name. So is macOS taken at its word: APFS
/// is usually case-insensitive but may not be.
pub fn path_key(p: &str) -> String {
    if cfg!(windows) {
        p.replace('/', "\\").trim_end_matches('\\').to_lowercase()
    } else {
        p.trim_end_matches('/').to_string()
    }
}

/// `path_key` for where it is missing a likeness that would be the mistake: a
/// session not recognized as a chat's leaves the chat without it. On
/// macOS the spelling a chat was given and the one its CLI reports differ only
/// where the volume does not care, as it usually does not.
pub fn path_key_loose(p: &str) -> String {
    if cfg!(target_os = "macos") {
        path_key(p).to_lowercase()
    } else {
        path_key(p)
    }
}

/// A session id as the name of a file or folder of its own under the data dir
/// (`hooks/`, `mcp/`, `media/`, a note's name): the one spelling
/// every such path takes. Lowercase letters, digits, `-` and `_` stay as they
/// are, which is every id Luna mints, so the files of a chat keep their names;
/// any other byte becomes `.` and two hex digits. A capital is one of them, so
/// two ids a case-insensitive volume would take for one name stay two, and `.`
/// is one, so no two ids meet in one name. That leaves nothing a file system
/// refuses, Windows' `:` of the login sessions' `login:<provider>:<name>`
/// among it. What Windows reserves (`nul`, `con`, `com1`...) has its first
/// letter written out as well, an empty id is `.~`, and one whose name would
/// run past `ID_NAME_MAX` is cut there and ends on `.~` and a digest of the
/// whole id: no other id is written with a `~`.
pub fn id_file_name(id: &str) -> String {
    use std::fmt::Write;
    if id.is_empty() {
        return ".~".into();
    }
    let mut name = String::with_capacity(id.len());
    for b in id.bytes() {
        if b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_' {
            name.push(char::from(b));
        } else {
            let _ = write!(name, ".{b:02x}");
        }
    }
    let stem = name.split('.').next().unwrap_or_default();
    let reserved = matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        name = format!(".{:02x}{}", name.as_bytes()[0], &name[1..]);
    }
    if name.len() > ID_NAME_MAX {
        use sha2::{Digest, Sha256};
        let digest: String = Sha256::digest(id.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
        name.truncate(ID_NAME_MAX - digest.len() - 2);
        name = format!("{name}.~{digest}");
    }
    name
}

/// How long `id_file_name` lets a name run, room left for an extension: a
/// name of a path has 255 at most on the volumes Luna runs on.
const ID_NAME_MAX: usize = 160;

/// The profile 0.19's WebView window kept in the data dir from 0.6.32 on:
/// its Local Storage held the chats and the layout, which the native window
/// imports once (native/import.rs), and its files keep Chromium's own ACLs
/// (secret.rs). Windows only: elsewhere the WebView kept its profile in its
/// own default place.
#[cfg(windows)]
pub fn webview_dir() -> PathBuf {
    data_dir().join("webview")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The probe is a file of its own, whatever has a name like it there: a
    /// second name of someone's file keeps what it holds.
    #[test]
    fn the_write_probe_empties_nothing_and_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("luna-writable-{}", crate::secret::random_hex(6)));
        let inside = dir.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let theirs = dir.join("theirs");
        std::fs::write(&theirs, "words").unwrap();
        std::fs::hard_link(&theirs, inside.join(format!(".luna-write-probe-{}", std::process::id()))).unwrap();
        assert!(writable(&inside));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "words");
        assert_eq!(std::fs::read_dir(&inside).unwrap().count(), 1, "its own is gone, theirs is left");
        assert!(!writable(&dir.join("not-there")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_asked_whether_it_takes_files_without_one() {
        let dir = std::env::temp_dir().join(format!("luna-takes-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let changed = || std::fs::metadata(&dir).unwrap().modified().unwrap();
        let before = changed();
        assert!(takes_files(&dir));
        assert_eq!((changed(), std::fs::read_dir(&dir).unwrap().count()), (before, 0));
        std::fs::remove_dir(&dir).unwrap();
        assert!(!takes_files(&dir), "not there");
    }

    #[test]
    fn a_session_id_becomes_a_file_name_every_volume_takes_and_no_other_id_shares() {
        // Every id Luna mints is its own name: the files of a chat keep theirs.
        for id in ["cmw8yfdg51", "golden-claude-chat", "dev", "0a1b2c3d-0000-4000-8000-00000000c1a0", "hofg_me"] {
            assert_eq!(id_file_name(id), id);
        }
        assert_eq!(id_file_name("login:claude:gfd"), "login.3aclaude.3agfd");
        let ids: Vec<String> = [
            "login:claude:gfd",
            "login:codex:gfd",
            "login:claude:Work",
            "login:claude:work",
            "login.3aclaude.3agfd",
            "login_claude_gfd",
            "login:claude:gfd ",
            "login:claude:gfd.",
            // An account named in another script.
            "login:claude:\u{440}\u{430}\u{431}\u{43e}\u{442}\u{430}",
            "a/b",
            "a\\b",
            "..",
            ".",
            "",
            ".~",
            "nul",
            "NUL",
            "con.json",
            "com1",
            "lpt9",
            "c",
            "Ab",
            "ab",
        ]
        .into_iter()
        .map(String::from)
        .chain(["x".repeat(400), format!("{}y", "x".repeat(399)), "X".repeat(200)])
        .collect();
        let mut seen = std::collections::HashMap::new();
        for id in &ids {
            let name = id_file_name(id);
            // Nothing Windows, macOS or Linux refuses in a name, nothing a
            // case-insensitive volume would take for another, no `.` or `..`.
            assert!(!name.is_empty() && name.len() <= ID_NAME_MAX, "{id:?}: {name}");
            assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.~".contains(&b)), "{id:?}: {name}");
            assert!(name != "." && name != ".." && !name.ends_with('.'), "{id:?}: {name}");
            let stem = name.split('.').next().unwrap();
            assert!(!["con", "prn", "aux", "nul", "com1", "lpt9"].contains(&stem), "{id:?}: {name} is a device on Windows");
            if let Some(other) = seen.insert(name.clone(), id) {
                panic!("{other:?} and {id:?} both become {name}");
            }
        }
    }

    #[test]
    fn a_path_in_another_case_or_with_other_separators_is_the_same_only_on_windows() {
        assert_eq!(path_key("/p/Foo") == path_key("/p/foo"), cfg!(windows));
        assert_eq!(path_key(r"/p\foo") == path_key("/p/foo"), cfg!(windows));
        assert_eq!(path_key("/p/foo/"), path_key("/p/foo"), "a trailing separator says nothing");
    }

    #[test]
    fn only_lunas_own_names_make_a_folder_lunas() {
        for own in [
            "luna.exe",
            "Uninstall.exe",
            "webview",
            "agents.jsonl",
            "claude-cli",
            "library-conflicts",
            "settings.json.1a2b3c4d.tmp",
            "luna.log.1",
        ] {
            assert!(lunas_own(own, "luna.exe"), "{own}");
        }
        for other in ["notes.txt", "other.exe", "webview2", "settings.json.bak", "agents.jsonl.old", "rm-luna-test.exe"] {
            assert!(!lunas_own(other, "luna.exe"), "{other}");
        }
        assert!(lunas_own(&format!("library-draft-{}.json", "a".repeat(64)), "luna.exe"));
        assert!(!lunas_own("library-draft-office.json", "luna.exe"));
    }

    #[cfg(windows)]
    #[test]
    fn repair_backups_stay_out_of_lunas_own_entries() {
        for name in [
            "claude-cli.old-20261130T112233Z-01234567",
            "agents.old-20261130T112233Z-abcde012",
            ".agents-repair-20261130T112233Z-01234567",
            "luna.log.old",
        ] {
            assert!(is_repair_backup(name), "{name}");
            assert!(!lunas_own(name, "luna.exe"), "{name}");
        }
        assert!(!is_repair_backup("codex-cli.old-backup"));
    }

    #[cfg(windows)]
    #[test]
    fn the_storage_check_finds_exposure_under_an_otherwise_private_provider() {
        let root = data_dir().join(format!("storage-privacy-{}", std::process::id()));
        crate::secret::private_dir(&root).unwrap();
        let versions = root.join("codex-cli").join("versions");
        let version = versions.join("1.0.0");
        std::fs::create_dir_all(&version).unwrap();
        assert!(provider_storage_problems(&root).is_empty());
        let grant = std::process::Command::new("icacls").arg(&version).args(["/grant", "*S-1-5-11:(OI)(CI)M"]).output().unwrap();
        assert!(grant.status.success(), "{}", String::from_utf8_lossy(&grant.stderr));
        assert_eq!(provider_storage_problems(&root), [version.display().to_string()]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The note the uninstaller goes by: a copy names itself once, whatever
    /// the case, a second is added to it, and one that does not read never
    /// comes to name a single folder.
    #[cfg(windows)]
    #[test]
    fn each_copy_notes_itself_once_in_the_shared_data_folder() {
        let dir = data_dir().join(format!("used-by-{}", std::process::id()));
        crate::secret::private_dir(&dir).unwrap();
        let file = dir.join(USED_BY);
        let said = || {
            let units: Vec<u16> = std::fs::read(&file).unwrap().as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
            String::from_utf16(&units).unwrap()
        };
        let (one, two) = (Path::new("Q:\\Apps\\Düna"), Path::new("Q:\\Tools\\Luna"));
        note_use(&dir, one).unwrap();
        note_use(&dir, Path::new("q:\\apps\\DÜNA\\")).unwrap();
        assert_eq!(said(), "Q:\\Apps\\Düna\n");
        note_use(&dir, two).unwrap();
        note_use(&dir, one).unwrap();
        assert_eq!(said(), "Q:\\Apps\\Düna\nQ:\\Tools\\Luna\n");
        // Cut short, or empty: what it said is not known.
        for broken in ["Q:\\Apps", ""] {
            crate::secret::write_private(&file, &broken.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()).unwrap();
            note_use(&dir, two).unwrap();
            assert_eq!(said(), "\nQ:\\Tools\\Luna\n");
        }
        // A copy that is gone, or left only its data, no longer counts; one
        // that still has its program does.
        let copy = |name: &str, file: &str| {
            let folder = dir.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(file), "").unwrap();
            folder
        };
        let (there, left) = (copy("there", "renamed.EXE"), copy("left", "luna.log"));
        std::fs::remove_file(&file).unwrap();
        for folder in [&there, &left, &dir.join("never"), one] {
            note_use(&dir, folder).unwrap();
        }
        assert_eq!(said(), format!("{}\nQ:\\Apps\\Düna\n", there.display()));
        // Two names in German, one name to Windows' language-aware compare.
        assert!(same_folder(Path::new("Q:\\Luna\\"), Path::new("q:/LUNA")));
        for other in ["Q:\\Strasse", "Q:\\Stra\u{df}e2"] {
            assert!(!same_folder(Path::new("Q:\\Stra\u{df}e"), Path::new(other)), "{other}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(include_str!("../windows/hooks.nsh").contains(&format!("!define LUNA_USED_BY \"{USED_BY}\"")));
    }

    /// Every file the installer puts in its folder is Luna's, so that an
    /// install outside `local_dir` is made private whole.
    #[test]
    fn what_the_installer_installs_is_lunas_own() {
        let nsi = include_str!("../windows/installer.nsi");
        let define = |name: &str| {
            let line = nsi.lines().find(|l| l.starts_with(&format!("!define {name} "))).unwrap();
            line.split('"').nth(1).unwrap().to_string()
        };
        let exe = format!("{}.exe", define("MAINBINARYNAME"));
        let installed: Vec<String> = nsi
            .lines()
            .filter_map(|l| l.trim().strip_prefix(r#"File "/oname="#))
            .map(|rest| rest.split('"').next().unwrap().replace("${MAINBINARYNAME}", &define("MAINBINARYNAME")))
            .collect();
        assert!(installed.len() >= 2 && installed.contains(&exe), "{installed:?}");
        for name in installed.iter().chain([&"uninstall.exe".to_string()]) {
            assert!(lunas_own(name, &exe), "{name}");
        }
    }

    /// In the test executables' folder under `test-build/`: what makes a
    /// folder a Luna install that may be made private whole.
    #[cfg(windows)]
    #[test]
    fn a_folder_is_made_private_whole_only_when_it_is_an_install_of_lunas_alone() {
        let exe = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let base = data_dir().join(format!("scope-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let install = base.join("Luna");
        std::fs::create_dir_all(install.join("webview")).unwrap();
        let receipts = install.join(crate::procs::KEPT_JOBS_DIR);
        std::fs::create_dir_all(&receipts).unwrap();
        std::fs::write(receipts.join("0123456789abcdef0123456789abcdef"), "").unwrap();
        for f in [exe.as_str(), "uninstall.exe", "settings.json", "guest-settings.json", "luna.run", TEMPLATE_MARKER] {
            std::fs::write(install.join(f), "").unwrap();
        }
        assert!(matches!(scope(&install), Scope::Whole));
        remove_template_marker(&crate::held::Dir::open_followed(&install).unwrap(), &install);
        assert!(!install.join(TEMPLATE_MARKER).exists());
        std::fs::write(install.join(TEMPLATE_MARKER), [0; 32]).unwrap();
        std::fs::create_dir(install.join(crate::environments::artifact::CACHE)).unwrap();
        assert!(matches!(scope(&install), Scope::Whole), "the environment core cache belongs to the portable install");
        std::fs::write(install.join("notes.txt"), "").unwrap();
        match scope(&install) {
            Scope::Own(items, why) => {
                assert!(why.contains("notes.txt"), "{why}");
                let names: Vec<String> = items.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
                assert!(names.contains(&"webview".to_string()) && names.contains(&"settings.json".to_string()), "{names:?}");
                assert!(!names.iter().any(|n| n == "notes.txt" || n == &exe), "{names:?}");
            }
            Scope::Whole => panic!("a folder with another's file is not Luna's alone"),
        }
        std::fs::remove_file(install.join("notes.txt")).unwrap();
        std::fs::remove_file(install.join("uninstall.exe")).unwrap();
        assert!(matches!(scope(&install), Scope::Own(_, why) if why.contains("not an installed Luna")));
        // Reached through a junction.
        std::fs::write(install.join("uninstall.exe"), "").unwrap();
        let link = base.join("via");
        let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&base).output().unwrap();
        assert!(made.status.success());
        assert!(matches!(scope(&link.join("Luna")), Scope::Own(_, why) if why.contains("link")));
        remove_template_marker(&crate::held::Dir::open_followed(&link.join("Luna")).unwrap(), &link.join("Luna"));
        assert!(install.join(TEMPLATE_MARKER).is_file());
        std::fs::remove_dir(&link).unwrap();
        assert!(matches!(scope(Path::new("C:\\")), Scope::Own(_, why) if why.contains("root of a drive")));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 0.19's handoff drafts folders go at start, Luna's copies of the
    /// handoffs beside them stay, and nothing goes where a junction is on the
    /// way: at the data dir, at `handoffs`, at a chat's folder or at `drafts`.
    #[cfg(windows)]
    #[test]
    fn handoff_drafts_0_19_left_go_and_nothing_through_a_junction() {
        let base = data_dir().join(format!("drafts-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let junction = |link: &Path, to: &Path| {
            let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(link).arg(to).output().unwrap();
            assert!(made.status.success(), "{link:?}");
        };
        // A tree 0.19 would leave: drafts with a file, and Luna's copy beside them.
        let tree = |root: &Path, chat: &str| {
            std::fs::create_dir_all(root.join("handoffs").join(chat).join("drafts")).unwrap();
            std::fs::write(root.join("handoffs").join(chat).join("drafts").join("handoff.md"), "draft").unwrap();
            std::fs::write(root.join("handoffs").join(chat).join("1.md"), "copy").unwrap();
        };
        let open = |root: &Path| crate::held::Dir::open_followed(root).unwrap();
        let drafts_of = |root: &Path, chat: &str| root.join("handoffs").join(chat).join("drafts").join("handoff.md");

        // Plain: its drafts go, the copy stays; a junction at another chat's
        // `drafts` or at a chat's folder is not gone into.
        let root = base.join("root");
        tree(&root, "c1");
        let out_drafts = base.join("out-drafts");
        std::fs::create_dir_all(&out_drafts).unwrap();
        std::fs::write(out_drafts.join("keep.md"), "elsewhere").unwrap();
        std::fs::create_dir_all(root.join("handoffs").join("c2")).unwrap();
        junction(&root.join("handoffs").join("c2").join("drafts"), &out_drafts);
        let out_chat = base.join("out-chat");
        std::fs::create_dir_all(out_chat.join("drafts")).unwrap();
        std::fs::write(out_chat.join("drafts").join("keep.md"), "elsewhere").unwrap();
        junction(&root.join("handoffs").join("c3"), &out_chat);
        remove_handoff_drafts(&open(&root), &root);
        assert!(!drafts_of(&root, "c1").exists(), "its drafts gone");
        assert_eq!(std::fs::read_to_string(root.join("handoffs").join("c1").join("1.md")).unwrap(), "copy", "Luna's copy stays");
        assert!(out_drafts.join("keep.md").exists(), "not through a junction at drafts");
        assert!(out_chat.join("drafts").join("keep.md").exists(), "not through a junction at a chat's folder");

        // A junction at `handoffs`.
        let root2 = base.join("root2");
        std::fs::create_dir_all(&root2).unwrap();
        let out_handoffs = base.join("out-handoffs");
        tree(&out_handoffs, "c1");
        junction(&root2.join("handoffs"), &out_handoffs.join("handoffs"));
        remove_handoff_drafts(&open(&root2), &root2);
        assert!(drafts_of(&out_handoffs, "c1").exists(), "not through a junction at handoffs");

        // A junction at the data dir itself.
        let real = base.join("real");
        tree(&real, "c1");
        let via = base.join("via");
        junction(&via, &real);
        remove_handoff_drafts(&open(&via), &via);
        assert!(drafts_of(&real, "c1").exists(), "not through a junction at the data dir");

        // A junction put in a chat's place once it has been looked at: the
        // chat's folder is held, so it cannot be.
        let (chat, aside, to) = (real.join("handoffs").join("c1"), real.join("aside"), out_chat.clone());
        let swapped = std::rc::Rc::new(std::cell::Cell::new(None));
        let said = swapped.clone();
        acl::swapped::MEANWHILE.set(Some(Box::new(move |_| {
            let moved = std::fs::rename(&chat, &aside).is_ok();
            if moved {
                junction(&chat, &to);
            }
            said.set(Some(moved));
        })));
        remove_handoff_drafts(&open(&real), &real);
        acl::swapped::MEANWHILE.set(None);
        assert_eq!(swapped.get(), Some(false), "tried, and refused");
        assert!(out_chat.join("drafts").join("keep.md").exists(), "nothing elsewhere went");
        assert!(!drafts_of(&real, "c1").exists(), "its own went");

        for link in [root.join("handoffs").join("c2").join("drafts"), root.join("handoffs").join("c3"), root2.join("handoffs"), via] {
            std::fs::remove_dir(&link).unwrap();
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A marker planted while the folder was open, made the user's (as the
    /// installer's takeover would), beside a junction out: the walk still
    /// runs, finds the junction, and the pass made again fails on it, the
    /// marker gone. Without the junction the pass holds, and the next start
    /// only looks. Under `test-build/`, with the walk timed on a tree twice
    /// the real data dir's size (about 1,300 entries, most in the WebView's
    /// profile).
    #[cfg(windows)]
    #[test]
    fn a_planted_marker_does_not_keep_the_walk_from_running() {
        let root = data_dir().join(format!("marker-test-{}", std::process::id()));
        let outside = data_dir().join(format!("marker-out-{}", std::process::id()));
        for d in [&root, &outside] {
            let _ = std::fs::remove_dir_all(d);
        }
        std::fs::create_dir_all(root.join("core")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let marker = root.join("core").join("private-verified");
        std::fs::write(&marker, "whole").unwrap();
        let link = root.join("webview");
        assert!(std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success());
        let held = crate::held::Dir::open_itself(&root).unwrap();
        let targets = [Tree::whole(&held, &root)];

        let failed = make_private(&held, &targets, "whole").err().expect("the junction keeps it from being private");
        assert!(failed.contains("webview") && failed.contains("link"), "{failed}");
        assert!(!marker.exists(), "no marker without a pass that held");
        assert!(make_private(&held, &targets, "whole").is_err(), "and the next start tries again");

        std::fs::remove_dir(&link).unwrap();
        for d in 0..300 {
            let sub = root.join("webview").join(format!("d{}", d / 30)).join(format!("e{d}"));
            std::fs::create_dir_all(&sub).unwrap();
            for f in 0..9 {
                std::fs::write(sub.join(format!("f{f}")), "x").unwrap();
            }
        }
        assert!(matches!(make_private(&held, &targets, "whole"), Ok(Pass::Done(_))));
        assert!(marker.is_file());
        let started = std::time::Instant::now();
        assert!(matches!(make_private(&held, &targets, "whole"), Ok(Pass::Held)), "verified, nothing to do");
        println!("verify of {} entries: {:?}", 300 * 10 + 12, started.elapsed());

        // A file that only inherits, from a folder others may read: what an
        // older version's check let pass under its marker is set right.
        let left = root.join("left.json");
        std::fs::write(outside.join("left.json"), "{}").unwrap();
        acl::set_for_test(&outside.join("left.json"), "D:AI(A;ID;0x1301bf;;;AU)(A;ID;FA;;;SY)").unwrap();
        std::fs::rename(outside.join("left.json"), &left).unwrap();
        assert!(matches!(make_private(&held, &targets, "whole"), Ok(Pass::Done(_))));
        assert!(!acl::dacl_sddl(&left).unwrap().contains(";AU)"));
        assert!(matches!(make_private(&held, &targets, "whole"), Ok(Pass::Held)));
        drop(held);
        for d in [&root, &outside] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A volume without access lists: nothing is set, gone into or marked, and
    /// one line says so. Shown on a folder that does keep them, so that a
    /// change would show.
    #[cfg(windows)]
    #[test]
    fn a_volume_without_access_lists_is_left_as_it_is_and_said_once() {
        let root = data_dir().join(format!("no-acls-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("agents")).unwrap();
        for n in 0..30 {
            std::fs::write(root.join("agents").join(format!("said-{n}.json")), "{}").unwrap();
        }
        let open = "D:P(A;OICI;FA;;;WD)";
        acl::set_for_test(&root, open).unwrap();
        acl::set_for_test(&root.join("agents"), open).unwrap();
        let held = crate::held::Dir::open_itself(&root).unwrap();
        assert!(keeps_acls(&held), "the folder the tests run in is on a volume that keeps them");
        let dacls = || [root.clone(), root.join("agents"), root.join("agents").join("said-7.json")].map(|p| acl::dacl_sddl(&p).unwrap());
        let before = dacls();

        for scope in [Scope::Whole, Scope::Own(vec![root.join("agents")], "a test".into())] {
            let said = pass_over(&held, &root, scope, false).0.err().expect("it is open to others");
            assert!(said.contains("open to others") && !said.contains("said-") && said.lines().count() == 1, "{said}");
        }
        assert_eq!(dacls(), before);
        assert!(!root.join("core").exists(), "and nothing says it held");
        // Where they are kept, the same folder is made private.
        assert!(matches!(pass_over(&held, &root, Scope::Whole, true).0, Ok(Pass::Done(_))));
        assert_ne!(dacls(), before);
        drop(held);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The marker is the held folder's, whatever the path to it leads to by
    /// then.
    #[cfg(windows)]
    #[test]
    fn the_marker_stays_in_the_folder_the_pass_was_given() {
        let at = |name: &str| data_dir().join(format!("marker-{name}-{}", std::process::id()));
        let (way, ours, other) = (at("way"), at("ours"), at("other"));
        let _ = std::fs::remove_dir(&way);
        for d in [&ours, &other] {
            let _ = std::fs::remove_dir_all(d);
            std::fs::create_dir_all(d.join("core")).unwrap();
        }
        let lead_to = |to: &Path| {
            let _ = std::fs::remove_dir(&way);
            let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&way).arg(to).output().unwrap();
            assert!(made.status.success());
        };
        lead_to(&ours);
        let held = crate::held::Dir::open_followed(&way).unwrap();
        lead_to(&other);
        std::fs::write(other.join("core").join(VERIFIED_MARKER), "whole").unwrap();
        let before = acl::dacl_sddl(&other.join("core")).unwrap();

        let targets = [Tree::whole(&held, &way)];
        assert!(matches!(make_private(&held, &targets, "whole"), Ok(Pass::Done(_))), "the other folder's marker is not this one's");
        assert_eq!(std::fs::read_to_string(ours.join("core").join(VERIFIED_MARKER)).unwrap(), "whole");
        assert!(acl::is_private(&ours.join("core")).unwrap());
        assert!(matches!(make_private(&held, &targets, "whole"), Ok(Pass::Held)));
        assert!(matches!(make_private(&held, &targets, "own: another scope"), Ok(Pass::Done(_))));
        let left: Vec<_> = std::fs::read_dir(ours.join("core")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, [VERIFIED_MARKER], "no temp file stays");

        assert_eq!(std::fs::read_to_string(other.join("core").join(VERIFIED_MARKER)).unwrap(), "whole");
        assert_eq!(acl::dacl_sddl(&other.join("core")).unwrap(), before);
        drop(held);
        let _ = std::fs::remove_dir(&way);
        for d in [&ours, &other] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn the_loose_key_takes_case_for_nothing_on_macos_too_and_separators_nowhere_more() {
        assert_eq!(path_key_loose("/p/Foo") == path_key_loose("/p/foo"), cfg!(any(windows, target_os = "macos")));
        assert_eq!(path_key_loose(r"/p\foo") == path_key_loose("/p/foo"), cfg!(windows));
        assert_eq!(path_key_loose("/p/foo/"), path_key_loose("/p/foo"));
    }
}
