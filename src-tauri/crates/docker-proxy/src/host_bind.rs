//! The private control link carries source spellings to the Windows host.
//! Only the host can resolve them and decide what they may expose.
use serde::{Deserialize, Serialize};

pub const DESCRIPTION_PREFIX: &str = "Windows path ";
pub const CONTROL_REVISION: u32 = 7;
pub const WORKLOAD: &str = "io.github.nrubinmosin.luna.workload";
pub const STAMP: &str = "io.github.nrubinmosin.luna.receipt";
pub const RESERVATION_GRACE_SECS: u64 = 600;

pub const OWN_LIMIT: &str = "this environment already has as many Windows folder mounts as Luna records for one";
pub const SHARED_LIMIT: &str = "Luna has no room to record another Windows folder mount";

/// Which limit on recorded binds a reservation met.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Full {
    /// What one environment may have.
    Environment,
    /// What all of them may have together.
    Shared,
}

impl Full {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Environment => OWN_LIMIT,
            Self::Shared => SHARED_LIMIT,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bind {
    pub source: String,
    pub read_only: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub id: String,
    pub environment: String,
    pub binds: Vec<Bind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_join: Option<crate::net_join::Join>,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Check,
    Reserve,
    Verify,
    Commit,
    Release,
    NetworkCheck,
    NetworkVerify,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: String,
    pub read_only: bool,
    pub identity: String,
    pub parents: Vec<String>,
}

pub fn overlaps(a: &Source, b: &Source) -> bool {
    if a.read_only && b.read_only {
        return false;
    }
    let path_a = Backend::Vmm.source(&a.path).map(|p| p.to_lowercase());
    let path_b = Backend::Vmm.source(&b.path).map(|p| p.to_lowercase());
    let related = path_a.zip(path_b).is_some_and(|(a, b)| {
        let (a, b) = (std::path::Path::new(&a), std::path::Path::new(&b));
        a.starts_with(b) || b.starts_with(a)
    });
    related || a.identity == b.identity || a.parents.contains(&b.identity) || b.parents.contains(&a.identity)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Resolved {
    pub source: Source,
    pub granted: bool,
    pub remember_folder: Option<String>,
}

const DESKTOP: &str = "/run/desktop/mnt/host/";
pub(crate) const ALIASES: [&str; 3] = [DESKTOP, "/host_mnt/", "/mnt/host/"];

/// Parse absolute drive-letter forms only. The VM has other mounts that
/// cannot be mapped to a Windows file from their source spelling.
pub fn windows_source(source: &str) -> Option<String> {
    let (drive, tail) = if let Some(tail) = ALIASES.iter().find_map(|prefix| source.strip_prefix(prefix)) {
        let (drive, tail) = tail.split_once('/')?;
        (drive.as_bytes(), tail)
    } else {
        let (drive, tail) = source.split_once(':')?;
        (drive.as_bytes(), tail.strip_prefix(['/', '\\'])?)
    };
    let [drive] = drive else { return None };
    let valid = |part: &str| {
        !part.is_empty()
            && !part.ends_with(['.', ' '])
            && !part.contains([':', '<', '>', '"', '|', '?', '*'])
            && !part.eq_ignore_ascii_case("docker.sock")
            && !part.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    };
    let tail = tail.trim_end_matches(['/', '\\']);
    if !drive.is_ascii_alphabetic() || !tail.split(['/', '\\']).all(valid) {
        return None;
    }
    Some(format!("{}:\\{}", char::from(drive.to_ascii_uppercase()), tail.replace('/', "\\")))
}

#[derive(Clone, Copy)]
pub enum Backend {
    Vmm,
    Wsl2,
}

impl Backend {
    pub fn from_kernel(kernel: &str) -> Option<Self> {
        let kernel = kernel.to_ascii_lowercase();
        if kernel.ends_with("-linuxkit") {
            Some(Self::Vmm)
        } else if kernel.contains("microsoft-standard-wsl2") {
            Some(Self::Wsl2)
        } else {
            None
        }
    }

    pub fn source(self, path: &str) -> Option<String> {
        let path = windows_source(path)?;
        let drive = char::from(path.as_bytes()[0].to_ascii_lowercase());
        let prefix = match self {
            Self::Vmm => "/host_mnt/",
            Self::Wsl2 => DESKTOP,
        };
        Some(format!("{prefix}{drive}/{}", path[3..].replace('\\', "/")))
    }
}

#[cfg(test)]
#[test]
fn host_bind_sources_map_to_one_drive_spelling() {
    for form in [r"E:\work\repo", "E:/work/repo", "/run/desktop/mnt/host/e/work/repo", "/host_mnt/e/work/repo", "/mnt/host/E/work/repo"] {
        assert_eq!(windows_source(form).as_deref(), Some(r"E:\work\repo"));
        assert_eq!(Backend::Vmm.source(form).as_deref(), Some("/host_mnt/e/work/repo"));
        assert_eq!(Backend::Wsl2.source(form).as_deref(), Some("/run/desktop/mnt/host/e/work/repo"));
    }
    for form in [r"E:\", r"E:repo", r"\\server\share", "/host_mnt/e", "/run/desktop/mnt/host/e/../c/file", "/outside", "E:/a:b", "E:/a."] {
        assert!(windows_source(form).is_none(), "{form}");
    }
}
