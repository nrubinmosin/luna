//! The Docker core's data volume. The driver supplies the stable guest
//! path to the relay, which passes it to the core at startup.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) const DRIVER_VOLUME: &str = "LUNA_ENVIRONMENT_VOLUME";
static VOLUME: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn root() -> Option<&'static Path> {
    VOLUME.get().map(PathBuf::as_path)
}

pub(crate) fn init(data: &Path) -> Result<(), String> {
    let Some(raw) = std::env::var_os(DRIVER_VOLUME) else { return Ok(()) };
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("Docker session cores need Linux x64".into());
    }
    let path = crate::boundary::absolute(raw.to_str().ok_or("The environment volume path is not UTF-8")?)?;
    check_layout(&path, data)?;
    #[cfg(target_os = "linux")]
    {
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        for folder in [data.to_path_buf(), data.join("accounts"), data.join("library")] {
            crate::secret::claim_private(&folder, uid)?;
        }
    }
    VOLUME.set(path).map_err(|_| "The core volume is already set".into())
}

fn check_layout(volume: &Path, data: &Path) -> Result<(), String> {
    let expected = || "The environment needs a plain engine volume with Luna data directly inside it".to_owned();
    let relative = volume.strip_prefix("/var/lib/docker/volumes").map_err(|_| expected())?;
    let parts: Vec<_> = relative.iter().collect();
    if parts.len() != 2 || parts[1] != "_data" || data != volume.join("luna") {
        return Err(expected());
    }
    if std::fs::canonicalize(volume).is_ok_and(|real| real == volume) && std::fs::symlink_metadata(volume).is_ok_and(|meta| meta.is_dir()) {
        Ok(())
    } else {
        Err(expected())
    }
}

/// Never take a persisted host override as authority to select a guest
/// account or library. The driver does not mount any host source there.
pub(crate) fn private_root(data: &Path, name: &str) -> PathBuf {
    data.join(name)
}

pub(crate) fn reject_override(volume: Option<&Path>, path: &str, data: &Path, name: &str) -> Result<(), String> {
    if volume.is_some()
        && !path.is_empty()
        && Path::new(path) != private_root(if name == "library" { volume.unwrap_or(data) } else { data }, name)
    {
        return Err(format!("The environment keeps its {name} in its own volume"));
    }
    Ok(())
}
