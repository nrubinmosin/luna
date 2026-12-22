# ADR-0040: Connect one window to This PC and all running environments

- **Status:** Proposed
- **Date:** 2026-12-14

## Context

[ADR-0039](0039-docker-environments.md) gave each Docker environment a
local core. In use, switching the entire window hid ongoing work elsewhere,
prevented mixed boards and left users maintaining separate settings and
libraries. An agent needs to edit shared skills from where it works. The
host must also know when work anywhere should keep the PC awake, even
with the window closed. A shell hook alone cannot govern Docker calls
made by scripts or libraries.

Keep the local cores. Both CLIs depend on local account files, processes
and loopback services. On a shared account mount, Linux Claude Code rewrote
OAuth credentials and Linux Codex crashed. Sharing the Library source
read-write also failed on Docker VMM. Host and guest locks were independent.
The host saw 57 invalid reads during 100 concurrent writes. Replacements
failed and `Skill` and `skill` named the same file.

## Decision

### Two link planes

Move the registry and lifecycle from `native/environments.rs` to the native
core on **This PC**. It coordinates each guest over a **control link**.
The GPUI window keeps a separate **UI link** directly to each core for
commands, events and terminal bytes. Both guest links use host-initiated
`docker exec -i` relays. This keeps guest terminals up across a native core
restart and coordination alive across a window restart. Each core owns its
sessions, hub and MCP dispatcher. There is no cross-target session broker.

Give `guest-control` its own admission and versioned, directional messages
for activity, admission leases, shutdown, snapshots and Library operations.
It cannot fall through to ordinary calls, desktop commands or MCP. Keep
control compatible across app builds so power and Quit still work with
older guests. A mismatched UI build requires Refresh at idle.

### Identity and delivery

Use `ThisPc` or `Docker(EnvironmentId)` with a random registry ID. Qualify
chat, helper, login and provider/account keys by target. Each core generates
a random incarnation ID at startup. The OS boot ID is shared in Docker's VM.
The coordinator issues an attachment generation per target and advances it
on replacement, maintenance, removal or manual retry. Bind work to that
generation, both core incarnations and the connection revision (native
epoch for This PC). Reconcile healthy UI links with a new coordinator.

Derive origin from the receiving link and only cross-check payload IDs.
Recheck the binding at delivery, including delayed replies, dialogs, consent
and picker results. Changing the New chat target invalidates pending choices.
One workspace holds separate models and polling per target. Bound events
per link (256 events, 4 MiB) and globally, meter PTY output separately and
resync only the overflowing target. Keep PTY generations and offsets.
Replay preserves main-screen history and records alternate-screen state
at both ends of the backlog, with best effort on older cores.

### Start and maintenance

Probe containers without starting them. Only the native control plane may
start a guest core. The UI relay only attaches. On its first connection to
each running container a new coordinator starts a missing core so helpers
with `resumeOnRestart` can resume. After an observed orderly exit (idle or
Quit), retries leave it down until a user action or core job needs it.
After unexplained loss, count the target as active and make one recovery
start to pick up work. Give each environment its own preparation lock and
retry backoff. Release the registry lock during downloads and swaps.

Serialize startup with maintenance and power. Before starting the core,
reconcile dirty Library items and seed a versioned snapshot by
`docker exec -i`, bound to the start ID, desired revisions and drain epoch.
Verify complete application before `restore_chats`, helper resume, pending
spawns or notification work. Fail the start through the same exec on seed
or apply failure. An incompatible seed requires Refresh. Waiting for the
endpoint would be too late because restoration precedes publication.

Maintenance freezes reconnects on both links of one target, covers pending
starts and requires guest acknowledgment that new starts are sealed.
Without a live core, a non-starting `inspect` mode checks the singleton
lock, `core.json`, keeper ties and pending starts. Under the seal it also
checks the process namespace and refuses unexpected processes before
Stop, Refresh or Remove.

### Accounts and configuration

Keep sign-in, credentials, usage, memory, transcripts, worktrees, caches
and local trust per target. In a guest, the browser callback on host
loopback misses Codex's listener. Use `codex login --device-auth` there and
explain how to enable device login in the pane. Keep native login and
Claude Code's paste flow unchanged.

**Operator decision, 2026-12-17.** Account settings belong to each target.
A parent syncs only to accounts of the same CLI on its own target, including
in an environment. It still requires two accounts and offers Copy on every
start. Settings installed by the previous delivery system belong to their
accounts. This PC supplies shared Luna settings and the Library, with
revision checks, bounded transfers and redacted diagnostics.

Accounts offers Paste from for a deliberate, one-time copy. The window
reads from the source attachment and writes to the destination attachment.
Both CLIs use the same flow. Select individual settings, then review the
fetched values locally. The destination receives the exact payload only
after confirmation, then checks its own revision before writing. A
guest-to-PC copy shows each selected key and value whole, except for a
fixed list of plain credential fields. Other suspected secrets must be
copied by hand in that direction. Login, trust and MCP credentials stay
on their accounts. A busy Codex account or changed revision refuses the write.

Shared provider/name selectors for blocked accounts and Library reach
apply to matching names everywhere. Accounts asks whether to move shared
selectors across targets when renaming an account.

Library folder placements are local to the target, as in the settings
seed. The host window groups them by target and edits them through that
target's UI attachment. Shared Library files, reach outside folders, and
audiences continue to use This PC.

### Library copies and returns

This PC owns the source. Each guest has an editable volume copy outside
Luna's data so helpers can work there. Scan hashes at turn and session
end, before layout, on connection and periodically. Rescan the host after
returns. Treat existing guest differences as returns before the first seed.
Update clean items from the host and queue offline edits against their bases.

Journal idempotent operations per item (whole skill directory, instruction
file or system text), with source incarnation, operation ID, base manifest,
submitted hash and contents or deletion. On both ends hold directories,
check types and sizes, and reject links, case collisions, Windows stream
names, reserved names and trailing spaces or dots.

**Operator decision.** Stage returned items outside the source on This PC.
The Library page shows the originating target, the diff and Accept and
Reject actions. Edits take effect immediately in the originating guest.
Only after acceptance does This PC lay out the item locally and send it
to other environments.

The native core owns the incoming queue. Only sessions on This PC with
Luna tools can see or call these two MCP tools. Guest sessions get neither.

- `luna_library_incoming_list` returns the target, item and diff for each
  staged return.
- `luna_library_incoming_decide` requests acceptance or rejection of one
  or more items. The call alone changes nothing. Luna's window shows
  the requesting agent, the items, a short diff summary and Accept and
  Reject buttons. Only the operator's click decides those items. An
  unanswered request times out and is refused. An agent's claim of prior
  approval never counts as consent.

Slice W7 includes implementation and a security review of this MCP surface.

Under the Library lock compare the base before replacement. On conflict
keep the host version in place and show both for resolution. Preserve
displaced versions privately on both sides. Acknowledge durable storage
with the submitted hash. Replace the guest item only if it still matches
that hash. Otherwise send the newer edit as another operation. Show
inventory-bound confirmation per guest on This PC before removing its last
skill or instruction. Flush or explicitly preserve pending returns before
Remove.

### Power and Quit

Only the native core can arm or execute a power rule. Each guest publishes
numbered activity, bounded descriptions, admitted call counts and heartbeats even
outside a countdown. From native startup, unknown means active for every
registration. A stopped container or confirmed orderly core exit clears
that hold. A lost link, stale publisher, inaccessible engine or incompatible
build keeps it with a reason. Account for guest work, unknowns, armed rules,
pending delivery and maintenance before native idle exit or replacement.
A control link alone does not keep a guest core alive as a window would.

At the final check, freeze membership and verify the rule epoch. If
draining, obtain acknowledged
admission leases across targets. Drain still allows structured answers
and Luna pane input. Before **any** rule fires, even without drain, obtain
an additional closure lease from each live target, blocking those too. Require
fresh activity stamps and pending counts under closure. Abort on change,
lost lease or timeout. A disconnect releases guest leases and leaves the
host counting the guest as active. Hold closure through the OS decision,
and release on cancellation, OS refusal or wake. Obtain OS consent before
winding down guests for shutdown or reboot.

Give Quit a separate operation. Freeze starts and both planes' reconnects,
flush writers, wind down guests in parallel with a deadline, report each
result (UI alone is unconfirmed), then end the native core. Guest cores
exit cleanly, removing discovery and tie files. Leave containers running.

### Docker through a sidecar

Run one proxy per environment. Only the sidecar mounts the engine socket.
It has a separate UID, group 0, no network, a read-only root filesystem,
no capabilities and no new privileges. A one-shot installer writes Luna's
Linux proxy executable to a private volume mounted read-only in the sidecar.
The host verifies its hash before every start. Policy ships with the app.
The environment drops group 0 and sees only the filtered socket at
`/var/run/docker.sock` through a stable symlink into the read-only socket
directory. A socket file bind kept the old inode on listener restart in
the Docker VMM test. Use a shared nonzero group. Detect and refuse
Docker Desktop configurations that expose the daemon on TCP 2375.

Recreate the sidecar by receipt and check readiness before guest start.
Verify and repair on adoption of a running environment. Retire the
proxy on clean guest exit and native shutdown. To clean up after an
interrupted sidecar create, or to forget a stopped guest or initializer
whose create reply was lost, require the exact reserved name and Luna
ownership labels before removing an object without a receipt. Never use
such an object. For missing receipts, Forget now cleans up verified
resources on the original engine before dropping the entry. This changes
the corresponding ADR-0039 rule for that engine. Show degraded
status and fail closed on proxy loss. Apply these rules to all clients.

- Allow only modeled methods and paths at one API version. Advertise it
  through `/_ping` and `/version`. Refuse other versions and unmodeled
  endpoints including plugins, swarm, services, secrets, checkpoints and
  `attach/ws`. Reject ambiguous HTTP framing and unknown, duplicate or
  incorrectly capitalized fields. Serialize typed requests on separate upstream
  connections. Relay upgraded attach/exec streams with half-close support
  and stream logs, events and build output.
- Stamp owner labels at creation, refuse client Luna labels and keep private
  receipts. Under the environment lock resolve names, verify and act by
  full ID. Refuse 64-hex names at create and rename. Hide foreign inspect,
  logs and archive with 404, scope exec and mutations to owned resources,
  and filter lists, prune and events. Image reads are shared. Tag only
  free names or tags pointing to owned images. Check load and import names before and after the operation.
- Separate `work` from Luna data. Translate work binds to volume
  `Subpath` (API 1.45 or later) and Docker socket binds to the filtered
  socket. For both `Mounts` and `-v`, require a proxy creation receipt
  for any other named or anonymous volume source. Never expose
  management or executable volumes. Allow only local volumes without
  driver options and bridge networks. Provision a separate default bridge
  for each environment. Create missing source directories
  inside work as for `-v`. Never manufacture files. Disable copy-up.
- Refuse or hold outside-work binds, privileged mode, added capabilities,
  devices, device requests and cgroup rules, security options beyond
  no-new-privileges, custom runtimes, host or foreign namespaces (network,
  PID, IPC, UTS, user and cgroup), cgroup parents, sysctls, masked or
  read-only path overrides, storage options and foreign links or
  `VolumesFrom`. Unknown options are refused outright.

Use the engine's BuildKit without an extra builder. Terminate h2c on
`/grpc`. Forward only checked `Control.Solve`, `Status`, `ListWorkers`,
`Info` and required LLBBridge operations. Relay FileSync, auth
and secrets on the reverse `/session` connection. The Docker driver
uses unversioned paths for both h2c upgrades. Reject engine-wide
calls including `ListenBuildHistory`, `Prune` and `DiskUsage`. Refuse
`network.host` and `security.insecure` entitlements. Validate all Solve
exporter names and classic builder tags before forwarding. Each must
be free or point to an owned image. An independent client can race that
check. Use image events only for notices. They lack caller identity and
the engine offers no conditional restore, so undoing a tag change could
overwrite another client's work. Allow classic builds, validated loads and uploaded
imports without a question. Recheck requested output names. A Dockerfile
can select a different base platform and silently replace another
client's shared tag, even on containerd when a single-platform local
image gives way to a registry index. An external retag can race a load.

For exceptions the proxy holds one request per environment with a rate
limit and a ten-minute deadline. Python SDK 7.2.0 disconnected at 60 seconds
in the VMM test. Give docker-py and Testcontainers a retry explanation at
45 seconds. Other clients can wait for the full deadline. The native core
connects by exec to a peer-UID-checked endpoint on sidecar tmpfs outside
the socket volume. Show the proxy's description, age and live waiting
state. Only the original window and control link can answer. A client
disconnect leaves the question open. A late approval allows one exact
retry for ten minutes, bound to the environment, peer UID and GID and
canonical request including resolved IDs. A denial, timeout or lost
control link permits nothing. Layout 2 installs no Docker guard hooks.
Claude Code and Codex retain their ordinary permission prompts.

### Legacy layout and Recreate

[ADR-0041](0041-short-environment-paths.md) supersedes this section.
The following describes layout 2.


Use the signed env-v3 or newer baseline and installer contract 1 to
enable layout 2 and block legacy start and attachment together. Both
the original raw-socket layout and the transitional single-volume
sidecar require Recreate. Keep guest paths stable for provider history
and socket lengths. Use registry schema 5 so older builds stop before
interpreting the new receipts.
Recreate requires idle and journals both sets of receipts through recovery.
Check the source read-only and refuse other containers using the old
volume before retiring the idle guest. A confirmed missing guest needs
no stop. Archive its ID and register a new
ID atomically. Create `<name>-luna-v2` and `<name>-work-v2`. Mount the
original read-only in the initializer. Validate and copy `work`,
`home` and complete `luna/accounts` trees, retaining sign-in, transcripts
and memory. Skip sockets and FIFOs and warn about split hard links.
Check counts and sizes and hash account contents. A verified archive with
no active replacement can be used again. The old guest library stays
there for reconciliation. Guest Luna settings also remain there. Leave Luna chat and helper
records behind. Keep the untouched old volume and the host chat list
(`window/environment-<id>`) archived under the original ID until explicit
deletion.

## Behavior

- **B1.** This PC is always connected. At startup Luna connects to every
  running environment and leaves stopped ones stopped.
- **B2.** A lost link leaves chats listed under “unavailable”. Panes say
  “no connection” and explain why input is blocked. Other targets continue.
  Reconnection is automatic and restores panes with scrollback.
- **B3.** Maintenance affects only the chosen environment's links.
- **B4.** This PC comes first, then environments in registration order.
  Each group shows state, Start if stopped, folders and chats. Equal IDs
  and account names on different targets stay separate.
- **B5.** New chat asks for the target first, defaulting to the focused
  chat's target or the last used. It starts a stopped choice with progress.
  Quick chat uses the focused chat's target.
- **B6.** A board can mix panes labeled with their targets. Old layouts migrate.
- **B7.** Only This PC can open files and links, install, control power or
  issue desktop notifications. Environment chat paths never open on the host.
  [ADR-0042](0042-window-link-carries-environment-attachments.md) adds
  desktop-initiated paste and drop into a specific guest chat on this link.
- **B8.** Accounts has a target selector. In a guest, use the device code
  in the Codex pane or paste the code into Claude.
- **B9.** Edit the shared Settings and Library pages on This PC. Guests
  receive a seed before core start and live updates thereafter. This PC
  shows shared settings and Library delivery status per environment.
- **B10.** A guest agent's edit takes effect in that environment at once.
  This PC stages it for review in Library. Only acceptance applies it on
  This PC and sends it to other environments. Concurrent versions survive
  and conflicts are visible.
- **B11.** `luna_*` sees and drives sessions only on its own target,
  including with `scope: "all"`.
- **B12.** Tray Quit ends sessions on every connected target and leaves
  containers running. Restart window ends no sessions.
- **B13.** Work anywhere keeps the PC awake and delays deferred shutdown.
  The window and `luna_power_set` name the holding target, session and process.
- **B14.** Notices, Docker approval questions and status name their target.
  Answers return on the link that supplied the question.
- **B15.** Environment sessions reach the engine only through the proxy
  under the refusal and hold rules above. Ordinary Docker, Compose,
  Testcontainers, exec and logs must work.
  [ADR-0043](0043-environments-share-images-not-objects.md) amends the
  rules for images, foreign objects, ports and host reads.

## Consequences

Two links per guest cost separate admission, reconnect and maintenance
coordination. Unknown activity can delay power indefinitely. Guests are
trusted with shared settings. Review matters because returned text can
influence host prompts. An external writer can still race the Library's
final compare and replace, as with checked saves in `library/commands.rs`.

Accept operator-approved exceptions, engine or kernel bugs, host services
reachable through `host.docker.internal`, engine denial of service, shared
image-cache poisoning, BuildKit `type=cache` mounts shared across workloads,
published ports on all interfaces and workloads returning under restart policies.
Exposure on TCP 2375 precludes use. Independent engine clients retain the
management races in the [threat model](../security/threat-model.md#8-accepted-risks).

**BuildKit access to the default bridge is an accepted risk pending
operator confirmation.** A default `RUN` on Docker VMM reached a
listener on `docker0` over HTTP. Like `host.docker.internal`, this
exposes services outside the environment's workload network even when
`network.host` is refused. The engine driver cannot redirect builds to
the environment bridge. Disabling networking would break ordinary
builds that download packages.

**Frontend-generated build operations remain a risk pending operator
confirmation.** Check cgroup parents, ulimits and shared memory
overrides in client-supplied build definitions. A frontend selected
by `# syntax=` can still send these settings directly to BuildKit
inside the engine.

## Later

On Docker VMM (Desktop 4.102.0, Engine 29.10.1), directory and file
Subpath mounts worked and missing sources failed at start. The engine
checked containment again at restart. No escape was observed in 600
racing starts. The boundary is the whole volume. A privileged workload
can remount a read-only mount. Read-only executable installation, socket
directory sharing, unprivileged Ryuk 0.12.0 and engine BuildKit worked in
the experiments. Through the standalone proxy, buildx 0.39.1 and
Compose 5.8.1 built scratch images. The proxy refused a foreign tag,
host networking and build history. Repeat the measurements on WSL 2.
Require integrated startup, recovery, proxy and acceptance tests on
both backends with both providers. Track implementation in the [proxy model](../architecture/docker-proxy.md).
