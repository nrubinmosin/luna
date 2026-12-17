//! Pre-execution policy for Docker commands visible to a shell hook. It
//! guards accidental engine access, not scripts or the socket itself.

mod compose;
mod consent;
mod direct;
#[cfg(target_os = "linux")]
mod engine;
mod launch;
mod runtime;
mod shell;
#[cfg(all(luna_test, target_os = "linux"))]
mod startup;

pub(crate) use launch::{Mode, TIMEOUT, URL_ENV};
pub(crate) use runtime::{admit, answer, configure, from_args, hook, Launch};

#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) use runtime::configure_fake_volume;

#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) fn fake_check_command(command: &str, mode: Mode) -> bool {
    std::env::current_exe().ok().and_then(|exe| launch::command(&exe, mode).ok()).as_deref() == Some(command)
}

use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// Explicit opt-in for workload resources. This label is not an engine ACL.
pub(crate) const OWNER_LABEL: &str = "io.github.nrubinmosin.luna.workload";

/// Supplied by the provisioner, once at core startup. Work is mounted at the
/// same absolute path in the guest and on the engine. Management objects
/// never count as workload objects, even if they bear a workload label.
#[derive(Debug)]
pub(crate) struct EnvironmentPolicy {
    pub id: String,
    pub work: PathBuf,
    pub management_container: String,
    pub management_volume: String,
}

pub(crate) struct ShellAction<'a> {
    pub command: &'a str,
    pub cwd: &'a Path,
    shell: shell::Dialect,
    profiles: &'a str,
    plain: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Decision {
    Pass,
    NeedsConfirmation(&'static str),
    Unavailable(&'static str),
}

type Check<T = ()> = Result<T, Decision>;
use Decision::{NeedsConfirmation as Ask, Unavailable};

const AMBIGUOUS: Decision = Ask("Luna could not verify this shell command from its literal command positions and arguments.");
const DISGUISED: Decision = Ask("The Docker executable is spelled with escapes or joined quotes.");
const FOREIGN: Decision = Ask("The Docker target is missing, unowned, or an environment management resource.");
const BIND: Decision = Ask("A bind source does not resolve inside this workspace.");
const PRIVILEGE: Decision = Ask("This command requests elevated Docker privileges, devices, or shared namespaces.");
const INSPECT: Decision = Unavailable("Luna could not verify the Docker configuration or target.");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Container,
    Volume,
    Network,
    Image,
}

pub(crate) struct Resource {
    pub kind: Kind,
    pub id: String,
    pub owner: Option<String>,
    /// False for an existing container that would not be allowed to start, or
    /// a volume/network whose driver or options have not been verified.
    pub ordinary: bool,
}

#[derive(Debug)]
pub(crate) struct InspectError;

#[derive(Debug)]
pub(crate) enum ComposeError {
    Unsupported,
    Failed,
}

impl From<InspectError> for ComposeError {
    fn from(_: InspectError) -> Self {
        Self::Failed
    }
}

pub(crate) trait OwnershipLookup {
    /// Absent is different from an unavailable inspection.
    fn resource(&self, kind: Kind, target: &str) -> Result<Option<Resource>, InspectError>;
    fn project_containers(&self, project: &str) -> Result<Vec<String>, InspectError>;
    /// Read Compose's rendered model, not its raw YAML. No build, start,
    /// hook, or interpolation of a dynamic execution environment.
    fn compose_config(&self, cwd: &Path, files: &[String], project: Option<&str>, profiles: &[&str]) -> Result<Value, ComposeError>;
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, InspectError>;
}

pub(crate) fn evaluate(input: &ShellAction<'_>, env: &EnvironmentPolicy, inspect: &dyn OwnershipLookup) -> Decision {
    let shell::DockerCommand { words, disguised } = match shell::classify(input.command, input.shell) {
        shell::Action::Other => return Decision::Pass,
        shell::Action::Ambiguous => return if shell::mentions_engine(input.command) { AMBIGUOUS } else { Decision::Pass },
        shell::Action::Docker(command) => command,
    };
    if !input.plain {
        return Ask("Docker or Compose has a nondefault execution context.");
    }
    let checker = Checker { env, inspect, cwd: input.cwd };
    let tail: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    let result = match words[0].as_str() {
        "docker" | "/usr/bin/docker" => match tail.as_slice() {
            ["--version"] => Ok(()),
            ["--version", "compose", args @ ..] | ["compose", args @ ..] => compose::check(&checker, args, input.profiles),
            ["--version", args @ ..] => direct::check(&checker, args),
            args => direct::check(&checker, args),
        },
        "docker-compose" | "/usr/bin/docker-compose" => compose::check(&checker, &tail, input.profiles),
        _ => Err(AMBIGUOUS),
    };
    // An escaped or split spelling cannot gain an automatic pass, but
    // still goes through inspection so a failure remains a denial.
    result.err().unwrap_or(if disguised { DISGUISED } else { Decision::Pass })
}

struct Checker<'a> {
    env: &'a EnvironmentPolicy,
    inspect: &'a dyn OwnershipLookup,
    cwd: &'a Path,
}

fn windows_bind_source(source: &str) -> bool {
    // A drive-qualified source is not relative to the Linux workspace.
    // Also recognize a drive component that a Compose renderer has
    // already rebased under a Linux project directory.
    source.starts_with("//")
        || source.starts_with("\\\\")
        || source.split('/').any(|part| matches!(part.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()))
}

impl Checker<'_> {
    fn bind(&self, source: &str, relative: bool) -> Check {
        let path = Path::new(source);
        // Moby cleans paths lexically before mounting. Resolving a symlink
        // and then a parent in the guest can produce a different source.
        if source.is_empty()
            || windows_bind_source(source)
            || path.components().any(|p| p == Component::ParentDir)
            || (!relative && !path.is_absolute())
        {
            return Err(BIND);
        }
        let path = self.cwd.join(path);
        // The guest may not be able to stat a literal host path. It still
        // needs confirmation, not permission based on a failed lookup.
        if !path.starts_with(&self.env.work) {
            return Err(BIND);
        }
        let path = self.inspect.canonicalize(&path).map_err(|_| INSPECT)?;
        // Do not follow a replacement of the work root out of the volume.
        // The source is checked as it exists before Docker opens it.
        if !path.starts_with(&self.env.work) {
            return Err(BIND);
        }
        Ok(())
    }

    fn lookup(&self, kind: Kind, target: &str) -> Check<Option<Resource>> {
        if !identifier(target) {
            return Err(AMBIGUOUS);
        }
        if (kind == Kind::Container && target == self.env.management_container)
            || (kind == Kind::Volume && target == self.env.management_volume)
        {
            return Err(FOREIGN);
        }
        let resource = self.inspect.resource(kind, target).map_err(|_| INSPECT)?;
        if let Some(resource) = &resource {
            if resource.kind != kind || !identifier(&resource.id) {
                return Err(INSPECT);
            }
            if (kind == Kind::Container && resource.id == self.env.management_container)
                || (kind == Kind::Volume && resource.id == self.env.management_volume)
            {
                return Err(FOREIGN);
            }
        }
        Ok(resource)
    }

    fn owned(&self, kind: Kind, target: &str, absent_ok: bool, ordinary: bool) -> Check {
        match self.lookup(kind, target)? {
            Some(r) if r.owner.as_deref() == Some(&self.env.id) => {
                if ordinary && !r.ordinary {
                    return Err(PRIVILEGE);
                }
                Ok(())
            }
            None if absent_ok => Ok(()),
            _ => Err(FOREIGN),
        }
    }

    fn local_image(&self, target: &str, owned: bool) -> Check {
        let image = self.lookup(Kind::Image, target)?.ok_or(FOREIGN)?;
        if owned && image.owner.as_deref() != Some(&self.env.id) {
            return Err(FOREIGN);
        }
        Ok(())
    }
}

/// Literal Docker identifiers, not flag-like words or transport URLs.
fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 255
        && text.as_bytes()[0].is_ascii_alphanumeric()
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:/@-".contains(&b))
        && !text.contains("://")
}

fn destination(path: &str) -> Check {
    // Docker resolves the destination inside the image. Keep out of the
    // namespaces where a mount can change what the kernel exposes.
    if !path.starts_with('/')
        || path == "/"
        || path.split('/').any(|p| matches!(p, "." | ".."))
        || ["/proc", "/sys", "/dev"].iter().any(|prefix| Path::new(path).starts_with(prefix))
    {
        return Err(AMBIGUOUS);
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
