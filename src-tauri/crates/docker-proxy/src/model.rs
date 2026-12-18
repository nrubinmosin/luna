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
pub const OWNER: &str = "io.github.nrubinmosin.luna.workload";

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
    DNSNames: Strings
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
    VolumeOptions: VolumeOptions
});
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
        return deny("invalid, reserved or ID-shaped name");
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
    pub fn check(&self) -> Result<()> {
        if options(&self.DriverOpts) || any(&self.Links) || !text(&self.NetworkID).is_empty() || !text(&self.EndpointID).is_empty() {
            return deny("unsupported endpoint settings");
        }
        Ok(())
    }
}

fn clean(path: &str) -> bool {
    path.starts_with('/') && !path.contains(['\0', '\\']) && !path[1..].split('/').any(|p| matches!(p, "" | ".." | "."))
}

fn bind_key(source: &str) -> String {
    // Keep the receipt key used by earlier builds for these two spellings.
    host_bind::Backend::Vmm.source(source).map_or_else(|| source.to_owned(), |path| path.to_lowercase())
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
        let drive = matches!(spec.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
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

    fn writable(&self) -> Option<String> {
        (text(&self.Type) == "bind" && !self.ReadOnly.unwrap_or(false)).then(|| bind_key(text(&self.Source)))
    }
    fn rewrite(&mut self, proxy: &Proxy, receipts: &Receipts) -> Result<()> {
        let source = text(&self.Source);
        let target = text(&self.Target);
        if !clean(target) || !matches!(text(&self.Consistency), "" | "default" | "consistent") {
            return deny("invalid mount options");
        }
        match text(&self.Type) {
            "volume" if self.BindOptions.is_none() => {
                if self.VolumeOptions.as_ref().is_some_and(|v| v.Subpath.is_some() || v.Labels.is_some() || v.DriverConfig.is_some()) {
                    return deny("volume options are restricted");
                }
                proxy.volume(source, receipts)?;
            }
            "bind" if self.VolumeOptions.is_none() => {
                if self.BindOptions.take().is_some_and(|b| {
                    !matches!(text(&b.Propagation), "" | "rprivate")
                        || b.NonRecursive == Some(true)
                        || b.ReadOnlyNonRecursive == Some(true)
                        || b.ReadOnlyForceRecursive == Some(true)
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
                        return deny("the environment home is private");
                    }
                    if host_bind::windows_source(source).is_none() || target.chars().any(char::is_control) {
                        return deny("bind source is not a supported Windows host path");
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
        if self.MaskedPaths.is_some()
            || self.ReadonlyPaths.is_some()
            || options(&self.StorageOpt)
            || options(&self.Sysctls)
            || options(&self.Annotations)
            || options(&self.Tmpfs)
            || any(&self.Links)
            || any(&self.VolumesFrom)
            || !text(&self.CgroupParent).is_empty()
            || !text(&self.Cgroup).is_empty()
            || !text(&self.ContainerIDFile).is_empty()
            || !matches!(text(&self.Isolation), "" | "default")
            || !matches!(text(&self.VolumeDriver), "" | "local")
            || self.LogConfig.as_ref().is_some_and(|l| !matches!(text(&l.Type), "" | "json-file" | "local" | "none") || options(&l.Config))
            || any(&self.BlkioWeightDevice)
            || any(&self.BlkioDeviceReadBps)
            || any(&self.BlkioDeviceWriteBps)
            || any(&self.BlkioDeviceReadIOps)
            || any(&self.BlkioDeviceWriteIOps)
        {
            let host = serde_json::to_value(self)?;
            let settings = [
                "MaskedPaths",
                "ReadonlyPaths",
                "StorageOpt",
                "Sysctls",
                "Annotations",
                "Tmpfs",
                "Links",
                "VolumesFrom",
                "CgroupParent",
                "Cgroup",
                "ContainerIDFile",
                "Isolation",
                "VolumeDriver",
                "LogConfig",
                "BlkioWeightDevice",
                "BlkioDeviceReadBps",
                "BlkioDeviceWriteBps",
                "BlkioDeviceReadIOps",
                "BlkioDeviceWriteIOps",
            ]
            .into_iter()
            .filter(|k| match &host[*k] {
                Value::Null => false,
                Value::String(s) => !s.is_empty() && !matches!(s.as_str(), "default" | "local"),
                Value::Array(a) => !a.is_empty() || matches!(*k, "MaskedPaths" | "ReadonlyPaths"),
                Value::Object(o) => !o.is_empty(),
                _ => true,
            })
            .collect::<Vec<_>>()
            .join(", ");
            return Err(Error::Refusal(format!(
                "Luna: unsupported host settings ({settings}). These options can change isolation or host resources. Remove them and use the environment defaults."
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
    pub fn materialize(&self, proxy: &Proxy, receipts: &mut Receipts) -> Result<()> {
        if let Some(mounts) = self.HostConfig.as_ref().and_then(|h| h.Mounts.as_ref()) {
            let paths = mounts.iter().filter_map(|m| m.VolumeOptions.as_ref()?.Subpath.as_deref()).collect::<Vec<_>>();
            proxy.prepare_sources(&paths)?;
            receipts.writable.extend(mounts.iter().filter_map(Mount::writable));
        }
        Ok(())
    }

    pub fn prepare(&mut self, proxy: &Proxy, receipts: &Receipts) -> Result<Strings> {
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
        host.prepare_ports(&mut risks);
        let mut mounts = host.Mounts.take().unwrap_or_default();
        for bind in host.Binds.take().unwrap_or_default() {
            mounts.push(Mount::short(&bind)?)
        }
        for mount in &mut mounts {
            mount.rewrite(proxy, receipts)?
        }
        check_writable(&mounts, receipts)?;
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
        let resolve = |key: &str| match key {
            "" | "default" | "bridge" => Ok(proxy.config.default_network.clone()),
            "none" | "host" => Ok(key.into()),
            other => proxy.network(other, receipts),
        };
        host.NetworkMode = Some(resolve(text(&host.NetworkMode))?);
        if let Some(endpoints) = endpoints {
            for (key, value) in std::mem::take(endpoints) {
                if let Some(endpoint) = &value {
                    endpoint.check()?
                }
                let key = resolve(&key)?;
                if matches!(text(&host.NetworkMode), "host" | "none") && text(&host.NetworkMode) != key {
                    return deny("conflicting network modes");
                }
                if endpoints.insert(key, value).is_some() {
                    return deny("duplicate network");
                }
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

    pub fn rewrite_host_binds(
        &mut self,
        backend: host_bind::Backend,
        resolved: &[host_bind::Resolved],
        receipts: &Receipts,
        risks: &mut Strings,
    ) -> Result<()> {
        let Some(mounts) = self.HostConfig.as_mut().and_then(|h| h.Mounts.as_mut()) else { return Ok(()) };
        let mut descriptions = Vec::new();
        let mut needs_approval = false;
        for (mount, result) in mounts.iter_mut().filter(|mount| text(&mount.Type) == "bind").zip(resolved) {
            let read_only = mount.ReadOnly == Some(true);
            let source = backend.source(&result.path).ok_or(Error::Engine)?;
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
            descriptions.push(format!("{}{} mounted at {} ({mode})", host_bind::DESCRIPTION_PREFIX, result.path, text(&mount.Target)));
            needs_approval |= !read_only || !result.granted;
        }
        if needs_approval || !risks.is_empty() {
            risks.extend(descriptions);
        }
        check_writable(mounts, receipts)
    }
}

fn check_writable(mounts: &[Mount], receipts: &Receipts) -> Result<()> {
    let writable = mounts.iter().filter_map(Mount::writable).collect::<BTreeSet<_>>();
    for mount in mounts.iter().filter(|mount| text(&mount.Type) == "bind") {
        if Path::new(&bind_key(text(&mount.Source)))
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .any(|path| receipts.writable.contains(path) || writable.contains(path))
        {
            return deny("bind below writable host directory");
        }
    }
    Ok(())
}
