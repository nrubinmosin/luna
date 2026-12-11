//! The driver supplies the environment ID with the engine-visible volume.
//! Neither marker is a session setting.

use super::EnvironmentPolicy;
#[cfg(target_os = "linux")]
use crate::environments::{EnvironmentId, EnvironmentName, GUEST_ENV, SUFFIX};
#[cfg(target_os = "linux")]
use std::path::Path;

#[cfg(target_os = "linux")]
pub(super) fn configured() -> Result<Option<EnvironmentPolicy>, &'static str> {
    read(crate::core_volume::root())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn configured() -> Result<Option<EnvironmentPolicy>, &'static str> {
    Ok(None)
}

#[cfg(target_os = "linux")]
pub(super) fn read(volume: Option<&Path>) -> Result<Option<EnvironmentPolicy>, &'static str> {
    match (std::env::var_os(GUEST_ENV), volume) {
        (None, None) => Ok(None),
        (Some(id), Some(volume)) => policy(id.into_string().map_err(|_| "invalid environment ID")?, volume).map(Some),
        _ => Err("Docker environment startup needs both its identity and volume"),
    }
}

#[cfg(target_os = "linux")]
fn policy(id: String, volume: &Path) -> Result<EnvironmentPolicy, &'static str> {
    let id = EnvironmentId::try_from(id).map_err(|_| "invalid environment ID")?;
    let directory = volume.parent().filter(|_| volume.file_name().is_some_and(|p| p == "_data")).ok_or("invalid environment volume")?;
    let name = directory.file_name().and_then(|name| name.to_str()).ok_or("invalid environment volume")?;
    let environment = EnvironmentName::try_from(name.strip_suffix(SUFFIX).ok_or("invalid environment volume")?.to_owned())
        .map_err(|_| "invalid environment volume")?;
    let work = volume.join("work");
    if work.canonicalize().ok().as_deref() != Some(work.as_path()) || !work.is_dir() {
        return Err("invalid environment work directory");
    }
    let management = environment.volume();
    Ok(EnvironmentPolicy { id: id.into(), work, management_container: management.clone(), management_volume: management })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn driver_identity_and_volume_determine_owned_work() {
        let stage = tempfile::tempdir().unwrap();
        let volume = stage.path().canonicalize().unwrap().join(format!("guard{SUFFIX}/_data"));
        let id = "21fa6bfed9a2c01dbc3fbc9552af2910";
        assert!(policy(id.into(), &volume).is_err(), "missing work");
        std::fs::create_dir_all(volume.join("work")).unwrap();
        let env = policy(id.into(), &volume).unwrap();
        assert_eq!(env.id, id);
        assert_eq!(env.work, volume.join("work"));
        assert_eq!(env.management_container, format!("guard{SUFFIX}"));
        assert_eq!(env.management_volume, env.management_container);
        assert!(policy("wrong".into(), &volume).is_err());
        assert!(policy(id.into(), stage.path()).is_err());
        std::fs::remove_dir(&env.work).unwrap();
        std::os::unix::fs::symlink(stage.path(), &env.work).unwrap();
        assert!(policy(id.into(), &volume).is_err(), "linked work");
    }
}
