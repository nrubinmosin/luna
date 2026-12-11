//! Read-only inspection of the local engine and the installed Compose
//! renderer. A command in the tool input never becomes a shell command here.

use super::{identifier, ComposeError, EnvironmentPolicy, InspectError, Kind, OwnershipLookup, Resource, OWNER_LABEL};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SOCKET: &str = "/var/run/docker.sock";
const MANAGEMENT_ROLE: &str = "io.github.nrubinmosin.luna.role";
const MAX_REPLY: u64 = 512 * 1024;
const API: &str = "http://localhost/v1.44";

pub(super) struct Engine<'a> {
    env: &'a EnvironmentPolicy,
    deadline: Instant,
}

impl<'a> Engine<'a> {
    pub(super) fn new(env: &'a EnvironmentPolicy, budget: Duration) -> Self {
        Self { env, deadline: Instant::now() + budget }
    }

    fn left(&self) -> Result<String, InspectError> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left < Duration::from_millis(50) {
            return Err(InspectError);
        }
        Ok(format!("{:.3}", left.as_secs_f64()))
    }

    fn get(&self, path: &str) -> Result<Option<Value>, InspectError> {
        let seconds = self.left()?;
        let data = output(Command::new("/usr/bin/curl").env_clear().current_dir("/").args([
            "--disable",
            "--noproxy",
            "*",
            "--unix-socket",
            SOCKET,
            "--max-time",
            &seconds,
            "--max-filesize",
            &MAX_REPLY.to_string(),
            "--silent",
            "--write-out",
            "\n%{http_code}",
            "--url",
            &format!("{API}{path}"),
        ]))?;
        let Some(split) = data.iter().rposition(|b| *b == b'\n') else { return Err(InspectError) };
        match &data[split + 1..] {
            b"200" => serde_json::from_slice(&data[..split]).map(Some).map_err(|_| InspectError),
            b"404" => Ok(None),
            _ => Err(InspectError),
        }
    }

    fn ordinary_container(&self, value: &Value) -> Result<bool, InspectError> {
        let host = &value["HostConfig"];
        if host["Privileged"] != Value::Bool(false)
            || ["CapAdd", "Devices", "DeviceRequests", "DeviceCgroupRules", "SecurityOpt", "VolumesFrom"]
                .iter()
                .any(|k| !empty_array(&host[*k]))
            || ["PidMode", "UsernsMode", "UTSMode", "CgroupnsMode", "IpcMode"]
                .iter()
                .any(|k| !matches!(host[*k].as_str(), None | Some("" | "private" | "shareable")))
            || !matches!(host["Runtime"].as_str(), None | Some("" | "runc" | "io.containerd.runc.v2"))
            || host["NetworkMode"].as_str().is_none_or(|s| s == "host" || s.starts_with("container:"))
        {
            return Ok(false);
        }
        let mounts = value["Mounts"].as_array().filter(|mounts| mounts.len() <= 32).ok_or(InspectError)?;
        for mount in mounts {
            match mount["Type"].as_str() {
                Some("bind") if matches!(mount["Propagation"].as_str(), Some("rprivate" | "private")) => {
                    let source = mount["Source"].as_str().map(Path::new).ok_or(InspectError)?;
                    if !source.starts_with(&self.env.work) || !self.canonicalize(source)?.starts_with(&self.env.work) {
                        return Ok(false);
                    }
                }
                Some("volume") if self.workload(Kind::Volume, &mount["Name"])? => {}
                Some("tmpfs") => {}
                _ => return Ok(false),
            }
        }
        let networks = value["NetworkSettings"]["Networks"].as_object().filter(|n| n.len() <= 16).ok_or(InspectError)?;
        for (name, network) in networks {
            if !matches!(name.as_str(), "none" | "bridge") && !self.workload(Kind::Network, &network["NetworkID"])? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn workload(&self, kind: Kind, target: &Value) -> Result<bool, InspectError> {
        let target = target.as_str().filter(|s| identifier(s)).ok_or(InspectError)?;
        if kind == Kind::Volume && target == self.env.management_volume {
            return Ok(false);
        }
        Ok(matches!(self.resource(kind, target)?, Some(r) if r.ordinary && r.owner.as_deref() == Some(&self.env.id)))
    }
}

impl OwnershipLookup for Engine<'_> {
    fn resource(&self, kind: Kind, target: &str) -> Result<Option<Resource>, InspectError> {
        let target = encode(target);
        let path = match kind {
            Kind::Container => format!("/containers/{target}/json"),
            Kind::Volume => format!("/volumes/{target}"),
            Kind::Network => format!("/networks/{target}"),
            Kind::Image => format!("/images/{target}/json"),
        };
        let Some(value) = self.get(&path)? else { return Ok(None) };
        let (id, labels, mut ordinary) = match kind {
            Kind::Container => (&value["Id"], &value["Config"]["Labels"], false),
            Kind::Image => (&value["Id"], &value["Config"]["Labels"], true),
            Kind::Network => (
                &value["Id"],
                &value["Labels"],
                value["Driver"] == "bridge" && value["Scope"] == "local" && empty_object(&value["Options"]),
            ),
            Kind::Volume => (
                &value["Name"],
                &value["Labels"],
                value["Driver"] == "local" && value["Scope"] == "local" && empty_object(&value["Options"]),
            ),
        };
        let id = id.as_str().filter(|id| valid_id(kind, id)).ok_or(InspectError)?.to_owned();
        let owner = if labels.get(MANAGEMENT_ROLE).is_none() { labels[OWNER_LABEL].as_str().map(str::to_owned) } else { None };
        if kind == Kind::Container && owner.as_deref() == Some(&self.env.id) {
            ordinary = self.ordinary_container(&value)?;
        }
        Ok(Some(Resource { kind, id, owner, ordinary }))
    }

    fn project_containers(&self, project: &str) -> Result<Vec<String>, InspectError> {
        let labels = json!({"label": [format!("com.docker.compose.project={project}")]});
        let list = self.get(&format!("/containers/json?all=1&filters={}", encode(&labels.to_string())))?.ok_or(InspectError)?;
        list.as_array()
            .filter(|items| items.len() <= 32)
            .ok_or(InspectError)?
            .iter()
            .map(|r| r["Id"].as_str().filter(|id| valid_id(Kind::Container, id)).map(str::to_owned).ok_or(InspectError))
            .collect()
    }

    fn compose_config(&self, cwd: &Path, files: &[String], project: Option<&str>, profiles: &[&str]) -> Result<Value, ComposeError> {
        let cwd = self.canonicalize(cwd)?;
        if !cwd.starts_with(&self.env.work) {
            return Err(ComposeError::Unsupported);
        }
        let first = files.first().map(|f| cwd.join(f));
        let project_folder = first.as_deref().and_then(Path::parent).unwrap_or(&cwd);
        // An implicit .env can change which project Compose loads. Without
        // -f, Compose searches parents, including for an override file.
        for folder in cwd.ancestors().take_while(|p| p.starts_with(&self.env.work)).chain([project_folder]) {
            match folder.join(".env").symlink_metadata() {
                Ok(_) => return Err(ComposeError::Unsupported),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(ComposeError::Failed),
            }
        }
        if first.is_none() {
            // Do not let default discovery climb above work.
            let main = default_compose_file(&cwd, &self.env.work)?.ok_or(ComposeError::Unsupported)?;
            if !self.canonicalize(&main)?.starts_with(&self.env.work) {
                return Err(ComposeError::Unsupported);
            }
            for name in ["compose.override.yaml", "compose.override.yml", "docker-compose.override.yml", "docker-compose.override.yaml"] {
                let path = main.with_file_name(name);
                if compose_metadata(&path)?.is_some() && !self.canonicalize(&path)?.starts_with(&self.env.work) {
                    return Err(ComposeError::Unsupported);
                }
            }
        }
        let mut cmd = Command::new("/usr/bin/timeout");
        cmd.env_clear()
            .env("HOME", "/nonexistent")
            .env("PATH", "/usr/bin:/bin")
            .env("DOCKER_HOST", "unix:///nonexistent/docker.sock")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .current_dir(cwd)
            .args(["--signal=KILL", &self.left()?, "/usr/libexec/docker/cli-plugins/docker-compose"])
            .args(["--env-file", "/dev/null"]);
        for file in files {
            cmd.args(["--file", file]);
        }
        if let Some(project) = project {
            cmd.args(["--project-name", project]);
        }
        for profile in profiles {
            cmd.args(["--profile", profile]);
        }
        let data = output(cmd.args(["config", "--no-interpolate", "--format", "json"]))?;
        serde_json::from_slice(&data).map_err(|_| ComposeError::Failed)
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, InspectError> {
        std::fs::canonicalize(path).map_err(|_| InspectError)
    }
}

fn default_compose_file(cwd: &Path, work: &Path) -> Result<Option<PathBuf>, ComposeError> {
    for folder in cwd.ancestors().take_while(|p| p.starts_with(work)) {
        for name in ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"] {
            let path = folder.join(name);
            if compose_metadata(&path)?.is_some_and(|meta| meta.is_file()) {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

fn compose_metadata(path: &Path) -> Result<Option<std::fs::Metadata>, ComposeError> {
    use std::io::ErrorKind::NotFound;
    match path.metadata() {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == NotFound => match path.symlink_metadata() {
            // A dangling link is not evidence that Compose will skip this
            // name. Only a genuinely absent candidate can be skipped.
            Err(e) if e.kind() == NotFound => Ok(None),
            _ => Err(ComposeError::Failed),
        },
        Err(_) => Err(ComposeError::Failed),
    }
}

fn output(cmd: &mut Command) -> Result<Vec<u8>, InspectError> {
    let mut child = cmd.stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|_| InspectError)?;
    let mut bytes = Vec::new();
    let read = child.stdout.take().ok_or(InspectError)?.take(MAX_REPLY + 1).read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_REPLY {
        // The pipe was closed by the bounded read. Let the command's
        // deadline reap its children instead of killing the timeout wrapper.
        let _ = child.wait();
        return Err(InspectError);
    }
    if !child.wait().map_err(|_| InspectError)?.success() {
        return Err(InspectError);
    }
    Ok(bytes)
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn empty_array(v: &Value) -> bool {
    v.is_null() || v.as_array().is_some_and(Vec::is_empty)
}

fn empty_object(v: &Value) -> bool {
    v.is_null() || v.as_object().is_some_and(serde_json::Map::is_empty)
}

fn valid_id(kind: Kind, id: &str) -> bool {
    let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    match kind {
        Kind::Image => id.strip_prefix("sha256:").is_some_and(hex),
        Kind::Volume => identifier(id),
        Kind::Container | Kind::Network => hex(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;

    #[test]
    fn unreadable_compose_directory_is_not_an_approvable_missing_file() {
        const CHILD: &str = "LUNA_TEST_UNREADABLE_COMPOSE_DIR";
        const TEST: &str = "environments::guard::engine::tests::unreadable_compose_directory_is_not_an_approvable_missing_file";
        let check = |dir: &Path| {
            assert_eq!(dir.join("compose.yaml").metadata().unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
            assert!(matches!(default_compose_file(dir, dir), Err(ComposeError::Failed)));
        };
        if let Some(dir) = std::env::var_os(CHILD) {
            check(Path::new(&dir));
            println!("unreadable fixture checked");
            return;
        }
        let stage = tempfile::tempdir().unwrap();
        let dir = stage.path().join("unreadable");
        fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("compose.yaml"), b"services: {}\n").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        // The pinned Linux check runs the harness as root. Have an
        // unprivileged copy of this exact test make the same lookup.
        // SAFETY: geteuid has no preconditions.
        let result = if unsafe { libc::geteuid() } == 0 {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, &dir)
                .uid(65534)
                .gid(65534)
                .output()
                .map(Some)
        } else {
            check(&dir);
            Ok(None)
        };
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        if let Some(output) = result.unwrap() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("unreadable fixture checked"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
