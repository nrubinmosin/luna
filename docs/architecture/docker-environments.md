# Docker environments

New environments use the [Docker API proxy](docker-proxy.md) in a
separate container. The signed env-v3 baseline enables layout 2 and
blocks startup and attachment on older layouts in the same release.

[A Docker environment](../adr/0039-docker-environments.md) puts Luna's
Linux core and its sessions in a container on the local Docker Desktop Linux
engine. Settings exposes the host-owned provisioner. MCP has no such command.

## Native coordinator

The native core owns the registry and lifecycle. The window keeps one
native reader and a separate UI reader for each running environment.
`native/environments.rs` reconciles inspected registry snapshots at
startup, after changes and periodically. It skips busy registrations
and drops a snapshot that raced maintenance. Each workspace survives
its own reader's loss. Reconciliation of a healthy link to the same
container updates its coordinator stamp in place. Queued events take the
new stamp only at delivery on that same reader. Old requests and
consents cannot cross the change. A changed receipt requires a new reader.
Only the typed
`corelink::coordinate` adapter sends this protocol call. Generic command
dispatch has no entry for it. The endpoint requires an admitted native
`ui` window with matching version and fingerprint. The window checks the
same pair before asking. An older core can continue to serve This PC
when its fingerprint matches, but Docker operations require a restart
into the window's release. This keeps provisioning and Refresh tied to
the release the guest UI handshake expects.

Explicit Attach reserves a generation and the recorded container ID for
one target and one native connection. Prepare and Cancel carry the native
core's incarnation so a reused generation after restart cannot authorize
or revoke a new start. Prepare consumes the reservation before trying the
driver or target lock. Under the target lock it checks
that the container is running and verifies the guest executable. Detach
cancels only its own generation. A Cancel timeout leaves the native
connection up. A late reply has no waiting request. Disconnect, a newer Attach or maintenance
that acquires the target lock also revokes permission. The coordinator
checks again at spawn under the same mutex used for revocation. A short
`relay-seeded` handshake can then start a missing guest core.

The window opens its own attach-only `relay-ui` transport. Retries read
committed receipts before and after Docker inspection without taking the
maintenance lock. A changed container ID ends that reader's retries. A dropped link or
failed UI handshake retries after 2, 4, 8, 16 and then 30 seconds. A stable
connection of 30 seconds resets the delay. Maintenance cancels the wait for that target.
Preparation failure or build mismatch requires user action.

## Guest control

The native core starts `environments/monitor.rs` before publishing its
endpoint. It reads the registry every two seconds. Each receipt has a
supervised worker, including creation, recovery and removal journals.
It checks both recorded container IDs during a swap. Only a pinned ID
on the registered engine can be inspected. For a running container
the worker checks the engine, container,
volume and executable, runs `inspect`, and connects to a live core through
`docker exec -i -u agent <id> <exe> relay-control`. This attach-only relay
survives a UI disconnect and never starts a guest core. The worker polls
status every four seconds and backs off independently on failure, from
two seconds up to a minute. Spawn failures and terminated workers use
the same bounded backoff. The log and the row's `controlError` give the
current reason for an unknown state without echoing guest output. A new
connection failure or loss takes precedence over an earlier settings
failure. The delivery query retains the settings result separately.

A stopped or missing container or a clean coreless inspection needs no
pipe. The next check is staggered by ID, initially after 60 to 74 seconds
and eventually every five minutes. Lifecycle operations and explicit
preparation wake the worker. A changed receipt retires it immediately.
Preparation and maintenance take the target lock and wait up to five
seconds for an existing guest inspection outside the registry lock.
An observer yields to either operation. The shared relay gate covers only
receipt revalidation and spawn.

After OS peer verification, a dedicated opening frame selects the
`guest-control` role. `environments/control.rs` checks the guest identity
and negotiates versions 1 to 2 independently of the app release. Version
1 retains status and maintenance across builds. Version 2 adds live
settings and negotiates power and Library support independently.
Opening messages ignore extra fields. Requests after admission are
strict. The reply
echoes the native incarnation and names the guest incarnation. A scoped
pipe carries one numbered request at a time, with distinct request and
reply frame kinds and a 4 KiB limit. It never registers a window or
enters ordinary command dispatch. Status reports the guest incarnation,
idle state, pending launches and seal. The idle-only `WindDown` still
requires a fresh maintenance seal. Its requests expire after twelve
seconds. V2 peers advertising power accept `Activity` with an epoch and
closing flag, a lease-bound `PowerCommit` after OS consent, and a
distinct `Quit` that can end busy sessions. Explicit
Quit sets a persistent marker before cleanup, including when a worktree
removal delays exit or the reply times out. A marker with stale discovery
suppresses automatic recovery and holds power until inspection verifies
idle or a user attaches. Only a committed seeded launch clears the marker.
OS shutdown leaves no marker. Both keep
the container running. A different build can accept Quit but cannot
attest quiet for [PC power](power-and-lifecycle.md#power-across-targets).
The observer retires the sidecar after a clean guest exit. Native core
shutdown also retires sidecars, including on explicit Quit. Closing a
window alone does not do this.
V2 peers advertising Library support exchange bounded offers and
receipts. The in-band Seed verb remains reserved. A launch envelope travels
on the starting exec before a control connection exists.

A guest still needs Refresh when its UI build differs. A receipt from
before control support can use only its recorded maintenance contract's
fixed stop verb during migration. A failed control handshake never
selects that path. Unknown state holds the native core open
([lifetime rules](power-and-lifecycle.md)).

## Discovery and seeded starts

When the native core starts, each ready running container gets a control
connection, even if the window shows This PC. A stopped or missing
container parks its observer until a registry change, foreground wake
or shutdown check. Running containers without a guest core keep their
staggered discovery cadence. For each
environment and full container ID the coordinator remembers whether it
has seen a core. On first contact a clean coreless container gets a seeded
start so helpers configured to resume can do so. Once seen, a clean
exit (free singleton, no discovery and no keeper ties) leaves the core
down until an explicit Attach or Start, or until the next native core
starts. After an explicit Quit, `inspect` reports `quit` on a clean exit
with the private marker, so even the next native core waits for an
explicit launch. Stale discovery or keeper ties with a free singleton indicate
loss. The coordinator counts the target
as active and allows one recovery launch per container in its lifetime.
An unconfirmed recovery remains uncertain until a live core is confirmed.
A clean first contact can retry after another inspection. An explicit
refusal before restore also permits retry, even during recovery. Failed
discovery launches back off from two seconds to five minutes, doubling
after each failure. This includes a busy settings writer because each
attempt requires a new process. No automatic start is attempted on an
older receipt that lacks seed support. A clean inspection clears its hold.
An unavailable engine, invalid inspection or broken transport alone
cannot authorize a launch.

The coordinator rechecks the receipt, running state and recorded executable
under the target lock. Start and shutdown admission cover the launch. The
window relay, control relay and shutdown inspections never start cores.
An old receipt without the supported seed version requires Refresh.
Settings can offer a same-image refresh for that receipt even while
the container is stopped, before any UI handshake. With development
receipts that predate seeding, an older running guest can remain
unreachable from the window until it goes idle and the operator runs
Refresh.
Creation, Start, Prepare and discovery share the launch transaction.

1. `environments/seed.rs` projects This PC settings and both provider
   templates into one document, assigns a sequence and hashes the payload.
   Envelope v3 binds the coordinator incarnation, environment ID, random
   start ID, matching settings and template revisions and the required
   Library revision. Older envelopes require Refresh. A draining rule
   supplies its odd epoch. The native core streams the manifest and contents
   with the settings in chunks of up to 64 KiB before the hello on
   `docker exec -i -u agent <id> <exe> relay-seeded <start ID>`.
2. The relay checks the IDs and forwards the bounded envelope to the
   child on a private socket. Only the singleton winner applies it.
   A contender losing the lock acknowledges contention with the start
   ID and its relay waits for the winner's discovery. EOF cannot stand
   in for that acknowledgment.
   Before applying templates the winner ends the previous core's tied jobs
   and checks saved turns. Every saved guest helper, keeper tie and
   pending job carries its own kernel boot, PID namespace and init start
   ticks. Only a different start on that record proves staleness. A failed
   write of `guest-retirement.json` cannot make newer jobs appear stale.
   A missing start identity cannot prove a restart.
   Restore takes the same snapshot, recovering valid helpers even if
   a neighboring record is malformed. A turn without proof of exit
   delays template writes and automatic resume on its own account.
   Unreadable records without an identifiable account delay all accounts.
   Manual work stays available. Later passes check surviving jobs without
   signaling processes of new turns. A container restart clears stamped
   evidence. Unreadable records without a stamp remain uncertain until
   repaired or replaced. An old job alone does not veto idle exit.
   Under the settings lock the winner merges the allowed fields, writes atomically,
   reads back the complete file, compares bytes and decodes the saved
   settings. It saves and checks a private copy of the complete snapshot
   in `guest-settings.json`. The winner attempts every selected account
   before acknowledging the start ID and revision on the same socket.
   The relay allows 16 seconds for the receipt and commits the exact
   verified start over that socket. A late acknowledgment after relay
   timeout cannot authorize automatic work. A busy writer blocks launch.
   An unsafe or invalid account blocks only
   its own helpers from resuming automatically. The delivery report names
   failed accounts and other accounts can proceed.
   A retry can finish partially applied work without replaying a stale
   snapshot from disk.
   A failed start returns the reason through the original exec. No settings
   values appear in arguments or diagnostics.
3. Only a verified start can publish discovery, restore chats and helpers,
   take pending spawns or start the notifier. A validation probe skips
   both seeding and automatic work.

While connected the worker samples This PC settings and selected parent
file metadata on each heartbeat. A change to either template advances the same
revision as a settings edit. The hash includes skip markers but excludes
the original skipped values and comments.
Control v2 carries one ordered settings transfer at a time in chunks of at most
2,400 bytes, with a 512 KiB total limit. A large template can exhaust
the 12-second transfer deadline even below that limit. Partial transfers disappear
with the link. A busy writer retries the newest revision on the next
heartbeat. Other refusals delay retries of the same revision for 30
seconds, doubling up to five minutes. A new revision bypasses the delay.
Automatic shutdown offers the current revision again if needed, waits
for pending delivery and vetoes changes during confirmation. Explicit
shutdown skips this check. The guest rejects older revisions from the
same coordinator and superseded connections.

A receipt for the snapshot alone does not complete live delivery. The
host also asks for account progress and previous-job holds on that
connection and revision. The guest retries the current document on these
polls, on account creation or rename and every 30 seconds during an
outage. It never needs a local parent. `SettingsDelivery` reports desired
and applied revisions, pending or failed delivery, up to 24 waiting
and 24 failed account keys, overflow counts, skipped categories and
counts of machine-local fields. Invalid or directional labels count as
overflow. The Settings row subscribes to native delivery changes.
See [settings scope](accounts.md#luna-settings-in-docker).

## Host ownership

The driver accepts an environment name made of lowercase letters, digits
and hyphens, beginning with a letter. It budgets the entire guest socket
path, not just the Docker name. The container and data volume
are named `<name>-luna-v2`. The project volume is `<name>-work-v2`.
The test flavor adds `-test` to both. A random
environment ID lasts beyond the lifetime of a particular container. The
registry in the host Luna data directory records the engine, volume
creation stamp, container IDs, image identity and provisioning checkpoints.
It is private, bounded and published atomically under an exclusive lock.
Listing the registry does not require the engine to be running.
Schema 5 records the isolated work volume and Recreate journal. Luna
also reads schema 3 (raw socket) and 4 (transitional sidecar) and upgrades
them on the next write. Older readers must refuse schema 5 before decoding
entries so they cannot resume an archived guest or update a filtered guest
to a raw-socket candidate. Within one schema, new fields may only add optional metadata.
Readers validate known fields and preserve unknown fields on the registry,
entries, environment records and both journals across checkpoints. A field
that changes the meaning of existing data requires a schema bump. Readers
check the schema and flavor before decoding the entries. A newer schema
of the same flavor disables registry operations with a version error and
leaves the file untouched. The old core skips observation so it can exit
or be replaced by a compatible build. An unreadable current registry or
a flavor mismatch still holds automatic shutdown.

`store::Target` holds the private per-ID maintenance lock through Docker
operations. Each checkpoint briefly takes `registry.lock`, reloads all
rows, checks the last committed receipt and changes only its own row.
Insertion checks both ID and name. Competing registry commits have a
300 ms grace period. A busy target fails immediately. Registry snapshots
need neither lock.

On Windows x64 the driver runs Docker Desktop's CLI from Program Files,
without elevation, with a fixed local Linux named pipe and an empty Luna
CLI configuration directory. It does not use `PATH`, the current project's
directory, the user's current Docker context, or their Docker credentials.
It rejects another engine or volume layout. The driver validates labels
for the owning environment ID, flavor and resource role, and uses the
container's full ID for subsequent operations. Luna journals the full ID
from its own create response before inspecting, starting or removing that
container. If it finds a named candidate without that receipt, the journal
reports **Recovery** and Luna does not adopt, execute or remove it, even
when its configuration and labels match. An interrupted volume creation
without a creation stamp likewise cannot adopt a volume already there.
Sidecar cleanup and Forget of a stopped guest or initializer after
a lost create reply may remove an unjournaled resource only by exact
reserved name and all three ownership labels. A name lookup cannot
supply an ID for use. New volumes carry a random creation label in
addition to the timestamp. Older volumes with just the timestamp remain
vulnerable to a same-second replacement that repeats the ownership labels.

Docker VMM and WSL 2 use the same local `dockerDesktopLinuxEngine` pipe. The
driver checks `docker info` for `OperatingSystem = Docker Desktop`,
`OSType = linux`, `Architecture = x86_64`, and
`DockerRootDir = /var/lib/docker`. It pins the nonempty daemon `ID` from
that response and does not rely on the hostname, kernel version or any
Docker context field. Changing to a backend with a different daemon ID
does not make the registry entries usable on the new backend.

## Volume and startup

Luna creates a stopped holder with copy-up disabled and checks the volume
against the journal while the holder pins it. Only then does Luna start the
initializer by full container ID. The initializer has no networking or
engine socket, a read-only root filesystem, and only the capabilities needed
to prepare the volume for UID and GID 1000. It publishes missing directories
with mode 0700, checks the tree and does not replace existing entries. An
interruption can be retried on a partially populated volume. The holder
stays until the verified management container has its own reference and is
then removed by ID. Docker reports the source of each volume at
`/var/lib/docker/volumes/<volume>/_data`. The management container keeps
the original guest root `/var/lib/docker/volumes/<name>-luna/_data` so CLI
project paths and the longest Unix socket still work. It mounts the data
volume there and the work volume at its `work` child. The work root has
mode 0770 for the shared group. The data volume holds `home` and `luna`. `HOME` points to `home`
and the working directory is `work`. Both
providers use `luna/accounts` regardless of saved account-root settings.
The editable Library is `library` beside `luna`. The guest verifies the
seed and reconciles this copy before automatic work. Control v2 peers
advertise Library support at hello. One numbered exchange streams an
offer and receipt in direction-specific frames of up to 4,096 bytes
under a twelve-second deadline. A receipt carries up to 128 pending
items. [Library](library.md#environment-working-copies) describes review,
hashes and recovery.

Before removing a supported volume, the driver checks the engine and
ownership and runs a bounded final export in the pinned image as
`agent`. It mounts just that volume read-only, with no socket, network
or capabilities. The image verifies the executable hash. For older
volumes Luna streams a verified current exporter into a private
memory filesystem and checks its hash there. The exporter checks the
legacy source too. Without a base, differences from This PC are staged
as first-seed returns. The export starts no guest core. Luna stages dirty items on This PC before
removing containers or the volume. An unreadable inventory stops Remove unless the operator explicitly chooses Discard.
The driver supplies `LUNA_DOCKER_ENVIRONMENT` as the environment ID and
`LUNA_ENVIRONMENT_VOLUME` as the guest root. Luna data is
the `luna` directory directly inside that root. The relay preserves these
settings and the layout 2 marker `LUNA_DOCKER_PROXY=2` for the core.
Provider launches drop all three.

The guest runs as `agent` with all capabilities dropped and
no-new-privileges. On layout 2 it joins its own bridge and mounts the
filtered socket volume read-only at `/run`. In env-v3, `/var/run` resolves there.
Only the sidecar gets primary group 0 and the direct engine socket. The guest
entrypoint never repairs permissions. Starting the same inspected
guest recreates its sidecar from host receipts and verifies readiness
first. See [sidecar lifecycle and recovery](docker-proxy.md#sidecar-contract).

### Recreate and the archive

A missing sidecar or sidecar version 1 requires Recreate when the release
switch is on. If a pre-release Update was interrupted, Recover rolls back while the
original container still exists. Once it is gone, Recover finishes the
verified candidate's rename without restarting it. The host checks a
confirmed receipt and verifies the new image, including its layout label,
before retiring the idle guest. Once
the old container is stopped, `Retiring` forbids restart. A retry can
finish removing the container and its sidecar. The host keeps the original
project and account volume. A single registry write changes the old ID to
`Archive` and creates a new ID with `CopyFrom` bound to the old ID and
creation stamp. The archive keeps its original `window/environment-<id>`
chat list until explicit removal. It cannot be removed while a replacement
needs it. A changed image floor or build can prevent retry with the old
replacement receipt. Remove or forget that incomplete replacement and
choose Recreate on the verified archive. The host assigns a fresh ID
under the registry lock and requires the original creation stamp. If
Docker confirms the legacy guest is absent, skip stopping it. For a lost
initializer, management or Update candidate create reply, recovery removes
only a stopped occupant with the exact reserved name, ID on inspection
and all ownership labels. It never uses the discovered ID to start it.
A conflicting occupant remains named for cleanup. Retry or Recover can
clear the conflict after manual removal.

Before retirement a networkless, read-only scanner from the signed image
mounts the source read-only. Check all Docker users including stopped
containers and refuse any other than the original guest. Check again
before copy with only the initializer allowed. The scanner and initializer
run the same isolated Python code. They reject linked roots and devices,
list skipped sockets and FIFOs and warn about hard links across trees.
Only the hard link warnings and volume identify the reviewed copy. A
changing list of runtime paths cannot force repeated confirmation. Skip
sockets and FIFOs even if they first appear after the scan.
Within a tree preserve hard links. If Linux forbids a hard link to a
symlink, copy its link text instead. Across trees make separate files.
The initializer copies `work`, `home` and `luna/accounts` without following
links. It restores directory modification times after copying children
and verifies those times, paths, counts, sizes and link targets, plus SHA-256
of every regular account file, including any template receipts stored
there. It assigns them to the agent and syncs
both volumes. A retry before the seed checkpoint clears just these new
trees and repeats the copy. A later retry skips copying. The driver
clears the source reference after retiring the initializer. This preserves
local CLI history, memory and signed-in accounts without starting a second
guest on the same credentials. Before the work volume stamp is saved,
removal checks the exact reserved name, owner, role and flavor. It
reports conflicting volumes and leaves them in place. After the seed
is removed but before readiness, the guest cannot have admitted
sessions. Remove can stop that guest by its full ID after checking
the name and labels, without running a core command. Luna's own session and helper records stay
behind. The archive entry retains the original ID, engine and stamped
volume. Before archive removal, Luna reads the working copy from
`library` or the older `luna/library` through a verified read-only mount. Guest settings remain archived too. Account
files are still sensitive in the retained archive.

### Image selection

The host image selector authenticates the numbered descriptor before it
reads the image claims. A separate locator names candidate releases only.
Under the registry lock, Luna atomically records the highest accepted
version and its signed descriptor in `docker-environments/image-selection.json`.
New creation can use the compiled signed baseline offline unless that would
roll back an accepted image. In that case it needs the last verified
compatible descriptor or a valid newer one. Choosing the baseline writes
the same high-water record before returning it, even offline.
A separate shared lock on `image-floor.lock` pins that floor during
creation and replacement. Advancing the floor requires exclusive access.
An update rechecks the floor after downloading and before journaling.
A check or Update that needs to persist a new offer while another target
pins the floor reports a busy error. A later check revalidates the offer
and retries publication. Already recorded offers need no exclusive lock.

The provisioner pulls and creates from the exact authenticated
`repository@digest`, with no implicit pull at create time. The daemon must
report that digest for the inspected Linux amd64 image. Before starting a
container Luna checks the immutable engine image ID and requested reference.
A test build can instead take the ID of a local test image, or use a signed
fixture via a loopback registry. Neither override is compiled into release
builds. See [Releasing](../releasing.md#releasing-the-docker-environment-image)
for the bootstrap and verification steps. Release builds without a signed
production baseline fail closed. Loopback fixtures and local dry runs do
not exercise the production key, `env-release`, or GHCR publication.

The provisioner streams the verified Linux core bytes to a fixed guest
installer, checks the staged hash and atomically renames the executable.
It refuses to overwrite a different executable. Interrupted operations
can be retried with the same name and inputs. A retry does not remove a
volume, and an unavailable daemon never means a resource is absent.

Provisioning validates the first relay Welcome against the exact Luna
version, build fingerprint and flavor. An attachment uses
`docker exec -i -u agent <container-id> <absolute-path-to-luna> relay-ui`
without a TTY. The deferred relay launcher rechecks the registry, engine,
mount and immutable container ID when spawned. It does not install or
replace the guest executable.
The caller owns the long-lived relay, including its handshake deadline
and reaping. The relay checks the local core's OS peer identity inside
the guest. No host listener or archive extraction is involved.

Each native or guest core generates a random 128-bit `incarnation` once
per process and includes it in `core.json` and every Welcome. It is
public. The kernel boot ID can be common to many guest processes.
The native hello cross-checks discovery. Older builds without the field
remain readable for replacement. UI relays require a valid incarnation
alongside the expected guest identity. Only the inspected relay supplies
the target. A payload cannot route a frame, and the guard environment
must agree with that relay.

The window checks the target, attachment generation, incarnation and
connection revision again on delivery. A reconnect invalidates outstanding
questions even when it finds the same process. The relay shares the
[window's budgets](native-window.md#the-crate-and-its-host) with other
readers, with separate allowances per target for events and PTY output.
Every reader exit, including EOF and event overflow, clears that exact
binding's queued events before the next retry. The replacement
shares the target's one pending turn. PTY overflow counts the lost bytes
in the affected pane and leaves the relay connected. Other targets continue.

## Image update and core refresh

The host resolves the signed offer again at the time of the request. The
window's expected environment, container ID, digest, and target generation
do not grant permission to use a different offer or a different attachment.
Update refuses any pending journal. Recover is a separate action bound to
the displayed journal nonce and candidate digest.
The host holds the target lock through the download and swap. Ordinary attach refuses a pending update rather than starting either
side. The journal's original record includes its container receipt, image
digest, and volume creation stamp. The pending fields add the candidate
image, executable hash, control support, name, create receipt and phase.
Read-only inspection and control admission leave the journal in Planned.
The host records Stopping immediately before it requests the stop. A
failed inspection can therefore be retried without an unconfirmed stop.

Luna verifies the image and Linux executable before asking the guest to stop.
The target lock excludes preparation. A separate per-target relay gate
excludes new UI launches and control probes during maintenance. For a live
core, the host opens a dedicated control connection, requests status and
then asks for a seal. The guest takes shutdown admission, closes ordinary
requests and waits for admitted launches to register. Its snapshot
includes panes, logins, pending removals and active helper jobs.
The seal acknowledgment must show idle and zero pending launches. Only that
pipe can commit the stop or release the seal. A disconnect, bad frame
or six seconds without a decision releases it. On commit the core refuses
active keeper ties. It closes the empty keeper's pipe, waits for the child
and checks the tie directory.

A starting relay holds `guest-start.lock` shared until it finds the core.
Both maintenance paths take it exclusively. `inspect` starts no helpers.
A held `core.lock` requires a live handshake. With the singleton free,
stale `core.json`, keeper records or unreadable evidence prevent an idle
verdict. A replacement probe removes only its own discovery under that
singleton. To stop a coreless guest, `inspect --stop` repeats the checks
and holds both locks through namespace exit. Only under those locks can
a regular stale discovery file be disregarded. Keeper ties still veto
the stop. For a crashed control-capable guest without seed support, Luna
stages a verified current inspector by hash alongside the old executable.
It verifies the installed hash and leaves the original receipt intact.
For Stop and Remove, a separately staged inspector uses
`inspect --stop-temporary`. Under both locks, after checking the namespace,
it unlinks only the hash-named file matching its running executable before
signaling init. Refresh keeps the executable for the replacement.

Both paths verify the process namespace under the seal, refuse unexpected
processes and signal only the verified init child through a Linux pidfd.
The host confirms that the same container stopped even if namespace exit
cut off the reply. No guest PID is used as a host PID.

The old container stays stopped and pins the same volume while Luna creates
a candidate at a fresh name and records the returned ID. The candidate's
validation relay starts a probe core with command dispatch and session
restore disabled. The host checks its handshake, executable hash, owned
configuration, and opens and checks read and search access on the account
and work roots as `agent`. Reading one entry or a clean end suffices,
regardless of directory size. Only success, not filenames, leaves the guest.

Installer contract 1 is declared by the image label
`io.github.nrubinmosin.luna.installer-contract=1`. Its signed descriptor
advertises `installer_contract: 1` so Settings can check the offer before
pulling. Luna checks the label on the verified image ID after pulling.
Contract 1 provides `install-core.sh <sha256> --named` to stage a hash-named
executable without overwriting the old one. Provisioning records support
only when the verified core's Welcome advertises maintenance version 1
and its image has the installer label. Older pre-release environments
must be recreated to use Update or Refresh.

A failed probe checks the unpublished candidate's receipt before stopping
or removing it, then revalidates and journals the original's restart. If
the candidate is already absent and the original is running after rollback,
recovery leaves it running.
A verified journal can finish retirement after a crash. Once the original
is absent, Luna journals the rename, checks that the canonical
`<name>-luna-v2` name is free, and renames the replacement by its recorded ID.
If the rename already happened, Luna validates the canonical name against
that same receipt. An occupant with any other ID prevents recovery.
A missing receipt, ambiguous stop, changed daemon, or unknown process is
reported as recovery, never permission to delete or adopt a resource.
No update path initializes, copies, recreates, or deletes the existing volume.

## Start, Stop and permanent removal

Settings reads an atomic registry snapshot first. Its asynchronous local
status check shares a daemon probe across rows and inspects them serially
outside the registry lock. It stops on daemon loss. Settings publishes
local actions before requesting the image offer, then merges offers only
for the same target revision, environment ID and entry fingerprint.
A failed Refresh check is shown on its row. A missing container receipt
retires the reader and shows the target as stopped or unavailable.
A mutation invalidates pending checks and triggers another read even on
failure. Container state is independent of the relay connection.

Start in the sidebar and New chat shares `settings/start.rs`. It flushes
the selected workspace and asks This PC for fresh status and an entry
fingerprint. Closing New chat or switching targets before submission
cancels the request. After submission, only the native coordinator
starts the container and core. The window waits for the UI link to attach.

The window checks the coordinator connection revision for Start, Stop,
Remove and Forget. It freezes workspace writes for that target while
the request runs. A refusal preserves the UI reader and the writer's
acknowledged sequence. A lost reply to Remove or Forget leaves the writer
and workspace frozen. List marks targets already under maintenance before
reading the registry. The window waits for a successful snapshot from the
current coordinator that did not overlap maintenance on that target.
A surviving registration restores writes with the same sequence. A missing
registration retires the writer, removes the workspace and its UI models,
and invalidates the serial on any late saves. Under the target lock,
`environments/lifecycle_driver.rs` checks the displayed entry's SHA-256
fingerprint, including receipts and journals. Remove and Forget also
require confirmation of the displayed volume. All targets come from the
locked record. Start refuses an unsupported recorded maintenance version
or seed version before starting the container. It verifies the executable
hash and uses `relay-seeded` to establish a matching core. Stop
accepts a verified stopped container or requires the same idle maintenance
as Update, including sealed inspection when the guest core has exited.

Remove normally refuses pending updates. The lost-candidate recovery path
checks a ready original for pending Library edits before cleanup, just as
ordinary Remove and archive removal do. A failed export requires explicit
discard. An unpublished replacement cannot have admitted a session.
Remove checks the engine, volume, outstanding
seed and management receipts before stopping a running guest. An incomplete
creation can be removed with verified stopped resources or proven absence.
The status check uses this same preflight. If Docker has lost a ready
environment's management container, Remove can still delete the verified
volume after checking the ID and name are both absent. A conflicting
name or running initializer blocks removal. A random nonce and phase preserve the
original receipts while blocking creation retries, attachment, Start,
Stop and Update. In `RemovingContainers` the host checks each outstanding
ID, pinned volume and stopped state before removal, seed first. In
`RemovingVolume` it confirms absence of the containers and checks the
volume's name, labels, driver, mountpoint and recorded creation stamp
before deletion. Only successful exact listings prove absence. A new
confirmation can resume a partial deletion. No destructive call retries
automatically.

Forget requires a recorded missing receipt, including a sidecar conflict
on an otherwise ready environment. On the original engine it removes
verified resources by receipt before dropping the row, including any
recorded data volume. A running guest must admit idle maintenance.
During probing, a missing original prevents rollback. Record
`MissingUpdateOriginal` and preserve the unverified candidate. Forget
then reports that container and its volume for manual inspection.
A verified cutover can already have removed the original. Confirm its
absence by full ID before discarding the stopped replacement. If Docker
reports a volume still in use, Forget lists all holders including stopped
containers and returns their names and IDs and the retained volume to
Settings. A bridge with active endpoints is also reported as retained.
Other removal errors remain retryable. Only a missing receipt before any resources
were recorded can be forgotten offline. An older recovery flag alone
cannot authorize Forget.

A different Docker Desktop engine ID also allows Forget, even if a
journal belongs to the previous backend. Settings derives this status
from a successful probe each time. The host checks the ID again under
the target lock before clearing the registration. A failed probe or
a switch back to the original engine cannot establish a mismatch.
On a different engine, Forget leaves Docker resources on both backends alone.

The window freezes and flushes the guest workspace writer before sending
either action. It retires the writer only on success or confirmed absence.
After the checks and any Docker removals, the native core
deletes `window/environment-<id>` through a held directory before removing
the row. Window exit cannot interrupt this step. A cleanup error retains
the row for retry. A crash before publishing the registry can leave a row
whose local chat list is already gone.

## Limits

The legacy socket grants the guest real authority over Docker Desktop, including
other engine resources, configured Windows shares on Docker VMM, and all
Windows drives on WSL 2. Either backend can reach host services exposed at
`host.docker.internal`. Layout 2 installs no Docker pre-tool hook.
Direct clients and shell commands both use the [proxy](docker-proxy.md),
which explains refusals in Docker error messages. Container user,
capability and mount checks constrain the management container's
configuration, not what a program can ask the engine to run. The bounded
guest-to-window allowlist and attachment generation fence are separate
defenses. Guest-writable volume data does not authorize host actions. The driver
does not protect a volume against a different client with full access to
that same daemon. Volume names, labels and creation timestamps are not
immutable IDs. An indistinguishable
replacement before the holder pins the volume cannot be detected from them.
Container inspection and operations are separate Docker calls. If the
checked container disappears in between, Moby can resolve the full ID
argument to another container with that exact name. See boundary B8 in the
[threat model](../security/threat-model.md#b8-host-provisioner-and-guest-to-the-docker-desktop-engine).
Holding the volume prevents ordinary removal while the reference exists.
After the last holder goes, Docker has no atomic conditional volume removal.
A replacement between final inspection and deletion can be lost.
The CLI pins the local named pipe on every call, but it does not offer a
transaction tying an engine identity check to the next command across a
daemon reset. Luna passes the recorded full ID to start, exec and remove.
[Moby's container lookup](https://github.com/moby/moby/blob/master/daemon/container.go)
tries the full ID first and, if no container has it, tries an exact name.
Full IDs are valid container names. If the verified container disappears
between Luna's inspection and the separate command, the command can act
on a different container named with that ID. The ownership checks protect
against accidental collisions and stale state, not against a concurrent
engine client. That client already has full control of the engine and can
exec into, stop or remove Luna's containers and act on its volumes directly.
