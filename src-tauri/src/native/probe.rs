//! Windows test build only. A single operator exchange beside the disposable
//! fixture, outside the drive file, logs, process arguments and guest mounts.
use crate::{boundary, secret};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub(super) fn handoff(stage: &Path, challenge: &str, submit: bool) -> io::Result<Option<String>> {
    let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
    let build = stage.parent().ok_or_else(refused)?;
    let dir = build.join("probe-signin");
    if build.file_name().and_then(|s| s.to_str()) != Some("test-build")
        || !stage.file_name().is_some_and(|s| s.to_string_lossy().starts_with("provision-"))
        || boundary::is_link(&fs::symlink_metadata(build)?)
        || !secret::acl::private_directory(&dir, true)?
        || challenge.is_empty()
        || challenge.len() > 8192
    {
        return Err(refused());
    }
    let output = dir.join("out.txt");
    let input = dir.join("in.txt");
    if !submit {
        if input.try_exists()? {
            return Err(refused());
        }
        secret::create_private(&output)?.write_all(challenge.as_bytes())?;
        return Ok(None);
    }
    // A reply belongs only to the same challenge, still on screen.
    if secret::read_own_private(&output, 8192)?.as_deref() != Some(challenge.as_bytes()) {
        return Err(refused());
    }
    let bytes = secret::read_own_private(&input, 2048)?.ok_or_else(refused)?;
    fs::remove_file(input)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| refused())?.trim_start_matches('\u{feff}').trim();
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(refused());
    }
    Ok(Some(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_signin_refuses_replacement_links_and_multiline_input() {
        let root = tempfile::tempdir().unwrap();
        let build = root.path().join("test-build");
        let stage = build.join("provision-fixture");
        let dir = build.join("probe-signin");
        fs::create_dir_all(&stage).unwrap();
        secret::private_dir(&dir).unwrap();
        let input = dir.join("in.txt");
        assert!(handoff(&stage, "first", false).is_ok());
        // The probe runs unelevated. CI can give new files to Administrators.
        secret::acl::own_for_test(&dir.join("out.txt")).unwrap();
        assert!(handoff(&stage, "second", false).is_err());
        assert!(handoff(&stage, "second", true).is_err());
        let other = dir.join("other");
        fs::write(&other, "test").unwrap();
        secret::acl::own_for_test(&other).unwrap();
        fs::hard_link(&other, &input).unwrap();
        assert!(handoff(&stage, "first", true).is_err());
        fs::remove_file(&input).unwrap();
        fs::write(&input, "two\nlines").unwrap();
        secret::acl::own_for_test(&input).unwrap();
        assert!(handoff(&stage, "first", true).is_err());
        assert!(!input.exists());
        fs::write(&input, "fixture\r\n").unwrap();
        secret::acl::own_for_test(&input).unwrap();
        assert!(handoff(&stage, "first", true).is_ok_and(|v| v.as_deref() == Some("fixture")));
        assert!(!input.exists());
    }
}
