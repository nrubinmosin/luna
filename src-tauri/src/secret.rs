//! The secrets Luna mints for this run and the checks against them: the MCP
//! bearer tokens (agents/) and the hook URLs' secrets (hub.rs). The core has
//! none: who may reach it is the OS's to say (peer.rs). Each one is all that
//! keeps another local process off a door on loopback, so it comes from the
//! OS's CSPRNG, never
//! from anything a process on the same machine could reconstruct (time, pid,
//! addresses). The files that hold them are made here too, readable by
//! their owner alone.

use std::io;
use std::path::Path;

/// `bytes` from the OS's CSPRNG, as lowercase hex (twice as many characters).
/// With no randomness to be had the process cannot hand out a door it could
/// keep shut, so it stops rather than mint something weaker.
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the OS gives no randomness");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether a presented secret is the one expected, in time that depends only
/// on their lengths (`subtle`), so a caller timing the answer learns nothing
/// about how much of a guess was right. The lengths are no secret: every one
/// Luna mints is of a fixed size.
pub fn same(presented: &str, expected: &str) -> bool {
    use subtle::ConstantTimeEq;
    presented.as_bytes().ct_eq(expected.as_bytes()).into()
}

/// HMAC-SHA256 (RFC 2104) of `msg` under `key`, as lowercase hex: a secret
/// of its own for each `msg`, which nobody can work out from another's
/// without `key`.
pub fn hmac_hex(key: &[u8], msg: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    // Any key length will do for HMAC; `new_from_slice` cannot fail for it.
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(msg);
    mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// Makes `dir` (and its parents) for files that hold a secret, and leaves it
/// readable by its owner alone, whatever an older Luna made it with. On Unix
/// that is 0700: with umask 022 and a traversable data dir, another OS user
/// could otherwise list it and read what is in it. On Windows it is a DACL of
/// its own, not inherited: the data dir is often the install folder, which
/// takes the ACL of wherever the user put it, and on a second drive that
/// commonly lets every signed-in user change anything (`acl::claim`).
pub fn private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        if let Some(parent) = dir.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
        }
        // SAFETY: geteuid has no preconditions and cannot fail.
        claim_private(dir, unsafe { libc::geteuid() }).map_err(io::Error::other)
    }
    #[cfg(windows)]
    {
        own_dir(dir)?;
        acl::claim(dir)
    }
    #[cfg(not(any(unix, windows)))]
    std::fs::create_dir_all(dir)
}

/// Makes `dir`, a folder of Luna's own in its data folder, where there is
/// none, private from the moment it is there (`make_own_dir`). The data folder
/// may be open to others, where only what is in it as the core starts is made
/// private (paths.rs `scope`): a folder made later would take its access, and
/// so would all that is put in it. What is there already stays as it is, a
/// link to somewhere else included: what an earlier Luna left is the start's to
/// look at.
pub fn own_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match make_own_dir(dir) {
        // Made by another of Luna's in between.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        made => made,
    }
}

/// A new folder at `dir`, made for its owner alone: 0700 on Unix, on Windows
/// the DACL of `private_sddl`, which what is put in it takes over. Fails where
/// something is there already.
pub fn make_own_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(dir)
    }
    #[cfg(windows)]
    return acl::create_dir(dir);
    #[cfg(not(any(unix, windows)))]
    std::fs::create_dir(dir)
}

/// A folder for a test that others can write to, as a data folder that is not
/// Luna's alone: what is made in it plainly is open to them.
#[cfg(test)]
pub(crate) fn open_dir_for_test(name: &str) -> std::path::PathBuf {
    let dir = crate::paths::data_dir().join(format!("open-{name}-{}", random_hex(6)));
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("icacls").arg(&dir).args(["/grant", "*S-1-5-11:(OI)(CI)M"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let plain = dir.join("plain");
    std::fs::create_dir(&plain).unwrap();
    assert!(!is_private_for_test(&plain), "a folder made plainly in {} is open to others", dir.display());
    std::fs::remove_dir(&plain).unwrap();
    dir
}

/// Whether nobody but this user, and on Windows SYSTEM and Administrators, may
/// open what is at `path`.
#[cfg(test)]
pub(crate) fn is_private_for_test(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o077 == 0
    }
    #[cfg(windows)]
    {
        let user = acl::trustee(&acl::user_sid().unwrap()).unwrap();
        sddl_allows_only(&acl::dacl_sddl(path).unwrap(), &user)
    }
}
/// The DACL, as SDDL, of a folder that is this user's, SYSTEM's and
/// Administrators' alone: full control for each, by SID, inherited by what
/// is in it, and nothing from above (`P`). No BUILTIN\Users: the data dir
/// holds what the sessions were told and answered (agents.jsonl), the log,
/// settings, attachments and the WebView's profile, and is the install
/// folder too where the exe's own is writable.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn private_sddl(user: &str) -> String {
    format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
}

/// SYSTEM and Administrators as Windows writes them back, by alias or SID.
#[cfg_attr(not(windows), allow(dead_code))]
const MACHINE_TRUSTEES: [&str; 4] = ["SY", "S-1-5-18", "BA", "S-1-5-32-544"];

/// The ACEs of a DACL in SDDL (`D:<flags>(ace)(ace)…`), each split into its
/// fields (type; flags; rights; object; inherited object; trustee), and the
/// DACL's own flags. None for what is no DACL.
#[cfg_attr(not(windows), allow(dead_code))]
fn sddl_aces(sddl: &str) -> Option<(&str, Vec<Vec<&str>>)> {
    let rest = sddl.strip_prefix("D:")?;
    let at = rest.find('(').unwrap_or(rest.len());
    let (flags, aces) = rest.split_at(at);
    let aces =
        aces.strip_prefix('(').and_then(|a| a.strip_suffix(')')).map(|a| a.split(")(").map(|ace| ace.split(';').collect()).collect());
    Some((flags, aces.unwrap_or_default()))
}

/// Whether `sddl` is protected and lets nobody in but `user`, SYSTEM and
/// Administrators: any allow of another kind or for anyone else, and it is not.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sddl_is_private(sddl: &str, user: &str) -> bool {
    let Some((flags, aces)) = sddl_aces(sddl) else { return false };
    flags.contains('P') && !aces.is_empty() && sddl_allows_only(sddl, user)
}

/// Whether `sddl` lets nobody in but `user`, SYSTEM and Administrators,
/// protected or not: a file in a private folder inherits just those, and
/// one made by `create_private` has them of its own. No DACL at all
/// (`NO_ACCESS_CONTROL`) lets everyone in.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sddl_allows_only(sddl: &str, user: &str) -> bool {
    let Some((flags, aces)) = sddl_aces(sddl) else { return false };
    !flags.contains("NO_ACCESS_CONTROL") && aces.iter().all(|ace| ace_allows_only(ace, user))
}

/// Whether an ACE of `sddl_aces` lets in nobody but `user`, SYSTEM and
/// Administrators.
#[cfg_attr(not(windows), allow(dead_code))]
fn ace_allows_only(ace: &[&str], user: &str) -> bool {
    match ace {
        ["D", ..] => true,
        ["A", _, _, _, _, who] => *who == user || MACHINE_TRUSTEES.contains(who),
        _ => false,
    }
}

/// Whether an ACE of `sddl_aces` came from the folder above.
#[cfg_attr(not(windows), allow(dead_code))]
fn ace_inherited(ace: &[&str]) -> bool {
    ace.get(1).is_some_and(|flags| flags.contains("ID"))
}

/// Whether `sddl` takes something from its parent, and that lets nobody in but
/// `user`, SYSTEM and Administrators. An inherited ACE is what the folder
/// above handed down when it was written, not what that folder has now: one
/// from before the folder was made private, or from the folder a file was
/// moved out of, stays until it is written again. No list at all
/// (`NO_ACCESS_CONTROL`) takes nothing and lets everyone in. What is not
/// inherited is for the caller to look at.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sddl_inherits_private(sddl: &str, user: &str) -> bool {
    sddl_aces(sddl).is_some_and(|(flags, aces)| {
        let inherited: Vec<_> = aces.iter().filter(|ace| ace_inherited(ace)).collect();
        !flags.contains('P') && !inherited.is_empty() && inherited.iter().all(|ace| ace_allows_only(ace, user))
    })
}

/// Whether `sddl` is what Chromium leaves on the WebView's files once it has
/// run: unprotected, so it takes the private folder's ACEs from above, with
/// only these of its own: denies (it keeps its databases' files from being
/// run), and grants to a named capability (`S-1-15-3-1024-…`) of its
/// sandboxed network service, which it adds back at every start. Such a
/// grant lets in only an AppContainer process given that capability, and
/// then only as far as the rest of the DACL lets its user in too; only a
/// process holding WRITE_DAC there, this user's, could have added it. What
/// it takes from above is `sddl_inherits_private`'s.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sddl_is_chromiums(sddl: &str) -> bool {
    sddl_aces(sddl).is_some_and(|(flags, aces)| {
        !flags.contains('P')
            && aces.iter().all(|ace| match ace.as_slice() {
                ace if ace_inherited(ace) => true,
                ["D", ..] => true,
                ["A", _, _, _, _, who] => who.starts_with("S-1-15-3-1024-"),
                _ => false,
            })
    })
}

/// Whether `sddl` takes everything from its parent: not protected, and every
/// ACE inherited (`ID`), whoever those let in (`sddl_inherits_private`). What
/// is not gets reset by `acl::protect_tree`, since an explicit ACE outlives
/// any change to the folder above it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn sddl_inherits_only(sddl: &str) -> bool {
    sddl_aces(sddl).is_some_and(|(flags, aces)| !flags.contains('P') && aces.iter().all(|ace| ace_inherited(ace)))
}

/// Windows' side of `private_dir`, and of the data dir's protection
/// (paths.rs `protect_data_dir`).
#[cfg(windows)]
pub mod acl {
    use crate::held::{self, EntryKind};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use windows::core::{BOOL, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        GetSecurityDescriptorDacl, GetTokenInformation, SetKernelObjectSecurity, TokenOwner, TokenUser, ACL, DACL_SECURITY_INFORMATION,
        OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        TOKEN_INFORMATION_CLASS, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows::Win32::Storage::FileSystem::{FILE_READ_ATTRIBUTES, READ_CONTROL, WRITE_DAC, WRITE_OWNER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// Who may own what is in a private folder: this user, Administrators (an
    /// elevated run's), SYSTEM and TrustedInstaller. Anyone else who owns a
    /// file may rewrite its DACL at will, whatever the folder says.
    fn owner_ok(owner: &str, user: &str) -> bool {
        const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
        owner == user || ["S-1-5-32-544", "S-1-5-18", TRUSTED_INSTALLER].contains(&owner)
    }

    /// Gives `dir` the protected DACL of `super::private_sddl`, through a handle
    /// on the folder itself that also says it is one, no link or junction, and
    /// whose it is (`claim_by_handle`). What is in it takes the change as
    /// Windows hands it down, by name: the folder is held against a rename or
    /// removal until that is done. For a token folder (`private_dir`), whose
    /// files Luna writes itself; a tree that may hold anything is
    /// `protect_tree`'s.
    pub fn claim(dir: &Path) -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let held = std::fs::OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0 | READ_CONTROL.0 | WRITE_DAC.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(dir)?;
        if held::kind(&held)? != EntryKind::Directory {
            return Err(not_a_folder(dir));
        }
        claim_by_handle(&held).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.display())))
    }

    fn not_a_folder(path: &Path) -> io::Error {
        io::Error::other(format!("{} is not a folder (a link or a file is there)", path.display()))
    }

    /// Whether `path` belongs to someone `owner_ok` names.
    pub fn owner_trusted(path: &Path) -> io::Result<bool> {
        Ok(owner_ok(&owner_sid(path)?, &user_sid()?))
    }

    /// The directory's effective grants, including inherited ones.
    pub fn private_directory(path: &Path, protected: bool) -> io::Result<bool> {
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_dir() || crate::boundary::is_link(&meta) {
            return Ok(false);
        }
        let user = user_sid()?;
        let owner = owner_sid(path)?;
        let named = trustee(&user)?;
        let dacl = dacl_sddl(path)?;
        Ok(owner_ok(&owner, &user)
            && if protected { super::sddl_is_private(&dacl, &named) } else { super::sddl_allows_only(&dacl, &named) })
    }

    /// Whether `path`'s own DACL is `super::sddl_is_private`: the root alone,
    /// a quick look for the tests; `verify` is the whole of it.
    #[cfg(test)]
    pub fn is_private(path: &Path) -> io::Result<bool> {
        Ok(super::sddl_is_private(&dacl_sddl(path)?, &trustee(&user_sid()?)?))
    }

    /// What `protect_tree` and `verify` are asked of: a folder held open
    /// (`whole`), or a file or folder right in it (`inside`). It is reached
    /// from that handle alone, each time, so what the path to it leads to
    /// meanwhile is of no matter: a data folder may be reached through a link
    /// which is then made to lead somewhere else. `path` is for what is said
    /// of it, and to know the WebView's folder by.
    pub struct Tree<'a> {
        base: &'a held::Dir,
        name: Vec<u16>,
        path: std::path::PathBuf,
    }

    impl<'a> Tree<'a> {
        /// The folder `base` is open on, which `path` led to.
        pub fn whole(base: &'a held::Dir, path: &Path) -> Tree<'a> {
            Tree { base, name: Vec::new(), path: path.to_path_buf() }
        }

        /// `name` in it.
        pub fn inside(base: &'a held::Dir, path: &Path, name: &std::ffi::OsStr) -> Tree<'a> {
            Tree { base, name: name.encode_wide().collect(), path: path.join(name) }
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        fn place(&self) -> Place<'_> {
            Place { parent: self.base.handle(), name: &self.name }
        }

        /// The folder or file itself, for a change to be made to it: no link,
        /// and owned by someone `owner_ok` names.
        fn root(&self, access: u32, user: &str) -> io::Result<Thing> {
            match self.place().look(access)? {
                Seen::Link => Err(not_a_folder(&self.path)),
                Seen::Thing(it) if !owner_ok(&it.owner, user) => {
                    Err(io::Error::other(format!("{} belongs to someone else ({})", self.path.display(), it.owner)))
                }
                Seen::Thing(it) => Ok(it),
            }
        }

        /// What `protect_tree` would say of it before it goes into it, and
        /// whether its own DACL is a private one: for a volume that keeps
        /// none, where every file would be found open.
        pub fn root_private(&self) -> io::Result<bool> {
            let user = user_sid()?;
            Ok(super::sddl_is_private(&self.root(0, &user)?.dacl, &trustee(&user)?))
        }

        /// Gives the folder a protected DACL of its own, once a pass has been
        /// through it: what is in it has from the data folder what it would
        /// have from this one, so nothing is left to be handed down.
        pub fn protect_root(&self) -> io::Result<()> {
            let user = user_sid()?;
            let it = self.root(WRITE_DAC.0, &user)?;
            if !it.folder {
                return Err(not_a_folder(&self.path));
            }
            set_security(&it.file, &super::private_sddl(&user), PROTECTED)
        }
    }

    /// Something in a tree, by where it is: `name` in the folder `parent` is
    /// open on, or that folder itself where the name is empty. Every open of
    /// it is of the thing itself, never of what a link there leads to.
    struct Place<'a> {
        parent: &'a std::fs::File,
        name: &'a [u16],
    }

    /// What is at a `Place`, all of it read through the one handle it is then
    /// changed through.
    enum Seen {
        /// A link or a junction: not to be changed or gone into.
        Link,
        Thing(Thing),
    }

    struct Thing {
        file: std::fs::File,
        folder: bool,
        owner: String,
        dacl: String,
    }

    impl Place<'_> {
        /// Opened with `access` beside what a look takes.
        fn look(&self, access: u32) -> io::Result<Seen> {
            let open = |access: u32| held::open_itself(self.parent, self.name, access | FILE_READ_ATTRIBUTES.0);
            let file = match open(access | READ_CONTROL.0) {
                // A link is told all the same where its own access list may
                // not be read.
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    let link = open(0).and_then(|file| held::kind(&file)).is_ok_and(|kind| kind == EntryKind::Link);
                    return if link { Ok(Seen::Link) } else { Err(e) };
                }
                file => file?,
            };
            let kind = held::kind(&file)?;
            if kind == EntryKind::Link {
                return Ok(Seen::Link);
            }
            let (owner, dacl) = owner_and_dacl(&file)?;
            Ok(Seen::Thing(Thing { file, folder: kind == EntryKind::Directory, owner, dacl }))
        }
    }

    /// `look` at everything in the folder at `place`, whose path is `at`, and,
    /// where it says so, at everything in that. Each folder is held open while
    /// what is in it is reached through its handle: with `pinned`, for a walk
    /// that changes things, so that it stays where it is until then, and what
    /// is in it with it, as a folder moved out of the tree would be changed
    /// where it went. One somebody else is moving or deleting just then is
    /// passed over and named in `pinned`. What is gone meanwhile is passed
    /// over: a running WebView comes and goes with files.
    fn walk(
        place: &Place,
        at: &Path,
        mut pinned: Option<&mut Vec<String>>,
        look: &mut dyn FnMut(&Place, &Path) -> io::Result<bool>,
    ) -> io::Result<()> {
        let named = |path: &Path, e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
        let listed = patiently(|| held::open_listed(place.parent, place.name, pinned.is_some()));
        let (dir, names) = match (listed, pinned.as_deref_mut()) {
            (Err(e), _) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            (Err(e), Some(left)) if in_use(&e) => {
                left.push(format!("{}: another program is moving or deleting it, left alone", at.display()));
                return Ok(());
            }
            (listed, _) => listed.map_err(|e| named(at, e))?,
        };
        for name in names {
            let path = at.join(std::ffi::OsString::from_wide(&name));
            let place = Place { parent: &dir, name: &name };
            match look(&place, &path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(named(&path, e)),
                Ok(true) => walk(&place, &path, pinned.as_deref_mut(), look)?,
                Ok(false) => {}
            }
        }
        Ok(())
    }

    /// Whether an open was refused for how somebody else has the thing open.
    fn in_use(e: &io::Error) -> bool {
        e.raw_os_error() == Some(windows::Win32::Foundation::ERROR_SHARING_VIOLATION.0 as i32)
    }

    /// `open`, tried again for a moment while somebody else has the thing open
    /// in its way: whoever moves or deletes a folder is soon done.
    pub fn patiently<T>(mut open: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        for _ in 0..10 {
            match open() {
                Err(e) if in_use(&e) => std::thread::sleep(std::time::Duration::from_millis(20)),
                opened => return opened,
            }
        }
        open()
    }

    /// Makes `tree` (a folder or a file) and everything in it private:
    /// everything below set to what it inherits alone, since an explicit ACE
    /// (or a protected DACL) below outlives any change to the root; a file
    /// owned by someone `owner_ok` does not name taken over, since its owner
    /// could open it again; links and junctions left alone and not gone into.
    /// Each owner and DACL is set through a handle on the thing itself which
    /// also said what it is, so on nothing else, whatever is put at its path
    /// meanwhile; and set as it is to be, as nothing is handed down by a set
    /// through a handle. Each folder is held where it is while the pass is in
    /// it (`walk`). The root gets its protected DACL last, so a pass that
    /// fails halfway leaves it as it was and is gone through again; `verify`
    /// says whether one held. What was taken over or left alone is returned,
    /// for the log and Settings' checks: a file taken over may have been
    /// changed by its owner.
    pub fn protect_tree(tree: &Tree) -> io::Result<Vec<String>> {
        let (place, root) = (tree.place(), tree.path());
        let user = user_sid()?;
        let folder = tree.root(0, &user)?.folder;
        let handed = Handed::down_to(&user)?;
        let (mut odd, mut left) = (Vec::new(), Vec::new());
        if folder {
            walk(&place, root, Some(&mut left), &mut |place, path| {
                let done = reset(root, place, path, &user, &handed)?;
                odd.extend(done.odd);
                Ok(done.folder)
            })?;
        }
        set_security(&tree.root(WRITE_DAC.0, &user)?.file, &super::private_sddl(&user), PROTECTED)?;
        if folder {
            // What was made right in the root since it was listed took the
            // access it had then: once more, into what had to be set alone.
            walk(&place, root, Some(&mut left), &mut |place, path| {
                let done = reset(root, place, path, &user, &handed)?;
                Ok(done.folder && done.set)
            })?;
        }
        odd.append(&mut left);
        Ok(odd)
    }

    const PROTECTED: OBJECT_SECURITY_INFORMATION =
        OBJECT_SECURITY_INFORMATION(DACL_SECURITY_INFORMATION.0 | PROTECTED_DACL_SECURITY_INFORMATION.0);
    const INHERITING: OBJECT_SECURITY_INFORMATION =
        OBJECT_SECURITY_INFORMATION(DACL_SECURITY_INFORMATION.0 | UNPROTECTED_DACL_SECURITY_INFORMATION.0);

    /// What `reset` came to.
    #[derive(Default)]
    struct Reset {
        /// A folder, to be gone into.
        folder: bool,
        /// Its DACL was not as it is to be.
        set: bool,
        odd: Option<String>,
    }

    /// What is at `place` (`path`) as `protect_tree` leaves it. A link, or one
    /// put there between two looks, is left alone.
    fn reset(root: &Path, place: &Place, path: &Path, user: &str, handed: &Handed) -> io::Result<Reset> {
        let link = || Reset { odd: Some(format!("{}: a link or junction, left alone", path.display())), ..Default::default() };
        let mut done = Reset::default();
        let Seen::Thing(mut it) = place.look(0)? else { return Ok(link()) };
        if !owner_ok(&it.owner, user) {
            #[cfg(test)]
            swapped::between(path);
            let Seen::Thing(theirs) = place.look(WRITE_OWNER.0)? else { return Ok(link()) };
            set_security(&theirs.file, &format!("O:{user}"), OWNER_SECURITY_INFORMATION)?;
            done.odd = Some(format!("{}: was owned by {}, taken over", path.display(), theirs.owner));
            let Seen::Thing(ours) = place.look(0)? else { return Ok(link()) };
            it = ours;
        }
        let keeps = |dacl: &str| in_webview(root, path) && super::sddl_is_chromiums(dacl);
        done.folder = it.folder;
        if handed.wanted(&it, keeps).is_some() {
            #[cfg(test)]
            swapped::between(path);
            let Seen::Thing(it) = place.look(WRITE_DAC.0)? else { return Ok(link()) };
            // By what this handle shows, not by what the look before did.
            if !owner_ok(&it.owner, user) {
                return Err(io::Error::other(format!("it became {}'s while it was made private", it.owner)));
            }
            if let Some(sddl) = handed.wanted(&it, keeps) {
                set_security(&it.file, &sddl, INHERITING)?;
            }
            (done.folder, done.set) = (it.folder, true);
        }
        Ok(done)
    }

    /// What the private root's DACL (`super::private_sddl`) hands down, as
    /// Windows writes it: the ACEs of a folder and of a file below it.
    struct Handed {
        folder: Vec<String>,
        file: Vec<String>,
    }

    impl Handed {
        fn down_to(user: &str) -> io::Result<Handed> {
            let aces = |flags: &str| {
                let sddl = as_written(&format!("D:(A;{flags};FA;;;{user})(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)"))?;
                let (_, aces) = super::sddl_aces(&sddl).ok_or_else(|| io::Error::other(format!("no DACL in {sddl}")))?;
                Ok::<_, io::Error>(aces.iter().map(|ace| ace.join(";")).collect())
            };
            Ok(Handed { folder: aces("OICIID")?, file: aces("ID")? })
        }

        /// The DACL to give `it`, None where it has it: what is handed down to
        /// it, after its own ACEs where it `keeps` them.
        fn wanted(&self, it: &Thing, keeps: impl Fn(&str) -> bool) -> Option<String> {
            let (flags, now) = super::sddl_aces(&it.dacl).unwrap_or_default();
            let mut want: Vec<String> = Vec::new();
            if now.iter().any(|ace| !super::ace_inherited(ace)) && keeps(&it.dacl) {
                want.extend(now.iter().filter(|ace| !super::ace_inherited(ace)).map(|ace| ace.join(";")));
            }
            want.extend(if it.folder { &self.folder } else { &self.file }.iter().cloned());
            // In whatever order: Windows keeps the one it was given.
            let sorted = |mut aces: Vec<String>| {
                aces.sort_unstable();
                aces
            };
            let as_is = !flags.contains('P') && sorted(now.iter().map(|ace| ace.join(";")).collect()) == sorted(want.clone());
            // `AR` with `AI`: how a DACL is said to be an inheriting one.
            (!as_is).then(|| format!("D:ARAI({})", want.join(")(")))
        }
    }

    /// What keeps `tree` from being private down to the last file: none when
    /// it is. The root's own DACL must be `super::sddl_is_private`; each
    /// thing below must inherit only, and that what lets in nobody else
    /// (`super::sddl_inherits_private`), belong to someone `owner_ok` names
    /// and be no link or junction. Walked as `protect_tree` walks it, but in
    /// nobody's way: a link's target is never taken for what is there.
    pub fn verify(tree: &Tree) -> io::Result<Vec<String>> {
        let (place, root) = (tree.place(), tree.path());
        let user = user_sid()?;
        let named = trustee(&user)?;
        let Seen::Thing(it) = place.look(0)? else { return Ok(vec![format!("{}: a link or junction", root.display())]) };
        let mut problems = Vec::new();
        if !owner_ok(&it.owner, &user) {
            problems.push(format!("{}: owned by {}", root.display(), it.owner));
        }
        if !super::sddl_is_private(&it.dacl, &named) {
            problems.push(format!("{}: open to others", root.display()));
        }
        if it.folder {
            walk(&place, root, None, &mut |place, path| verify_one(root, place, path, &user, &named, &mut problems))?;
        }
        Ok(problems)
    }

    /// `root` is the folder `verify` was asked of; `user` is this user's SID,
    /// for owners; `named` is the same user as a DACL's SDDL names them
    /// (`trustee`). Whether it is a folder, to be gone into.
    fn verify_one(root: &Path, place: &Place, path: &Path, user: &str, named: &str, problems: &mut Vec<String>) -> io::Result<bool> {
        let Seen::Thing(it) = place.look(0)? else {
            problems.push(format!("{}: a link or junction", path.display()));
            return Ok(false);
        };
        if !owner_ok(&it.owner, user) {
            problems.push(format!("{}: owned by {}", path.display(), it.owner));
        }
        // A token folder keeps the private DACL of its own (`private_dir`).
        // The WebView's files may hold what Chromium adds to its own at every
        // start (`super::sddl_is_chromiums`), beside what they inherit.
        if !super::sddl_is_private(&it.dacl, named) {
            if !super::sddl_inherits_only(&it.dacl) && !(in_webview(root, path) && super::sddl_is_chromiums(&it.dacl)) {
                problems.push(format!("{}: has access entries of its own", path.display()));
            } else if !super::sddl_inherits_private(&it.dacl, named) {
                problems.push(format!("{}: open to others by what it inherited", path.display()));
            }
        }
        Ok(it.folder)
    }

    /// Whether `path` is below the WebView's data folder, not that folder
    /// itself: `webview` right in `root`, the data folder where Luna has it
    /// whole, or `root` itself where that is the data folder's `webview`
    /// (paths.rs `webview_dir`) and only Luna's own things are checked
    /// (paths.rs `scope`). A folder of that name anywhere else is no
    /// WebView's. Names are compared as Windows does, whatever their case.
    pub(super) fn in_webview(root: &Path, path: &Path) -> bool {
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let webview = if lower(root) == lower(&crate::paths::webview_dir()) { root.to_path_buf() } else { root.join("webview") };
        let (webview, path) = (lower(&webview), lower(path));
        path.strip_prefix(&webview).is_some_and(|rest| rest.len() > 1 && rest.starts_with(std::path::MAIN_SEPARATOR))
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }

    /// The SID as text (`S-1-5-…`), for a SID the caller keeps alive.
    fn sid_text(sid: PSID) -> io::Result<String> {
        let mut text = PWSTR::null();
        // SAFETY: `sid` is valid for the call; the string it makes is
        // LocalAlloc'd, read here and freed once.
        unsafe {
            ConvertSidToStringSidW(sid, &mut text)?;
            let out = text.to_string();
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
            out.map_err(io::Error::other)
        }
    }

    /// The SID of the user this process runs as.
    pub fn user_sid() -> io::Result<String> {
        // SAFETY: TokenUser fills the buffer with a TOKEN_USER, its SID in it.
        token_sid(TokenUser, |buf| unsafe { (*buf.cast::<TOKEN_USER>()).User.Sid })
    }

    /// The SID that owns what this process makes, the token's default owner:
    /// this user, or Administrators where Windows gives an elevated admin's
    /// new files to the group, as it does for the built-in Administrator
    /// that GitHub's Windows runners run as.
    pub fn maker_sid() -> io::Result<String> {
        // SAFETY: TokenOwner fills the buffer with a TOKEN_OWNER, its SID in it.
        token_sid(TokenOwner, |buf| unsafe { (*buf.cast::<TOKEN_OWNER>()).Owner })
    }

    /// A SID of this process's token: `class` read, `sid` picked from it.
    fn token_sid(class: TOKEN_INFORMATION_CLASS, sid: impl FnOnce(*const u64) -> PSID) -> io::Result<String> {
        let mut token = HANDLE::default();
        // SAFETY: the token is opened for query only, read into a buffer of
        // the size it asks for (u64s, aligned for the struct it holds), and
        // closed; the SID points into the buffer and is read while it lives.
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, class, None, 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let got = GetTokenInformation(token, class, Some(buf.as_mut_ptr().cast()), len, &mut len);
            let _ = CloseHandle(token);
            got?;
            sid_text(sid(buf.as_ptr()))
        }
    }

    /// `sid` as a DACL's SDDL names it. Windows writes a SID it has an alias
    /// for by the alias: the machine's built-in Administrator account (RID
    /// 500), which an admin may well run as and GitHub's Windows runners do,
    /// reads back as `LA`, not as the SID `user_sid` gives. A DACL read back
    /// is matched against this, or a private one would never look private.
    pub fn trustee(sid: &str) -> io::Result<String> {
        let written = as_written(&format!("D:(A;;FA;;;{sid})"))?;
        super::sddl_aces(&written)
            .and_then(|(_, aces)| aces.first().and_then(|ace| ace.get(5)).map(|who| who.to_string()))
            .ok_or_else(|| io::Error::other(format!("no trustee in {written}")))
    }

    /// `sddl` (a DACL) as Windows writes it back once it is set.
    pub(super) fn as_written(sddl: &str) -> io::Result<String> {
        let text: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is made from the string, read and freed once.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
            let out = sd_text(sd);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            out
        }
    }

    /// The DACL of `sd` as SDDL, for a descriptor the caller keeps alive.
    fn sd_text(sd: PSECURITY_DESCRIPTOR) -> io::Result<String> {
        let mut text = PWSTR::null();
        // SAFETY: `sd` is valid for the call; the string it makes is
        // LocalAlloc'd, read here and freed once.
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut text, None)?;
            let out = text.to_string();
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
            out.map_err(io::Error::other)
        }
    }

    /// The SID, as text, that an SDDL alias (`LA`, `BA`…) stands for here.
    #[cfg(test)]
    pub fn sid_of(alias: &str) -> io::Result<String> {
        let text: Vec<u16> = alias.encode_utf16().chain(Some(0)).collect();
        let mut psid = PSID::default();
        // SAFETY: the SID is made from the string, read and freed once.
        unsafe {
            windows::Win32::Security::Authorization::ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &mut psid)?;
            let out = sid_text(psid);
            let _ = LocalFree(Some(HLOCAL(psid.0)));
            out
        }
    }

    /// The SID of the owner of `path`.
    fn owner_sid(path: &Path) -> io::Result<String> {
        let name = wide(path.as_os_str());
        let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
        // SAFETY: `owner` points into `sd`, which is read before it is freed.
        unsafe {
            GetNamedSecurityInfoW(
                PCWSTR(name.as_ptr()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                &mut sd,
            )
            .ok()?;
            let text = sid_text(owner);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            text
        }
    }

    /// CI's elevated token can give new files to Administrators. Fixtures
    /// for an ordinary core's files use the user's own SID.
    #[cfg(test)]
    pub(crate) fn own_for_test(path: &Path) -> io::Result<()> {
        let user = user_sid()?;
        if maker_sid()? != user {
            let (dir, name) = (path.parent().unwrap(), path.file_name().unwrap());
            let dir = held::Dir::open_followed(dir)?;
            let name: Vec<u16> = name.encode_wide().collect();
            set_security(&held::open_itself(dir.handle(), &name, WRITE_OWNER.0)?, &format!("O:{user}"), OWNER_SECURITY_INFORMATION)?;
        }
        Ok(())
    }

    /// Gives what is at `path` the DACL `sddl`, as an inheriting one.
    #[cfg(test)]
    pub(crate) fn set_for_test(path: &Path, sddl: &str) -> io::Result<()> {
        let (dir, name) = (held::Dir::open_followed(path.parent().unwrap())?, path.file_name().unwrap());
        let name: Vec<u16> = name.encode_wide().collect();
        set_security(&held::open_itself(dir.handle(), &name, WRITE_DAC.0)?, sddl, INHERITING)
    }

    /// Sets what `which` names of `sddl` (an owner, a DACL and whether it is
    /// protected) on what `file` is open on, as it is written: nothing is
    /// handed down to what is in a folder.
    fn set_security(file: &std::fs::File, sddl: &str, which: OBJECT_SECURITY_INFORMATION) -> io::Result<()> {
        let text: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is made from the string, handed on while it
        // lives with the File's handle, open through the call, and freed once.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
            let set = SetKernelObjectSecurity(HANDLE(file.as_raw_handle()), which, sd);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            // As the Win32 error it wraps, so its kind is told.
            set.map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
        }
    }

    /// The rights a file of `open_private`'s is opened with: std's own for
    /// `write` or `append`, `FILE_READ_ATTRIBUTES` for what `found` reads
    /// through the handle (its owner and DACL take `READ_CONTROL`, which
    /// `FILE_GENERIC_WRITE` holds), and `WRITE_DAC` for `tighten`, which an
    /// owner always has.
    pub fn write_access(append: bool) -> u32 {
        use windows::Win32::Storage::FileSystem::{FILE_GENERIC_WRITE, FILE_WRITE_DATA};
        let write = if append { FILE_GENERIC_WRITE.0 & !FILE_WRITE_DATA.0 } else { FILE_GENERIC_WRITE.0 };
        write | FILE_READ_ATTRIBUTES.0 | WRITE_DAC.0
    }

    /// A new file at `path` (`CREATE_NEW`), open with `access`
    /// (`write_access`), made with a protected DACL for this user, SYSTEM
    /// and Administrators: set as it is created, never a moment open to what
    /// the folder hands down. A rename in the same volume keeps it.
    pub fn create_new(path: &Path, access: u32) -> io::Result<std::fs::File> {
        use std::os::windows::io::{FromRawHandle, RawHandle};
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        let name = wide(path.as_os_str());
        // A file has nothing to hand down: the folder's ACEs without OICI.
        let made = made_with(&format!("D:P(A;;FA;;;{})(A;;FA;;;SY)(A;;FA;;;BA)", user_sid()?), |attrs| {
            // The share modes std opens with, so others' reads go on as before.
            // A link at `path` is a name taken like any other, never followed.
            // SAFETY: the name and the attributes live through the call.
            unsafe {
                CreateFileW(
                    PCWSTR(name.as_ptr()),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    Some(attrs),
                    CREATE_NEW,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                    None,
                )
            }
        })?;
        // SAFETY: a handle just opened, owned by nothing else: the File closes it.
        Ok(unsafe { std::fs::File::from_raw_handle(made.0 as RawHandle) })
    }

    /// A new folder at `path`, made with `super::private_sddl` as its DACL, as
    /// `create_new` makes a file.
    pub fn create_dir(path: &Path) -> io::Result<()> {
        use windows::Win32::Storage::FileSystem::CreateDirectoryW;
        let name = wide(path.as_os_str());
        // SAFETY: the name and the attributes live through the call.
        made_with(&super::private_sddl(&user_sid()?), |attrs| unsafe { CreateDirectoryW(PCWSTR(name.as_ptr()), Some(attrs)) })
    }

    /// `make`, handed the DACL `sddl` to make something with.
    fn made_with<T>(
        sddl: &str,
        make: impl FnOnce(&windows::Win32::Security::SECURITY_ATTRIBUTES) -> windows::core::Result<T>,
    ) -> io::Result<T> {
        use windows::Win32::Security::SECURITY_ATTRIBUTES;
        let sddl: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is made from the string, lives through `make`,
        // which reads it, and is freed once.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
            let attrs = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: BOOL(0),
            };
            let made = make(&attrs);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            made
        };
        // As the Win32 error it wraps, so its kind is told (AlreadyExists,
        // NotFound) as std's own calls tell it; `open_private` goes by it.
        made.map_err(|e| match e.code().0 as u32 {
            h if h & 0xFFFF_0000 == 0x8007_0000 => io::Error::from_raw_os_error((h & 0xFFFF) as i32),
            _ => io::Error::from(e),
        })
    }

    /// What the file open on `file` is, read through the handle so nothing
    /// can be swapped in between (`super::Found`): foreign if it is a link or
    /// junction (opened as itself, `FILE_FLAG_OPEN_REPARSE_POINT`), a folder,
    /// a second name (a hard link to a file elsewhere) or owned by someone
    /// `owner_ok` does not name; loose if its DACL lets anyone else in, and
    /// foreign then too unless this process could have made it (`judge`).
    pub fn found(file: &std::fs::File) -> io::Result<super::Found> {
        use super::Found;
        use windows::Win32::Storage::FileSystem::{
            FileAttributeTagInfo, GetFileInformationByHandle, GetFileInformationByHandleEx, BY_HANDLE_FILE_INFORMATION,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
        };
        let handle = HANDLE(file.as_raw_handle());
        let user = user_sid()?;
        // SAFETY: the handle is the File's, open through the calls; each
        // buffer is of the size the call is told.
        unsafe {
            let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
            GetFileInformationByHandleEx(handle, FileAttributeTagInfo, (&raw mut tag).cast(), size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32)?;
            if tag.FileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
                return Ok(Found::Foreign("a link, junction or folder".into()));
            }
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            GetFileInformationByHandle(handle, &mut info)?;
            if info.nNumberOfLinks != 1 {
                return Ok(Found::Foreign(format!("{} names (hard links)", info.nNumberOfLinks)));
            }
        }
        let (owner, sddl) = owner_and_dacl(file)?;
        judge(&owner, &sddl, &user, &maker_sid()?)
    }

    /// Who owns what `file` is open on (`READ_CONTROL`), and its DACL as SDDL.
    fn owner_and_dacl(file: &std::fs::File) -> io::Result<(String, String)> {
        let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
        // SAFETY: the handle is the File's, open through the call; `owner`
        // points into `sd`, which is read before it is freed once.
        unsafe {
            GetSecurityInfo(
                HANDLE(file.as_raw_handle()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                Some(&mut sd),
            )
            .ok()?;
            let read = sid_text(owner).and_then(|owner| sd_text(sd).map(|sddl| (owner, sddl)));
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            read
        }
    }

    /// `found`'s verdict on a plain file of one name owned by `owner`, with
    /// the DACL `sddl`, for this user `user`, whose process gives what it
    /// makes to `maker` (`maker_sid`). Administrators, SYSTEM and
    /// TrustedInstaller may own a private file of Luna's, but one open to
    /// others is taken back only if this process could have made it: owned
    /// by this user or by `maker`. An elevated run's maker may be
    /// Administrators, whose files only an elevated admin or SYSTEM can
    /// make, and either can read whatever Luna writes anyway; a run that is
    /// not elevated still moves such a file aside.
    pub(super) fn judge(owner: &str, sddl: &str, user: &str, maker: &str) -> io::Result<super::Found> {
        use super::Found;
        if !owner_ok(owner, user) {
            return Ok(Found::Foreign(format!("owned by {owner}")));
        }
        if super::sddl_allows_only(sddl, &trustee(user)?) {
            return Ok(Found::Private);
        }
        let why = format!("open to others ({sddl})");
        Ok(if owner == user || owner == maker { Found::Loose(why) } else { Found::Foreign(format!("owned by {owner}, {why}")) })
    }

    /// Gives the file open on `file` the protected DACL `create_new` makes
    /// files with, through the handle (`WRITE_DAC`, in `write_access`).
    pub fn tighten(file: &std::fs::File) -> io::Result<()> {
        set_dacl_by_handle(file, &format!("D:P(A;;FA;;;{})(A;;FA;;;SY)(A;;FA;;;BA)", user_sid()?))
    }

    /// The SID of the owner of what `file` is open on, read through the
    /// handle (`READ_CONTROL`).
    pub(crate) fn owner_sid_by_handle(file: &std::fs::File) -> io::Result<String> {
        let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
        // SAFETY: the handle is the File's, open through the call; `owner`
        // points into `sd`, which is read before it is freed once.
        unsafe {
            GetSecurityInfo(
                HANDLE(file.as_raw_handle()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                Some(&mut sd),
            )
            .ok()?;
            let text = sid_text(owner);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            text
        }
    }

    /// Whether what `file` is open on belongs to someone `owner_ok` names,
    /// read through the handle: for a folder held open as itself, which its
    /// path may no longer lead to (desktop/updater.rs `Stage`).
    pub fn owner_trusted_by_handle(file: &std::fs::File) -> io::Result<bool> {
        Ok(owner_ok(&owner_sid_by_handle(file)?, &user_sid()?))
    }

    /// Whether what `file` is open on is owned as `super::own_owner` says,
    /// read through the handle; who owns it, where it is not.
    pub fn owner_own_by_handle(file: &std::fs::File) -> io::Result<Result<(), String>> {
        let owner = owner_sid_by_handle(file)?;
        Ok(if super::own_owner(&owner, &user_sid()?) { Ok(()) } else { Err(format!("owned by {owner}")) })
    }

    /// `claim` through a handle on the folder (`READ_CONTROL`, `WRITE_DAC`),
    /// for one opened relative to another and never by its path: its owner
    /// one `owner_ok` names, then the protected DACL of `super::private_sddl`.
    /// The caller has held it to a folder, no link.
    pub fn claim_by_handle(dir: &std::fs::File) -> io::Result<()> {
        let user = user_sid()?;
        let owner = owner_sid_by_handle(dir)?;
        if !owner_ok(&owner, &user) {
            return Err(io::Error::other(format!("it belongs to someone else ({owner})")));
        }
        set_dacl_by_handle(dir, &super::private_sddl(&user))
    }

    /// Writes `sddl`'s DACL, protected, on what `file` is open on, through
    /// its handle (`WRITE_DAC`).
    fn set_dacl_by_handle(file: &std::fs::File, sddl: &str) -> io::Result<()> {
        use windows::Win32::Security::Authorization::SetSecurityInfo;
        let sddl: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is made from the string, its DACL read out of
        // it and handed on with the File's handle, open through the call, while
        // it lives, and freed once.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)?;
            let (mut present, mut defaulted, mut dacl) = (BOOL::default(), BOOL::default(), std::ptr::null_mut::<ACL>());
            let set = GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted).map_err(io::Error::from).and_then(|()| {
                SetSecurityInfo(
                    HANDLE(file.as_raw_handle()),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    None,
                    None,
                    Some(dacl.cast_const()),
                    None,
                )
                .ok()
                .map_err(io::Error::from)
            });
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            set
        }
    }

    /// `path`'s DACL as SDDL.
    pub fn dacl_sddl(path: &Path) -> io::Result<String> {
        let name = wide(path.as_os_str());
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: as in `owner_sid`; the string is freed once it is read.
        unsafe {
            GetNamedSecurityInfoW(PCWSTR(name.as_ptr()), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, None, None, &mut sd)
                .ok()?;
            let out = sd_text(sd);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            out
        }
    }

    pub(crate) fn file_dacl(file: &std::fs::File) -> io::Result<Option<String>> {
        let path = crate::desktop::volume::final_path(file)?;
        if !crate::desktop::volume::of(file, &path)?.persistent_acls() {
            return Ok(None);
        }
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the live READ_CONTROL handle and output pointer. Only
        // the descriptor is allocated. Free it after reading its text.
        unsafe {
            GetSecurityInfo(HANDLE(file.as_raw_handle()), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, None, None, Some(&mut sd))
                .ok()?;
            let result = sd_text(sd);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            result.map(Some)
        }
    }

    /// Copies the DACL of a held file to its empty replacement before any
    /// text is written. Both handles refer to plain files in the same folder.
    pub(crate) fn copy_dacl(source: &std::fs::File, replacement: &std::fs::File) -> io::Result<()> {
        use windows::Win32::Security::Authorization::SetSecurityInfo;
        use windows::Win32::Security::{GetSecurityDescriptorControl, SE_DACL_PROTECTED};

        let path = crate::desktop::volume::final_path(source)?;
        if !crate::desktop::volume::of(source, &path)?.persistent_acls() {
            return Ok(());
        }
        let (mut dacl, mut sd) = (std::ptr::null_mut::<ACL>(), PSECURITY_DESCRIPTOR::default());
        // SAFETY: the source has READ_CONTROL and the replacement WRITE_DAC.
        // GetSecurityInfo's DACL points into the descriptor, which stays
        // alive through the copy and is then freed once.
        unsafe {
            GetSecurityInfo(
                HANDLE(source.as_raw_handle()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                Some(&mut sd),
            )
            .ok()?;
            let (mut control, mut revision) = (0, 0);
            let result = GetSecurityDescriptorControl(sd, &mut control, &mut revision).and_then(|()| {
                let inherit = if control & SE_DACL_PROTECTED.0 != 0 {
                    PROTECTED_DACL_SECURITY_INFORMATION
                } else {
                    UNPROTECTED_DACL_SECURITY_INFORMATION
                };
                SetSecurityInfo(
                    HANDLE(replacement.as_raw_handle()),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | inherit,
                    None,
                    None,
                    Some(dacl.cast_const()),
                    None,
                )
                .ok()
            });
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            result.map_err(io::Error::from)
        }
    }

    /// What a test has happen between a look at a path and the open its
    /// change goes through.
    #[cfg(test)]
    pub(crate) mod swapped {
        use std::path::Path;
        type Act = Box<dyn FnMut(&Path)>;
        thread_local! {
            pub static MEANWHILE: std::cell::RefCell<Option<Act>> = const { std::cell::RefCell::new(None) };
        }
        pub(crate) fn between(path: &Path) {
            let act = MEANWHILE.with_borrow_mut(Option::take);
            if let Some(mut act) = act {
                act(path);
                MEANWHILE.set(Some(act));
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn has_unix_acl(file: &std::fs::File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    for name in [c"system.posix_acl_access", c"system.posix_acl_default"] {
        // SAFETY: a live descriptor and a NUL-terminated name. A null
        // value and zero length request only the extended attribute size.
        let size = unsafe { libc::fgetxattr(file.as_raw_fd(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if size >= 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::ENODATA | libc::ENOTSUP)) {
            return Err(error);
        }
    }
    Ok(false)
}

#[cfg(target_os = "macos")]
pub(crate) fn has_unix_acl(file: &std::fs::File) -> io::Result<bool> {
    use std::ffi::c_void;
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, id: libc::c_int, entry: *mut *mut c_void) -> libc::c_int;
        fn acl_free(acl: *mut c_void) -> libc::c_int;
    }
    // Darwin sys/acl.h: ACL_TYPE_EXTENDED and ACL_FIRST_ENTRY.
    // SAFETY: the descriptor is live. A returned ACL is owned here.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTSUP) => Ok(false),
            _ => Err(error),
        };
    }
    let mut entry = std::ptr::null_mut();
    // SAFETY: the ACL is live through lookup and is freed once afterwards.
    let result = unsafe { acl_get_entry(acl, 0, &mut entry) };
    let error = io::Error::last_os_error();
    unsafe { acl_free(acl) };
    if result == 0 {
        Ok(true)
    } else if error.raw_os_error() == Some(libc::EINVAL) {
        Ok(false)
    } else {
        Err(error)
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub(crate) fn has_unix_acl(_: &std::fs::File) -> io::Result<bool> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Cannot verify the settings file's ACL on this platform"))
}

/// Makes `dir` `0700` if it is not there, and checks that it is a folder
/// (not a link, which a chmod would follow out to wherever it points) owned
/// by `uid` with no access for anyone else: one this user made before is
/// tightened, one someone else made is refused, since its owner could open
/// it again at will.
#[cfg(unix)]
pub fn claim_private(dir: &Path, uid: u32) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("cannot create {}: {e}", dir.display())),
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    if !meta.file_type().is_dir() {
        return Err(format!("{} is not a folder (a link or a file is there)", dir.display()));
    }
    if meta.uid() != uid {
        return Err(format!("{} belongs to another user (uid {})", dir.display(), meta.uid()));
    }
    if meta.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot make {} private: {e}", dir.display()))?;
    }
    Ok(())
}

/// A new file at `path`, private from the moment it exists: owner-only on
/// Unix (0600), whatever the umask; on Windows made with a protected DACL of
/// this user's, SYSTEM's and Administrators' (`acl::create_new`), whatever
/// the folder would have it inherit. A data dir that is not Luna's alone has
/// only Luna's own things made private, and only those there as it starts
/// (paths.rs `scope`): a file made later in the open folder would take its
/// ACL. Fails if `path` is there already, so a file planted ahead of it is
/// never written into.
pub fn create_private(path: &Path) -> io::Result<std::fs::File> {
    create(path, false, false)
}

/// `create_private`, open for reading as well: for a file read back through
/// the handle it was made with, so that nothing put at its name meanwhile is
/// read in its place. Only the Unix shutdown path keeps one (power/machine.rs
/// `stderr_file`); Windows asks for nothing of the kind.
#[cfg(not(windows))]
pub fn create_private_rw(path: &Path) -> io::Result<std::fs::File> {
    create(path, false, true)
}

/// `create_private`, open for appending where `append` says so, and for
/// reading too where `read` does.
fn create(path: &Path, append: bool, read: bool) -> io::Result<std::fs::File> {
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::FILE_GENERIC_READ;
        let access = acl::write_access(append) | if read { FILE_GENERIC_READ.0 } else { 0 };
        acl::create_new(path, access)
    }
    #[cfg(not(windows))]
    {
        let mut options = std::fs::OpenOptions::new();
        if append {
            options.append(true);
        } else {
            options.write(true);
        }
        options.read(read);
        options.create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)
    }
}

/// `path` open for writing in place, for a file held as a lock: one there
/// already is used only if it is this user's alone, else it is moved aside
/// and a private one made (`open_or_make`).
pub fn open_private(path: &Path) -> io::Result<std::fs::File> {
    open_or_make(path, false)
}

/// `path` open for appending (a log), as `open_private` opens it.
pub fn append_private(path: &Path) -> io::Result<std::fs::File> {
    open_or_make(path, true)
}

/// How often a file that is not this user's alone is moved aside before
/// `open_or_make` gives up: someone putting one back each time is not
/// outlasted, only refused.
const ASIDE_TRIES: usize = 3;

/// A file written in place in a folder others may write to (a data dir that
/// is not Luna's alone, paths.rs `scope`), where one may be there before Luna
/// makes it, or put there between a log's rotation and its next line. What
/// is open is read through the handle (`found`): a plain file of one name,
/// this user's, which nobody else may open, is used as it is; one this user
/// owns that others may open (as an older Luna left its files) is made
/// private through the same handle and used, since nobody else can make a
/// file this user owns, so what is in it is Luna's (on Windows, nor one owned
/// as this process makes its files, `acl::judge`). Anything else is moved
/// aside under a name of its own (`set_aside`), as anyone who could make it
/// could keep a handle and read every later line, and a new one made with
/// `create`, whose handle is the one returned, never reopened by name: the
/// data stays where it was moved for whoever looks, and Luna goes on writing.
fn open_or_make(path: &Path, append: bool) -> io::Result<std::fs::File> {
    for _ in 0..ASIDE_TRIES {
        let why = match open_existing(path, append) {
            Ok(file) => match found(&file)? {
                Found::Private => return Ok(file),
                Found::Loose(why) => {
                    tighten(&file)
                        .map_err(|e| io::Error::new(e.kind(), format!("{} ({why}) could not be made private: {e}", path.display())))?;
                    note(format!("{} was open to others ({why}): made private", path.display()));
                    return Ok(file);
                }
                Found::Foreign(why) => why,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => match create(path, append, false) {
                // Made by someone else in between: looked at like any other.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                made => return made,
            },
            Err(e) if in_the_way(&e) => e.to_string(),
            Err(e) => return Err(e),
        };
        set_aside(path, &why)?;
    }
    Err(io::Error::other(format!("{} was put back each time it was moved aside", path.display())))
}

/// `path` as it is, opened without following a link at it: on Windows the
/// link itself (`FILE_FLAG_OPEN_REPARSE_POINT`), which `found` sees for
/// what it is; on Unix `O_NOFOLLOW` refuses one (`in_the_way`), and
/// `O_NONBLOCK` keeps a FIFO from holding the open until someone reads it.
fn open_existing(path: &Path, append: bool) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    if append {
        options.append(true);
    } else {
        options.write(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.access_mode(acl::write_access(append)).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options.open(path)
}

/// An open refused for what is at the path rather than for the folder or
/// the disk: a file someone else's that this user may not write, a link
/// (Unix's `O_NOFOLLOW`), a FIFO nobody reads. Moved aside like any other
/// untrusted file (a folder is not, `set_aside`).
fn in_the_way(e: &io::Error) -> bool {
    #[cfg(unix)]
    {
        if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENXIO)) {
            return true;
        }
    }
    e.kind() == io::ErrorKind::PermissionDenied
}

/// What a file open in place turned out to be (`open_or_make`).
pub enum Found {
    /// A plain file of one name, of a trusted owner, nobody else may open.
    Private,
    /// The same, of this user's own making, but open to others: made private.
    Loose(String),
    /// Anything else: moved aside.
    Foreign(String),
}

/// What the file open on `file` is, read through its handle.
fn found(file: &std::fs::File) -> io::Result<Found> {
    #[cfg(windows)]
    {
        acl::found(file)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        Ok(if !meta.file_type().is_file() {
            Found::Foreign("not a plain file".into())
        } else if meta.uid() != uid {
            Found::Foreign(format!("owned by uid {}", meta.uid()))
        } else if meta.nlink() != 1 {
            Found::Foreign(format!("{} names (hard links)", meta.nlink()))
        } else if meta.mode() & 0o077 != 0 {
            Found::Loose(format!("mode {:o}", meta.mode() & 0o777))
        } else {
            Found::Private
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(Found::Private)
    }
}

/// What a private file of Luna's at `path` holds, at most `max` bytes: read
/// only where it is one, by what its handle says (`found`), opened without
/// following a link at it or waiting on a FIFO (`boundary::open_no_follow`):
/// a plain file of one name, of a trusted owner, nobody else may open. None
/// where nothing is there. Anything else is refused, not read: a link there
/// leads to a file anyone may have made, and one others may write is not
/// Luna's word.
pub fn read_private(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    read_private_owned(path, max, false)
}

/// Whether `owner` is this user's own SID. Not Administrators, SYSTEM or
/// TrustedInstaller, whom `read_private` lets own a private file, and so
/// not what an elevated admin's run makes either: Windows gives that to
/// Administrators. (Unix's owner is a uid, which `found` holds to this
/// user's.)
#[cfg(any(windows, test))]
pub fn own_owner(owner: &str, user: &str) -> bool {
    owner == user
}

/// `read_private`, of a file this user's own SID holds (`own_owner`; on
/// Unix, as there, this user): for a file whose word reaches outside
/// Luna's folder (desktop/gsync.rs, what the undo removes from NVIDIA's
/// profiles), which no other account's process is to have put there.
pub fn read_own_private(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    read_private_owned(path, max, true)
}

fn read_private_owned(path: &Path, max: u64, own: bool) -> io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let refused = |why: String| io::Error::other(format!("{} is not this user's alone ({why}): not read", path.display()));
    let file = match crate::boundary::open_no_follow(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        // A link (Unix's `O_NOFOLLOW`), a folder or a junction (which
        // Windows will not open as a file), one this user may not read.
        Err(e) => return Err(refused(e.to_string())),
    };
    match found(&file)? {
        Found::Private => {}
        Found::Loose(why) | Found::Foreign(why) => return Err(refused(why)),
    }
    // Unix's `found` holds the file to this user already.
    #[cfg(windows)]
    if own {
        acl::owner_own_by_handle(&file)?.map_err(refused)?;
    }
    #[cfg(not(windows))]
    let _ = own;
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::other(format!("{} is over {max} bytes: not read", path.display())));
    }
    Ok(Some(bytes))
}

/// Whether the file open on `file` is of this user's making, private or not:
/// a plain file of one name a trusted owner holds (`found`). For a file of
/// the person's own in a folder of theirs (library/system.rs, an override),
/// which need not be private. Why not, where it is not.
pub fn own_file(file: &std::fs::File) -> io::Result<Result<(), String>> {
    Ok(match found(file)? {
        Found::Private | Found::Loose(_) => Ok(()),
        Found::Foreign(why) => Err(why),
    })
}

/// Whether the file open on `file` is Luna's alone, as `found` reads it
/// through the handle: a plain file of one name, of a trusted owner, nobody
/// else may open. Why not, where it is not. For a file checked and then
/// used through the same handle (the updater's staged installer,
/// desktop/updater.rs `hold`).
pub fn private_file(file: &std::fs::File) -> io::Result<Result<(), String>> {
    Ok(match found(file)? {
        Found::Private => Ok(()),
        Found::Loose(why) | Found::Foreign(why) => Err(why),
    })
}

/// Makes the file open on `file` this user's alone, through its handle:
/// 0600 on Unix (`fchmod`), the protected DACL on Windows.
fn tighten(file: &std::fs::File) -> io::Result<()> {
    #[cfg(windows)]
    {
        acl::tighten(file)
    }
    #[cfg(not(windows))]
    {
        restrict(file)
    }
}

const ASIDE_RANDOM_BYTES: usize = 8;

/// Moves what is at `path` to `<name>.untrusted-<random>` beside it, said
/// in the log (`take_notes`). A rename moves a link, never what it points at.
/// A folder there is refused instead: nothing written can go into one, and
/// whatever it holds is not Luna's to move. A name already set aside stays.
fn set_aside(path: &Path, why: &str) -> io::Result<()> {
    if path.file_name().is_some_and(is_set_aside) {
        return Err(io::Error::other(format!("{} was already set aside ({why})", path.display())));
    }
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return Err(io::Error::other(format!("{} is a folder", path.display())));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let aside = path.with_file_name(format!("{name}.untrusted-{}", random_hex(ASIDE_RANDOM_BYTES)));
    std::fs::rename(path, &aside).map_err(|e| {
        io::Error::new(e.kind(), format!("{} is not this user's alone ({why}) and could not be moved aside: {e}", path.display()))
    })?;
    note(format!("{} was not this user's alone ({why}): moved to {}, a new one made", path.display(), aside.display()));
    Ok(())
}

/// Quarantine names are kept for inspection and never treated as lock names.
pub(crate) fn is_set_aside(name: &std::ffi::OsStr) -> bool {
    let marker = b".untrusted-";
    let name = name.as_encoded_bytes();
    let width = marker.len() + ASIDE_RANDOM_BYTES * 2;
    if name.len() <= width {
        return false;
    }
    let (tag, hex) = name[name.len() - width..].split_at(marker.len());
    tag.eq_ignore_ascii_case(marker) && hex.iter().all(u8::is_ascii_hexdigit)
}

/// What `open_or_make` moved aside or made private, until the log takes it:
/// the log's own file is opened through `append_private`, so it cannot be
/// logged as it happens.
static NOTES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn note(what: String) {
    NOTES.lock().unwrap_or_else(|e| e.into_inner()).push(what);
}

/// The notes `open_or_make` left since the last call, for the log (log.rs).
pub fn take_notes() -> Vec<String> {
    std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Makes an open file the owner's alone on Unix (0600), for one written in
/// place rather than made anew. Elsewhere it keeps the ACL it has: the one
/// file written so is the CLI's own, in its account folder (claude/oauth.rs).
pub fn restrict(file: &std::fs::File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

/// Writes `bytes` to `path` through `create_private` and a rename in the
/// same folder: a reader sees the old file or the new one whole, and the new
/// one is never readable by anyone else. What a run leaves for itself or can
/// make again is written so; what must outlast a power cut goes through
/// `write_private_synced`. The temporary file's name is random, so nobody
/// can have one ready for it.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_private_as(path, bytes, ".tmp")
}

/// `write_private` of what `write` puts into the file, for one too large to
/// hold.
pub fn write_private_with(path: &Path, write: impl FnOnce(&mut std::fs::File) -> io::Result<()>) -> io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    write_through(path, &path.with_file_name(format!("{name}.{}.tmp", random_hex(8))), write, false)
}

/// `write_private` with a temporary name that ends in `suffix`, for a folder
/// whose reader knows its writer's temps by their end (library/files.rs).
pub fn write_private_as(path: &Path, bytes: &[u8], suffix: &str) -> io::Result<()> {
    use std::io::Write;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    write_through(path, &path.with_file_name(format!("{name}.{}{suffix}", random_hex(8))), |file| file.write_all(bytes), false)
}

/// `write_private`, on disk before it is in place: the new file is flushed
/// before the rename and, on Unix, the folder after it, so a power cut
/// leaves the old file or the new one whole, never the name on half a
/// file. For what Luna cannot make again: the settings, the helpers, the
/// library's ledger, an editor's draft, what it runs (the managed CLI's `current`).
pub fn write_private_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_private_synced_as(path, bytes, ".tmp")
}

/// `write_private_synced` with `write_private_as`'s temporary name.
pub fn write_private_synced_as(path: &Path, bytes: &[u8], suffix: &str) -> io::Result<()> {
    use std::io::Write;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    write_through(path, &path.with_file_name(format!("{name}.{}{suffix}", random_hex(8))), |file| file.write_all(bytes), true)?;
    match path.parent() {
        Some(dir) => sync_dir(dir),
        None => Ok(()),
    }
}

/// Makes a folder's entries (a rename into it, a new file) durable where
/// the platform lets a folder be flushed: Unix, by fsync on the folder.
/// Windows has no such call for a folder short of flushing the whole volume,
/// which takes an administrator; NTFS journals the rename so it is whole or
/// absent after a crash, but a recent one may be undone.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

/// `write_private` through `tmp`, flushed to disk before the rename where
/// `sync` says so. What is left of a failed write is removed only once this
/// call has made `tmp`: a file someone else has there is not ours to delete.
fn write_through(path: &Path, tmp: &Path, write: impl FnOnce(&mut std::fs::File) -> io::Result<()>, sync: bool) -> io::Result<()> {
    let mut file = create_private(tmp)?;
    let wrote = write(&mut file).and_then(|()| if sync { file.sync_all() } else { Ok(()) });
    // Closed before the rename, which Windows refuses for a file held open.
    drop(file);
    let written = wrote.and_then(|()| std::fs::rename(tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("luna-secret-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn an_untrusted_file_already_set_aside_stays_at_its_name() {
        let dir = crate::paths::data_dir().join(format!("already-set-aside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let private = dir.join("private");
        write_private(&private, b"original").unwrap();
        let aside = dir.join("lock.Untrusted-1234567890abcdef");
        std::fs::hard_link(&private, &aside).unwrap();

        for _ in 0..2 {
            let error = open_private(&aside).unwrap_err();
            assert!(error.to_string().contains("already set aside"), "{error}");
        }
        assert_eq!(std::fs::read(&aside).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_complete_set_aside_suffix_matches() {
        let prerelease = "0.172.0-rc.untrusted-build";
        assert!(semver::Version::parse(prerelease).is_ok());
        for name in [
            prerelease,
            "lock.untrusted-0123456789abcde",
            "lock.untrusted-0123456789abcdef0",
            "lock.untrusted-0123456789abcdeg",
            "lock.untrusted-0123456789abcdef.log",
        ] {
            assert!(!is_set_aside(name.as_ref()), "{name}");
        }
        assert!(is_set_aside("lock.Untrusted-0123456789ABCDEF.UNTRUSTED-fedcba9876543210".as_ref()));
    }

    #[test]
    fn a_file_of_this_users_own_is_owned_by_its_sid_alone() {
        const USER: &str = "S-1-5-21-1-2-3-1001";
        assert!(own_owner(USER, USER));
        // Trusted for a private file, but not this user's own: an elevated
        // admin's run makes its files Administrators'.
        for other in ["S-1-5-32-544", "S-1-5-18", "S-1-5-21-1-2-3-1002"] {
            assert!(!own_owner(other, USER), "{other}");
        }
    }

    #[test]
    fn hmac_is_rfc_4231s() {
        // Test cases 1, 2 and 6 (a key longer than a block).
        assert_eq!(hmac_hex(&[0x0b; 20], b"Hi There"), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        assert_eq!(hmac_hex(b"Jefe", b"what do ya want for nothing?"), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        assert_eq!(
            hmac_hex(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First"),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn a_private_file_replaces_the_old_whole_and_leaves_no_temp_behind() {
        let dir = scratch("write");
        private_dir(&dir.join("sub")).unwrap();
        let path = dir.join("sub").join("core.json");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let names: Vec<_> = std::fs::read_dir(dir.join("sub")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, [std::ffi::OsString::from("core.json")]);
        // Never into a file already there, and said so (`open_private` goes by it).
        assert_eq!(create_private(&path).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        // A temp name someone else holds: refused, and their file left alone.
        let theirs = dir.join("sub").join("core.json.planted.tmp");
        std::fs::write(&theirs, "theirs").unwrap();
        assert!(write_through(&path, &theirs, |_| Ok(()), false).is_err());
        assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A data dir that is not Luna's alone stays open to others, only what of
    /// Luna's is there as it starts made private (paths.rs `scope`): what it
    /// writes there later is private all the same, replaced or appended to.
    #[test]
    fn a_file_made_later_in_an_open_data_dir_is_private_all_the_same() {
        use std::io::Write;
        #[cfg(windows)]
        let dir = crate::paths::data_dir().join(format!("open-test-{}", std::process::id()));
        #[cfg(not(windows))]
        let dir = scratch("open");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(windows)]
        {
            // As a shared tools folder on a second drive has it.
            let out = std::process::Command::new("icacls").arg(&dir).args(["/grant", "*S-1-5-11:(OI)(CI)M"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let plain = dir.join("notes.txt");
            std::fs::write(&plain, "theirs").unwrap();
            assert!(!acl::is_private(&plain).unwrap(), "the folder is open to what is made plainly");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        let helpers = dir.join("helpers.json");
        write_private(&helpers, b"[]").unwrap();
        write_private(&helpers, b"[{}]").unwrap();
        let log = dir.join("agents.jsonl");
        for line in ["one", "two"] {
            writeln!(append_private(&log).unwrap(), "{line}").unwrap();
        }
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "one\ntwo\n");
        let lock = dir.join("settings.json.lock");
        open_private(&lock).unwrap().lock().unwrap();
        for p in [&helpers, &log, &lock] {
            #[cfg(windows)]
            {
                assert!(acl::is_private(p).unwrap(), "{}: {}", p.display(), acl::dacl_sddl(p).unwrap());
                assert_eq!(verify(p).unwrap(), Vec::<String>::new());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600, "{}", p.display());
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What `set_aside` moved `name` in `dir` to.
    fn moved_aside(dir: &Path, name: &str) -> Vec<std::path::PathBuf> {
        let prefix = format!("{name}.untrusted-");
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
            .map(|e| e.path())
            .collect()
    }

    /// A file written in place that someone else could open, there before
    /// Luna makes it or put back after a log's rotation, in a data dir open
    /// to others (under `test-build/`, which inherits Authenticated Users'
    /// Modify here): this user's own is made private and kept; a second name
    /// or a junction is moved aside, never written into, and a private one
    /// made in its place. Another user's file cannot be made here (Linux's
    /// run as root covers it).
    #[cfg(windows)]
    #[test]
    fn a_file_planted_where_one_is_written_in_place_is_moved_aside() {
        use std::io::Write;
        let icacls = |p: &Path, args: &[&str]| {
            let out = std::process::Command::new("icacls").arg(p).args(args).output().unwrap();
            assert!(out.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let dir = crate::paths::data_dir().join(format!("plant-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        icacls(&dir, &["/grant", "*S-1-5-11:(OI)(CI)M"]);

        let log = dir.join("luna.log");
        for line in ["one", "two"] {
            writeln!(append_private(&log).unwrap(), "{line}").unwrap();
        }
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "one\ntwo\n", "Luna's own is used as it is");
        assert!(moved_aside(&dir, "luna.log").is_empty());
        // Rotated, and one of this user's own open to others in its place, as
        // an older Luna left its files: inherited Modify for Authenticated
        // Users and a grant of its own. Made private and kept.
        std::fs::rename(&log, dir.join("luna.log.1")).unwrap();
        std::fs::write(&log, "older\n").unwrap();
        icacls(&log, &["/grant", "*S-1-5-11:M"]);
        assert!(!acl::is_private(&log).unwrap());
        writeln!(append_private(&log).unwrap(), "three").unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "older\nthree\n");
        assert!(acl::is_private(&log).unwrap(), "{}", acl::dacl_sddl(&log).unwrap());
        assert!(moved_aside(&dir, "luna.log").is_empty());

        // A second name of a private file elsewhere: that file is never written.
        let elsewhere = dir.join("elsewhere.json");
        write_private(&elsewhere, b"secret").unwrap();
        let lock = dir.join("settings.json.lock");
        std::fs::hard_link(&elsewhere, &lock).unwrap();
        writeln!(open_private(&lock).unwrap(), "lock").unwrap();
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"secret");
        assert_eq!(moved_aside(&dir, "settings.json.lock").len(), 1);
        assert!(acl::is_private(&lock).unwrap());

        // A junction where the file should be: moved, never gone into.
        let target = dir.join("target");
        std::fs::create_dir(&target).unwrap();
        let jsonl = dir.join("agents.jsonl");
        let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&jsonl).arg(&target).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        writeln!(append_private(&jsonl).unwrap(), "x").unwrap();
        assert!(std::fs::symlink_metadata(&jsonl).unwrap().is_file());
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        assert_eq!(moved_aside(&dir, "agents.jsonl").len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `a_file_planted_where_one_is_written_in_place_is_moved_aside` on Unix:
    /// this user's own left 0644 kept and tightened; a link, a second name, a
    /// FIFO and, as root in the container, another user's moved aside.
    #[cfg(unix)]
    #[test]
    fn a_file_planted_where_one_is_written_in_place_is_moved_aside() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = scratch("plant");
        std::fs::create_dir_all(&dir).unwrap();

        let log = dir.join("luna.log");
        for line in ["one", "two"] {
            writeln!(append_private(&log).unwrap(), "{line}").unwrap();
        }
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "one\ntwo\n", "Luna's own is used as it is");
        assert!(moved_aside(&dir, "luna.log").is_empty());
        // One of this user's own left 0644 by an older Luna: made private, kept.
        std::fs::rename(&log, dir.join("luna.log.1")).unwrap();
        std::fs::write(&log, "older\n").unwrap();
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).unwrap();
        writeln!(append_private(&log).unwrap(), "three").unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "older\nthree\n");
        assert_eq!(mode(&log), 0o600);
        assert!(moved_aside(&dir, "luna.log").is_empty());

        // A link: moved, what it points at untouched.
        let target = dir.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        let lock = dir.join("settings.json.lock");
        std::os::unix::fs::symlink(&target, &lock).unwrap();
        writeln!(open_private(&lock).unwrap(), "lock").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        assert!(std::fs::symlink_metadata(&lock).unwrap().is_file());
        assert_eq!(moved_aside(&dir, "settings.json.lock").len(), 1);

        // A second name of a private file elsewhere.
        let elsewhere = dir.join("elsewhere.json");
        write_private(&elsewhere, b"secret").unwrap();
        let jsonl = dir.join("agents.jsonl");
        std::fs::hard_link(&elsewhere, &jsonl).unwrap();
        writeln!(append_private(&jsonl).unwrap(), "x").unwrap();
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"secret");
        assert_eq!(moved_aside(&dir, "agents.jsonl").len(), 1);

        // A FIFO nobody reads: no open held up, moved like the rest.
        let fifo = dir.join("library-state.json.lock");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: the name is a NUL-terminated path that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        open_private(&fifo).unwrap();
        assert!(std::fs::symlink_metadata(&fifo).unwrap().is_file());
        assert_eq!(moved_aside(&dir, "library-state.json.lock").len(), 1);

        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            let foreign = dir.join("account-settings.lock");
            std::fs::write(&foreign, "").unwrap();
            std::fs::set_permissions(&foreign, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::os::unix::fs::chown(&foreign, Some(65534), None).unwrap();
            open_private(&foreign).unwrap();
            assert_eq!(moved_aside(&dir, "account-settings.lock").len(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_secret_folder_is_this_users_alone_or_refused() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("claim");
        std::fs::create_dir_all(&base).unwrap();
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        let fresh = base.join("fresh");
        claim_private(&fresh, uid).unwrap();
        assert_eq!(mode(&fresh), 0o700);
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        claim_private(&open, uid).unwrap();
        assert_eq!(mode(&open), 0o700, "one of this user's own is tightened");

        // Another user's, as a folder made first by someone else reads.
        assert!(claim_private(&fresh, uid.wrapping_add(1)).unwrap_err().contains("another user"));
        // A link to a folder: refused, and what it points at keeps its mode.
        let target = base.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = base.join("hooks");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(private_dir(&link).unwrap_err().to_string().contains("not a folder"));
        assert_eq!(mode(&target), 0o755);
        let file = base.join("file");
        std::fs::write(&file, "").unwrap();
        assert!(claim_private(&file, uid).is_err());
        // Root in the container: a folder really owned by somebody else.
        if uid == 0 {
            let foreign = base.join("foreign");
            std::fs::create_dir(&foreign).unwrap();
            std::os::unix::fs::chown(&foreign, Some(65534), None).unwrap();
            assert!(private_dir(&foreign).unwrap_err().to_string().contains("another user"));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// In a data folder others can write to, a folder of Luna's is private from
    /// the moment it is made, with what is put in it, and one that was there
    /// before is left as it was.
    #[test]
    fn a_folder_of_lunas_is_made_private_and_one_there_is_left_alone() {
        let data = open_dir_for_test("own");
        let made = data.join("library");
        make_own_dir(&made).unwrap();
        assert!(is_private_for_test(&made), "before anything looks at it again");
        std::fs::write(made.join("a.md"), "text").unwrap();
        std::fs::create_dir(made.join("skills")).unwrap();
        #[cfg(windows)]
        assert!(is_private_for_test(&made.join("a.md")) && is_private_for_test(&made.join("skills")), "it hands its access down");
        assert_eq!(make_own_dir(&made).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        own_dir(&made).unwrap();
        assert_eq!(std::fs::read(made.join("a.md")).unwrap(), b"text");

        let old = data.join("agents");
        std::fs::create_dir(&old).unwrap();
        own_dir(&old).unwrap();
        assert!(!is_private_for_test(&old), "the core's start looks at it, not each write");
        // What it is in is made as it comes; a file at its name is refused.
        own_dir(&data.join("deep").join("mcp")).unwrap();
        assert!(is_private_for_test(&data.join("deep").join("mcp")));
        std::fs::write(data.join("file"), "").unwrap();
        assert!(own_dir(&data.join("file")).is_err());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn secrets_are_the_owners_alone_whatever_the_umask_or_the_old_mode() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = scratch("modes");
        let sub = dir.join("hooks");
        // As an older Luna left it: open to everyone.
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
        private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
        private_dir(&dir.join("mcp").join("deep")).unwrap();
        assert_eq!(mode(&dir.join("mcp").join("deep")), 0o700);
        // umask 0 would give 0666 to a plain write.
        // SAFETY: umask only swaps the process's file-mode mask; nothing here
        // depends on it but the files this test makes.
        let old = unsafe { libc::umask(0) };
        let file = sub.join("c.json");
        let written = write_private(&file, b"secret");
        unsafe { libc::umask(old) };
        written.unwrap();
        assert_eq!(mode(&file), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// In the test executables' own folder, under `test-build/`: on this
    /// machine it inherits Authenticated Users' Modify, as an install folder
    /// on a second drive does. icacls's view is printed for the record.
    #[cfg(windows)]
    #[test]
    fn a_secret_folder_on_windows_is_the_users_systems_and_administrators_alone() {
        let icacls = |p: &Path, args: &[&str]| {
            let out = std::process::Command::new("icacls").arg(p).args(args).output().unwrap();
            assert!(out.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let base = crate::paths::data_dir().join(format!("acl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("core");
        std::fs::create_dir_all(&dir).unwrap();
        // Granted outright too, whatever the folder above gives.
        icacls(&dir, &["/grant", "*S-1-5-11:(OI)(CI)M"]);
        std::fs::write(dir.join("core.json"), "token").unwrap();
        println!("before:\n{}", icacls(&dir, &[]));
        private_dir(&dir).unwrap();
        println!("after:\n{}", icacls(&dir, &[]));
        let user = acl::trustee(&acl::user_sid().unwrap()).unwrap();
        let broad = [";AU)", ";S-1-5-11)", ";BU)", ";WD)", ";IU)"];
        for p in [dir.clone(), dir.join("core.json")] {
            let sddl = acl::dacl_sddl(&p).unwrap();
            assert!(!broad.iter().any(|b| sddl.contains(b)), "{}: {sddl}", p.display());
            assert!(sddl.contains(&user) && sddl.contains(";SY)") && sddl.contains(";BA)"), "{sddl}");
        }
        assert!(acl::dacl_sddl(&dir).unwrap().starts_with("D:P"), "inherits nothing from above");
        private_dir(&dir).unwrap();
        assert!(dir.join("core.json").is_file(), "claimed again, nothing lost");

        // A junction where the folder should be: refused, its target untouched.
        let target = base.join("target");
        std::fs::create_dir(&target).unwrap();
        let before = acl::dacl_sddl(&target).unwrap();
        let link = base.join("hooks");
        let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        assert!(private_dir(&link).unwrap_err().to_string().contains("not a folder"));
        assert_eq!(acl::dacl_sddl(&target).unwrap(), before);

        let _ = std::fs::remove_dir_all(&base);
    }

    /// A data dir as an install on a second drive leaves it, under
    /// `test-build/` (which inherits Authenticated Users' Modify here): an
    /// explicit grant on a file, a protected folder of its own, a junction out.
    #[cfg(windows)]
    #[test]
    fn the_data_dir_is_made_private_down_to_what_is_in_it() {
        let icacls = |p: &Path, args: &[&str]| {
            let out = std::process::Command::new("icacls").arg(p).args(args).output().unwrap();
            assert!(out.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let root = crate::paths::data_dir().join(format!("tree-test-{}", std::process::id()));
        let outside = crate::paths::data_dir().join(format!("tree-out-{}", std::process::id()));
        for d in [&root, &outside] {
            let _ = std::fs::remove_dir_all(d);
        }
        std::fs::create_dir_all(root.join("webview").join("Default")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("luna.exe"), "exe").unwrap();
        std::fs::write(root.join("agents.jsonl"), "{}").unwrap();
        std::fs::write(root.join("webview").join("Default").join("Local State"), "{}").unwrap();
        icacls(&root.join("luna.exe"), &["/grant", "*S-1-5-11:M"]);
        icacls(&root.join("webview"), &["/inheritance:d"]);
        let link = root.join("elsewhere");
        let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap();
        assert!(made.status.success());
        let outside_before = acl::dacl_sddl(&outside).unwrap();
        println!("before, root:\n{}before, luna.exe:\n{}", icacls(&root, &[]), icacls(&root.join("luna.exe"), &[]));
        assert!(!acl::is_private(&root).unwrap());

        let odd = protect_tree(&root).unwrap();
        println!("after, root:\n{}after, luna.exe:\n{}", icacls(&root, &[]), icacls(&root.join("luna.exe"), &[]));
        assert!(acl::is_private(&root).unwrap());
        assert_eq!(odd.len(), 1, "{odd:?}");
        assert!(odd[0].contains("elsewhere") && odd[0].contains("link"), "{odd:?}");
        for p in [
            root.join("luna.exe"),
            root.join("agents.jsonl"),
            root.join("webview"),
            root.join("webview").join("Default").join("Local State"),
        ] {
            let sddl = acl::dacl_sddl(&p).unwrap();
            assert!(sddl_inherits_only(&sddl) && !sddl.contains(";AU)") && !sddl.contains(";BU)"), "{}: {sddl}", p.display());
        }
        assert_eq!(acl::dacl_sddl(&outside).unwrap(), outside_before, "nothing done through the junction");
        // What Chromium adds to the WebView's files at its every start is
        // kept and no reason to make the folder private again; the same
        // anywhere else is not.
        let cap = "*S-1-15-3-1024-1-2-3-4-5-6-7-8";
        let state = root.join("webview").join("Default").join("Local State");
        icacls(&state, &["/grant", &format!("{cap}:M")]);
        icacls(&state, &["/deny", "*S-1-1-0:(X)"]);
        icacls(&root.join("agents.jsonl"), &["/grant", &format!("{cap}:M")]);
        let open = verify(&root).unwrap();
        assert!(
            open.len() == 2 && open.iter().any(|o| o.contains("agents.jsonl")) && open.iter().any(|o| o.contains("elsewhere")),
            "{open:?}"
        );
        protect_tree(&root).unwrap();
        let kept = acl::dacl_sddl(&state).unwrap();
        assert!(kept.contains("S-1-15-3-1024-1-2-3-4-5-6-7-8") && kept.contains("(D;"), "{kept}");
        assert!(sddl_inherits_only(&acl::dacl_sddl(&root.join("agents.jsonl")).unwrap()));
        // Only the WebView's own folder: by its place, whatever the case.
        assert!(acl::in_webview(&root, &root.join("WebView").join("Default")));
        assert!(!acl::in_webview(&root, &root.join("webview")), "the folder itself keeps the private DACL");
        assert!(!acl::in_webview(&root, &root.join("webviews").join("x")));
        let elsewhere = root.join("hooks").join("webview");
        assert!(!acl::in_webview(&elsewhere, &elsewhere.join("x")), "a folder of that name that is not the data folder's");
        let real = crate::paths::webview_dir();
        assert!(acl::in_webview(&real, &real.join("EBWebView")));
        // The junction is what is still in the way, and nothing else.
        let open = verify(&root).unwrap();
        assert!(open.len() == 1 && open[0].contains("elsewhere"), "{open:?}");
        std::fs::remove_dir(&link).unwrap();
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());
        // A token folder's own private DACL is no problem.
        private_dir(&root.join("core")).unwrap();
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());
        for d in [&root, &outside] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// A pass that cannot finish leaves the root as it was, so the next start
    /// goes through it again: here a file whose DACL nobody may rewrite, its
    /// owner included (OWNER RIGHTS denied WRITE_DAC).
    #[cfg(windows)]
    #[test]
    fn a_pass_that_fails_halfway_leaves_the_root_open_to_be_done_again() {
        let icacls = |p: &Path, args: &[&str]| {
            let out = std::process::Command::new("icacls").arg(p).args(args).output().unwrap();
            assert!(out.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let root = crate::paths::data_dir().join(format!("half-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let stuck = root.join("stuck.json");
        std::fs::write(&stuck, "{}").unwrap();
        let user = acl::user_sid().unwrap();
        icacls(&stuck, &["/grant", "*S-1-5-11:M", "/deny", "*S-1-3-4:(WDAC)", &format!("*{user}:(WDAC)")]);
        assert!(protect_tree(&root).is_err());
        assert!(!acl::is_private(&root).unwrap(), "the root is done last");
        assert!(!verify(&root).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    fn in_tree<T>(root: &Path, act: impl FnOnce(&acl::Tree) -> T) -> T {
        let parent = root.parent().unwrap();
        let held = crate::held::Dir::open_followed(parent).unwrap();
        act(&acl::Tree::inside(&held, parent, root.file_name().unwrap()))
    }

    #[cfg(windows)]
    fn protect_tree(root: &Path) -> io::Result<Vec<String>> {
        in_tree(root, acl::protect_tree)
    }

    #[cfg(windows)]
    fn verify(root: &Path) -> io::Result<Vec<String>> {
        in_tree(root, acl::verify)
    }

    /// A folder for `protect_tree`, open to every signed-in user; and icacls.
    #[cfg(windows)]
    fn open_tree(name: &str) -> (std::path::PathBuf, impl Fn(&Path, &[&str])) {
        let icacls = |p: &Path, args: &[&str]| {
            let out = std::process::Command::new("icacls").arg(p).args(args).output().unwrap();
            assert!(out.status.success(), "icacls {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        let root = crate::paths::data_dir().join(format!("{name}-{}", random_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        icacls(&root, &["/grant", "*S-1-5-11:(OI)(CI)M"]);
        (root, icacls)
    }

    #[cfg(windows)]
    fn has_strangers(path: &Path) -> bool {
        !sddl_allows_only(&acl::dacl_sddl(path).unwrap(), &acl::trustee(&acl::user_sid().unwrap()).unwrap())
    }

    /// A junction put in a folder's place once the pass has looked at it: what
    /// it leads to keeps its access list, and the pass goes on past it.
    #[cfg(windows)]
    #[test]
    fn a_pass_changes_nothing_behind_a_link_put_there_meanwhile() {
        let (root, icacls) = open_tree("swap-in");
        let (outside, _) = open_tree("swap-out");
        std::fs::write(outside.join("theirs"), "x").unwrap();
        icacls(&outside.join("theirs"), &["/grant", "*S-1-5-11:M"]);
        let was = [&outside, &outside.join("theirs")].map(|p| acl::dacl_sddl(p).unwrap());
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(root.join("zzz"), "x").unwrap();
        let (at, to) = (sub.clone(), outside.clone());
        acl::swapped::MEANWHILE.set(Some(Box::new(move |path| {
            if path == at && std::fs::remove_dir(&at).is_ok() {
                let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&at).arg(&to).output().unwrap();
                assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
            }
        })));
        let odd = protect_tree(&root);
        acl::swapped::MEANWHILE.set(None);
        let odd = odd.unwrap();
        assert!(std::fs::symlink_metadata(&sub).unwrap().file_type().is_symlink(), "it was swapped");
        assert!(odd.len() == 1 && odd[0].contains("sub: a link or junction, left alone"), "{odd:?}");
        assert_eq!([&outside, &outside.join("theirs")].map(|p| acl::dacl_sddl(p).unwrap()), was);
        assert!(!has_strangers(&root) && !has_strangers(&root.join("zzz")), "the rest is private");
        assert_eq!(verify(&root).unwrap().len(), 1, "and the link is what is in the way");
        std::fs::remove_dir(&sub).unwrap();
        for d in [&root, &outside] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// What is private once the pass is through: what was made in the root while
    /// it ran, what a move brought with another folder's access on it, a folder
    /// whose access list keeps even its owner out, and what Chromium marked,
    /// with its marks.
    #[cfg(windows)]
    #[test]
    fn a_pass_leaves_nothing_open_whatever_it_came_with() {
        let (root, icacls) = open_tree("came-with");
        let (other, _) = open_tree("came-from");
        let deep = root.join("one").join("two");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("plain"), "x").unwrap();
        std::fs::write(other.join("moved"), "x").unwrap();
        std::fs::rename(other.join("moved"), deep.join("moved")).unwrap();
        let shut = root.join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::write(shut.join("inside"), "x").unwrap();
        icacls(&shut, &["/inheritance:r"]);
        let state = root.join("webview").join("Local State");
        std::fs::create_dir(root.join("webview")).unwrap();
        std::fs::write(&state, "{}").unwrap();
        icacls(&state, &["/deny", "*S-1-1-0:(X)"]);
        let late = root.join("aaa-late");
        let made = late.clone();
        acl::swapped::MEANWHILE.set(Some(Box::new(move |_| {
            if !made.exists() {
                std::fs::create_dir(&made).unwrap();
                std::fs::write(made.join("log"), "x").unwrap();
            }
        })));
        let odd = protect_tree(&root);
        acl::swapped::MEANWHILE.set(None);
        assert_eq!(odd.unwrap(), Vec::<String>::new());
        for p in [&root, &deep, &deep.join("plain"), &deep.join("moved"), &shut, &shut.join("inside"), &state, &late, &late.join("log")] {
            assert!(!has_strangers(p), "{}: {}", p.display(), acl::dacl_sddl(p).unwrap());
        }
        assert!(acl::dacl_sddl(&state).unwrap().contains("(D;"), "Chromium's own is kept");
        let sddl = acl::dacl_sddl(&deep).unwrap();
        assert!(sddl.starts_with("D:AI(") && sddl_inherits_only(&sddl), "as Windows hands it down: {sddl}");
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());
        // What is put there from now on is private as well.
        std::fs::write(shut.join("next"), "x").unwrap();
        assert!(!has_strangers(&shut.join("next")));
        for d in [&root, &other] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// What a file only inherited still lets in whom the folder it came from
    /// let in, as an older Luna's pass left it: found, and set right by the
    /// next pass, as is a file with no access list and one with an empty one.
    #[cfg(windows)]
    #[test]
    fn a_file_that_inherited_a_strangers_access_is_not_private() {
        let (root, _) = open_tree("handed");
        let (other, _) = open_tree("handed-from");
        std::fs::create_dir(root.join("webview")).unwrap();
        for name in ["none", "empty"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        protect_tree(&root).unwrap();
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());

        std::fs::create_dir(other.join("moved")).unwrap();
        std::fs::write(other.join("moved").join("log"), "x").unwrap();
        std::fs::write(other.join("state"), "x").unwrap();
        std::fs::rename(other.join("moved"), root.join("moved")).unwrap();
        let state = root.join("webview").join("state");
        std::fs::rename(other.join("state"), &state).unwrap();
        let handed = acl::dacl_sddl(&state).unwrap();
        assert!(sddl_inherits_only(&handed) && has_strangers(&state), "{handed}");
        // Beside it what Chromium adds, which is kept.
        acl::set_for_test(&state, &handed.replacen("(", "(D;;FX;;;WD)(", 1)).unwrap();
        acl::set_for_test(&root.join("none"), "D:NO_ACCESS_CONTROL").unwrap();
        acl::set_for_test(&root.join("empty"), "D:").unwrap();

        let all = [root.join("empty"), root.join("moved"), root.join("moved").join("log"), root.join("none"), state.clone()];
        let open = verify(&root).unwrap();
        assert_eq!(open.len(), all.len(), "{open:?}");
        for p in &all {
            assert!(open.iter().any(|o| o.starts_with(&format!("{}: ", p.display()))), "{}: {open:?}", p.display());
        }
        assert_eq!(protect_tree(&root).unwrap(), Vec::<String>::new());
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());
        assert!(all.iter().all(|p| !has_strangers(p)));
        assert!(acl::dacl_sddl(&state).unwrap().contains("(D;;FX;;;WD)"), "Chromium's own is kept");
        for d in [&root, &other] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// While the pass is in a folder it stays in the tree: moved out, what is
    /// in it would be changed where it went. One that somebody else has open to
    /// move is left alone and said, and the rest is gone through.
    #[cfg(windows)]
    #[test]
    fn a_folder_the_pass_is_in_cannot_be_moved_out_of_the_tree() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_BACKUP_SEMANTICS};
        let (root, icacls) = open_tree("held-in");
        let (outside, _) = open_tree("held-out");
        let (sub, gone) = (root.join("sub"), outside.join("sub"));
        std::fs::create_dir(&sub).unwrap();
        for name in ["a", "b"] {
            std::fs::write(sub.join(name), "x").unwrap();
            icacls(&sub.join(name), &["/grant", "*S-1-5-11:M"]);
        }
        let moved = std::rc::Rc::new(std::cell::Cell::new(None));
        let (first, from, to, said) = (sub.join("a"), sub.clone(), gone.clone(), moved.clone());
        acl::swapped::MEANWHILE.set(Some(Box::new(move |path| {
            if path == first {
                said.set(Some(std::fs::rename(&from, &to).is_ok()));
            }
        })));
        let odd = protect_tree(&root);
        acl::swapped::MEANWHILE.set(None);
        assert_eq!(moved.get(), Some(false), "tried, and refused");
        assert_eq!(odd.unwrap(), Vec::<String>::new());
        assert!(!has_strangers(&sub.join("a")) && !has_strangers(&sub.join("b")));
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());

        icacls(&sub.join("b"), &["/grant", "*S-1-5-11:M"]);
        std::fs::write(root.join("zzz"), "x").unwrap();
        icacls(&root.join("zzz"), &["/grant", "*S-1-5-11:M"]);
        let moving = std::fs::OpenOptions::new().access_mode(DELETE.0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(&sub).unwrap();
        let odd = protect_tree(&root).unwrap();
        assert!(odd.len() == 1 && odd[0].contains("sub: another program"), "{odd:?}");
        assert!(!has_strangers(&root.join("zzz")), "the rest is done");
        assert_eq!(verify(&root).unwrap().len(), 1, "and what was left is found");
        drop(moving);
        protect_tree(&root).unwrap();
        assert_eq!(verify(&root).unwrap(), Vec::<String>::new());
        for d in [&root, &outside] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The folder is found once: a link on the way to it, made to lead
    /// somewhere else while the pass runs, takes the pass nowhere else.
    #[cfg(windows)]
    #[test]
    fn a_pass_stays_in_the_folder_it_was_given_whatever_its_path_leads_to() {
        let link = |at: &Path, to: &Path| {
            let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        };
        let (base, icacls) = open_tree("led");
        let (here, there) = (base.join("here"), base.join("there"));
        for d in [&here, &there] {
            std::fs::create_dir_all(d.join("data")).unwrap();
            std::fs::write(d.join("data").join("a"), "x").unwrap();
            icacls(&d.join("data").join("a"), &["/grant", "*S-1-5-11:M"]);
        }
        let was = [there.join("data"), there.join("data").join("a")].map(|p| acl::dacl_sddl(&p).unwrap());
        let way = base.join("way");
        link(&way, &here);
        let data = way.join("data");
        let held = crate::held::Dir::open_followed(&data).unwrap();
        let (at, to) = (way.clone(), there.clone());
        acl::swapped::MEANWHILE.set(Some(Box::new(move |_| {
            std::fs::remove_dir(&at).unwrap();
            link(&at, &to);
        })));
        let odd = acl::protect_tree(&acl::Tree::whole(&held, &data));
        acl::swapped::MEANWHILE.set(None);
        assert_eq!(odd.unwrap(), Vec::<String>::new());
        assert_eq!([there.join("data"), there.join("data").join("a")].map(|p| acl::dacl_sddl(&p).unwrap()), was, "led to, not touched");
        assert_eq!(acl::verify(&acl::Tree::whole(&held, &data)).unwrap(), Vec::<String>::new());
        assert!(acl::is_private(&here.join("data")).unwrap() && !has_strangers(&here.join("data").join("a")));
        drop(held);
        std::fs::remove_dir(&way).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The built-in Administrator's SID reads back from a DACL as `LA`: what
    /// a DACL says is matched against that, so a folder made private for an
    /// admin running as that account is private (GitHub's runners do).
    #[cfg(windows)]
    #[test]
    fn a_user_windows_names_by_an_alias_is_matched_by_it() {
        let admin = acl::sid_of("LA").unwrap();
        assert!(admin.starts_with("S-1-5-21-") && admin.ends_with("-500"), "{admin}");
        assert_eq!(acl::trustee(&admin).unwrap(), "LA");
        let written = acl::as_written(&private_sddl(&admin)).unwrap();
        assert!(!sddl_is_private(&written, &admin), "by its SID it is not there: {written}");
        assert!(sddl_is_private(&written, &acl::trustee(&admin).unwrap()), "{written}");
        // Anyone else keeps the SID.
        assert_eq!(acl::trustee("S-1-5-21-1-2-3-1001").unwrap(), "S-1-5-21-1-2-3-1001");
    }

    /// A file open to others is taken back only if this process could have
    /// made it: an elevated run whose files Windows gives to Administrators
    /// (GitHub's runners, as the built-in Administrator) takes back one owned
    /// by Administrators, as it does its user's own; a run that makes files
    /// as its user moves that one aside.
    #[cfg(windows)]
    #[test]
    fn an_open_file_is_taken_back_only_if_this_process_could_have_made_it() {
        let (user, admins, other) = ("S-1-5-21-1-2-3-1001", "S-1-5-32-544", "S-1-5-21-1-2-3-1002");
        let open = format!("D:(A;;FA;;;{user})(A;;0x1301bf;;;AU)");
        let loose = |owner: &str, maker: &str| matches!(acl::judge(owner, &open, user, maker).unwrap(), Found::Loose(_));
        assert!(loose(admins, admins), "an elevated run's own");
        assert!(loose(user, admins) && loose(user, user), "the user's own, elevated or not");
        assert!(!loose(admins, user), "an admin's, for a run that is not elevated");
        assert!(!loose("S-1-5-18", admins), "SYSTEM's");
        assert!(matches!(acl::judge(other, &open, user, other).unwrap(), Found::Foreign(_)), "nobody else's, whoever makes it");
        let private = private_sddl(user);
        assert!(matches!(acl::judge(admins, &private, user, user).unwrap(), Found::Private), "a private one is used by any trusted owner");
    }

    #[test]
    fn a_dacl_is_private_only_when_protected_and_for_the_user_and_the_machine_alone() {
        let user = "S-1-5-21-1-2-3-1001";
        assert!(sddl_is_private(&private_sddl(user), user));
        // As Windows writes it back, inherited flags and all.
        assert!(sddl_is_private("D:PAI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)", user));
        assert!(!sddl_is_private("D:AI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)", user), "not protected");
        assert!(!sddl_is_private("D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;0x1200a9;;;BU)", user), "Users may read");
        assert!(!sddl_is_private("D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1002)", user), "another user");
        assert!(!sddl_is_private("D:P(A;ID;0x1301bf;;;AU)", user));
        assert!(!sddl_is_private("D:P", user), "no one at all");
        assert!(!sddl_is_private("O:SYD:P(A;;FA;;;SY)", user), "not a DACL on its own");
        assert!(sddl_is_private("D:P(D;;FA;;;WD)(A;;FA;;;SY)", user), "a deny takes nothing away from privacy");

        assert!(sddl_inherits_only("D:AI(A;ID;FA;;;SY)(A;OICIID;FA;;;BA)"));
        assert!(!sddl_inherits_only("D:AI(A;;0x1301bf;;;AU)(A;ID;FA;;;SY)"), "an explicit grant");
        assert!(!sddl_inherits_only("D:PAI(A;ID;FA;;;SY)"), "protected");
        assert!(sddl_inherits_only("D:AI"), "nothing but what is inherited, which is nothing");

        assert!(sddl_inherits_private("D:AI(A;ID;FA;;;S-1-5-21-1-2-3-1001)(A;ID;FA;;;SY)(A;OICIID;FA;;;BA)", user));
        assert!(sddl_inherits_private("D:AI(A;;FA;;;AU)(A;ID;FA;;;SY)", user), "its own is not this one's to judge");
        assert!(!sddl_inherits_private("D:AI(A;ID;FA;;;SY)(A;ID;0x1301bf;;;AU)", user), "handed down, and open all the same");
        assert!(!sddl_inherits_private("D:AI(A;ID;FA;;;SY)(A;ID;FA;;;S-1-5-21-1-2-3-1002)", user), "another user's");
        assert!(!sddl_inherits_private("D:PAI(A;ID;FA;;;SY)", user), "protected");
        for none in ["D:AI", "D:", "D:NO_ACCESS_CONTROL", "D:AI(A;;FA;;;SY)", ""] {
            assert!(!sddl_inherits_private(none, user), "{none:?} inherits nothing");
        }

        // As Chromium leaves the WebView's Network folder and its databases.
        let cap = "S-1-15-3-1024-3239966617-1410756637-3494353204-65451782-2225605771-3526040376-1730753648-3419555762";
        assert!(sddl_is_chromiums(&format!("D:AI(A;;0x1301bf;;;{cap})(A;OICIIO;0x1301bf;;;{cap})(A;OICIID;FA;;;SY)")));
        assert!(sddl_is_chromiums("D:AI(D;;FX;;;WD)(A;ID;FA;;;SY)"));
        assert!(sddl_is_chromiums("D:AI(A;ID;FA;;;SY)"), "inherited alone");
        assert!(!sddl_is_chromiums(&format!("D:PAI(A;;0x1301bf;;;{cap})(A;;FA;;;SY)")), "protected: not what it inherits");
        assert!(!sddl_is_chromiums("D:AI(A;;0x1301bf;;;AU)(A;ID;FA;;;SY)"), "a grant to anyone but a named capability");
        assert!(!sddl_is_chromiums("D:AI(A;;FA;;;S-1-15-2-1)(A;ID;FA;;;SY)"), "every AppContainer");
        assert!(!sddl_is_chromiums("D:AI(A;;FA;;;S-1-15-3-1)(A;ID;FA;;;SY)"), "a capability every store app may have");
    }

    #[test]
    fn random_hex_is_long_lowercase_hex_and_never_repeats() {
        let all: Vec<String> = (0..1000).map(|_| random_hex(16)).collect();
        for s in &all {
            assert_eq!(s.len(), 32);
            assert!(s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')), "{s}");
        }
        let unique: std::collections::HashSet<&String> = all.iter().collect();
        assert_eq!(unique.len(), all.len());
        assert_eq!(random_hex(20).len(), 40);
        assert_eq!(random_hex(32).len(), 64);
    }

    #[test]
    fn same_tells_equal_from_unequal() {
        assert!(same("abc123", "abc123"));
        assert!(same("", ""));
        assert!(!same("abc124", "abc123"));
        assert!(!same("bbc123", "abc123"));
        assert!(!same("abc12", "abc123"));
        assert!(!same("abc1234", "abc123"));
        assert!(!same("", "abc123"));
    }
}
