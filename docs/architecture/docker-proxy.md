# Docker API proxy

[ADR-0040](../adr/0040-one-window-for-all-targets.md) defines the destination.
The standalone Linux binary in `src-tauri/crates/docker-proxy` isolates the
engine interface from the desktop and GPUI dependencies. It has no provider
input. Claude Code, Codex, their child processes and other clients get the
same checks. The [current driver](docker-environments.md) still gives the
guest the engine socket. Starting the sidecar, migration, hash checks,
native approval UI and hook changes are pending.

## Sidecar contract

Run one instance per environment. Give the sidecar the engine socket at
`/var/run/docker.sock`, a private persistent directory at `/private`, its
own mode 0700 tmpfs at `/control`, the isolated work volume at `/work` and
the socket volume at `/shared`. Give the sidecar UID write access to
these directories. Give it engine group access and membership in the
guest's nonzero shared group. The guest sees only the socket directory
read-only and work read-write. Never share private data or the executable
volume. Make work directories group writable for both users.

`/private/config.json` is a strict object supplied by the provisioner.
For example,

```json
{
  "environment": "env-1",
  "control_uid": 1001,
  "gid": 1000,
  "default_network": "luna-env-1-bridge",
  "guest_work": "/work",
  "work_volume": "env-1-work",
  "socket_volume": "env-1-ipc",
  "private_volumes": ["env-1-data", "env-1-bin", "env-1-state"]
}
```

The provisioner creates a dedicated bridge named by `default_network`.
Empty, default and bridge network modes and endpoint keys use this bridge.
Explicit host networking needs approval. The none network stays isolated.
Other networks must have a workload receipt.

The proxy binds `/shared/docker.sock` with mode 0660. A symlink in the
guest image must point there. Replacing the socket refreshes the directory
entry visible to clients. A file bind would retain the old inode.
`luna_docker_proxy::engine_exposed()` probes both loopbacks on TCP 2375.
Any accepted connection counts as exposed, including a slow or malformed
HTTP reply. The native driver still has to call it and refuse exposure.

## Requests

Advertise 1.45 via `GET` or `HEAD /_ping` and `GET /version`. This is the
first Subpath version and the common version of Docker CLI 26.1.5 and
Compose 2.26.1 in the guest. The Python SDK can negotiate down. Require
`/v1.45` everywhere else. Reject unknown routes, options, case changes to
field names, duplicate JSON keys, folded headers, bare LF, repeated length,
request transfer encodings and unexpected upgrades. Rebuild the query and
headers and serialize typed bodies. Use a fresh upstream socket per
request. The proxy closes each ordinary downstream connection after one
response. Limits are 64 active guest connections, 64 KiB of headers, 4 MiB
per request and 32 MiB per buffered engine response. At most four guest
exchanges can buffer engine replies at once. Relays release their slots
after the response headers. A single 30-second budget covers the guest
headers and body. Ordinary engine responses have 30 seconds. Create,
start and wait have five minutes to respond. Stop, restart and kill get
the requested timeout (0 to 600 seconds) plus 30 seconds, or five minutes by default.
Streaming bodies continue after response headers.

| Route family | Supported operations |
| --- | --- |
| System | Negotiation, reduced info and filtered events |
| Containers | Create, list, inspect, delete, rename, start, stop, restart, pause, unpause, kill, wait, resize, top, changes, logs, stats, read archive, attach and create exec |
| Exec | Inspect, start and resize an exec created here for an owned container |
| Volumes and networks | Create, list, inspect and delete. Network connect and disconnect also verify the container |
| Prune | Containers, networks and volumes by filtered enumeration and individual deletion. Label filters only. Volumes require explicit all. Reclaimed size is unknown and reported as zero |
| Images | Shared list and inspect |

Logs, stats and archive data stream directly. Attach and exec relay bytes
only after a successful protocol upgrade and close each write half
independently. Container events require both the owner label and a receipt. Network
and volume events often omit labels, so match their actor ID against
current network IDs or volume names in receipts. Reject contradictory
owner or stamp values. An independent client reusing a volume name can
therefore cause an unrelated event to appear. Hide other event types
and events for deleted networks and volumes after retiring the receipt. The last 1,024 retired IDs remain eligible for late die and
destroy events only. Engine event errors return an HTTP status before a
stream begins. Replace every engine error body (status 400 or above) with a generic message.
Apply container list limits after filtering. Container list cursors are
unsupported.

## Ownership and mounts

The proxy stamps `io.github.nrubinmosin.luna.workload` and rejects labels
in Luna's namespace. A per-instance lock covers resolution, creation and
receipt updates. It resolves resource names to full IDs, checks receipts
and engine labels and acts by full ID. Targeted calls release the lock after resolving immutable IDs,
so even a long stop can overlap unrelated operations. Volume calls
stay serialized because Docker volumes have only a name. They must match a random creation stamp in addition to the
owner. The private file `/private/receipts.json` is replaced atomically.
Before each container create, persist a random pending stamp and include it
in the labels. If the reply is lost, the next matching list or event can
consume this stamp once and recover the full ID. Stop accepting creates
at 1,024 unresolved stamps. An owner label alone grants no access.
Reconcile on startup and every minute against the engine's full list of
labeled containers and exec inspection. Retire missing containers and
missing or completed execs. After a successful inventory, expire unused
create stamps and never-started execs at ten minutes from issuance.
A container appearing after its stamp expires remains hidden.
Limit outstanding exec receipts to 256. An independent
engine client still controls all resources and can race these operations.

Rewrite both work bind syntaxes to volume mounts. Only after network
resolution, approval when required and final validation, create missing directories
relative to open work directory descriptors, refuse symlink components,
preserve existing regular files and disable copy-up. The engine resolves
Subpath again on start. Projects sharing work are not isolated. A socket
bind at a docker.sock destination becomes a read-only mount of the entire
filtered socket volume at the parent directory. This obscures other files
there. Socket clients need the shared group. A read-only directory mount
prevents replacing the socket entry. It still permits connecting to the
socket and issuing commands, so even read-only engine binds are unsafe.

| Request | Action |
| --- | --- |
| Unknown route, method, field, query option or API version, 64-hex name or reserved `luna-env-` or `luna-seed-` prefix at create or rename, client Luna label | Refuse |
| Foreign container, exec, network or volume, unreceipted named or anonymous volume source, direct management, binary, work or IPC volume reference | Hide with 404 on lookup. Refuse reserved volume creation |
| Non-local volume, driver options, non-bridge network, arbitrary mount options, links, VolumesFrom, container namespace reference | Refuse |
| Cgroup parent, sysctls, masked or read-only path overrides, storage options, custom log driver, arbitrary annotations | Refuse |
| `Tmpfs`, `Cgroup`, `ContainerIDFile`, non-default `Isolation`, `BlkioWeightDevice`, `BlkioDeviceReadBps`, `BlkioDeviceWriteBps`, `BlkioDeviceReadIOps`, `BlkioDeviceWriteIOps` | Refuse nonempty settings, including Compose and Testcontainers requests using `--tmpfs` |
| Negative OomScoreAdj or Ulimits other than nofile up to 65,536 and nproc up to 4,096 | Refuse. Both limits must be nonnegative and soft cannot exceed hard |
| Work bind, filtered socket bind | Rewrite |
| Root, engine socket ancestors, `/proc`, `/sys`, `/dev`, `/run`, `/var/run`, Docker and Desktop containerd storage, `/mnt` root, `/mnt/wsl` subtree, `/mnt/host`, `/host_mnt` and drive roots, other docker.sock paths | Refuse. Noncanonical paths also fail closed |
| Other absolute host bind | Hold with Windows folder or Docker VM path, destination and read-only or read-write access |
| Privileged create or exec, added capabilities, devices, device requests or cgroup rules, custom runtime, host namespaces, security options beyond no-new-privileges | Hold |
| Build, image mutations, load and import | Refuse pending the image policy and BuildKit tag guard |

The approval prompt shows the path as given, rendering both
`/mnt/host/<drive>/...` and `/host_mnt/<drive>/...` as Windows folders.
The engine follows symlinks. The sidecar cannot resolve host paths itself.
Persist approved read-write sources in the environment receipts and refuse
new outside binds below them, even through the other drive spelling or in
the same request. This component comparison cannot detect other aliases.

A hold is an explicit exception. Granting it can expose host resources
or defeat read-only mounts. The existing guard asks about host binds and
privilege requests. The proxy refuses unknown options and foreign targets
even when the guard would ask. As in ordinary Docker Desktop use, a
PortBindings entry on `0.0.0.0` may expose a service on all interfaces.
Restart policies can bring workloads back without another approval.

## Approval protocol

The private `/control/control.sock` checks Linux SO_PEERCRED against
`control_uid`. Use the sidecar UID for the native exec client. Send
newline-delimited JSON. Requests are limited to 1,024 bytes and replies
to 16,384 bytes, including JSON escaping and the newline. Oversized
questions fail closed before admission. A client polls on
one link and answers on that same link.

```json
{"version":1,"command":{"op":"list"}}
{"version":1,"command":{"op":"approve","id":"<id>"}}
{"version":1,"command":{"op":"deny","id":"<id>"}}
```

Replies carry `version`, `accepted` and nullable `held`. A question carries
a random ID, the configured environment, image, target name or ID,
requested command and entrypoint arrays, and proxy-generated descriptions
of risky fields. The first list claims the question for that connection.
A link should poll within the 30-second idle timeout. One hold may exist
at a time, with at least five seconds between admissions and a 55-second
deadline. After explicit denial, the guest peer UID waits five seconds.
Repeated denials double the wait up to five minutes. Approval resets it.
The proxy remembers up to 256 UIDs in memory. Processes sharing a UID
share the delay. Denial, timeout or disconnect cancels the hold. Approval consumes the
ID once. Revalidate the prepared request before sending. No retry grant
is stored.

## Verification and limits

Run `./scripts/docker-proxy-test.ps1` from PowerShell against Docker Desktop.
The harness mounts the standalone test executable, uses the pinned local
guest image and scopes cleanup to this run. It does not change the Desktop
backend. Release still requires WSL 2 and Docker VMM coverage, image
operations and BuildKit, lifecycle checks and integrated tests with both
providers. The guard in a running environment is unchanged.
