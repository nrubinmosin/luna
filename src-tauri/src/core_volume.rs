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
    let expected = || "The environment needs its data and projects volumes at /home/agent and /home/agent/projects".to_owned();
    if volume != Path::new(crate::environments::HOME)
        || data != Path::new(crate::environments::DATA)
        || volume.canonicalize().ok().as_deref() != Some(volume)
    {
        return Err(expected());
    }
    #[cfg(target_os = "linux")]
    {
        use crate::held::Dir;
        let parent = Dir::viewer_root(Path::new("/home")).map_err(|_| expected())?;
        let home = parent.browser_child("agent").map_err(|_| expected())?;
        let projects = home.browser_child("projects").map_err(|_| expected())?;
        let data = home.browser_child(".luna").map_err(|_| expected())?;
        if parent.same_mount(&home).map_err(|_| expected())?
            || home.same_mount(&projects).map_err(|_| expected())?
            || !home.same_mount(&data).map_err(|_| expected())?
        {
            return Err(expected());
        }
    }
    Ok(())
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
