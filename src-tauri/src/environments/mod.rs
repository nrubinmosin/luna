#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) mod acceptance_test;
pub(crate) mod approvals;
pub(crate) mod artifact;
pub(crate) mod control;
pub(crate) mod coordinator;
pub(crate) mod driver;
pub(crate) mod guard;
pub(crate) mod image;
mod image_claims;
#[cfg(target_os = "linux")]
pub(crate) mod inspect;
pub(crate) mod monitor;
mod process;
#[cfg(luna_test)]
pub(crate) mod provision_test;
pub(crate) mod seed;
mod store;
pub(crate) mod update;
pub(crate) const PROXY_MARKER: &str = "LUNA_DOCKER_PROXY";
pub(crate) use crate::core_volume::DRIVER_VOLUME as GUEST_VOLUME;
pub(crate) use store::DIRECTORY;

use serde::{Deserialize, Serialize};

const VOLUME_PARENT: &str = "/var/lib/docker/volumes/";
const SOCKET_TAIL: &str = "/_data/luna/core/core-0000000000000000.sock";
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
    // Linux sockaddr_un.sun_path holds 108 bytes including the NUL.
    pub(crate) const MAX: usize = 107 - VOLUME_PARENT.len() - SUFFIX.len() - SOCKET_TAIL.len();

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    fn versioned(&self, role: &str) -> String {
        let test = if cfg!(luna_test) { "-test" } else { "" };
        format!("{}-{role}-v2{test}", self.0)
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

    // The guest paths stay stable across Recreate. This keeps old absolute
    // account paths valid and the longest core socket within sun_path.
    fn root(&self) -> String {
        format!("{VOLUME_PARENT}{}/_data", self.name.volume())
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
