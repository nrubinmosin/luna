# Docker shell guard

This describes the original guest layout. In the current layout, the
[Docker proxy](docker-proxy.md) checks requests on the filtered socket
and asks in the Luna window.

The driver gives a Linux guest `LUNA_DOCKER_ENVIRONMENT`, its immutable ID,
and `LUNA_ENVIRONMENT_VOLUME`, its engine-visible volume root. The guard
uses the core's validated volume and checks its `work` tree before
starting sessions. It gives each launch its own
guard credential and installs the hook in the provider's normal launch
configuration. The hook makes a bounded request to the core's loopback hub.
It does not run the proposed shell command.

Guest shells receive the environment ID in `LUNA_DOCKER_ENVIRONMENT_ID`.
The provider launches keep `LUNA_DOCKER_ENVIRONMENT` and the volume and
proxy markers private to startup. The shell ID does not select guest mode.

In the current proxy, refusals for unmapped binds report the source spelling
from the Docker request, with control characters escaped and long paths
truncated. The message explains the projects-folder limit for guest paths
and suggests `TMPDIR` under projects for temporary sources. Windows paths
keep their own diagnostic.

Workload containers, networks, volumes, and built images can declare
`io.github.nrubinmosin.luna.workload=<environment-id>`. A Compose service
label does not label its volumes, networks, or images. Give each resource
its own label. The provisioner's management labels are separate, and the
management container and volume never count as workload resources.

For literal Docker actions, Luna checks bind sources against the
engine-visible `work` tree. It resolves explicit relative binds against the
shell working directory and asks about sources with parent components,
which the guest and the engine may resolve differently. It checks each
mutable target by type, identity and inspected label. An image already
present on the engine can be used without claiming it. Pulls, builds, prunes, unknown flags, and
other unclassified operations are referred for confirmation. A failed
inspection is a denial.

On Docker Desktop's WSL2 backend, Windows drives are still host paths.
Desktop's Linux mount aliases, drive-letter paths, and double-slash drive
paths require confirmation in direct Docker commands and Compose.

For Compose, Luna asks the image's installed renderer for the merged JSON
model, without interpolation or a live socket for the renderer. It checks
the effective mounts and service settings, existing project containers,
and shared and external resource names. Unattended `down` requires an
explicit file so that the rendered model is the one Compose uses. Luna
models explicit files and profiles or an inherited profile list. Projects
that use an implicit `.env`, variables, unrecognized extensions, or
alternate invocation contexts are referred for confirmation. A fixture
can use a locally present image with `pull_policy: never`, an explicitly
labeled default network and services, and relative bind paths that resolve
under `work`.

The guard checks command positions in ordinary Bash and PowerShell lists,
pipelines, and redirections. A list with only plainly non-Docker commands
can proceed. The guard follows literal inline shell commands and known
prefix runners up to four levels deep. Running a script file through an
interpreter is treated the same as running it directly. When a command
cannot be resolved, only an engine mention in its normalized text triggers
confirmation. Alternate Docker execution contexts and compound Docker
commands still require confirmation. Automatic Docker decisions require
literal arguments, not splats, substitutions, or shell globs. Docker names
with escapes or multiple quoted parts do not get an automatic pass.
The guard cannot see
Docker calls made later by scripts or other programs or freeze the
filesystem and engine at inspection time. See the [threat
model](../security/threat-model.md#8-accepted-risks) for the residual.
