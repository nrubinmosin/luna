#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) mod acceptance_test;
pub(crate) mod approvals;
pub(crate) mod artifact;
pub(crate) mod control;
pub(crate) mod coordinator;
pub(crate) mod driver;
pub(crate) mod facts;
#[cfg(windows)]
mod host_read;
pub(crate) mod image;
mod image_claims;
#[cfg(target_os = "linux")]
pub(crate) mod inspect;
pub(crate) mod monitor;
mod net_join;
mod process;
mod said;
pub(crate) use process::wait_for_desktop_engine_stop;
#[cfg(luna_test)]
pub(crate) mod provision_test;
pub(crate) mod seed;
mod store;
pub(crate) mod update;
mod work;
pub(crate) const PROXY_MARKER: &str = "LUNA_DOCKER_PROXY";

/// Refuses to start a core in an environment set up by halves: one without
/// its identity, its volumes or the filtered Docker socket would run as a
/// core of this PC, or its sessions with the engine's own socket.
pub(crate) fn check_core_setup() -> Result<(), &'static str> {
    whole_setup(
        std::env::var(PROXY_MARKER).as_deref() == Ok("2"),
        crate::core_volume::root().is_some(),
        std::env::var_os(GUEST_ENV).is_some(),
    )
}

fn whole_setup(proxy: bool, volumes: bool, identity: bool) -> Result<(), &'static str> {
    if proxy == volumes && volumes == identity {
        return Ok(());
    }
    Err("Docker environment startup needs its identity, volumes, and proxy")
}
pub(crate) use crate::core_volume::DRIVER_VOLUME as GUEST_VOLUME;
pub(crate) use store::DIRECTORY;

use serde::{Deserialize, Serialize};

const VOLUME_PARENT: &str = "/var/lib/docker/volumes/";
pub(crate) const HOME: &str = "/home/agent";
pub(crate) const PROJECTS: &str = "/home/agent/projects";
pub(crate) const DATA: &str = "/home/agent/.luna";
const TEST_SUFFIX: &str = if cfg!(luna_test) { "-test" } else { "" };
const SOCKET_PATH: &str = "/home/agent/.luna/core/core-0000000000000000.sock";
const _: () = assert!(SOCKET_PATH.len() <= 107);
pub(crate) use image_claims::PLATFORM;
use image_claims::REPOSITORY;
const SUFFIX: &str = if cfg!(luna_test) { "-luna-test" } else { "-luna" };
pub(crate) const FLAVOR: &str = if cfg!(luna_test) { "test" } else { "release" };

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|hash| hex(hash, 64))
}

pub(crate) use luna_window::identity::EnvironmentId;

fn fresh_id() -> EnvironmentId {
    EnvironmentId::try_from(crate::secret::random_hex(16)).expect("32 lowercase hex digits")
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct EnvironmentName(String);

impl EnvironmentName {
    pub(crate) const MAX: usize = luna_window::identity::MAX_ENVIRONMENT_NAME - TEST_SUFFIX.len();

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn versioned(&self, role: &str) -> String {
        let test = if cfg!(luna_test) { "-test" } else { "" };
        format!("{}-{role}-v2{test}", self.0)
    }

    fn projects(&self) -> String {
        format!("{}-projects{TEST_SUFFIX}", self.0)
    }

    fn volume(&self) -> String {
        format!("{}{SUFFIX}", self.0)
    }
}

impl TryFrom<String> for EnvironmentName {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        if s.len() > Self::MAX
            || !s.as_bytes().first().is_some_and(|b| b.is_ascii_lowercase())
            || !s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        {
            return Err(format!("use 1–{} lowercase letters, digits or hyphens, starting with a letter", Self::MAX));
        }
        Ok(Self(s))
    }
}

impl From<EnvironmentName> for String {
    fn from(name: EnvironmentName) -> Self {
        name.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EnvironmentRecord {
    pub id: EnvironmentId,
    pub name: EnvironmentName,
    pub engine_id: String,
    pub volume: String,
    pub container_id: Option<String>,
    pub image_digest: String,
    pub image_version: u32,
    #[serde(flatten)]
    pub(super) extra: store::Extra,
}

impl EnvironmentRecord {
    fn mountpoint(&self) -> String {
        format!("{VOLUME_PARENT}{}/_data", self.volume)
    }
}

/// A capability from the image verifier, not a deserializable window argument.
#[derive(Debug)]
pub(crate) struct ImageDescriptor {
    repository: String,
    digest: String,
    image_version: u32,
    platform: &'static str,
    installer_contract: u32,
    #[cfg(luna_test)]
    local: bool,
}

impl ImageDescriptor {
    #[cfg(test)]
    pub(crate) fn update_test_offer(installer_contract: u32) -> Self {
        let mut image = Self::from_verified_manifest(REPOSITORY, &format!("sha256:{}", "b".repeat(64)), 2, PLATFORM).unwrap();
        image.installer_contract = installer_contract;
        image
    }

    /// Slice 5 calls this only after authenticating the manifest and checking
    /// its version floor and rollback state.
    fn from_verified_manifest(repository: &str, hash: &str, image_version: u32, platform: &str) -> Result<Self, String> {
        if repository != REPOSITORY || !digest(hash) || image_version == 0 || platform != PLATFORM {
            return Err("invalid verified environment image descriptor".into());
        }
        Ok(Self {
            repository: repository.into(),
            digest: hash.into(),
            image_version,
            platform: PLATFORM,
            installer_contract: 0,
            #[cfg(luna_test)]
            local: false,
        })
    }

    #[cfg(luna_test)]
    pub(crate) fn local_test_image(image_id: &str) -> Result<Self, String> {
        if !digest(image_id) {
            return Err("a local test image needs its immutable sha256 image ID".into());
        }
        Ok(Self {
            repository: String::new(),
            digest: image_id.into(),
            image_version: 0,
            platform: PLATFORM,
            installer_contract: 0,
            local: true,
        })
    }

    fn reference(&self) -> String {
        #[cfg(luna_test)]
        if self.local {
            return self.digest.clone();
        }
        format!("{}@{}", self.repository, self.digest)
    }
}

pub(crate) const GUEST_ENV: &str = "LUNA_DOCKER_ENVIRONMENT";
/// Informational ID for shells, separate from the guest core's startup markers.
pub(crate) const SESSION_ENV: &str = "LUNA_DOCKER_ENVIRONMENT_ID";

#[cfg(test)]
#[test]
fn a_core_starts_with_all_of_an_environments_setup_or_none() {
    for bits in 0..8 {
        let (proxy, volumes, identity) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        assert_eq!(whole_setup(proxy, volumes, identity).is_ok(), bits == 0 || bits == 7, "{proxy} {volumes} {identity}");
    }
}
