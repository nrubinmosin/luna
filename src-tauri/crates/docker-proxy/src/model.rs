//! The modeled subset of the v1.45 create, connect and exec bodies.
//! Keep spelling exact, including Moby's mixed CPU, ID and IP casing.
use super::{
    Error, Result, deny, host_bind,
    proxy::{Proxy, Receipts},
    strict,
};
use rustix::fs::{FileType, Mode, OFlags, fstat, mkdirat, open, openat};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::Path;

type Map<T> = BTreeMap<String, T>;
type Strings = Vec<String>;
pub const OWNER: &str = host_bind::WORKLOAD;
pub const GATEWAY_PRIORITY: &str = "gateway priority needs Docker API v1.48";
pub const TMPFS_OPTION: &str = "unsupported tmpfs option";
pub const INVALID_NAME: &str = "invalid, reserved or ID-shaped name";

macro_rules! object {
    ($name:ident {$($field:ident:$type:ty),* $(,)?})=>{
        #[derive(Default,Serialize,Deserialize)]
        #[allow(non_snake_case)]
        #[serde(deny_unknown_fields)]
        pub struct $name{
            $(#[serde(skip_serializing_if="Option::is_none")]
            pub $field:Option<$type>,)*
        }
    };
}

object!(Empty {});
object!(Health { Test: Strings, Interval: i64, Timeout: i64, StartPeriod: i64, StartInterval: i64, Retries: i64 });
object!(Create {
    Hostname: String,
    Domainname: String,
    User: String,
    AttachStdin: bool,
    AttachStdout: bool,
    AttachStderr: bool,
    ExposedPorts: Map<Empty>,
    Tty: bool,
    OpenStdin: bool,
    StdinOnce: bool,
    Env: Strings,
    Cmd: Strings,
    Healthcheck: Health,
    ArgsEscaped: bool,
    Image: String,
    Volumes: Map<Empty>,
    WorkingDir: String,
    Entrypoint: Strings,
    NetworkDisabled: bool,
    MacAddress: String,
    OnBuild: Strings,
    Labels: Map<String>,
    StopSignal: String,
    StopTimeout: i64,
    Shell: Strings,
    HostConfig: Host,
    NetworkingConfig: Networking
});
object!(Networking {
    EndpointsConfig: Map<Option<Endpoint>>
});
object!(Endpoint {
    Aliases: Strings,
    MacAddress: String,
    Links: Strings,
    IPAMConfig: Ipam,
    DriverOpts: Map<String>,
    NetworkID: String,
    EndpointID: String,
    Gateway: String,
    IPAddress: String,
    IPPrefixLen: i64,
    IPv6Gateway: String,
    GlobalIPv6Address: String,
    GlobalIPv6PrefixLen: i64,
    DNSNames: Strings,
    GwPriority: i64
});
object!(Ipam { IPv4Address: String, IPv6Address: String, LinkLocalIPs: Strings });
object!(Restart { Name: String, MaximumRetryCount: i64 });
object!(Log {
    Type: String,
    Config: Map<String>
});
object!(Port { HostIp: String, HostPort: String });
const LOOPBACK: &str = "127.0.0.1";
object!(Limit { Name: String, Soft: i64, Hard: i64 });
object!(Device { PathOnHost: String, PathInContainer: String, CgroupPermissions: String });
object!(Request {
    Driver: String,
    Count: i64,
    DeviceIDs: Strings,
    Capabilities: Vec<Strings>,
    Options: Map<String>
});
object!(Host {
    Binds: Strings,
    ContainerIDFile: String,
    LogConfig: Log,
    NetworkMode: String,
    PortBindings: Map<Option<Vec<Port>>>,
    RestartPolicy: Restart,
    AutoRemove: bool,
    VolumeDriver: String,
    VolumesFrom: Strings,
    ConsoleSize: [u32; 2],
    CapAdd: Strings,
    CapDrop: Strings,
    CgroupnsMode: String,
    Dns: Strings,
    DnsOptions: Strings,
    DnsSearch: Strings,
    ExtraHosts: Strings,
    GroupAdd: Strings,
    IpcMode: String,
    Cgroup: String,
    Links: Strings,
    OomScoreAdj: i64,
    PidMode: String,
    Privileged: bool,
    PublishAllPorts: bool,
    ReadonlyRootfs: bool,
    SecurityOpt: Strings,
    StorageOpt: Map<String>,
    Tmpfs: Map<String>,
    UTSMode: String,
    UsernsMode: String,
    ShmSize: i64,
    Sysctls: Map<String>,
    Runtime: String,
    Isolation: String,
    CpuShares: i64,
    Memory: i64,
    NanoCpus: i64,
    CgroupParent: String,
    BlkioWeight: i64,
    BlkioWeightDevice: Vec<Empty>,
    BlkioDeviceReadBps: Vec<Empty>,
    BlkioDeviceWriteBps: Vec<Empty>,
    BlkioDeviceReadIOps: Vec<Empty>,
    BlkioDeviceWriteIOps: Vec<Empty>,
    CpuPeriod: i64,
    CpuQuota: i64,
    CpuRealtimePeriod: i64,
    CpuRealtimeRuntime: i64,
    CpusetCpus: String,
    CpusetMems: String,
    Devices: Vec<Device>,
    DeviceCgroupRules: Strings,
    DeviceRequests: Vec<Request>,
    MemoryReservation: i64,
    MemorySwap: i64,
    MemorySwappiness: i64,
    OomKillDisable: bool,
    PidsLimit: i64,
    Ulimits: Vec<Limit>,
    CpuCount: i64,
    CpuPercent: i64,
    IOMaximumIOps: i64,
    IOMaximumBandwidth: i64,
    Mounts: Vec<Mount>,
    MaskedPaths: Strings,
    ReadonlyPaths: Strings,
    Init: bool,
    Annotations: Map<String>
});
object!(Mount {
    Type: String,
    Source: String,
    Target: String,
    ReadOnly: bool,
    Consistency: String,
    BindOptions: Bind,
    VolumeOptions: VolumeOptions,
    TmpfsOptions: TmpfsOptions
});
object!(TmpfsOptions { SizeBytes: i64, Mode: i64 });
object!(Bind { Propagation: String, CreateMountpoint: bool, NonRecursive: bool, ReadOnlyNonRecursive: bool, ReadOnlyForceRecursive: bool });
object!(VolumeOptions {
    NoCopy: bool,
    Subpath: String,
    Labels: Map<String>,
    DriverConfig: Driver
});
object!(Driver {
    Name: String,
    Options: Map<String>
});
object!(Volume {
    Name: String,
    Driver: String,
    DriverOpts: Map<String>,
    Labels: Map<String>
});
object!(Network {
    Name: String,
    Driver: String,
    Scope: String,
    ConfigOnly: bool,
    ConfigFrom: Empty,
    CheckDuplicate: bool,
    Internal: bool,
    Attachable: bool,
    EnableIPv6: bool,
    Ingress: bool,
    IPAM: NetworkIpam,
    Options: Map<String>,
    Labels: Map<String>
});
object!(NetworkIpam {
    Driver: String,
    Options: Map<String>,
    Config: Vec<Empty>
});
object!(Connect { Container: String, EndpointConfig: Endpoint, Force: bool });
object!(Exec {
    Detach: bool,
    AttachStdin: bool,
    AttachStdout: bool,
    AttachStderr: bool,
    DetachKeys: String,
    Tty: bool,
    ConsoleSize: [u32; 2],
    Env: Strings,
    Cmd: Strings,
    Privileged: bool,
    User: String,
    WorkingDir: String
});
object!(Start { Detach: bool, Tty: bool, ConsoleSize: [u32; 2] });

pub fn parse<T: serde::de::DeserializeOwned + Serialize>(body: &[u8]) -> Result<T> {
    let value: T = strict(body)?;
    // Derived structs also accept positional arrays. Only accept object
    // fields which round-trip, allowing omitted null options.
    fn matches_shape(input: &Value, out: &Value) -> bool {
        match (input, out) {
            (Value::Object(a), Value::Object(b)) => a.iter().all(|(k, v)| matches_shape(v, b.get(k).unwrap_or(&Value::Null))),
            (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| matches_shape(a, b)),
            _ => input == out,
        }
    }
    if !matches_shape(&serde_json::from_slice(body)?, &serde_json::to_value(&value)?) {
        return deny("noncanonical JSON object");
    }
    Ok(value)
}

pub fn hex_id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn identifier(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric) && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
pub fn name(s: &str) -> Result<()> {
    if !identifier(s) || hex_id(s) || s.starts_with("luna-env-") || s.starts_with("luna-seed-") {
        return deny(INVALID_NAME);
    }
    Ok(())
}

pub fn stamp(labels: &mut Option<Map<String>>, environment: &str) -> Result<()> {
    let labels = labels.get_or_insert_default();
    if labels.keys().any(|key| key.to_ascii_lowercase().starts_with("io.github.nrubinmosin.luna")) {
        return deny("reserved Luna label");
    }
    labels.insert(OWNER.into(), environment.into());
    Ok(())
}

fn text(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or_default()
}
fn any<T>(v: &Option<Vec<T>>) -> bool {
    v.as_ref().is_some_and(|v| !v.is_empty())
}
fn options(v: &Option<Map<String>>) -> bool {
    v.as_ref().is_some_and(|v| !v.is_empty())
}

impl Volume {
    pub fn check(&mut self, proxy: &Proxy) -> Result<()> {
        name(text(&self.Name))?;
        if proxy.reserved(text(&self.Name)) || !matches!(text(&self.Driver), "" | "local") || options(&self.DriverOpts) {
            return deny("only plain local workload volumes are allowed");
        }
        stamp(&mut self.Labels, &proxy.config.environment)
    }
}
impl Network {
    pub fn check(&mut self, env: &str) -> Result<()> {
        name(text(&self.Name))?;
        if !matches!(text(&self.Driver), "" | "bridge")
            || !matches!(text(&self.Scope), "" | "local")
            || self.ConfigOnly == Some(true)
            || self.ConfigFrom.is_some()
            || options(&self.Options)
            || self.Ingress == Some(true)
            || self.IPAM.as_ref().is_some_and(|i| !matches!(text(&i.Driver), "" | "default") || options(&i.Options) || any(&i.Config))
        {
            return deny("only plain bridge networks are allowed");
        }
        stamp(&mut self.Labels, env)
    }
}
impl Endpoint {
    /// Compose sends `GwPriority: 0`, the engine's default, whatever API
    /// version it negotiated. The field came with v1.48, so it goes no
    /// further, and a priority that would be lost is refused.
    fn drop_gateway_priority(&mut self) -> Result<()> {
        match self.GwPriority.take() {
            None | Some(0) => Ok(()),
            Some(_) => deny(GATEWAY_PRIORITY),
        }
    }

    pub fn check(&mut self) -> Result<()> {
        self.drop_gateway_priority()?;
        if options(&self.DriverOpts) || any(&self.Links) || !text(&self.NetworkID).is_empty() || !text(&self.EndpointID).is_empty() {
            return deny("unsupported endpoint settings");
        }
        Ok(())
    }

    /// The engine keeps an endpoint's network ID from the start. Without one
    /// it finds the network by name at the container's first start, and the
    /// environment could have let another network take that name.
    pub fn own(mut self, id: &str) -> Result<Self> {
        self.check()?;
        self.NetworkID = Some(id.into());
        Ok(self)
    }

    pub fn foreign(mut self, id: &str, prefix: &str) -> Result<Self> {
        self.drop_gateway_priority()?;
        let Self {
            Aliases,
            IPAMConfig,
            MacAddress,
            NetworkID,
            Links,
            DriverOpts,
            EndpointID,
            DNSNames,
            Gateway,
            IPAddress,
            IPPrefixLen,
            IPv6Gateway,
            GlobalIPv6Address,
            GlobalIPv6PrefixLen,
            GwPriority: _,
        } = self;
        if IPAMConfig
            .is_some_and(|ipam| !text(&ipam.IPv4Address).is_empty() || !text(&ipam.IPv6Address).is_empty() || any(&ipam.LinkLocalIPs))
            || !text(&MacAddress).is_empty()
            || any(&Links)
            || options(&DriverOpts)
            || !text(&EndpointID).is_empty()
            || any(&DNSNames)
            || !text(&Gateway).is_empty()
            || !text(&IPAddress).is_empty()
            || IPPrefixLen.unwrap_or_default() != 0
            || !text(&IPv6Gateway).is_empty()
            || !text(&GlobalIPv6Address).is_empty()
            || GlobalIPv6PrefixLen.unwrap_or_default() != 0
            || (!text(&NetworkID).is_empty() && text(&NetworkID) != id)
        {
            return deny("static IP, MAC, or unsupported endpoint settings on a This PC network");
        }
        let aliases = Aliases
            .map(|aliases| {
                aliases
                    .into_iter()
                    .map(|alias| {
                        if !crate::net_join::valid_name(&alias) {
                            return deny("invalid network alias");
                        }
                        let alias = if alias.starts_with(prefix) { alias } else { format!("{prefix}{alias}") };
                        if !crate::net_join::valid_name(&alias) || alias.len() == prefix.len() {
                            return deny("invalid prefixed network alias");
                        }
                        Ok(alias)
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        Ok(Self { NetworkID: Some(id.into()), Aliases: aliases, ..Default::default() })
    }
}

// The last 3 files of 10 MB, in the engine's decimal units.
const LOG_SIZE: &str = "10m";
const LOG_FILES: &str = "3";
const LOG_BYTES: f64 = 30e6;
// The engine renames every file at each rotation.
const MAX_LOG_FILES: i64 = 10;
const LOG_ALLOWED: &str =
    " A container can set its log limit only with the json-file driver and its options max-size (such as 10m) and max-file (such as 3).";
pub const LOG_LOWERED: &str =
    "Luna: the log limit asked for is over 30 MB in all or over 10 files. This container keeps the last 3 files of 10 MB instead.";

/// A `max-size` as the engine reads it. What it takes for no limit, or for
/// less than a byte, is infinite.
fn log_size(value: &str) -> Option<f64> {
    if value.strip_prefix('-').is_some_and(|rest| rest.parse::<u64>().is_ok()) {
        return Some(f64::INFINITY);
    }
    let (number, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(value.len()));
    if !number.starts_with(|c: char| c.is_ascii_digit()) || !number.ends_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let power = match unit.strip_prefix(' ').unwrap_or(unit).to_ascii_lowercase().as_str() {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 1,
        "m" | "mb" | "mib" => 2,
        "g" | "gb" | "gib" => 3,
        "t" | "tb" | "tib" => 4,
        _ => return None,
    };
    let bytes = number.parse::<f64>().ok()? * 1000_f64.powi(power);
    Some(if bytes < 1.0 { f64::INFINITY } else { bytes })
}

impl Log {
    /// The log settings the engine gets, and whether they keep less than was
    /// asked for. None where the driver or an option is refused.
    fn limited(asked: Option<&Self>) -> Option<(Self, bool)> {
        let driver = asked.map_or("", |log| text(&log.Type));
        let config = asked.and_then(|log| log.Config.as_ref()).filter(|config| !config.is_empty());
        let keep = |driver: &str, size: &str, files: &str| Self {
            Type: Some(driver.into()),
            Config: Some([("max-size", size), ("max-file", files)].map(|(key, value)| (key.into(), value.into())).into()),
        };
        let Some(config) = config else {
            return match driver {
                "" | "json-file" => Some((keep("json-file", LOG_SIZE, LOG_FILES), false)),
                "local" => Some((keep("local", LOG_SIZE, LOG_FILES), false)),
                "none" => Some((Self { Type: Some("none".into()), Config: None }, false)),
                _ => None,
            };
        };
        if !matches!(driver, "" | "json-file") || config.keys().any(|key| !matches!(key.as_str(), "max-size" | "max-file")) {
            return None;
        }
        // The engine keeps one file where only a size is given.
        let size = config.get("max-size").map_or(LOG_SIZE, String::as_str);
        let files = config.get("max-file").map_or("1", String::as_str);
        let (bytes, count) = (log_size(size)?, files.parse::<i64>().ok()?);
        if count < 1 {
            return None;
        }
        if count <= MAX_LOG_FILES && bytes * count as f64 <= LOG_BYTES {
            return Some((keep("json-file", size, files), false));
        }
        Some((keep("json-file", LOG_SIZE, LOG_FILES), true))
    }
}

fn cap_is(cap: &str, expected: &str) -> bool {
    let upper = cap.to_ascii_uppercase();
    upper.strip_prefix("CAP_").unwrap_or(&upper) == expected
}

fn allows_raw_access(caps: &[String]) -> bool {
    caps.iter().any(|cap| ["ALL", "NET_RAW", "NET_ADMIN"].iter().any(|name| cap_is(cap, name)))
}

pub fn restricted_network_caps(host: &Value) -> bool {
    (host["Privileged"].is_null() || host["Privileged"] == false)
        && host["CapDrop"]
            .as_array()
            .is_some_and(|caps| caps.iter().filter_map(Value::as_str).any(|cap| cap_is(cap, "ALL") || cap_is(cap, "NET_RAW")))
        && match &host["CapAdd"] {
            Value::Null => true,
            Value::Array(caps) => {
                caps.iter().all(|cap| cap.as_str().is_some_and(|cap| !["ALL", "NET_RAW", "NET_ADMIN"].iter().any(|name| cap_is(cap, name))))
            }
            _ => false,
        }
}

pub fn network_prefix(environment_name: &str) -> Result<String> {
    if !environment_name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || !environment_name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || environment_name.len() > 61
    {
        return deny("the environment name cannot prefix a Docker hostname");
    }
    Ok(format!("{environment_name}-"))
}

pub fn prefixed_hostname(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|suffix| !suffix.is_empty())
        && value.len() <= 63
        && value.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// What a tmpfs may carry: its size, owner and mode. Everything else the
/// kernel or Docker would take is refused, `suid` and `dev` above all.
fn tmpfs_option(option: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    match option.split_once('=') {
        None => matches!(option, "rw" | "ro" | "exec" | "noexec" | "nosuid" | "nodev"),
        Some(("size", v)) => digits(v.strip_suffix(['k', 'K', 'm', 'M', 'g', 'G', '%']).unwrap_or(v)),
        Some(("nr_inodes", v)) => digits(v.strip_suffix(['k', 'K', 'm', 'M', 'g', 'G']).unwrap_or(v)),
        Some(("uid" | "gid", v)) => digits(v),
        Some(("mode", v)) => matches!(v.len(), 1..=4) && v.bytes().all(|c| matches!(c, b'0'..=b'7')),
        _ => false,
    }
}

fn clean(path: &str) -> bool {
    path.starts_with('/') && !path.contains(['\0', '\\']) && !path[1..].split('/').any(|p| matches!(p, "" | ".." | "."))
}

const PROJECT_BIND_ADVICE: &str = "In an environment, you can only bind mount guest folders under the projects folder.";
const BIND_TARGET_CONTROL: &str = "Luna: bind target contains a control character. Use a target path without control characters.";

fn bind_refusal(source: &str, reason: &str, advice: &str) -> Error {
    const LIMIT: usize = 160;
    let mut chars = source.chars();
    let mut display = String::new();
    display.extend(chars.by_ref().take(LIMIT).flat_map(char::escape_debug));
    if chars.next().is_some() {
        display.push_str("...");
    }
    Error::Refusal(format!("Luna: bind source \"{display}\" {reason}. {advice}"))
}

fn unmapped_bind(source: &str) -> Error {
    let windows = matches!(source.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic())
        || source.starts_with("//")
        || source.starts_with("\\\\")
        || host_bind::ALIASES.iter().any(|prefix| source.starts_with(prefix));
    if windows {
        return bind_refusal(
            source,
            "is not a supported Windows host path",
            "Use a local volume created here or a real directory under the project folder. Create missing parent folders as the project owner.",
        );
    }
    let path = Path::new(source);
    if path.starts_with("/tmp") || path.starts_with("/var/tmp") {
        return bind_refusal(
            source,
            "cannot be mounted",
            &format!("{PROJECT_BIND_ADVICE} Set TMPDIR to a folder under projects and retry."),
        );
    }
    bind_refusal(source, "cannot be mounted", PROJECT_BIND_ADVICE)
}

pub fn ensure_source(root: &Path, relative: &str) -> Result<()> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let invalid = |_| Error::Denied("work source unavailable");
    let mut parent = open(root, flags | OFlags::DIRECTORY, Mode::empty()).map_err(invalid)?;
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        if matches!(part, "" | "." | "..") {
            return deny("invalid source path");
        }
        let child = match openat(&parent, part, flags, Mode::empty()) {
            Err(rustix::io::Errno::NOENT) => {
                mkdirat(&parent, part, Mode::from_raw_mode(0o775)).map_err(invalid)?;
                openat(&parent, part, flags, Mode::empty()).map_err(invalid)?
            }
            result => result.map_err(invalid)?,
        };
        match FileType::from_raw_mode(fstat(&child).map_err(invalid)?.st_mode) {
            FileType::Directory => parent = child,
            FileType::RegularFile if parts.peek().is_none() => return Ok(()),
            _ => return deny("work source must be a directory or regular file"),
        }
    }
    Ok(())
}

impl Mount {
    fn short(spec: &str) -> Result<Self> {
        let short_volume = matches!(spec.split(':').collect::<Vec<_>>().as_slice(),
            [_, dest] | [_, dest, "ro" | "rw"] if clean(dest));
        let drive = !short_volume && matches!(spec.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
        let drive_prefix = if drive { 2 } else { 0 };
        let fields = spec[drive_prefix..].split(':').collect::<Vec<_>>();
        let (source, target, ro) = match fields.as_slice() {
            [from, to] | [from, to, "rw"] => (*from, *to, false),
            [from, to, "ro"] => (*from, *to, true),
            _ => return deny("invalid volume syntax"),
        };
        let source = &spec[..drive_prefix + source.len()];
        let kind = if drive || source.starts_with('/') { "bind" } else { "volume" };
        Ok(Self {
            Type: Some(kind.into()),
            Source: Some(source.into()),
            Target: Some(target.into()),
            ReadOnly: Some(ro),
            ..Default::default()
        })
    }

    fn rewrite(&mut self, proxy: &Proxy, receipts: &Receipts) -> Result<()> {
        let source = text(&self.Source);
        let target = text(&self.Target);
        if !clean(target) || !matches!(text(&self.Consistency), "" | "default" | "consistent") {
            if text(&self.Type) == "bind" && target.chars().any(char::is_control) {
                return Err(Error::Refusal(BIND_TARGET_CONTROL.into()));
            }
            return deny("invalid mount options");
        }
        match text(&self.Type) {
            "tmpfs" if self.BindOptions.is_none() && self.VolumeOptions.is_none() => {
                let options = self.TmpfsOptions.as_ref();
                if !source.is_empty()
                    || options.is_some_and(|o| o.SizeBytes.unwrap_or(0) < 0 || !(0..=0o7777).contains(&o.Mode.unwrap_or(0)))
                {
                    return deny(TMPFS_OPTION);
                }
            }
            "volume" if self.BindOptions.is_none() && self.TmpfsOptions.is_none() => {
                if self.VolumeOptions.as_ref().is_some_and(|v| v.Subpath.is_some() || v.Labels.is_some() || v.DriverConfig.is_some()) {
                    return deny("volume options are restricted");
                }
                // A free name is created with the container, once the
                // request is final (`Proxy::create_volumes`).
                proxy.check_mounted_volume(source, receipts)?;
            }
            "bind" if self.VolumeOptions.is_none() && self.TmpfsOptions.is_none() => {
                if self.BindOptions.take().is_some_and(|b| {
                    !matches!(text(&b.Propagation), "" | "rprivate")
                        || b.NonRecursive == Some(true)
                        || b.ReadOnlyNonRecursive == Some(true)
                        || (b.ReadOnlyForceRecursive == Some(true) && self.ReadOnly != Some(true))
                }) {
                    return deny("unsupported bind options");
                }
                let cfg = &proxy.config;
                let (volume, relative) = if source == "/var/run/docker.sock" {
                    if !target.ends_with("/docker.sock") {
                        return deny("invalid socket target");
                    }
                    self.Target = Some(target.strip_suffix("/docker.sock").unwrap().into());
                    if !clean(text(&self.Target)) {
                        return deny("invalid socket directory");
                    }
                    self.ReadOnly = Some(true);
                    (&cfg.socket_volume, None)
                } else if source == cfg.guest_work {
                    (cfg.work_volume.as_ref().ok_or(Error::Denied("work binds require an isolated work volume"))?, None)
                } else if let Some(part) = source.strip_prefix(&cfg.guest_work).and_then(|s| s.strip_prefix('/')).filter(|_| clean(source))
                {
                    (cfg.work_volume.as_ref().ok_or(Error::Denied("work binds require an isolated work volume"))?, Some(part.to_owned()))
                } else {
                    // The guest home is an alias for a private data volume.
                    // Give its parent and siblings no outside-mount exception.
                    if Path::new(source).starts_with("/home/agent") || Path::new("/home/agent").starts_with(source) {
                        return Err(bind_refusal(source, "is in or contains the private environment home", PROJECT_BIND_ADVICE));
                    }
                    if target.chars().any(char::is_control) {
                        return Err(Error::Refusal(BIND_TARGET_CONTROL.into()));
                    }
                    if host_bind::windows_source(source).is_none() {
                        return Err(unmapped_bind(source));
                    }
                    return Ok(());
                };
                self.Type = Some("volume".into());
                self.Source = Some(volume.clone());
                self.VolumeOptions = Some(VolumeOptions { NoCopy: Some(true), Subpath: relative, ..Default::default() });
            }
            _ => return deny("unsupported mount type or source"),
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn host_bind_short_syntax_preserves_single_letter_volumes() {
    for spec in ["c:/data", "c:/data:ro", "c:/data:rw"] {
        let mount = Mount::short(spec).unwrap();
        assert_eq!(text(&mount.Type), "volume");
        assert_eq!(text(&mount.Source), "c");
        assert_eq!(text(&mount.Target), "/data");
    }
    let bind = Mount::short("c:/project:/data:ro").unwrap();
    assert_eq!(text(&bind.Type), "bind");
    assert_eq!(text(&bind.Source), "c:/project");
}

impl Host {
    fn prepare_ports(&mut self, risks: &mut Strings) {
        for (port, bindings) in self.PortBindings.iter_mut().flatten() {
            let Some(bindings) = bindings else { continue };
            let mut seen = BTreeSet::new();
            bindings.retain_mut(|binding| {
                let address = text(&binding.HostIp);
                let literal = address.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(address);
                let ip = literal.parse::<IpAddr>().map(|ip| ip.to_canonical());
                let (address, held) = match ip {
                    Ok(ip) if ip.is_unspecified() => (LOOPBACK.to_owned(), false),
                    Ok(ip) if ip.is_loopback() => (ip.to_string(), false),
                    _ if address.is_empty() => (LOOPBACK.to_owned(), false),
                    _ => (address.to_owned(), true),
                };
                let host_port = text(&binding.HostPort);
                if !seen.insert((address.clone(), host_port.to_owned())) {
                    return false;
                }
                if held {
                    risks.push(format!("Publish container port {port:?} on host address {address:?}, port {host_port:?}"));
                }
                binding.HostIp = Some(address);
                true
            });
        }
    }

    fn risks(&self) -> Result<Strings> {
        if self.OomScoreAdj.unwrap_or(0) < 0
            || self.Ulimits.iter().flatten().any(|limit| {
                let max = match text(&limit.Name) {
                    "nofile" => 65536,
                    "nproc" => 4096,
                    _ => return true,
                };
                !matches!((limit.Soft,limit.Hard),(Some(soft),Some(hard)) if soft>=0 && soft<=hard && hard<=max)
            })
        {
            return deny("unsupported OOM adjustment or process limits");
        }
        for (target, options) in self.Tmpfs.iter().flatten() {
            if !clean(target) {
                return deny("a tmpfs needs an absolute path with no trailing slash");
            }
            if !options.is_empty() && !options.split(',').all(tmpfs_option) {
                return deny(TMPFS_OPTION);
            }
        }
        let log = Log::limited(self.LogConfig.as_ref()).is_none();
        let settings = [
            ("MaskedPaths", self.MaskedPaths.is_some()),
            ("ReadonlyPaths", self.ReadonlyPaths.is_some()),
            ("StorageOpt", options(&self.StorageOpt)),
            ("Sysctls", options(&self.Sysctls)),
            ("Annotations", options(&self.Annotations)),
            ("Links", any(&self.Links)),
            ("VolumesFrom", any(&self.VolumesFrom)),
            ("CgroupParent", !text(&self.CgroupParent).is_empty()),
            ("Cgroup", !text(&self.Cgroup).is_empty()),
            ("ContainerIDFile", !text(&self.ContainerIDFile).is_empty()),
            ("Isolation", !matches!(text(&self.Isolation), "" | "default")),
            ("VolumeDriver", !matches!(text(&self.VolumeDriver), "" | "local")),
            ("LogConfig", log),
            ("BlkioWeightDevice", any(&self.BlkioWeightDevice)),
            ("BlkioDeviceReadBps", any(&self.BlkioDeviceReadBps)),
            ("BlkioDeviceWriteBps", any(&self.BlkioDeviceWriteBps)),
            ("BlkioDeviceReadIOps", any(&self.BlkioDeviceReadIOps)),
            ("BlkioDeviceWriteIOps", any(&self.BlkioDeviceWriteIOps)),
        ]
        .into_iter()
        .filter_map(|(name, refused)| refused.then_some(name))
        .collect::<Vec<_>>()
        .join(", ");
        if !settings.is_empty() {
            return Err(Error::Refusal(format!(
                "Luna: unsupported host settings ({settings}). These options can change isolation or host resources. Remove them and use the environment defaults.{}",
                if log { LOG_ALLOWED } else { "" }
            )));
        }
        let mut risks = Vec::new();
        if self.Privileged == Some(true) {
            risks.push("Privileged container".into())
        }
        let fields = serde_json::to_value(self)?;
        for key in ["CapAdd", "Devices", "DeviceRequests", "DeviceCgroupRules", "SecurityOpt"] {
            if let Some(values) = fields[key].as_array().filter(|v| !v.is_empty()) {
                if key == "SecurityOpt"
                    && values
                        .iter()
                        .all(|v| matches!(v.as_str(), Some("no-new-privileges" | "no-new-privileges:true" | "no-new-privileges=true")))
                {
                    continue;
                }
                risks.push(format!("{key} = {}", fields[key]));
            }
        }
        if !matches!(text(&self.Runtime), "" | "runc") {
            risks.push(format!("Runtime = {:?}", text(&self.Runtime)))
        }
        for key in ["PidMode", "IpcMode", "UTSMode", "UsernsMode", "CgroupnsMode", "NetworkMode"] {
            match fields[key].as_str().unwrap_or_default() {
                "" | "private" => (),
                "host" => risks.push(format!("{key} = host")),
                "none" | "shareable" if key == "IpcMode" => (),
                value if key == "NetworkMode" && (identifier(value) || value.starts_with("container:")) => (),
                _ => return deny("unsupported namespace"),
            }
        }
        Ok(risks)
    }
}

impl Create {
    pub fn pin_networks(&mut self, foreign: &BTreeSet<String>, prefix: &str, name: &str) -> Result<()> {
        if !prefixed_hostname(name, prefix) {
            return Err(Error::Refusal(format!("This PC network joins require a container name starting with {prefix}.")));
        }
        let hostname = self.Hostname.get_or_insert_with(|| name.into());
        if hostname.is_empty() {
            *hostname = name.into();
        }
        if !prefixed_hostname(hostname, prefix) {
            return Err(Error::Refusal(format!("This PC network joins require a hostname starting with {prefix}.")));
        }
        if !text(&self.MacAddress).is_empty() {
            return deny("a This PC network join cannot set a MAC address");
        }
        let host = self.HostConfig.get_or_insert_default();
        if host.Privileged == Some(true) || host.CapAdd.as_deref().is_some_and(allows_raw_access) {
            return deny("a This PC network join cannot use privileged mode, NET_RAW, or NET_ADMIN");
        }
        let drops = host.CapDrop.get_or_insert_default();
        if !drops.iter().any(|cap| cap_is(cap, "NET_RAW") || cap_is(cap, "ALL")) {
            drops.push("NET_RAW".into());
        }
        let endpoints = self.NetworkingConfig.get_or_insert_default().EndpointsConfig.get_or_insert_default();
        for id in foreign {
            let endpoint = endpoints.remove(id).flatten().unwrap_or_default();
            endpoints.insert(id.clone(), Some(endpoint.foreign(id, prefix)?));
        }
        Ok(())
    }

    /// Whether `prepare` keeps less of the logs than this request asks for.
    pub fn lowers_logs(&self) -> bool {
        Log::limited(self.HostConfig.as_ref().and_then(|host| host.LogConfig.as_ref())).is_some_and(|(_, lowered)| lowered)
    }

    pub fn publish_all_ports(&mut self, image_ports: &Value) -> Result<()> {
        let host = self.HostConfig.get_or_insert_default();
        if host.PublishAllPorts != Some(true) {
            return Ok(());
        }
        host.PublishAllPorts = Some(false);
        let image_ports = if image_ports.is_null() { None } else { Some(image_ports.as_object().ok_or(Error::Engine)?) };
        let bindings = host.PortBindings.get_or_insert_default();
        // Moby treats bare ports and case variants of the same protocol as
        // aliases. Preserve existing mappings for those ports.
        let key = |port: &str| {
            let (number, protocol) = port.split_once('/').unwrap_or((port, ""));
            let protocol = if protocol.is_empty() { "tcp" } else { protocol };
            (number.trim_start_matches('0').to_owned(), protocol.to_lowercase())
        };
        let mut mapped: BTreeSet<_> = bindings.keys().map(|port| key(port)).collect();
        let exposed = self.ExposedPorts.iter().flat_map(|ports| ports.keys()).chain(image_ports.into_iter().flat_map(|ports| ports.keys()));
        for port in exposed {
            if mapped.insert(key(port)) {
                bindings.insert(port.clone(), None);
            }
        }
        // With PublishAllPorts set, Moby also auto-publishes empty bindings.
        for binding in bindings.values_mut() {
            let entries = binding.get_or_insert_default();
            if entries.is_empty() {
                entries.push(Port { HostIp: Some(LOOPBACK.into()), HostPort: Some(String::new()) });
            }
        }
        Ok(())
    }

    // Only the final, approved request may alter work. At this point
    // subpaths can only have come from our work bind rewrite.
    pub fn materialize(&self, proxy: &Proxy) -> Result<()> {
        if let Some(mounts) = self.HostConfig.as_ref().and_then(|h| h.Mounts.as_ref()) {
            let paths = mounts.iter().filter_map(|m| m.VolumeOptions.as_ref()?.Subpath.as_deref()).collect::<Vec<_>>();
            proxy.prepare_sources(&paths)?;
        }
        Ok(())
    }

    /// The named volumes the container mounts, the environment's own among them.
    pub fn volumes(&self) -> BTreeSet<&str> {
        let mounts = self.HostConfig.iter().flat_map(|host| host.Mounts.iter().flatten());
        mounts.filter(|mount| text(&mount.Type) == "volume").map(|mount| text(&mount.Source)).collect()
    }

    pub fn prepare(&mut self, proxy: &Proxy, receipts: &Receipts, foreign: &mut BTreeSet<String>) -> Result<Strings> {
        stamp(&mut self.Labels, &proxy.config.environment)?;
        if text(&self.Image).is_empty() {
            return deny("image required");
        }
        let host = self.HostConfig.get_or_insert_default();
        let endpoints = self.NetworkingConfig.as_mut().and_then(|n| n.EndpointsConfig.as_mut());
        if let Some(map) = &endpoints {
            for mode in ["host", "none"] {
                if map.contains_key(mode) {
                    if map.len() != 1 || !(text(&host.NetworkMode).is_empty() || text(&host.NetworkMode) == mode) {
                        return deny("conflicting network modes");
                    }
                    host.NetworkMode = Some(mode.into());
                }
            }
        }
        let mut risks = host.risks()?;
        host.LogConfig = Log::limited(host.LogConfig.as_ref()).map(|(log, _)| log);
        host.prepare_ports(&mut risks);
        let mut mounts = host.Mounts.take().unwrap_or_default();
        for bind in host.Binds.take().unwrap_or_default() {
            mounts.push(Mount::short(&bind)?)
        }
        for mount in &mut mounts {
            mount.rewrite(proxy, receipts)?
        }
        if !mounts.is_empty() {
            host.Mounts = Some(mounts)
        }
        if let Some(target) = text(&host.NetworkMode).strip_prefix("container:") {
            if endpoints.as_ref().is_some_and(|map| !map.is_empty()) {
                return deny("container network mode cannot specify network endpoints");
            }
            host.NetworkMode = Some(format!("container:{}", proxy.network_container(target, receipts)?));
            // Sharing supplies the network namespace. The endpoint rewrite
            // below applies only to containers that attach their own endpoints.
            return Ok(risks);
        }
        let resolve = |key: &str, foreign: &mut BTreeSet<String>| match key {
            "" | "default" | "bridge" => Ok(proxy.config.default_network.clone()),
            "none" | "host" => Ok(key.into()),
            // The Docker CLI takes a 404 here for a missing image, which it
            // then pulls, reporting that failure instead.
            other => proxy.network_for_join(other, receipts, foreign).map_err(|e| match e {
                Error::Missing => Error::Denied(crate::proxy::NETWORK_MISSING),
                e => e,
            }),
        };
        host.NetworkMode = Some(resolve(text(&host.NetworkMode), foreign)?);
        if let Some(endpoints) = endpoints {
            for (key, mut value) in std::mem::take(endpoints) {
                let key = resolve(&key, foreign)?;
                // Foreign endpoints are checked and pinned after resolving the primary network too.
                if receipts.networks.contains(&key) {
                    value = Some(value.unwrap_or_default().own(&key)?);
                } else if !foreign.contains(&key)
                    && let Some(endpoint) = &mut value
                {
                    endpoint.check()?;
                }
                if matches!(text(&host.NetworkMode), "host" | "none") && text(&host.NetworkMode) != key {
                    return deny("conflicting network modes");
                }
                if endpoints.insert(key, value).is_some() {
                    return deny("duplicate network");
                }
            }
        }
        let primary = text(&host.NetworkMode);
        if receipts.networks.contains(primary) {
            let endpoints = self.NetworkingConfig.get_or_insert_default().EndpointsConfig.get_or_insert_default();
            // The engine attaches only the endpoints listed, if any are.
            if endpoints.is_empty() {
                endpoints.insert(primary.into(), Some(Endpoint::default().own(primary)?));
            }
        }
        Ok(risks)
    }

    pub fn host_binds(&self) -> Vec<host_bind::Bind> {
        self.HostConfig
            .iter()
            .flat_map(|host| host.Mounts.iter().flatten())
            .filter(|mount| text(&mount.Type) == "bind")
            .map(|mount| host_bind::Bind { source: text(&mount.Source).into(), read_only: mount.ReadOnly == Some(true) })
            .collect()
    }

    pub fn rewrite_host_binds(&mut self, backend: host_bind::Backend, resolved: &[host_bind::Resolved], risks: &mut Strings) -> Result<()> {
        let Some(mounts) = self.HostConfig.as_mut().and_then(|h| h.Mounts.as_mut()) else { return Ok(()) };
        let mut descriptions = Vec::new();
        let mut needs_approval = false;
        for (mount, result) in mounts.iter_mut().filter(|mount| text(&mount.Type) == "bind").zip(resolved) {
            let read_only = mount.ReadOnly == Some(true);
            let source = backend.source(&result.source.path).ok_or(Error::Engine)?;
            mount.Source = Some(source);
            mount.ReadOnly = Some(read_only);
            // Docker must fail the bind if the checked source disappears.
            mount.BindOptions = Some(Bind {
                Propagation: Some("rprivate".into()),
                CreateMountpoint: Some(false),
                ReadOnlyForceRecursive: read_only.then_some(true),
                ..Default::default()
            });
            let mode = if read_only { "read-only" } else { "read-write" };
            descriptions.push(format!(
                "{}{} mounted at {} ({mode})",
                host_bind::DESCRIPTION_PREFIX,
                result.source.path,
                text(&mount.Target)
            ));
            needs_approval |= !read_only || !result.granted;
        }
        if needs_approval || !risks.is_empty() {
            risks.extend(descriptions);
        }
        Ok(())
    }
}
