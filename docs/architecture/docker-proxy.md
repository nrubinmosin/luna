# Docker API proxy

[ADR-0040](../adr/0040-one-window-for-all-targets.md) defines the destination.
The [environment driver](docker-environments.md#older-environment-layouts)
requires layout 3 for startup and attachment. The management container
mounts the filtered socket directory read-only at `/run` and runs without
group 0. Only the dedicated work volume can supply work subpaths.
The sidecar has no mount of the account or Luna data volume.

The driver records the creation stamps of private binary, private state
and socket volumes, plus the full bridge ID. It creates a socketless
installer on the selected image, with no network, a read-only root and
only CHOWN and DAC_OVERRIDE. It streams the verified Linux asset over
stdin and checks SHA-256 before renaming it. The host compares the
installed file's digest with the verified bytes. The sidecar verifies that
hash again on its read-only executable mount before running
`--docker-proxy`. UID 1001 has primary GID 0 and supplementary group
1000. Docker carries supplementary groups into exec. This arrangement
lets the work helper replace the primary group and lose group 0.
The sidecar has no network, no capabilities, no new privileges and a
read-only root. Its private control tmpfs is 1 MiB. The engine socket
is absent from both guest and installer.

Each start recreates the sidecar before starting the guest. A filtered
ping must succeed. Stop retires the sidecar after the guest stops.
Update, Refresh and rollback use the image of the container being
started. The locked journal records each installer or service ID, image,
role and hash before use. A failed operation can resume with that
receipt. Creation gives each new volume a random 128-bit label recorded
with Docker's creation time. Before deleting the guest and again before
deleting storage, the driver checks the sidecar resources. If it crashed
before recording a proxy, installer, private volume or bridge, it can
remove the orphan only when its exact reserved name, environment ID,
role and flavor match. It must create a fresh object before use. A
conflict persists a recovery reason. Forget on this engine cleans up
verified resources and leaves unclaimed objects for manual inspection.
Workloads still using the bridge or a volume can block removal.
Forget reports these resources and any mismatched private volumes.
Retirement needs the exact container ID, name and ownership labels.
Changed confinement prevents use, including a drain exec, but Luna can
still stop the container by ID and replace it. A container that disappears
between a name match and its ID check does not create an ownership conflict.

The native observer verifies a running sidecar on connection and can
repair a dead listener under the target lock after two failed checks.
Paused, restarting, dead or removing containers give a retryable state
error. Only identity conflicts trigger missing-receipt recovery.
On clean guest-core exit or native shutdown the driver retires the proxy,
leaving the guest container alone. Attachment or adoption reinstalls the
proxy when needed. The guest has no fallback while it is down. A stopped
guest has no approval worker.

Give the sidecar the engine socket at
`/var/run/docker.sock`, a private persistent directory at `/private`, its
own mode 0700 tmpfs at `/control`, the isolated work volume at `/work` and
the socket volume at `/shared`. Give the sidecar UID write access to
these directories. Give it engine group access and membership in the
guest's nonzero shared group. The guest sees only the socket directory
read-only and projects read-write. Never share private data or the executable
volume. Make work directories group writable for both users.

`/private/config.json` is a strict object supplied by the provisioner.
For example,

```json
{
  "environment": "env-1",
  "environment_name": "work",
  "control_uid": 1001,
  "gid": 1000,
  "default_network": "luna-env-1-bridge",
  "guest_work": "/home/agent/projects",
  "work_volume": "env-1-projects",
  "socket_volume": "env-1-ipc",
  "private_volumes": ["env-1-data", "env-1-bin", "env-1-state"]
}
```

The provisioner creates a dedicated bridge named by `default_network`.
Empty, default and bridge network modes and endpoint keys use this bridge.
Explicit host networking needs approval. The none network stays isolated.
Owned workload networks require a receipt. A create request or
`network connect` can also join a user-defined This PC bridge after
approval. The proxy resolves the target to a full network ID. The native
core inspects that ID on the environment's verified engine and refuses
Luna-labeled networks, other environments' networks, and built-in networks.
A name reused by a different network ID needs a new grant. The proxy
uses the verified ID as `NetworkID` in every foreign endpoint, including
the implicit primary endpoint and a connect request for a stopped
container. The container's name and hostname must start with the
registered environment name followed by a hyphen. The proxy applies the
same prefix to aliases on the joined network, refuses static IPAM and
MAC settings, and drops `NET_RAW` on create. Connect requires an eligible
container that already drops `NET_RAW`. Once a grant exists, the native
core checks the proposed name, hostname and rewritten aliases against
the names, hostnames and aliases of containers already configured on the
bridge, including stopped containers. Comparisons fold ASCII case and
ignore the trailing DNS dot. The check is a snapshot. Concurrent joins
outside the same proxy, and a This PC container that later takes a
conflicting name or alias, can still create a clash.
Attached containers cannot be renamed, borrow or lend a namespace through
the proxy, or run privileged
exec. On start and restart requests, the proxy verifies that every
recorded foreign network ID still resolves to that exact ID. Containers
with older attachments that lack an eligibility receipt or endpoint ID
must be recreated. The proxy pins the environment's own networks the same
way on create and connect. Left without an ID, the engine would look for the
name at the container's first start, and the environment could delete its
network by then and let a This PC network take the name. A container whose
endpoint has an empty ID, made before the pinning, is refused at start and has
to be recreated. Daemon-managed
starts, including restart policies and Docker Desktop restarts, bypass the
proxy's recheck.
An environment can detach its own container from an eligible This PC
bridge. Network list and inspect use the host's current full-ID grants
for discovery, including Compose's name filter. A granted bridge exposes
its Docker configuration, with only owned containers in its endpoint
map. The proxy drops other endpoint listings, including Services and
Peers, and refuses the `dangling` filter while a network grant can affect
discovery. Grants give no authority to delete or prune a network or change
another owner's attachments.
Container network sharing resolves `NetworkMode: container:<name-or-id>`
against the environment's receipts and inventory. An exact owned name
takes precedence over a unique owned ID prefix. The proxy inspects the full
ID, checks the owner label and refuses host networking along the donor
chain. It writes the immediate donor's full ID into the create request.
Sharing supplies the network namespace, so the create request cannot also
specify network endpoints.

The proxy binds `/shared/docker.sock` with mode 0660. The guest must resolve
its Docker socket through this directory. Replacing the socket refreshes the directory
entry visible to clients. A file bind would retain the old inode.
`luna_docker_proxy::engine_exposed()` probes both loopbacks on TCP 2375.
Any accepted connection counts as exposed, including a slow or malformed
HTTP reply. The driver refuses startup on sidecar layouts only. This
host check cannot see a daemon.json TCP listener confined to the VM,
a different interface or port, or a listener enabled after startup.

## Requests

Advertise 1.45 via `GET` or `HEAD /_ping` and `GET /version`. The version
document carries `Version`, `Os`, `Arch` and the two API versions and nothing
else of the engine's. The Docker CLI builds its Engine section from these when
there are no `Components`, and leaves the Go version, commit and build time
blank. Compose reads `ApiVersion`, and buildx tells the BuildKit version from
`Version`. 1.45 is the first Subpath version and the newest that the guest's
Docker CLI, Debian's 26.1.5, speaks. The guest's Compose 5.8.1 and the Python
SDK can negotiate down. Require
`/v1.45` for ordinary routes. The two BuildKit upgrade routes
also accept unversioned paths. Reject unknown routes, options, case changes to
field names, duplicate JSON keys, folded headers, bare LF, repeated length,
unmodeled transfer encodings and unexpected upgrades. Rebuild the query and
headers and serialize typed bodies. Use a fresh upstream socket per
request. The proxy closes each ordinary downstream connection after one
response. Limits are 64 active guest connections, 64 KiB of headers, 4 MiB
per ordinary request and 32 MiB per buffered engine response. At most four guest
exchanges can buffer engine replies at once. Another waits up to 30 seconds
for a slot before it is refused as busy, since Compose creates a project's
volumes side by side, and a request whose client has left by then is dropped.
Relays release their slots after the response headers. Start, stop, restart
and kill release theirs before the engine acts, since they return no body and
a stop can take the container's whole grace period.
A single 30-second budget covers the guest
headers and body. Ordinary engine responses have 30 seconds. Create,
start, build, load and wait have five minutes to respond. Stop, restart and kill get
the requested timeout (0 to 600 seconds) plus 30 seconds, or five minutes by default.
Streaming bodies continue after response headers.

| Route family | Supported operations |
| --- | --- |
| System | Negotiation, filtered events, reduced version (engine version, API version, OS and architecture) and reduced info (Linux, architecture, server version, CPU count, memory and the engine clock for attached Compose) |
| Containers | Create, list, inspect, delete, rename, start, stop, restart, pause, unpause, kill, wait, resize, top, changes, logs, stats, read archive, attach and create exec |
| Exec | Inspect, start and resize an exec created here for an owned container |
| Volumes and networks | Create, list, inspect and delete. Network connect and disconnect also verify the container |
| Prune | Containers, networks and volumes by filtered enumeration and individual deletion. Label filters only. Volumes require explicit all. Reclaimed size is unknown and reported as zero |
| Images | Shared list and inspect, tag, untag or delete, single-tag or digest pull, uploaded import and load |
| Build | Classic `POST /build`, h2c upgrade on `POST /grpc` and `POST /session` |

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

Forced volume removal returns HTTP 204 for a missing or foreign volume.
A name without a receipt is handled locally. A name with a receipt requires
a successful engine inspection that matches the creation stamp before the
proxy forwards a delete. If inspection fails, forced removal returns 204.
The proxy omits `force` upstream so a successful local deletion does not
also request deletion of a same-named Swarm volume. An engine 404 during
removal or its ownership check retires the receipt. Other engine errors
after ownership is verified, such as 409 when a volume is in use, still
fail. Removal without force returns 404 for a missing or foreign volume.

Before a verified volume delete or volume prune, read the engine's `/info`.
Refuse with 403 if `Swarm.ControlAvailable` is true. On a manager, even an
unforced volume delete can fall back to a cluster volume after a local miss.
An unavailable or incomplete status returns 502. An independent host client
can still change the engine's Swarm role after the check. The proxy refuses
Swarm API routes, including `/swarm/init` and `/swarm/join`, through its
route allowlist.

Before each container create, persist the expected image ID and a random
pending stamp. Include the stamp in the labels. If the reply is lost, a
matching list or event can consume the stamp once and recover the full
container ID. Require the expected image ID on recovery too, using the
list's `ImageID` or a fresh inspection for an event. Stop accepting creates
at 1,024 unresolved stamps. An owner label alone grants no access.
Reconcile on startup and every minute against the engine's full list of
labeled containers and exec inspection. Retire missing containers and
missing or completed execs. After a successful inventory, expire unused
create stamps and never-started execs at ten minutes from issuance.
A container appearing after its stamp expires remains hidden.

After that, `sweep` retires the receipts of networks and volumes every minute,
and of image tags every ten minutes, that another engine client removed. A
receipt proves ownership, so only two answers in a row count: the engine's
complete list without the object, then its answer for that one object. A list
that fails, is cut short or malformed, or comes with volume warnings retires
nothing. For the single object a 404 is the engine's word by its status alone,
whatever becomes of the body; any other answer that is not clear keeps the
receipt.

A pass asks about 64 objects of a kind at most, and the next one goes on behind
the last it asked about, round and round. An object that fails is passed over. A
lost connection or a timeout ends the pass. So 4,096 stale tags take about eleven
hours to go, but each pass frees up to 64 places.

No lock on the receipts is held while the engine is asked, so each kind has its
own guard against an answer older than a creation:

- **Networks.** The engine never reuses an ID, and a receipt is written only
  once it has answered with one. The receipts are read before the list is
  asked for.
- **Volumes.** The receipt is written before the volume is made and stays when
  the answer is lost. So the volume must be missing for ten minutes, counted in
  memory from the first list without it. The wait belongs to the stamp: a new
  creation under the name starts another. A volume of another stamp under the
  name counts as missing.
- **Image tags.** Every write of a tag goes through a reservation. One that is
  open when the pass begins, or is made during it, takes its names out of the
  pass. A name the engine gives to another image has lost its receipt too, so
  that it does not come back to life if the old image gets the name again.
  A pass also needs the image store the proxy found when it started (the
  storage driver, and whether it is a containerd snapshotter), before the
  questions and after them: another store lacks every tag. An engine does not
  load the containers of another store, so a sidecar normally never meets one.
  With `live-restore` its process can outlive the engine's restart, though. Once
  it has seen another store it retires no tag until it is started again.

A tag that another client removes and puts back on the same image between two
passes, or while the proxy is down, is not noticed: its receipt stays valid.
Limit outstanding exec receipts to 256. An independent
engine client still controls all resources and can race these operations.
For container network sharing, the proxy verifies the donor chain again
before forwarding a start or restart. Docker can fall back to a name when
a donor's full ID is gone. Daemon-initiated starts, including restart
policies, bypass this recheck.

Compose resolves relative binds against the project directory before
sending the absolute source to the engine API. Rewrite both bind syntaxes
under `/home/agent/projects` to projects-volume mounts, using
`VolumeOptions.Subpath` for descendants. The proxy refuses the rest of
`/home/agent` and its ancestors before any approval request. The engine
does not have to resolve a guest-visible path. The bind policy covers mount
sources. Build context uploads can contain any files the guest client can read.
Only after network resolution, approval when required and final validation, create missing directories
as UID 1000 relative to open work directory descriptors, refuse symlink components,
preserve existing regular files and disable copy-up. The engine resolves
Subpath again on start. The host writes the verified sidecar ID on its
private control tmpfs. The proxy uses that ID for an internal
exec of the same read-only binary as 1000:1000 without group 0. Only the list of relative
paths varies. This handles a missing directory below a migrated 0755
project without making user files group-writable. A failed check blocks
container creation. Projects sharing work are not isolated. A socket
bind at a docker.sock destination becomes a read-only mount of the entire
filtered socket volume at the parent directory. This obscures other files
there. Socket clients need the shared group. A read-only directory mount
prevents replacing the socket entry. It still permits connecting to the
socket and issuing commands, so even read-only engine binds are unsafe.

| Request | Action |
| --- | --- |
| Unknown route, method, field, query option or API version, 64-hex name or reserved `luna-env-` or `luna-seed-` prefix at create or rename, client or inherited Luna label | Refuse |
| Foreign container, exec, network or volume, unreceipted named or anonymous volume source, direct management, binary, work or IPC volume reference | Hide with 404 on lookup. List and inspect expose granted This PC networks with only owned endpoints. Forced volume removal answers 204. Refuse reserved volume creation. Refuse a container create that names a volume held elsewhere with 403, since the Docker CLI takes a 404 there for a missing image |
| Named volume in a container create that the engine does not have | Create it as `POST /volumes/create` would, then the container |
| Non-local volume, driver options, non-bridge network, arbitrary mount options, links, VolumesFrom, `container:` in PID, IPC, UTS, user or cgroup namespace settings | Refuse |
| `container:` in `NetworkMode` | Allow an owned target with a non-host network namespace. Forward its full ID |
| Cgroup parent, sysctls, masked or read-only path overrides, storage options, arbitrary annotations | Refuse |
| Log settings | Set or lower the limit of `json-file`. Refuse other drivers, except bare `local` and `none`, and other options ([Log limits](#log-limits)) |
| Tmpfs, as `HostConfig.Tmpfs` or a `tmpfs` mount | Allow at a clean absolute target with only `size`, `nr_inodes`, `mode`, `uid`, `gid`, `rw`, `ro`, `exec`, `noexec`, `nosuid` and `nodev`, or `SizeBytes` and `Mode`. Refuse any other option |
| `Cgroup`, `ContainerIDFile`, non-default `Isolation`, `BlkioWeightDevice`, `BlkioDeviceReadBps`, `BlkioDeviceWriteBps`, `BlkioDeviceReadIOps`, `BlkioDeviceWriteIOps` | Refuse nonempty settings |
| Negative OomScoreAdj or Ulimits other than nofile up to 65,536 and nproc up to 4,096 | Refuse. Both limits must be nonnegative and soft cannot exceed hard |
| Work bind, filtered socket bind | Rewrite |
| Engine and runtime paths, unmapped bind sources, protected Windows folders and drive roots | Refuse |
| Bind of a Windows file or folder | Verify on the Windows host. Allow a granted read-only source. Hold other verified sources with their real path, destination and access mode |
| Port binding with a missing, empty or unspecified host address | Rewrite to `127.0.0.1` |
| Port binding with an explicit loopback address | Normalize the address |
| Port binding with a non-loopback or unparseable host address | Hold with the host address, host port and container port |
| Privileged create or exec, added capabilities, devices, device requests or cgroup rules, custom runtime, host namespaces, security options beyond no-new-privileges | Hold |
| Classic tags, image exporter names, pull and tag destinations | Allow free names and matching receipts only. A pull by digest writes no tag and needs neither |
| Image tag source, untag or delete | Require ownership. Refuse force and disable parent pruning. Answer 404 for a `name@digest` source. Refuse deletion of an image a digest reference pins |
| Classic build on any image store | Allow after checking the options and output tags |
| Image load and uploaded filesystem import | Allow after checking destination names. Refuse remote import and loads lacking `manifest.json` or containing `repositories` |
| Image push, commit, image prune, build prune and engine-wide BuildKit calls | Refuse |

A refusal of an unmapped bind reports the source as the Docker request spells
it, with control characters escaped and long paths truncated. It explains the
projects-folder limit for guest paths and suggests `TMPDIR` under projects for
temporary sources. Windows paths keep their own diagnostic.

The engine creates a missing named volume itself during a container create,
with no label to tell whose it is. The proxy creates it first, with the
environment's label and a stamp, and the receipt recorded before the call, so
a lost answer does not leave it out of reach. It does so only
for the final request, after any approval and the last check, with the
receipts locked until the container create is answered. A name that belongs
to anyone else by then is refused, and the container is not created. A
volume made this way stays if the container create then fails. Another
engine client can still replace a volume between the two calls, as it can
before any start.

A tmpfs lives in the container's mount namespace and names nothing on the
host. Its pages are the container's memory, under its limit if it has one;
the proxy sets none. `suid` and
`dev` stay refused because Docker's defaults leave them off.

Before container creation, inspect the image's `Config.Labels` for the
reserved Luna prefix. A null config supplies no labels. Preserve the
requested image name in `Config.Image` for Docker and Compose. Verify
the resulting container's `Image` ID before granting access. On mismatch
or failed verification, refuse and request removal by full container ID.
If removal fails, return an engine error and withhold the receipt.
Both inspections run outside the receipts lock.
On Engine 29.10.1 with the containerd store and API v1.45, image
inspect `Id` and container `Image` matched for both forms of
`docker run --platform linux/amd64` tested. A tag resolved to the
multi-platform index digest. A reference pinned to the amd64 manifest
resolved to that manifest digest.

Both mount syntaxes accept absolute Windows drive paths and Docker
Desktop's `/run/desktop/mnt/host/<drive>/...`, `/host_mnt/<drive>/...`
and `/mnt/host/<drive>/...` spellings. The Windows core opens the source
and resolves local junctions, symbolic links and 8.3 names. The core
opens each component relative to a held parent and reads link targets
before following them. It refuses drive
roots, the user profile, Luna's data directory and known CLI account
folders, including `test-build/accounts`. It also refuses a directory
bind that contains protected folders or has a link out of its tree.
A direct file bind must have exactly one hard link. A directory can
contain pre-existing hard links whose contents are visible inside the
mount. Luna does not check the link count of every file in a directory
tree. Unverifiable paths fail closed.

The host registry keeps each environment's host-read folders. Its page in the
Environments panel can edit the list. A folder or network is taken back
whatever state the environment is in, a journaled removal included; none is
given to one that is being removed. When the sidecar accepts **Remember for this
environment**, the core saves the eligible folders from its own Windows
check for that request ID. The host matches grants by directory identity
(volume serial and file ID).
The proxy forwards the resolved path in the backend's mount layout and
sets `ReadOnly: true` with recursive read-only protection for each
read-only bind. Docker cannot create a missing host source. Read-write
approvals apply once. The proxy records every resolved host source and
its identity. A writable host bind may not equal, contain or be contained
by another host bind in the same request or in an existing receipt.
The native core checks pending and existing binds across its environments
on the same engine, including stopped containers. An uncertain create
keeps its reservation until receipt reconciliation recovers the container
or expires the unused creation stamp. A release checks engine inventory
for the stamp. The core can retire an old unconfirmed reservation after
the current sidecar confirms it has no receipt for the stamp and engine
inventory confirms the stamped container is absent. After environment
removal, the core uses the same inventory check. A create still running
after the 600-second grace can complete after its unused stamp expires.
If an existing bind cannot be verified, the proxy refuses the new bind
and identifies the container to remove or recreate.

Reservations live in the registry that all environments share
([its size](docker-environments.md)). One environment can hold 512 of
them and 256 KiB, and all together 768 KiB. `host_read.rs` looks at this
at the first check, before the operator is asked, and again when it adds
the reservation. It first drops the rows of containers that are gone and
saves that even if it then refuses. The refusal tells the Docker client
which limit it met. Rows of live containers are kept whatever their
number, and can still be confirmed and released.
A row of an engine that is no longer the current one goes once its
environment has left the registry and the 600-second grace has passed.
If that engine returns, its containers are still found by their label,
and those without a row have their mounts checked for overlaps.

The canonical source removes the original alias from the engine
request. Docker still opens the path by name. A guest with an overlapping
writable bind could swap a path component between create and start.
The overlap rule blocks that combination in either order. The proxy
rechecks the resolved path and identity on the Windows host before every
start or restart it forwards. Recreate any container with a changed
source or a legacy host bind without an identity receipt. A Windows
process or an independent Docker client with write access can still race
the time between the check and the engine's open. Separate Luna cores
that share an engine see existing workloads but do not share pending
reservations. Docker-managed restarts skip the proxy's start recheck,
including restarts triggered by a restart policy or by restarting the
daemon or Docker Desktop. Revoking a grant applies to future creates.
Existing containers keep their mount configuration.

A hold is an explicit exception. Granting it can expose host resources
or defeat read-only mounts. The proxy refuses unknown
options and foreign targets. Luna installs no Docker hook in either CLI,
including chat, helper and login paths. Only the proxy asks in
Luna. Provider permissions and This PC behavior are unchanged. Docker
errors name the refused operation, reason and a safer alternative.
Restart policies can bring workloads back without another approval.

`PublishAllPorts` becomes explicit loopback bindings with ephemeral host
ports. The proxy uses both the request's `ExposedPorts` and the inspected
image's exposed ports, preserving explicit mappings. The proxy keeps the
first occurrence of each binding after rewriting the addresses. Containers
created before this policy keep their bindings, including wildcard and
non-loopback addresses, until they are recreated. Engine port allocation
failures appear as `engine request failed`.

From inside the environment, published ports were reachable at
`host.docker.internal:<port>` on Docker VMM. WSL 2 remains unverified.

### Log limits

Every container created here gets a log driver and a limit in its create
request, whatever the engine's own `log-driver` and `log-opts` say. Without log
settings that is `json-file` with `max-size` 10m and `max-file` 3. The Docker
CLI sends `{"Type":"","Config":{}}` for this and Compose `"Config":null`.
`--log-opt` without a driver sends an empty `Type`, which is taken for
`json-file`. A bare `local` gets the same two options, as its own default is
100 MB. `none` keeps nothing and passes as it is.

The limit is a rotation, not a ceiling: the engine starts a new file once the
current one has reached its size, so each can pass it by one record.

A guest's `max-size` and `max-file` pass when they come to at most 30 MB
together and 10 files. The engine renames every file at each rotation, hence
the second bound. A missing `max-size` counts as 10m and a missing `max-file`
as 1, as in the engine, and both go into the request so that the daemon's
`log-opts` fill in neither. Sizes are read in the engine's decimal units. Rarer
spellings it also takes, such as `.5m`, `1e3` and `1p`, are refused, and like
any other driver or option the refusal names what is allowed. A larger limit,
or none (a negative size or zero), becomes the default rather than a refusal,
so that Compose files that set logging keep working. The reason goes into
`Warnings` of the create response, which the Docker CLI and Compose print.
Compose decides on recreating a container by the hash of its own configuration
in a label, not by the inspected log settings, so a changed limit does not
recreate it. Existing containers keep their settings.

## Builds and images

### BuildKit transport

The [buildx Docker driver](https://github.com/docker/buildx/blob/v0.39.0/driver/docker/driver.go)
uses two HTTP/1.1 upgrades with no request body. On `/session` the
engine is the gRPC client. Relay this reverse connection for FileSync,
auth, secrets and other client services using only the modeled session
headers. On `/grpc` the guest is the gRPC client. `grpc.rs` terminates
both h2c links with Rust `h2`, rebuilds the upstream requests and
relays DATA under flow control. Keep engine status trailers and discard
client trailers. Add a random per-process prefix to build references,
status lookups, gateway build IDs and session IDs, including the
explicit `SessionID` in `ResolveImageConfig`. Preserve `StoreID` so
the client can find the store within that session. Refuse `oci.session` and
`oci.store` in `ResolveSourceMeta` and raw LLB sources. Namespace each
session shared key by environment ID and hash the wire value and its
encoding flag. Other embedded session references still rely on the
unguessability of other clients' IDs.

| Service | Allowed methods |
| --- | --- |
| [Control](https://github.com/moby/buildkit/blob/v0.35.1/api/services/control/control.proto) | Solve, Status, ListWorkers, Info |
| [LLBBridge](https://github.com/moby/buildkit/blob/v0.35.1/frontend/gateway/pb/gateway.proto) | Solve, Ping, Return, Inputs, ResolveImageConfig, ResolveSourceMeta, ReadFile, ReadDir, StatFile, Evaluate, Warn |

Reject other methods, including ListenBuildHistory, Prune, DiskUsage,
gateway container execution and the alternative Control.Session tunnel.
The engine connection supports 32 concurrent streams per guest link.
Check one uncompressed protobuf message for ResolveImageConfig,
ResolveSourceMeta and each Solve, including the gateway's frontend
options. The message limit is 4 MiB with a 30-second read deadline.
Status requests are limited to 256 bytes.
At most four checks or buffered Solve responses run concurrently.
Other RPC bodies stream.

`solve.rs` checks the v0.35 outer schema, including the deprecated
exporter fields that [the client](https://github.com/moby/buildkit/blob/v0.35.1/client/solve.go)
duplicates alongside the repeated exporters. If both representations
occur they must agree on the first exporter. Check all exporters,
including every comma-separated name. Accept `moby` and `image`
with static names and modeled options, plus `local` and `tar` with
no attributes, delivered through the client session. Only inline cache
export is supported. Refuse unknown exporter types or options, dynamic
names, registry pushes, session exporters, all entitlements including
`network.host` and `security.insecure`, and frontend options requesting
host networking, insecure execution, extra hosts, `cgroup-parent`,
`ulimit` or `shm-size`. Check option names exactly so build arguments
such as `NETWORK_NAME` remain usable. The engine's BuildKit cache
and `type=cache` mounts remain shared across workloads.

Check client-supplied [LLB definitions](https://github.com/moby/buildkit/blob/v0.35.1/solver/pb/ops.proto)
in Control and gateway Solve, including frontend inputs and up to eight
levels of embedded BuildOp definitions. Inspect the original vertex
bytes without changing their digests. Refuse ExecOp Meta ulimits and
cgroup parents. BuildKit represents `shm-size` as a sized tmpfs mount
on `/dev/shm`. Refuse that mount and ambiguous sized mount paths.
This check imposes no memory limit. Unsized tmpfs at `/dev/shm` and
sized tmpfs at other unambiguous absolute paths remain allowed.
The decoder limits each message to 4,096 fields.

**Frontend-generated LLB remains a risk pending operator confirmation.**
A Dockerfile can select a frontend image with `# syntax=`. Its internal
calls to BuildKit do not cross the proxy. Such a frontend can still issue
operations with a cgroup parent, ulimits or a shared memory override.

**Build network access is an accepted risk pending operator confirmation.**
On Docker Desktop 4.102.0 with Docker VMM, Engine 29.10.1 and buildx
0.39.0, a default BuildKit `RUN` fetched a unique marker over HTTP
from a throwaway listener on the default bridge. The listener at
`172.17.0.3:9831` logged HTTP 200 from `172.17.0.4`. Workload bridge
isolation and refusal of `network.host` still leave services on
`docker0` reachable from builds, like services at `host.docker.internal`.
The engine driver cannot redirect these steps to the environment
bridge. Forcing `none` would also prevent package downloads.

### Engine routes

For classic builds accept a tar context, repeated `t` tags, relative
Dockerfile, target, platform, typed build arguments and labels, and
quiet output and modeled cleanup and cache flags. Force builder version 1,
`rm=1` and `forcerm=1`. On classic builds and pulls, treat an empty
`platform` query as omitted and compare other values case-insensitively
with the native `Os/Arch` from `/version`. Accept `linux/arm64/v8` on
arm64 and `linux/arm/v7` on a confirmed armv7 engine. Use the
environment bridge or `none`. Reject host and arbitrary networks,
extra hosts, non-default isolation, remote contexts, forced parent
pulls, session IDs, outputs and other unknown options. Stream progress
as JSON records, independent of HTTP chunk boundaries.

A Dockerfile can select another platform through `FROM --platform`,
including an expanded `ARG`. The [classic graph driver](https://github.com/moby/moby/blob/54cd494d0b39/daemon/images/image_builder.go)
can pull that platform and [replace a shared base tag](https://github.com/moby/moby/blob/54cd494d0b39/daemon/internal/distribution/pull_v2.go).
The containerd store can also replace a tag. On Docker Desktop 4.102.0,
Engine 29.10.1, a classic build with `FROM --platform=linux/arm64`
replaced a locally built amd64 image's tag with the index from a
private registry. When the tag already pointed to that same registry
index, pulling the missing platform left the digest unchanged.

Allow classic builds without asking. Reserve output tags before the
request and verify the resulting image ID at each tag before recording
ownership. The Dockerfile can still trigger a platform pull. On the
containerd store a locally built single-platform tag can silently move
to the registry index even if another client owns the name. The proxy
neither parses the Dockerfile nor rolls back tag changes.

Only build, load and image create accept uploads up to 64 MiB. Allow
at most two chunked or larger-than-4-MiB uploads concurrently. Accept
one explicit length or one chunked encoding without extensions or
trailers. Decode and send a single length upstream. Pull one explicit
tag (default `latest`) or one digest without forwarding registry
credentials. Allow load and `fromSrc=-` import without an approval.

A pull pinned by digest arrives in several forms. The Docker CLI and
Compose ([`ImagePull`](https://github.com/moby/moby/blob/docker-v29.10.2/client/image_pull.go))
send the bare repository with `tag=sha256:...` and drop the tag of
`name:tag@digest`. docker-py and dockerode split at `@`, so `fromImage`
keeps `name:tag` beside that digest. A raw API client can leave
`name[:tag]@digest` in `fromImage`, with or without a tag in `tag`. The
engine ([`postImagesCreate`](https://github.com/moby/moby/blob/docker-v29.10.2/daemon/server/router/image/image_routes.go))
takes a `tag` that parses as a digest as the digest and drops the name's
tag. A plain `tag` beside a digest in `fromImage` replaces the name's
tag, as `WithTag` does, and makes `name:tag@digest`, which the containerd
store would keep under that whole name. The proxy accepts all of these.
A `tag` holding `:` or `@` must be a digest. The digest must be `sha256:`
and 64 lowercase hex digits, and two different digests in one request
are refused. The name is parsed as strictly as a tag pull's, and any tag
beside a digest is checked, then dropped. The engine gets the normalized
repository and `tag=<digest>` only, so it writes the reference
`repo@digest` and no tag on either store
([`pull_v2.go`](https://github.com/moby/moby/blob/docker-v29.10.2/daemon/internal/distribution/pull_v2.go)
adds only a digest reference for a canonical name). There is nothing to
reserve, check or record, and no receipt is written. The graph store
never moves a digest reference to another image
([`store.go`](https://github.com/moby/moby/blob/docker-v29.10.2/daemon/internal/refstore/store.go)).
When another client pinned a multi-platform index for another platform,
a digest pull of it fails and `docker pull` shows `cannot overwrite
digest sha256:...`. The existing pin stays.

The supported references are `[host[:port]/]path[:tag][@sha256:<hex>]`.
A host is `localhost` or a lowercase DNS name of letters, digits and
inner hyphens, with an optional numeric port. Path components are
lowercase letters and digits joined by `.`, `_` or `-`, and a tag starts
with a letter or digit. Docker also accepts bracketed IPv6 hosts,
uppercase host names, tags starting with `_` and other digest
algorithms. The proxy refuses those.

That reference is shared like any other image. Inspect and container
create resolve `name:tag@digest` by its digest, and `FROM name:tag@digest`
needs no proxy route. A tag destination, build tag, exporter name, load
or import name never takes `@`. An image tag source or deletion named
`name@digest` answers 404, as an unowned tag does: no receipt covers it,
and on the containerd store
([`getSameReferences`](https://github.com/moby/moby/blob/docker-v29.10.2/daemon/containerd/image_delete.go))
removal by digest takes every tag of the repository that points at the
image.

Both stores also remove a repository's digest references with its last
tag or with the image, and the proxy holds no receipt for them. So it
refuses any deletion, by ID or by an owned tag, of an image a digest
reference pins, and the operator removes it from This PC. The
containerd store lists such references in `RepoTags`, and derives one
`RepoDigests` entry from the image ID for each tag, which pins nothing.
The graph store lists them in `RepoDigests` only, under a manifest digest
that never equals the image ID, and adds one on every registry pull, so
there an environment cannot delete an image it pulled from a registry.
Another client can pin the image between the check and the deletion.
An image ID or bare `sha256:` digest still names an owned tag's image as
a tag source or deletion.
For loads, accept uncompressed tar with at most 8,192 entries. Reject
links, extended headers, ambiguous paths, folders with a size, duplicate
metadata and `repositories` entries. The engine never receives the
client's tar. `wire.rs` replaces the upload with one that `archive.rs`
builds from the entries it read: `manifest.json` first, then the rest in
their order, each under a new header with only its name, size and type.
File contents go through unchanged, including the metadata, so image IDs
stay the same. Names are read from the rebuilt tar. Object keys in the
metadata must be ASCII and spelled as the engine spells them. Annotation
names are free. A key outside ASCII and a folder with a size are refused
with their own reason. Rebuilding rather than refusing keeps what tar writers
put in the other header fields (owner, time, mode) loadable, without
listing what each reader makes of them. It holds a second copy of an
upload, up to 64 MiB, until the new one is complete.
Require `manifest.json` even with an OCI index.
This excludes OCI-only archives such as buildx `--output type=oci`
with only `index.json` for names, even on the containerd store.
[Moby 29.10.1](https://github.com/moby/moby/blob/54cd494d0b39/daemon/internal/image/tarexport/load.go)
already rejects a missing manifest on its graph-driver path.
Read Docker `manifest.json` RepoTags and one name per descriptor of the
OCI `index.json` (up to 1 MiB per metadata file). As in
[containerd's import](https://github.com/containerd/containerd/blob/v2.4.2/client/import.go),
that name is the annotation `io.containerd.image.name`, or
`org.opencontainers.image.ref.name` where the first is missing, `null` or
empty. Any other type of either is refused, and so is a first name that is
not valid, without trying the second. Writers put the bare tag in the
second one, often `latest`, so reserving both would have unrelated loads
refused for sharing one name. Reserve the union of RepoTags and these names, or the named
import target, refusing foreign destinations before sending. Inspect tags
afterward. A named import must match the returned image ID. A load can
resolve a config digest or OCI descriptor, or leave an alternative name
unused. Report an unexpected destination in the output stream. Load
confers no ownership. An independent client can race the checks and the
engine can already have changed a tag before the final inspection.

### Tag receipts and notices

`images.rs` normalizes registry, library and tag defaults. Reserve up
to 32 distinct destinations per operation and 256 across the proxy.
Cap stored receipts plus new reservations at 4,096.
Check the engine before forwarding. Each name must be free or match
the exact name and image ID in `/private/images.json`. A successful
Solve response supplies the result digest. Classic build and import use
the result ID in the progress stream. Verify each name by fresh
inspection before recording it. If the result is missing or differs,
a successful write can leave an unowned tag. After a successful pull,
record the ID returned by inspecting the resolved name. The progress
digest identifies a manifest and can differ from the config ID used
by the classic graph driver. An independent retag before inspection
can affect this receipt. Explicit tagging uses the resolved source ID.
Deleting by ID (including a unique prefix of at least 12 hex digits)
requires receipts for every tag and coverage of each RepoDigests
repository by an owned tag. Send the full ID to the engine.

Independent engine clients can change names between a check and a
write. No compare-and-swap is available. Engine image events lack
caller identity. A dedicated stream observes tag and untag events
for recorded names and queues notices only. Suppress events during
an active reservation or with the recorded ID. This can hide unrelated
changes during a reservation and same-ID removals. An event never
updates ownership, and the proxy never rolls back another client's change. Reconnect
after five seconds on stream loss. Notices during gaps can be lost.

## Approval protocol

The native core starts `docker exec -i` on the verified sidecar ID as
UID 1001. Mode `--docker-proxy-control` connects to the private socket
and relays one bounded request and reply at a time. Adoption negotiates
the control revision before polling or checking the guest listener.
It retires a verified incompatible sidecar before attempting verified
installation. The native worker waits 400 ms when idle
and drains queued bind checks without idle waits, checking for held
answers between probes. It closes a stalled relay after seven seconds.
The exec helper also exits after ten seconds without progress.
Reconnects back off to 30 seconds.

One same-build This PC UI connection receives the question, including
the registered name and the checked environment ID. The window keeps
this binding across board changes and sends `HeldAnswer` through the
native coordinator. A matching environment, request ID, UI connection
and unexpired claim are all required. The observer rechecks the registry
before answering on the original pipe. A lost window or sidecar link
cancels the claim. The native process admits at most 16 simultaneous
questions and one per environment. The guest UI and guest control link
carry neither these questions nor answers.

The dialog (`crates/window/src/dialogs/held.rs`) comes up under whatever the
person is doing. So its two yeses, **Allow once** and **Remember for this
environment**, take a click or a key only once it has been up for 500 ms and
the end of the request has been in view, and its keyboard goes by the rule of
every such question (`dialogs/keys.rs`,
[Native window](native-window.md#dialogs)). While a yes that is kept is being
saved, neither Deny, Esc nor the close box takes the dialog down, so that a save
that failed is always told; one with no answer after ten seconds counts as failed.

The private `/control/control.sock` checks Linux SO_PEERCRED against
`control_uid`. Use the sidecar UID for the native exec client. Send
newline-delimited JSON. Requests and replies are limited to 16,384 bytes,
including JSON escaping and the newline. Oversized
questions fail closed before admission. A client polls on
one link and answers on that same link.

The private probe queue also carries full network IDs for join checks.
The native core keeps the verified network candidates for the matching
held request. Approval saves those IDs in the environment's grants.
The proxy checks the grant again before issuing a join. The native worker
publishes current engine-scoped grant IDs in the background about once a
second. List and inspect use the same local snapshot for hits and misses.
It expires after three seconds or when the publishing link closes.
Revocation takes effect for discovery on refresh or expiry. Join requests
always check the host's current grants.
A failed save prevents the join. The window shows a bounded snapshot of
container names and images from the native engine, with a count when
members cannot be shown. Network access works both ways and includes
unpublished services. The same answer approves other risks in the
request once.

```json
{"version":1,"command":{"op":"hello"}}
{"version":1,"command":{"op":"list"}}
{"version":1,"command":{"op":"bind_probe"}}
{"version":1,"command":{"op":"bind_result","id":"<id>","resolved":null}}
{"version":1,"command":{"op":"bind_missing","ids":["<stamp>"]}}
{"version":1,"command":{"op":"approve","id":"<id>"}}
{"version":1,"command":{"op":"deny","id":"<id>"}}
{"version":1,"command":{"op":"notices"}}
{"version":1,"command":{"op":"drain"}}
```

The idle worker can ask about up to 64 creation stamps with
`bind_missing`. A busy sidecar returns `missing: null` for retry. A list
of absent stamps is only evidence about sidecar receipts. Before the
core releases a reservation it also checks engine inventory.

Before stopping or replacing a proxy the driver sends drain through a
separate verified exec. It rejects new holds and answers a pending hold
with HTTP 403, including one claimed on a different link. A draining
proxy fails the filtered ping with HTTP 503 so adoption replaces it
even if the driver died between drain and stop. A dead or
unreachable proxy may only disconnect the client. A stalled window queue
invalidates its link so its stale dialog closes.

The notices command drains the last 16 in-memory messages as a
`notices` array with `version` and `accepted`. It does not claim a hold.
Approval replies carry `version`, `accepted` and nullable `held`. A question carries
a random ID, the configured environment, image, target name or ID,
requested command and entrypoint arrays, proxy-generated descriptions
of risky fields, `age` in seconds and a `waiting` flag for the requester. The first list claims the question for that connection.
A link should poll within the 30-second idle timeout. One hold may exist
at a time, with at least five seconds between admissions and a ten-minute
deadline. A second question is refused with the pending ID and subject.
After explicit denial the peer UID waits five seconds. Repeated denials
double the wait up to five minutes. Approval resets it. Up to 256 UIDs
share this in-memory policy.

A live CLI or Compose connection waits for the decision. For docker-py
and Testcontainers user agents, respond after 45 seconds with retry
instructions, before a typical 60-second timeout. The header only selects
the wait. On early reply or client disconnect release the request body and
keep the question with its hash. The window shows age and whether the
client is waiting. The native link must remain live. A denial, timeout,
drain or loss of the claiming link grants nothing.

If the requester has gone, approval allows one matching retry within ten
minutes. The in-memory key binds environment, peer UID and GID from
SO_PEERCRED, method, path, query, canonical JSON and prepared values
including resolved IDs, excluding the proxy's random creation stamp.
Sort query pairs and object keys recursively for hashing. Array order
remains significant. Forwarding still checks the original prepared body.
Changing the request requires another decision. Consume the retry under
the hold lock and recheck policy before forwarding. Processes sharing
the same Unix identity and exact request can consume that retry.
The cache holds 128 approvals, evicting the oldest first. Restart clears it.

The same verified link checks a bind batch before admitting a held
request. A bind result belongs to the link and probe ID that requested it.
A missing or rejected result stops the request. The proxy checks again
after a hold, including for a one-time retry. A remembered approval writes
only the folders offered by the host for that claim after the sidecar
accepts the answer. Pre-approval errors sent back to the guest do not
name the resolved Windows path.

## Verification and limits

Run `./scripts/docker-proxy-test.ps1` from PowerShell against Docker Desktop.
The harness mounts the standalone test executable, uses the pinned local
guest image and scopes cleanup to this run. It also takes a Compose project
with two networks, a published port, a healthcheck and ten volumes through
its life (`scripts/env-compose.test.sh`), as the environment acceptance run
does. It does not change the Desktop backend. Run `./scripts/docker-proxy-build-test.ps1` for the pinned
Docker CLI 29.10.2 image with buildx 0.39.1 and Compose 5.8.1. It
builds scratch images, exports files locally, pulls from a temporary
registry on VM loopback, refuses foreign load and import targets, checks tag ownership,
ID deletion and notices, and verifies
the refusal of a foreign tag, host networking and build history.
Release still requires WSL 2 and Docker VMM coverage, lifecycle checks
and integrated tests with both providers. See the [end-to-end tests](../testing.md).
