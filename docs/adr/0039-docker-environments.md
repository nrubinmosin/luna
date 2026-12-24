# ADR-0039: Run sessions in Docker environments, each with a Luna core inside

- **Status:** Proposed, amended by [ADR-0040](0040-one-window-for-all-targets.md)
- **Date:** 2026-12-10

[ADR-0041](0041-short-environment-paths.md) supersedes this ADR's
engine-visible guest paths and socket-derived name limit.
[ADR-0042](0042-window-link-carries-environment-attachments.md) extends the
guest window connection for user-initiated file and picture transfers.
[ADR-0043](0043-environments-share-images-not-objects.md) sets what the
proxy shares with an environment and how it reads host folders.

The pre-tool hook under "Guarding the socket" was removed on 2026-12-24
([#259](https://github.com/nrubinmosin/luna/issues/259)). The
[Docker API proxy](../architecture/docker-proxy.md) of ADR-0040 does its work.

## Context

Luna runs every session on the machine its window runs on. The core does three
things there:

- spawns `claude` / `codex` in a pty or as headless helpers;
- serves hooks and MCP on a loopback hub;
- reads the CLIs' own files for state
  ([ADR-0001](0001-session-state-lives-in-the-cli.md),
  [ADR-0003](0003-loopback-hub-for-hooks-and-mcp.md)).

An agent with shell access can therefore read and change the user's files, and
change the host OS: settings, installed software.

Users want some work sessions kept off the host's file system and OS. Others
keep running natively. Several repos and sessions may share one environment.
Inside it, a session must still be able to:

- keep toolchains and caches between sessions;
- work with git and reach the internet;
- run tests in containers (`docker`, `docker compose`, testcontainers,
  services that drive Docker through `/var/run/docker.sock`).

A spike on Windows 11 with Docker Desktop on its VMM backend measured the
following.

- **Sharing one account folder.** With a host account folder bind-mounted,
  Linux Claude Code rewrites the shared OAuth credential file from inside.
  Linux Codex crashes (`Bus error`) with `CODEX_HOME` on a virtiofs bind
  mount. Accounts must live inside the environment.
- **The core.** The Linux exe (0.24.1) runs as a headless core in a Debian 13
  slim container: endpoint socket, `core.json`, hub on the container's
  loopback, no display. It needs only GTK3, GObject and GLib at load time.
  They add 170 MB.
- **An unprivileged container with no bind mounts.** It sees none of the
  host's files and cannot change the host OS.
- **A privileged container with its own `dockerd`.** It can mount Docker's
  virtiofs share of every folder in Docker Desktop's file sharing list, and the
  VM's disk.
- **Rootless Podman in an unprivileged container.** It runs `docker` and
  `docker compose` through Podman's socket with full isolation. Its costs:
  31 MB idle, 90 ms per container start, writes inside nested containers about
  2.5 times slower in one measurement, and a second image store.
- **The host engine's socket mounted into the environment.** It runs `docker`
  and `docker compose` on the host engine. A compose bind mount (`./src:/app`)
  resolves on that engine, so it finds the environment's files only when the
  environment's volume is mounted at the path the engine keeps it at
  (`/var/lib/docker/volumes/<volume>/_data`). With that, it worked. The socket
  is `root:root` with mode `0660`, so the session user needs group `0`.
- **Host services.** A service on the host's `127.0.0.1` is reachable from any
  container at `host.docker.internal`.

Options for where the core runs:

- **A. Core on the host, CLI in the environment** through `docker exec -it`.
  Every local assumption would cross the boundary:
  - the hub URLs (`hub.rs:119`, `hub.rs:134`);
  - the files Luna writes and passes by path (`pty/start.rs`,
    `library/pass.rs`);
  - transcript and rollout lookup by cwd and pid
    (`claude/session/registry.rs`, `codex/session/rollouts.rs`);
  - process tracking (`procs/`, `keeper/`);
  - platform binaries (`cli.rs`);
  - accounts, which the spike shows cannot be shared.
- **B. A core inside each environment, the window as its client.** Everything
  the core reads and controls stays local to it. Only the window–core link
  crosses the boundary.
- **C. Terminal only** (a shell profile running `docker exec -it … claude`). No
  Luna work, but no helpers, MCP, activity, resume or clean-up.

Options for Docker inside the environment:

- **Rootless Podman.** Full isolation, at the costs above.
- **The host engine's socket.** Real Docker, a shared image cache and full
  speed. But control of the engine is control of every container, and of every
  folder in the file sharing list.

## Decision

Take B, with Docker as the environment Luna creates and manages, and the host
engine's socket for Docker inside it.

- **Host.** Windows x64 with Docker Desktop installed for all users in
  Program Files and its Linux engine on either Docker VMM or WSL 2. A
  per-user installation is not supported. A backend switch does not
  migrate images, containers, or volumes, and Luna will not adopt
  resources from a different engine.
- **Environment.** The user names it. Luna creates the container and the
  volume `<name>-luna` from one shared image, `env-luna`. In Settings the
  window attaches to **This PC** or one named environment at a time. New
  chat and workspace state belong to that target. Switching leaves the old
  target's sessions running. Settings can start the guest without attaching
  and stop it through idle maintenance. The selected environment must be
  detached before either action or deletion.
- **Image.** Debian 13 slim, chosen for glibc: the user's Node, Python and Go
  toolchains and native packages expect it. It carries:
  - the base tools: `git`, `curl`, `ca-certificates`, `ripgrep`, `procps`,
    `tini`;
  - the Docker CLI and Compose;
  - the libraries Luna's Linux exe needs.

  It changes rarely and does not follow Luna's version. An `env-v<N>` tag
  publishes one Linux amd64 platform manifest, not an index. A separately
  protected image key authenticates its descriptor after provenance is
  checked. The host pulls and creates by that exact digest, never by tag,
  and remembers the highest accepted version. The app release embeds a
  baseline digest and a floor. A distinct non-latest release channel keeps
  image discovery out of the Windows updater's app releases. See
  [Releasing](../releasing.md#releasing-the-docker-environment-image).
- **Volume.** Mounted at `/var/lib/docker/volumes/<name>-luna/_data`, so the
  host engine resolves compose bind mounts. It holds everything that
  accumulates:
  - `work` for repos;
  - `home` for the user's caches and toolchains, installed per user, e.g.
    with `mise`;
  - `luna`: Luna's data dir with its Linux exe, managed CLIs, accounts and
    guest-local library, initialized from Luna's shipped defaults.

  The host authenticates the separate Linux executable from the matching
  release before installation. Attach checks version, build fingerprint, and
  environment identity without replacing a mismatched core. Image update
  recreates the owned container only after guest idle admission, preserving
  the volume. A failed recreation rolls back or shows recovery. Core refresh
  is explicit and requires an idle guest even if the image stays current.
  Confirmed Remove journals container retirement and then permanent
  volume deletion. Forget leaves Docker resources untouched. It requires a
  recorded missing ownership receipt during creation or a fresh probe
  identifying a different Docker Desktop engine. This frees a name
  stranded by a reset or backend switch. A failed probe, name conflict,
  wrong or replaced volume, or older recovery flag alone cannot authorize
  Forget. Both actions discard the host workspace after the registry
  entry is gone.
- **Container.** It runs as `agent` (uid 1000) with group `0` for the engine
  socket. No capabilities, and no host bind mounts beyond the socket.
- **Guarding the socket.** Sessions in an environment, and only they, get a
  pre-tool hook from the core inside it. It stops a shell command that would:
  - bind-mount a path outside the environment's `work` tree;
  - start a privileged container, or add capabilities or devices;
  - use the host's network or PID namespace;
  - change or remove a container, network, volume or image that the
    environment does not own (workloads need explicit resource labels).

  Interactive Claude asks in its CLI. Codex and headless uses block until
  the operator allows one exact retry in Luna, bound to the session,
  operation, and expiry. Sessions are not told that they run in an
  environment or what lies behind the socket: the hook enforces the rule, and
  what a session does not know about the host, hostile content in its context
  cannot use. Native sessions get no hook.
- **Link.** The window runs `docker exec -i -u agent` by inspected container
  ID with the absolute guest executable and `relay`, without a TTY.
  The relay connects to the core's endpoint under the existing peer admission
  ([ADR-0021](0021-core-endpoint-by-os-identity.md)), starting the core if none
  runs, and copies frames both ways. The host never listens. The window
  bounds and allowlists guest messages, binds work to the active attachment,
  and does not perform host desktop actions on a guest's behalf.
- **Acceptance.** The [Docker Desktop test](../testing.md#docker-environment-acceptance)
  uses fake CLIs with real PTYs, hooks, MCP, a Compose bind, relay recovery,
  helpers, and volume-preserving recreation. Real CLI hook behavior and
  guest authentication have a separate, operator-driven procedure. Test
  fixtures do not exercise production signing. Release environments remain
  disabled until the production image channel and baseline are provisioned.

## Consequences

- **Easier.** Recovery, transcripts, helpers, worktrees and clean-up work
  unchanged inside the environment. A session's ordinary work (files, git,
  package installs) cannot touch the host's files or OS. Tests run on the real
  engine with its image cache.
- **Accepted risk.** Anything holding the socket can reach every container
  on the engine. WSL 2 shares all Windows drives with the engine and has no
  File sharing list, so a client holding the socket can bind-mount from any
  Windows drive. On Docker VMM it can bind-mount only the configured Windows
  shares. The guard asks for confirmation for any bind outside the
  environment's own work tree on both backends. It sees the commands a session
  runs, not those a script it starts runs (a Makefile calling `docker run`).
  It stops a model's mistake, not a session steered by hostile content
  (prompt injection). Containers can also reach services on the host's
  loopback through `host.docker.internal`. Accepted limits include direct
  socket and obfuscated calls, shell profiles changing execution context,
  same-UID approval forgery, and the engine's full-ID-to-name fallback if a
  concurrent client removes an inspected object. This also applies to
  Remove's container deletions. Once the last holder goes, Docker offers
  no atomic conditional volume deletion. A concurrent replacement after
  the final check can be lost. We accept both races because engine clients
  already control these objects. Luna rechecks immediately before each
  removal, never forces it and requires confirmation for each retry.
  Guest-writable volume
  data is not host authority. See [the threat model](../security/threat-model.md).
- **Host isolation is later work.** A filtering Docker API proxy is tracked
  in [#171](https://github.com/nrubinmosin/luna/issues/171) for the next wave.
  Rootless Podman remains a separate engine option.
- **Later.** A core-only build without GTK, to save 170 MB. Other environment
  kinds (SSH, WSL) through the same relay over another command. Docker on Linux
  and macOS hosts, which the same image serves.
- **Not in the first wave.** Simultaneous core aggregation, choosing a target
  in New chat, cross-target grouping, and host account or library sync.
