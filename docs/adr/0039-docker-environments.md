# ADR-0039: Run sessions in Docker environments, each with a Luna core inside

- **Status:** Proposed
- **Date:** 2026-12-10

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
  volume `<name>-luna` from one shared image, `env-luna`. The window lists
  environments in Settings with their state. New chat asks whether a chat runs
  natively or in an environment, and the chat list groups chats by
  environment.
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
    library copy.

  Luna copies its own Linux exe in and updates it, so the core inside always
  matches the window. A user who needs more system packages builds on
  `FROM env-luna`.
- **Container.** It runs as `agent` (uid 1000) with group `0` for the engine
  socket. No capabilities, and no host bind mounts beyond the socket.
- **Guarding the socket.** Sessions in an environment, and only they, get a
  pre-tool hook from the core inside it. It stops a shell command that would:
  - bind-mount a host path;
  - start a privileged container, or add capabilities or devices;
  - use the host's network or PID namespace;
  - change or remove a container, network, volume or image that the
    environment did not create (Luna labels what it creates).

  The hook asks for confirmation where the CLI's hooks can ask. Where they
  can only block, its message tells the session to get the operator's
  explicit yes and retry. Sessions are not told that they run in an
  environment or what lies behind the socket: the hook enforces the rule, and
  what a session does not know about the host, hostile content in its context
  cannot use. Native sessions get no hook.
- **Link.** The window runs `docker exec -i -u agent <name>-luna luna relay`.
  The relay connects to the core's endpoint under the existing peer admission
  ([ADR-0021](0021-core-endpoint-by-os-identity.md)), starting the core if none
  runs, and copies frames both ways. The host never listens.
- **First slice.**
  - Luna creates and starts an environment, copies its exe in and attaches
    the window to the core inside.
  - An account is signed in inside the environment.
  - It is accepted when Claude Code and Codex both start interactively,
    resize, make a real Luna MCP call, run a compose project with a bind
    mount, survive a lost link, reattach with scrollback and exit cleanly.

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
  loopback.
  Rootless Podman remains the option if this risk becomes unacceptable.
  See [Docker Desktop's backend comparison](https://docs.docker.com/desktop/features/vmm/).
- **Owed in the window.** Work it now does on local files moves behind core
  commands, so it can act on a remote core:
  - CLI install and refresh, and account settings sync
    (`native.rs:848-852`);
  - account listing and defaults, trust, library editing, folder pickers
    (`native.rs`, `native/panels.rs`, `native/dialogs.rs`);
  - path equality and paste quoting, which follow the core's OS.
- **Owed in the link.** A versioned protocol, a stable environment identity,
  and reconnect without replacing a running core inside. Discovery, the server
  pid check and fingerprint-based replacement now assume locality
  (`corelink.rs`, `coreproc.rs`, `peer/`).
- **Owed in security.** The threat model gets the environment as a trust
  boundary:
  - guest events bounded and allowlisted on the host;
  - no route from a guest to host file opens, updates or power actions;
  - power may keep the host awake for guest work, never shut it down;
  - the socket's reach, recorded as accepted.
- **Later.** A core-only build without GTK, to save 170 MB. Other environment
  kinds (SSH, WSL) through the same relay over another command. Docker on Linux
  and macOS hosts, which the same image serves.
- **Unproven.**
  - Codex login inside the environment (device code);
  - the TUI through `docker exec` in ConPTY;
  - the library's delivery into the volume;
  - whether Codex's hooks can ask rather than only block.
