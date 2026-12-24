//! The exact Linux executable a window can provision. The cache is not an
//! authority: provisioning gets a verified byte snapshot, never a pathname
//! that can be reopened after verification.

use crate::held::Dir;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
#[cfg(luna_test)]
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

pub(crate) const TARGET: &str = "linux-x86_64";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/nrubinmosin/luna/releases/download";
pub(super) const DOMAIN: &[u8] = b"Luna environment-core v1\n";
const CORE_MAX: usize = 256 << 20;
const SIG_MAX: usize = 4096;
pub(crate) const CACHE: &str = "environment-cores";

type Error = String;

struct Release {
    name: String,
    version: String,
}

impl Release {
    fn exact(current: &str, version: &str, target: &str) -> Result<Self, Error> {
        if target != TARGET {
            return Err(format!("unsupported Linux core target {target:?}"));
        }
        if version != current {
            return Err(format!("the Linux core must match Luna {current}, not {version}"));
        }
        let parsed = semver::Version::parse(version).map_err(|e| e.to_string())?;
        if !parsed.build.is_empty() || parsed.to_string() != version {
            return Err("the Linux core needs a release version".into());
        }
        Ok(Self { name: format!("rm-luna-{version}-{TARGET}"), version: version.into() })
    }

    fn url(&self) -> String {
        format!("{RELEASES}/v{}/{}", self.version, self.name)
    }

    fn cache_name(&self) -> String {
        format!("{}.verified", self.name)
    }

    fn verify(&self, bytes: &[u8], signature: &[u8], pubkey: &str) -> Result<(), Error> {
        check_elf(bytes)?;
        if signature.is_empty() || signature.len() > SIG_MAX {
            return Err("invalid Linux core signature length".into());
        }
        let signature = std::str::from_utf8(signature).map_err(|_| "the Linux core signature is not text")?;
        let sig = crate::release_signature::verify(&signed_bytes(bytes), signature, pubkey, false)?;
        let expected = format!("purpose:environment-core\tluna_version:{}\ttarget:{TARGET}\tfile:{}", self.version, self.name);
        // No optional, repeated or unknown claims, including installer version.
        if sig.trusted_comment().split_once('\t').is_none_or(|(time, claims)| {
            time.strip_prefix("timestamp:").is_none_or(|s| s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()))
                || claims != expected
        }) {
            return Err("the Linux core signature is not for this purpose, version, target and file".into());
        }
        Ok(())
    }
}

fn check_elf(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() < 64 || !bytes.starts_with(b"\x7fELF\x02\x01\x01") || !matches!(bytes[16..20], [2 | 3, 0, 62, 0]) {
        return Err("the Linux core is not an x86-64 ELF executable".into());
    }
    Ok(())
}

fn signed_bytes(core: &[u8]) -> Vec<u8> {
    // Older installers can accept signatures without a version. They check
    // the raw file, so even the older reader cannot accept this signature on
    // the core. The signed input is a domain and binary SHA-256, not an exe.
    let mut signed = DOMAIN.to_vec();
    signed.extend_from_slice(&Sha256::digest(core));
    signed
}

pub(crate) struct VerifiedCore {
    release: Release,
    directory: Dir,
    #[cfg(luna_test)]
    local: Option<(String, [u8; 32])>,
}

impl VerifiedCore {
    /// Pass these very bytes to the copy operation (e.g. on stdin). Do not
    /// give a second process the name of a file the verifier already closed.
    pub(crate) fn bytes_for_copy(&self) -> Result<Vec<u8>, Error> {
        #[cfg(luna_test)]
        if let Some((name, digest)) = &self.local {
            let bytes = local_bytes(&self.directory, name)?;
            if <[u8; 32]>::from(Sha256::digest(&bytes)) != *digest {
                return Err("the Linux test core changed after it was selected".into());
            }
            return Ok(bytes);
        }
        read_cache(&self.directory, &self.release, crate::desktop::updater::pubkey())?
            .ok_or_else(|| "the verified Linux core is missing from the cache".into())
    }
}

/// Run off the window's loop. Neither a release version nor a download URL
/// can be chosen by a guest, a manifest or an environment variable.
pub(crate) fn linux_core(version: &str, target: &str) -> Result<VerifiedCore, Error> {
    let release = Release::exact(VERSION, version, target)?;
    let root = crate::paths::data_dir();
    let held = Dir::open_itself(&root).map_err(|e| format!("cannot open Luna's data directory: {e}"))?;

    #[cfg(luna_test)]
    {
        let path = std::env::var_os("LUNA_TEST_LINUX_CORE").ok_or("set LUNA_TEST_LINUX_CORE to the staged Linux test core")?;
        let (directory, name) = local_staged(&root, &held, Path::new(&path))?;
        let bytes = local_bytes(&directory, &name)?;
        Ok(VerifiedCore { release, directory, local: Some((name, Sha256::digest(bytes).into())) })
    }
    #[cfg(not(luna_test))]
    {
        let directory = held.child_dir(CACHE, true).map_err(|e| e.to_string())?.ok_or("cannot make the Linux core cache")?;
        obtain(&directory, &release, crate::desktop::updater::pubkey(), download)?;
        Ok(VerifiedCore { release, directory })
    }
}

/// The test fingerprint hashes the test flavor as well as the core sources.
/// A release build of the same version cannot pass this check for a test
/// window. The provisioner calls this on the guest's first Welcome.
pub(crate) fn check_guest(welcome: &crate::ipc::Welcome) -> Result<(), Error> {
    if welcome.version != VERSION || welcome.fingerprint != env!("LUNA_CORE_FP") {
        return Err("the guest core does not match Luna's version, sources and build flavor".into());
    }
    Ok(())
}

#[cfg(luna_test)]
fn local_staged(root: &Path, held: &Dir, path: &Path) -> Result<(Dir, String), Error> {
    let staging = "environment-test";
    let name = path
        .strip_prefix(root.join(staging))
        .ok()
        .and_then(|p| {
            let mut parts = p.components();
            match (parts.next(), parts.next()) {
                (Some(std::path::Component::Normal(name)), None) => name.to_str(),
                _ => None,
            }
        })
        .ok_or("the Linux test core must be a plain file directly under Luna's environment-test directory")?;
    let directory = held.child_dir(staging, false).map_err(|e| e.to_string())?.ok_or("the Linux test core staging directory is missing")?;
    Ok((directory, name.into()))
}

#[cfg(luna_test)]
fn local_bytes(directory: &Dir, name: &str) -> Result<Vec<u8>, Error> {
    let file = directory.open_file(name).map_err(|e| e.to_string())?.ok_or("the staged Linux test core is missing")?;
    crate::secret::own_file(&file).map_err(|e| e.to_string())??;
    let bytes = read_bounded(file, CORE_MAX)?;
    check_elf(&bytes)?;
    Ok(bytes)
}

fn obtain(
    dir: &Dir,
    release: &Release,
    pubkey: &str,
    fetch: impl FnOnce(&Release) -> Result<(Vec<u8>, Vec<u8>), Error>,
) -> Result<(), Error> {
    // One download at a time in this window. Across processes cache readers
    // see only complete records; each writer uses its own temporary file.
    static FETCH: Mutex<()> = Mutex::new(());
    let _guard = FETCH.lock().unwrap_or_else(|e| e.into_inner());
    // A previous process may have died before publishing its record. Clean
    // even on a hit, without opening a fresh download or touching its record.
    let _ = dir.sweep_locked_temps(is_partial);
    // A corrupt cache can be replaced, but it is never used as a fallback.
    if matches!(read_cache(dir, release, pubkey), Ok(Some(_))) {
        drop_other_versions(dir, release);
        return Ok(());
    }
    let (body, signature) = fetch(release)?;
    if body.len() > CORE_MAX {
        return Err("the Linux core exceeds the download limit".into());
    }
    release.verify(&body, &signature, pubkey)?;
    install_cache(dir, release, &body, &signature).or_else(|e| {
        // Windows can refuse replacement while another process has the
        // destination open. That is fine if a verified copy is already there.
        if matches!(read_cache(dir, release, pubkey), Ok(Some(_))) {
            Ok(())
        } else {
            Err(e.to_string())
        }
    })?;
    drop_other_versions(dir, release);
    Ok(())
}

/// Removes the cores of other Luna versions: only this one's is ever read, and
/// each is tens of megabytes. Once this one's is there, so that a failed
/// download removes nothing. Another version's a process still has open goes
/// next time.
fn drop_other_versions(dir: &Dir, release: &Release) {
    let Ok(entries) = dir.entries() else { return };
    for (name, kind) in entries {
        if kind != crate::held::EntryKind::File || name == release.cache_name() || !is_record(&name) {
            continue;
        }
        match dir.remove_single_file(&name) {
            Ok(()) => crate::log::info("environments", &format!("removed the Linux core of another Luna version, {name}")),
            Err(e) => crate::log::warn("environments", &format!("cannot remove the Linux core of another Luna version, {name}: {e}")),
        }
    }
}

/// Whether `Release::cache_name` made the name.
fn is_record(name: &str) -> bool {
    name.strip_prefix("rm-luna-")
        .and_then(|s| s.strip_suffix(&format!("-{TARGET}.verified")))
        .is_some_and(|version| semver::Version::parse(version).is_ok())
}

fn download(release: &Release) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let agent = crate::http::Agent::new(crate::http::Timeouts {
        connect: Duration::from_secs(15),
        read: Duration::from_secs(30),
        total: Some(Duration::from_secs(300)),
    })?;
    download_from(agent, &release.url())
}

fn download_from(agent: crate::http::Agent, url: &str) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let get = |url: &str, limit| {
        let response = agent.get(url).call().map_err(|e| e.to_string())?;
        if response.status() != 200 {
            return Err(format!("expected a full Linux core release asset, got HTTP {}", response.status()));
        }
        response.bytes(limit)
    };
    let sig = get(&format!("{url}.sig"), SIG_MAX)?;
    Ok((get(url, CORE_MAX)?, sig))
}

fn read_bounded(reader: impl Read, max: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader.take(max as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("the cached Linux core exceeds its size limit".into());
    }
    Ok(bytes)
}

fn read_cache(dir: &Dir, release: &Release, pubkey: &str) -> Result<Option<Vec<u8>>, Error> {
    let Some(mut file) = dir.open_file(&release.cache_name()).map_err(|e| e.to_string())? else { return Ok(None) };
    crate::secret::private_file(&file).map_err(|e| e.to_string())??;
    let mut size = [0; 4];
    file.read_exact(&mut size).map_err(|e| e.to_string())?;
    let size = u32::from_le_bytes(size) as usize;
    if size == 0 || size > SIG_MAX {
        return Err("invalid cached Linux core signature length".into());
    }
    let mut sig = vec![0; size];
    file.read_exact(&mut sig).map_err(|e| e.to_string())?;
    let body = read_bounded(file, CORE_MAX)?;
    release.verify(&body, &sig, pubkey)?;
    Ok(Some(body))
}

fn is_partial(name: &str) -> bool {
    name.strip_prefix("core-")
        .and_then(|s| s.strip_suffix(".partial"))
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn create_partial(dir: &Dir, name: &str) -> io::Result<std::fs::File> {
    let file = dir.create_new(name, true)?;
    #[cfg(unix)]
    if let Err(e) = file.try_lock() {
        dir.remove_staged(&file, name);
        return Err(match e {
            std::fs::TryLockError::WouldBlock => io::ErrorKind::WouldBlock.into(),
            std::fs::TryLockError::Error(e) => e,
        });
    }
    Ok(file)
}

fn install_cache(dir: &Dir, release: &Release, body: &[u8], signature: &[u8]) -> io::Result<()> {
    // One record makes publication of the body and its signature atomic.
    let name = format!("core-{}.partial", crate::secret::random_hex(16));
    let mut file = create_partial(dir, &name)?;
    let result = (|| {
        file.write_all(&(signature.len() as u32).to_le_bytes())?;
        file.write_all(signature)?;
        file.write_all(body)?;
        file.sync_all()?;
        dir.rename(dir, &file, &name, &release.cache_name(), true)
    })();
    if result.is_err() {
        #[cfg(unix)]
        dir.remove_staged(&file, &name);
        #[cfg(not(unix))]
        dir.remove_file(&file, &name);
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::desktop::updater::tests::Key;

    const fn elf() -> [u8; 64] {
        let mut bytes = [0; 64];
        bytes[0] = 127;
        bytes[1] = b'E';
        bytes[2] = b'L';
        bytes[3] = b'F';
        bytes[4] = 2;
        bytes[5] = 1;
        bytes[6] = 1;
        bytes[16] = 3;
        bytes[18] = 62;
        bytes
    }

    const BODY: [u8; 64] = elf();
    const COMMENT: &str =
        "timestamp:1763500000\tpurpose:environment-core\tluna_version:0.20.0\ttarget:linux-x86_64\tfile:rm-luna-0.20.0-linux-x86_64";

    fn sign(key: &Key, claims: &str) -> String {
        // openssl dgst -blake2b512 of DOMAIN || SHA256(BODY).
        let hex = "c6a673ba898cd00218b7f615531f5b825e622cde87a469c5872d9137a6fb06a51158f3933958f9c93f977642f55c5643f6041648b3fab58554c01675920fbe77";
        let hash = std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap());
        key.sign_prehashed(&hash, claims)
    }

    pub(crate) fn signed_core(key: &Key) -> ([u8; 64], String) {
        (BODY, sign(key, COMMENT))
    }

    pub(crate) fn signed_core_frame(body: &[u8]) -> Vec<u8> {
        signed_bytes(body)
    }

    #[test]
    fn only_this_versions_record_stays_once_it_is_there() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(tmp.path()).unwrap();
        let release = release();
        let key = Key::new(*b"luna-key");
        let sig = sign(&key, COMMENT);
        let (old, newer) = ("rm-luna-0.19.0-linux-x86_64.verified", "rm-luna-0.21.0-beta.1-linux-x86_64.verified");
        let theirs = ["rm-luna-mine-linux-x86_64.verified", "notes.verified"];
        let write = |names: &[&str]| names.iter().for_each(|n| std::fs::write(tmp.path().join(n), b"core").unwrap());
        let there = |name: &str| tmp.path().join(name).exists();
        write(&[old, newer]);
        write(&theirs);
        assert!(obtain(&dir, &release, &key.public(), |_| Err("offline".into())).is_err());
        assert!(there(old) && there(newer), "a failed download removes nothing");
        obtain(&dir, &release, &key.public(), |_| Ok((BODY.to_vec(), sig.clone().into_bytes()))).unwrap();
        assert!(!there(old) && !there(newer), "only one version's is ever read");
        write(&[old]);
        obtain(&dir, &release, &key.public(), |_| panic!("cache hit must not fetch")).unwrap();
        assert!(!there(old), "on a hit too");
        assert!(theirs.iter().all(|n| there(n)), "not Luna's naming");
        assert_eq!(read_cache(&dir, &release, &key.public()).unwrap().unwrap(), BODY);
    }

    #[test]
    fn abandoned_partials_are_reclaimed_beside_a_valid_record() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(tmp.path()).unwrap();
        let release = release();
        let key = Key::new(*b"luna-key");
        let sig = sign(&key, COMMENT);
        install_cache(&dir, &release, &BODY, sig.as_bytes()).unwrap();

        let old = |digit: &str| {
            let name = format!("core-{}.partial", digit.repeat(32));
            let file = create_partial(&dir, &name).unwrap();
            file.set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::now() - Duration::from_secs(600))).unwrap();
            (name, file)
        };
        let (abandoned, file) = old("a");
        drop(file);
        let (active, writer) = old("b");
        let unrelated = "core-user.partial";
        std::fs::write(tmp.path().join(unrelated), b"keep").unwrap();

        obtain(&dir, &release, &key.public(), |_| panic!("cache hit must not fetch")).unwrap();
        assert!(!tmp.path().join(abandoned).exists());
        assert!(tmp.path().join(&active).is_file());
        assert!(tmp.path().join(unrelated).is_file());
        assert_eq!(read_cache(&dir, &release, &key.public()).unwrap().unwrap(), BODY);
        drop(writer);
        obtain(&dir, &release, &key.public(), |_| panic!("cache hit must not fetch")).unwrap();
        assert!(!tmp.path().join(active).exists());
    }

    fn release() -> Release {
        Release::exact("0.20.0", "0.20.0", TARGET).unwrap()
    }

    #[test]
    fn exact_release_only() {
        assert_eq!(release().url(), "https://github.com/nrubinmosin/luna/releases/download/v0.20.0/rm-luna-0.20.0-linux-x86_64");
        assert!(Release::exact("0.20.0", "0.20.1", TARGET).is_err());
        assert!(Release::exact("0.20.0", "0.19.0", TARGET).is_err());
        assert!(Release::exact("0.20.0", "0.20.0/latest", TARGET).is_err());
        assert!(Release::exact("0.20.0", "0.20.0", "linux-aarch64").is_err());
        let key = Key::new(*b"luna-key");
        let wrong_version = COMMENT.replace("luna_version:0.20.0", "luna_version:0.20.1");
        let wrong_name = COMMENT.replace("file:rm-luna", "file:luna");
        for wrong in [wrong_version, wrong_name] {
            assert!(release().verify(&BODY, sign(&key, &wrong).as_bytes(), &key.public()).is_err());
        }
    }

    #[test]
    fn rejects_installer_signature() {
        let key = Key::new(*b"luna-key");
        assert!(release().verify(&BODY, key.sign(&BODY, "0.20.0").as_bytes(), &key.public()).is_err());
        let legacy = include_str!("../../fixtures/updater/release-0.20.0.openssl.sig");
        let legacy_key = include_str!("../../fixtures/updater/tauri.key.pub");
        assert!(release().verify(&BODY, legacy.as_bytes(), legacy_key).is_err());

        // Even a valid signature over our framed digest cannot pass with
        // the installer's or the future image descriptor's claims.
        for claims in ["timestamp:1763500000\tfile:setup.exe\tversion:0.20.0", "timestamp:1763500000\tpurpose:environment-image\tversion:1"]
        {
            let sig = sign(&key, claims);
            assert!(crate::release_signature::verify(&signed_bytes(&BODY), &sig, &key.public(), false).is_ok());
            assert!(release().verify(&BODY, sig.as_bytes(), &key.public()).is_err());
        }
    }

    #[test]
    fn rejects_wrong_target() {
        let key = Key::new(*b"luna-key");
        let wrong = COMMENT.replace("target:linux-x86_64", "target:linux-aarch64");
        assert!(release().verify(&BODY, sign(&key, &wrong).as_bytes(), &key.public()).is_err());
        let mut arm = BODY;
        arm[18] = 183;
        assert!(check_elf(&arm).is_err());
    }

    #[test]
    fn refuses_wrong_key_bad_claims_and_truncated_bodies() {
        let key = Key::new(*b"luna-key");
        let sig = sign(&key, COMMENT);
        let verify = |body: &[u8], sig: &str| release().verify(body, sig.as_bytes(), &key.public());
        assert!(verify(&BODY, &sig).is_ok());
        let other = Key::new(*b"luna-key");
        assert!(verify(&BODY, &sign(&other, COMMENT)).is_err());
        assert!(verify(&BODY[..63], &sig).is_err());
        assert!(verify(&BODY, &sig[..sig.len() - 8]).is_err());
        assert!(verify(&BODY, &"A".repeat(SIG_MAX + 1)).is_err());
        let mut modified = BODY;
        modified[63] = 42;
        assert!(verify(&modified, &sig).is_err());
        for bad in [
            format!("{COMMENT}\tversion:0.20.0"),
            format!("{COMMENT}\ttarget:linux-x86_64"),
            format!("{COMMENT}\tpurpose:environment-core"),
            COMMENT.replace("luna_version:", "luna_version="),
            COMMENT.replace("timestamp:1763500000", "timestamp:forever"),
        ] {
            assert!(verify(&BODY, &sign(&key, &bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn rechecks_cached_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(tmp.path()).unwrap();
        let release = release();
        let key = Key::new(*b"luna-key");
        let sig = sign(&key, COMMENT);
        install_cache(&dir, &release, &BODY, sig.as_bytes()).unwrap();
        assert_eq!(read_cache(&dir, &release, &key.public()).unwrap().unwrap(), BODY);
        let mut corrupt = BODY;
        corrupt[63] = 1;
        install_cache(&dir, &release, &corrupt, sig.as_bytes()).unwrap();
        assert!(read_cache(&dir, &release, &key.public()).is_err());
        obtain(&dir, &release, &key.public(), |_| Ok((BODY.to_vec(), sig.into_bytes()))).unwrap();
        assert_eq!(read_cache(&dir, &release, &key.public()).unwrap().unwrap(), BODY);
        assert_eq!(dir.entries().unwrap().len(), 1);
    }

    #[test]
    fn failed_download_preserves_verified_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(tmp.path()).unwrap();
        let release = release();
        let key = Key::new(*b"luna-key");
        let sig = sign(&key, COMMENT);
        let got = obtain(&dir, &release, &key.public(), |_| {
            // A second process got there first. Our short download cannot
            // replace its verified record.
            install_cache(&dir, &release, &BODY, sig.as_bytes()).unwrap();
            Ok((BODY[..32].to_vec(), sig.clone().into_bytes()))
        });
        assert!(got.is_err());
        assert_eq!(read_cache(&dir, &release, &key.public()).unwrap().unwrap(), BODY);
        obtain(&dir, &release, &key.public(), |_| panic!("a cache hit needs no download")).unwrap();
        assert_eq!(dir.entries().unwrap().len(), 1);
    }

    #[test]
    fn download_refuses_an_oversize_signature_and_short_http_body() {
        use crate::desktop::updater::tests::{ok, serve};
        let agent = crate::http::Agent::new(crate::http::Timeouts {
            connect: Duration::from_secs(2),
            read: Duration::from_secs(2),
            total: Some(Duration::from_secs(5)),
        })
        .unwrap();
        let url = serve(vec![ok(&vec![b'A'; SIG_MAX + 1])]);
        assert!(download_from(agent, &format!("{url}/core")).unwrap_err().contains("larger than"));
        let url = serve(vec![ok(b"signature"), b"HTTP/1.1 200 OK\r\nContent-Length: 64\r\nConnection: close\r\n\r\nshort".to_vec()]);
        assert!(download_from(agent, &format!("{url}/core")).is_err());
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn refuses_a_link_where_the_cache_belongs() {
        use crate::desktop::updater::tests::{link_dir, unlink_dir};
        let tmp = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let link = tmp.path().join(CACHE);
        link_dir(&link, target.path());
        let root = Dir::open_itself(tmp.path()).unwrap();
        let refused = root.child_dir(CACHE, true).is_err();
        unlink_dir(&link);
        assert!(refused);
        assert_eq!(target.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn cannot_read_a_hard_link_as_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Dir::open_itself(tmp.path()).unwrap();
        let release = release();
        let key = Key::new(*b"luna-key");
        let sig = sign(&key, COMMENT);
        install_cache(&dir, &release, &BODY, sig.as_bytes()).unwrap();
        std::fs::hard_link(tmp.path().join(release.cache_name()), tmp.path().join("another-name")).unwrap();
        assert!(read_cache(&dir, &release, &key.public()).is_err());
    }

    #[cfg(luna_test)]
    #[test]
    fn test_override_stays_in_its_staging_directory_and_guest_must_match() {
        let tmp = tempfile::tempdir().unwrap();
        let held = Dir::open_itself(tmp.path()).unwrap();
        let dir = held.child_dir("environment-test", true).unwrap().unwrap();
        let path = tmp.path().join("environment-test/linux-core");
        dir.create_new("linux-core", true).unwrap().write_all(&BODY).unwrap();
        let (dir, name) = local_staged(tmp.path(), &held, &path).unwrap();
        let core = VerifiedCore { release: release(), directory: dir, local: Some((name, Sha256::digest(BODY).into())) };
        assert_eq!(core.bytes_for_copy().unwrap(), BODY);
        let outside = tmp.path().join("environment-test/../linux-core");
        assert!(local_staged(tmp.path(), &held, &outside).is_err());
        std::fs::hard_link(path, tmp.path().join("outside")).unwrap();
        assert!(core.bytes_for_copy().is_err());

        let mut welcome: crate::ipc::Welcome = serde_json::from_value(serde_json::json!({
            "pid": 1, "version": VERSION, "build": "test", "fingerprint": env!("LUNA_CORE_FP"), "started": 0
        }))
        .unwrap();
        check_guest(&welcome).unwrap();
        welcome.version = "0.0.0".into();
        assert!(check_guest(&welcome).is_err());
        welcome.version = VERSION.into();
        welcome.fingerprint = "0000000000000000".into();
        assert!(check_guest(&welcome).is_err());
    }
}
