# Docker environments

New environments use the [Docker API proxy](docker-proxy.md) in a
separate container. Layout 3 uses the signed env-v4 image or newer and
the installer contract. Older layouts remain listed for removal.

[A Docker environment](../adr/0039-docker-environments.md) puts Luna's
Linux core and its sessions in a container on the local Docker Desktop Linux
engine. The window's Environments panel exposes the host-owned provisioner.
MCP has no such command.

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
the release the guest UI handshake expects. A chat's settings left empty
([ADR-0048](../adr/0048-chats-run-on-the-clis-own-settings.md)) therefore
never reach an environment core of another build: the window does not attach
to one, and asks for the environment to be refreshed
(`corelink/guest.rs`). For the record, by its code a core of 0.30.3 takes an
empty mode as it took one from its own window: the config's, else Luna's Auto.

Explicit Attach (**Connect again** in the panel) reserves a generation and the recorded container ID for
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
An account read that finds no guest connection waits for the link's next
Up event. An Up event that arrives during a read queues another read.

The window's `Store` (`environments/store.rs`; the panel and Settings each hold
one while open) publishes a registry-only list while the coordinator inspects
Docker. A status read has a 45-second response deadline and retries
transient failures while its panel is open, starting at three seconds and
backing off to thirty. Retries ask only about unresolved rows. The core
holds the per-registration inspection lock across Docker calls, including
after a window deadline. Image offers are merged into
matching rows separately, so a slow offer cannot replace inspected status.
The status read verifies a pinned container with its full ID. When the
name lookup already returns that ID, the next call inspects it directly.
Settings' Agents and Updates sections use the same registry to show every target. It reads and
writes Codex roots and the automatic hook grant switch through the selected
core's attachment and uses that target's folder picker. Root additions and
removals each apply under the core's settings lock. A disconnected guest's previous attachment
cannot complete a pending edit. The first guest settings write supplies
`/home/agent/projects` as a default under the settings lock. Later seed
and live delivery preserve an existing roots list, including an empty one.

This PC owns what a delivery carries (`environments/seed.rs` `Shared`): a
value written in the environment is replaced, never combined. The guest keeps
the last delivery it applied in `guest-settings.json`, written after
`settings.json`. A value the delivery drops or changes that the kept one did
not carry was set in the environment, and the guest log gets one `WARN` line
per delivery naming the settings and entries, never their values. With no kept
delivery, the defaults stand for it. A guest that stops between the two
writes can name, at the next delivery, a value This PC had sent.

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
current reason for an unknown state without echoing guest output. The row
has it at once. For a link that had been up the log notes the first miss and
warns when the retry fails too, and both name the kind of failure
(`monitor.rs` `kind`) in words of Luna's own. A new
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
and negotiates versions 1 through 6 independently of the app release.
Version 1 retains status and maintenance across builds. Version 2
negotiates power and Library support independently. Version 3 adds live
settings. Version 4 adds `SealForStop` and lets it and `Stop` name a
process outside Luna's sessions. A version 3 connection still uses
`Seal` followed by `Stop` and receives the generic Busy reply.
Busy carries no reason. The host asks for a seal only of a guest that has just
counted no work, so it does not tell a Busy to that as an open chat (`BUSY`): it
says to try again in a moment and names no cause (`MOMENTARY`): it may be a
start, a request, another seal or a chat opened since. `SealForStop` and `Stop` also look at the programs in the
guest, so for a Busy to those it adds that a program may hold the environment
(`UNNAMED`): a guest from before the refusal named what it could not read
answers so to an ssh-agent, and the protocol's version does not tell one.
The guest's log has the reason of every refused seal and stop, whatever the
host's version can be told; a stop refused without a core (`inspect --stop`)
writes it there too.
Opening messages ignore extra fields. Requests after admission are
strict. The reply
echoes the native incarnation and names the guest incarnation. A scoped
pipe carries one numbered request at a time, with distinct request and
reply frame kinds and a 4 KiB limit. It never registers a window or
enters ordinary command dispatch. Status reports the guest incarnation,
idle state, pending launches and seal. Status, idle admission, power and Quit consider
registered Luna activity, including sessions, helpers, removals and
pending starts. The idle-only `WindDown` holds the guest shutdown gates
while admitting the exit. Its requests expire after twelve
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
receipts, on a control link of their own
([below](#the-librarys-own-link)). The in-band Seed verb remains reserved. A launch envelope travels
on the starting exec before a control connection exists.

A guest still needs a Refresh (an update on the same image; the window has one
**Update** for both) when its UI build differs. A receipt from
before control support can use only its recorded maintenance contract's
fixed stop verb during migration. A failed control handshake never
selects that path. Unknown state holds the native core open
([lifetime rules](power-and-lifecycle.md)).

### The Library's own link

The Library's exchange and its hooks do not take the observer's link
(`environments/monitor/library.rs`). A guest may take long over an offer: it
waits for its own pass, writes each item through to the disk with several
flushes per file, and lays all of it out in every account. On the observer's
link that held up the heartbeat, a wind-down and a seal, and an offer over the
limit cut the link itself. So the observer of a connected guest keeps a `Lane`:
one thread with a second `relay-control`, which costs one more `docker exec` per
connected environment.

- **Turns**: the observer nudges the lane after each settings delivery, so the
  Library is laid out by the settings that came before it. A turn that is due
  while one is on its way is the next one, and further ones are the same.
- **Time**: 120 s for an offer (`control.rs` `LIBRARY_ANSWER`), while each other
  message keeps its short limit. The guest gives the offer and the receipt 45 s
  each to cross and does not count its work between. A core of 0.32.0 there does
  count it, 12 s in all, and hangs up past them: that costs the lane its link and
  one retry, 30 s later. One of 0.32.0 on This PC goes on as before, on one link.
- **End**: the lane goes with the observer's link and its receipt, and never
  starts a guest. Whatever needs the guest still shuts it first (`Gate`) and
  gives an exchange 2 s to end. An exchange lasts until what came back is on This
  PC's disk, the notes on the hooks included, so one that waits for This PC's own
  Library is not over either. Past a shut gate nothing is sent, and what still
  comes back is not saved: the guest keeps its edits until This PC has said that
  it has them. Of an exchange that has not ended after the 2 s:
  - a closure, an idle check and a wind-down are refused, as the guest may still
    be writing;
  - **Remove** is refused too (`LIBRARY`) and leaves the exchange its link, so
    that it ends whole: a removal saves the environment's edits, for which no
    delivery may be cut in two;
  - **Stop**, **Update** and Quit cut its link and go on. The guest's seal
    decides, and Quit ends the core whatever it does. A refusal without a cause
    then names the Library, and no chat or program (`said.rs`
    `over_the_library`).

  A lifecycle operation shuts the gate itself (`settle_for_maintenance`), as the
  observer may be in a Docker call. No turn begins until the operation is over.
- **In the guest** an offer holds the guest's command admission from the time it
  has the Library lock, so no seal is given while it writes, and once a seal asks
  for that admission no further item is begun. The guest then settles which items
  came (`offered`), so that a removal can still tell This PC's from those edited
  there, and the next offer brings the rest. Scripts of the hooks are saved under
  the same admission. One offer is at work at a time: another link's
  is refused, not queued.
- **A failure** of the lane says so in the row's Library line and leaves the
  observer's link alone. The next try waits 30 s and then up to 60 s, and only a
  link that stood for 20 s clears the delay: a guest that answers and hangs up,
  or that has another core for the lane than for the observer, costs no more.
- **Locks**: ending a relay kills it and waits for nothing, and a thread of its
  own reaps it (`corelink/transport.rs`). Links are dropped outside the
  observation's lock, and what an environment said of its hooks is saved under a
  lock of that environment alone.

### Session environment facts

Control v5 sends `EnvironmentFacts` on the observer's first poll and when
the snapshot changes. The observer reads the local registry for the
inspected environment ID and sends its name and Host-read folders. A saved
edit wakes the connected observer, which also checks at each live heartbeat.
It sends an explicit unknown list if it cannot read the registry or that
grant. The guest retains any last good list. Earlier peers continue using
their negotiated operations. Absent environment text in a legacy manifest
carries no deletion instruction. The newer guest keeps the environment
item's sync metadata and install intent apart from the legacy Library
journals so a rolled-back reader can sync other items without knowing this key.

The extended seed applies the Library override and the facts before helper
restoration and discovery. The registry still records seed version 4, with
the extension's capability tied to the installed core hash in an extra
field. The waiting texts of Settings → New chats have a capability of their own
beside it (`seed.rs` `CAPABILITIES`): both a launch envelope and a live update
leave them out for a core that has none, which would refuse either whole. The
Library's hooks have the third, for the list in the envelope and for control
v6 ([library](library.md#hooks-in-environments)). An older host sends the original v4 envelope and a guest keeps
installed environment text and cached facts. The seeded launch supplies the environment
name as a fallback. The guest checks the ID, size, and connection order
of each snapshot. It retains a private
copy in `core/environment-facts.json` for starts while the host is away,
including across a guest core restart. A missing or unreadable cache leaves
the list unknown until the first successful delivery. Paths are
quoted with one path per line. Drive-letter paths use forward slashes.
Characters that require escaping are labeled as display only. The frame, path length and count
are bounded, with a count of omitted folders. The rendered facts go to
[Role layers](library.md#role-layers). The proxy authorizes operations
against the host registry and does not consult the guest cache.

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
The panel can offer a same-image refresh for that receipt even while
the container is stopped, before any UI handshake. With development
receipts that predate seeding, an older running guest can remain
unreachable from the window until it goes idle and the operator runs
Refresh.
The entry also keeps which build put the core in (`core_build`: the core's
hash, Luna's version and the core fingerprint, `seed::has_this_builds_core`).
Nothing in a stopped environment can tell of a mismatch, so the panel offers
the same-image refresh by that record, before a start. No record, or one of
another hash (an older Luna keeps the field and changes the core), means
another build. An older Luna that finishes an update of this one leaves this
core with no record; Update then writes the record and replaces nothing.
Creation, Start, Prepare and discovery share the launch transaction.

1. The native core projects the shared Luna settings into an envelope.
   The seed binds the coordinator, environment, random start ID, settings
   sequence and hash, and the required Library revision. It sends the
   envelope over stdin in chunks up to 64 KiB before the guest hello.
   Older seeds require Refresh.
2. The singleton winner retires the last generation's tied jobs and
   verifies the shared settings, Library and its private snapshot. Each
   guest job carries its own kernel boot, PID namespace and init start
   time. An unconfirmed job blocks automatic resume and writes that
   require an idle account for the affected account, or all accounts if
   the job is unidentified.
   The relay commits the exact start receipt before automatic work.
   Contenders acknowledge contention and wait for the winner's discovery.
3. Only a verified start publishes discovery and restores automatic work.
   Validation probes skip both seeding and automatic work.

Control v3 accepts ordered settings transfers of up to 512 KiB, in 2,400-byte
chunks, with a 12-second deadline. Older control peers can still perform
maintenance and report that settings need Refresh. Partial transfers disappear
with the link. A busy writer retries the newest revision on the next heartbeat.
Other refusals back off at 30 seconds up to five minutes. New revisions
bypass the delay. Automatic shutdown waits for pending delivery. The
guest rejects superseded connections and stale revisions.

Settings delivery reports shared settings and Library progress. Each
environment stores its own parent settings choices. To copy account
settings between targets, the window uses the two separate UI links.
The window reviews the selected payload locally and sends it to the destination with the confirmed write. Guest
parent sync on startup takes the same maintenance admission guard as a
window call. See [settings scope](accounts.md#luna-settings-in-docker).

## Host ownership

The driver accepts an environment name made of lowercase letters, digits
and hyphens, beginning with a letter. The longest generated name, the
projects volume, fits the Docker local volume driver's 255-byte name
component. This allows 246 characters, or 241 in the test flavor.
The management container and data volume are named `<name>-luna`.
The projects volume is `<name>-projects`. The test flavor adds
`-test` to both. The core socket has a fixed guest path, independent
of the environment name. A random
environment ID lasts beyond the lifetime of a particular container. The
registry in the host Luna data directory records the engine, volume
creation stamp, container IDs, image identity and provisioning checkpoints.
It is private, bounded and published atomically under an exclusive lock.
Listing the registry does not require the engine to be running.
Schema 6 records layout 3. Luna also reads schemas 3, 4 and 5 for
listing and explicit removal. A newer registry schema stops old builds
before they interpret entries. Historical migration fields are read to
validate resource ownership and relationships during removal. Within
one schema, new fields may only add optional metadata.
Readers validate known fields and preserve unknown fields on the registry,
entries, environment records and both journals across checkpoints. A field
that changes the meaning of existing data requires a schema bump. Readers
check the schema and flavor before decoding the entries. A newer schema
of the same flavor disables registry operations with a version error and
leaves the file untouched. The old core skips observation so it can exit
or be replaced by a compatible build. An unreadable current registry or
a flavor mismatch still holds automatic shutdown.

The registry is written up to 1 MiB, which is also all that Luna up to
0.32.0 reads. New environments, grants and bind reservations stop 64 KiB
below that. A change that does not make the file larger is always saved.
Receipts and journals of registered environments, their failures and their
removal may pass 1 MiB, up to 2 MiB, which is what this version reads. So a
registry that an older Luna filled can still be updated and emptied. After
a downgrade while the file is past 1 MiB, the older Luna says that the
registry exceeds its size limit. It lists and changes no environment,
leaves the file as it is, and the newer version reads it again.

`store::Target` holds the private per-ID maintenance lock through Docker
operations. Each checkpoint briefly takes `registry.lock`, reloads all
rows, checks the last committed receipt and changes only its own row.
Insertion checks both ID and name. A competing registry commit waits up to
three seconds (`LOCK_WAIT`), longer than another may hold the lock while it
tries to write (`REPLACE_WAIT`). A busy target fails immediately. Registry snapshots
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
then removed by ID. Docker reports engine-side mount sources as
`/var/lib/docker/volumes/<volume>/_data`. Luna checks those
sources against the receipts. The guest mounts the data volume at
`/home/agent` and the separate projects volume at
`/home/agent/projects`. The initializer mounts the volumes separately
while preparing directories. The project root has mode 0770 for the
shared group. `HOME` points to the data volume, and the project's mount
is the working directory. Both
providers use `/home/agent/.luna/accounts` regardless of saved account-root settings.
The editable Library is `/home/agent/library`. The guest verifies the
seed and reconciles this copy before automatic work. Control v2 peers
advertise Library support at hello. One numbered exchange streams an
offer and receipt in direction-specific frames of up to 4,096 bytes
on [the Library's own link](#the-librarys-own-link). A receipt carries up to 128 pending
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
removing containers or the volume. An unreadable inventory stops Remove unless the operator ticks **Remove it without saving its Library edits**.
The driver supplies `LUNA_DOCKER_ENVIRONMENT` as the environment ID and
`LUNA_ENVIRONMENT_VOLUME` as the guest root. Luna data is
the `.luna` directory directly inside that root. The core checks that the
home and projects mounts are distinct and that its data stays on the
home mount. The folder browser can cross from home into that projects
mount and refuses other mount changes on its held directory walk. The
relay preserves the driver markers and `LUNA_DOCKER_PROXY=2` for the core.
Provider and terminal launches drop all three. For Claude Code and Codex
chats, quick chats, and helpers, the core sets `LUNA_DOCKER_ENVIRONMENT_ID`
from its validated guest identity. For an environment terminal, the driver
sets it from the verified terminal target. This PC supplies no environment
ID and strips any copy inherited from a parent session. Luna startup never
reads the shell ID.

Window path labels derive from the originating attachment's
`SessionPaths`. The home abbreviation is for display, and the folder
browser expands it before sending a request. Both providers' cwd
readings enter the same workspace model. Hover text and Copy use full
guest paths, as does Docker approval.

The browser sends `project_folder_create` over the matching guest UI's
Call lane. Its arguments identify a browsed parent and a single new
name. The core walks to the parent through held directories, checks
its identity against the browse result, and calls `mkdirat` on that
handle. The projects mount is the only permitted transition. A rename
within that mount cannot redirect creation to a replacement directory.
The window applies a successful reply only to the original attachment.
The new-chat dialog selects the directory on that reply. The launched
chat keeps the full Linux path, while the window presents it under
`~/projects`.

The file viewer reads an environment's files through its core, over the
same Call lane ([native window](native-window.md)). A folder of This PC
that Docker Desktop shares into the container is on a network or FUSE
filesystem there, and the reader refuses those.

The guest runs as `agent` with all capabilities dropped and
no-new-privileges. It joins its own bridge and mounts the filtered socket
volume read-only at `/run`. The image resolves `/var/run` there.
Only the sidecar gets primary group 0 and the direct engine socket. The guest
entrypoint never repairs permissions. Starting the same inspected
guest recreates its sidecar from host receipts and verifies readiness
first. See [sidecar lifecycle and recovery](docker-proxy.md#sidecar-contract).

### Older environment layouts

Older environments stay listed for explicit removal. Luna
refuses to start, attach, update or refresh them. Luna can inspect and
stop a verified running older guest. Coreless maintenance keeps the guest
start and singleton locks and checks the process namespace before stopping.
Removal verifies the original engine and resource receipts. An old archived source remains
pinned in the registry until the referenced incomplete replacement is
removed. Luna never copies these environments or automatically deletes a
volume, including one left behind without its creation receipt.
In legacy recovery, Forget can retire the registration while leaving its
Docker resources in place. The questions of Remove and Forget name the
recorded volume, so a source and its replacement can be distinguished.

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
pins the floor reports that image selection is busy. A later check revalidates the offer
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

`environment-cores` in the data folder holds the downloaded core of this Luna
version alone: once it is there, those of other versions are removed
(`artifact.rs` `drop_other_versions`).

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
the target. A payload cannot route a frame.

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
Update refuses any pending journal. Recover (**Finish the update** in the
panel) is a separate action bound to
the displayed journal nonce and candidate digest.
The host holds the target lock through the download and swap. Ordinary attach refuses a pending update rather than starting either
side. The journal's original record includes its container receipt, image
digest, and volume creation stamp. The pending fields add the candidate
image, executable hash, control support, name, create receipt and phase.
Read-only inspection and control admission leave the journal in Planned.
The host records Stopping immediately before it requests the stop. A
failed inspection can therefore be retried without an unconfirmed stop.
A guest that refused the stop puts the journal back to Planned. Where that
could not be written, Recover finds Stopping: it verifies the original and
waits as long as a stop takes. An original that still runs then was not
stopped, as a guest stops only sealed and idle, and nothing was made yet, so
only the journal is dropped. One that stopped meanwhile is started again.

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
A process is told by its program, `/proc/<pid>/exe`. The kernel keeps that, and
the environment with `LUNA_TERMINAL`, from the same user where a process made
itself non-dumpable. One such is let go with the container: an `ssh-agent`,
which does so to guard its keys and which a shell's startup file often leaves
behind (`update.rs` `ssh_agent`). It has to run as the guest's user and go by
that name in both `comm` and its whole first argument, and the guest's log names
its pid as the environment stops. A program with that name that can be read is
held to what it runs. Any other that cannot be read refuses the stop, by its
`/proc/<pid>/comm`, as `OUTSIDE_WORK` does, so a host from control v4 on shows
the name whatever its release.
Each process is held by a pidfd from before the first read. It turns readable
only as the last thread ends, so a program whose first thread is over, a zombie
in `/proc`, counts as work while others run; and one that has not ended after
the reads had its pid throughout, so they were all of it. That does not hold the
name still: `ssh-agent command` leaves the agent to a child and becomes the
command under its own pid. So an agent's name is read once more after the pidfd
was looked at. The arguments would not do, as the agent keeps the command in its
own. Where `pidfd_open` fails, a process is gone only if the kernel or `/proc`
says that it is not there; else the refusal gives the call's error and names no
program (`UNCHECKED`). It crosses as `OutsideProcess`, so a host from before it
puts its words of a running process in front.
The guest writes what it answers and what its commands print, so the host shows
none of it as Luna's (`said.rs` `in_words`): a refusal it knows is said in its
own words, and a program's name, the reason of a failed look and any other text
are a short quote, named as the environment's, with the characters spelled out
that do not show. A refusal is known only where the relay's mark opens the
output; one inside it is quoted with the rest. That comes before Luna adds words
of its own, and a second time changes nothing. Cores of 0.32.0
use the same forms, and one that has another is only quoted. A process that would
refuse the stop gets 200 ms to finish ending, and the scan goes on to the next
only within its two seconds.
The host confirms that the same container stopped even if namespace exit
cut off the reply. No guest PID is used as a host PID.

The old container stays stopped and pins both volumes while Luna creates
a candidate at a fresh name and records the returned ID. The candidate's
validation relay starts a probe core with command dispatch and session
restore disabled. The host checks its handshake, executable hash, owned
configuration, and opens and checks read and search access on the account
and work roots as `agent`. Reading one entry or a clean end suffices,
regardless of directory size. Only success, not filenames, leaves the guest.

Installer contract 1 is declared by the image label
`io.github.nrubinmosin.luna.installer-contract=1`. Its signed descriptor
advertises `installer_contract: 1` so the panel can check the offer before
pulling. Luna checks the label on the verified image ID after pulling.
Contract 1 provides `install-core.sh <sha256> --named` to stage a hash-named
executable without overwriting the old one. Provisioning records support
only when the verified core's Welcome advertises maintenance version 1
and its image has the installer label. Older pre-release environments
must be removed and created again before they can be updated.

A failed probe checks the unpublished candidate's receipt before stopping
or removing it, then revalidates and journals the original's restart. If
the candidate is already absent and the original is running after rollback,
recovery leaves it running.
A verified journal can finish retirement after a crash. Once the original
is absent, Luna journals the rename, checks that the canonical
`<name>-luna` name is free, and renames the replacement by its recorded ID.
If the rename already happened, Luna validates the canonical name against
that same receipt. An occupant with any other ID prevents recovery.
A missing receipt, ambiguous stop, changed daemon, or unknown process is
reported as recovery, never permission to delete or adopt a resource.
Update and Refresh reuse both existing volumes with their original creation stamps.

The save that ends an update to another image, by Update or by Recover, also
notes the image it replaced in the registry (`replacedImages`). Once the
environment is free again, off the update's own time, `clean_images`
(update_driver.rs) removes the noted images, under the `repository@digest` names
Luna pulls by and never forced, so an image somebody tagged themselves stays. It
keeps one while anything may need it: an environment of the registry on any
engine (its image, its pending update), any container on this engine, stopped
ones included, and a volume of another Luna's environment (a test build, another
data folder) that has no container to tell its image by. The volumes of an
environment removed or forgotten here hold nothing: the registry keeps note of
those (`removedEnvironments`) until their volumes are gone. Volumes a Forget
left before it kept that note cannot be told from another Luna's and do hold; the
log names their label. A Docker call that fails or answers in a form Luna does
not know keeps the image too. One kept stays noted and is looked at again after
the next update and with the sweep of session files, 15 minutes after the core
starts and every 6 hours, which also catches up with a core that ended in
between. luna.log says each time what became of it. Removing an environment
leaves its image, which the next one is made of.

## Start, Stop and permanent removal

The panel reads an atomic registry snapshot first. Its asynchronous local
status check shares a daemon probe across rows and inspects them serially
outside the registry lock. It stops on daemon loss. The panel publishes
local actions before requesting the image offer, then merges offers only
for the same target revision, environment ID and entry fingerprint.
A failed Refresh check is shown on its page. A missing container receipt
retires the reader and shows the target as stopped or unavailable.
A mutation invalidates pending checks and triggers another read even on
failure. Container state is independent of the relay connection.

Start in the sidebar, Accounts, Library, Settings and New chat, where choosing
the environment alone starts nothing, shares `environments/start.rs`. It flushes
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
(no live chat session, idle or not, and no active helper) as Update, including sealed inspection when the guest core has exited.

After confirmation, the window model tracks an operation by target. Create
has its own slot until the registry contains a target. Closing the panel
releases its view while the command and workspace save continue. The core
keeps the active phase and latest outcome for Create and for each target's
Update, Refresh or Recover in memory. A new window reads this snapshot over
the native coordinator connection. A core restart clears the snapshot and
leaves the registry and its receipts to describe any interrupted work.
The native window suppresses guest disconnection during
an expected shutdown and publishes Stopped after a successful Stop. A
failure publishes the current link state, sends a notice, and stays on
the environment's page. The native command records Stop and Remove failures
independently in the registry metadata, including a refusal before guest
maintenance. Stop success or a verified stopped receipt clears a Stop
failure. A new Remove attempt or deletion clears a Remove failure.

Every request carries the fingerprint of the registry entry its row was read
from, and the core refuses one whose entry has changed
(`ENVIRONMENT_CHANGED`). On that refusal of a Start, which deletes and closes
nothing, the window reads the list again and asks once more
(`environments/store.rs` `start`); every other action is the person's to
confirm anew.

Windows refuses to replace `registry.json` while anyone has it open, however
shared: a virus scanner, or Luna itself, whose lists read it without the lock.
The core tries for two seconds with `registry.lock` held (`store.rs`
`persist`), and every other transaction waits longer than that. A rollback whose last write still
fails leaves the original running, its receipt as it was and the journal in
`RollingBack`: **Finish the update** then only drops the journal.

A refusal because work runs (`BUSY`, `UNNAMED`, `MOMENTARY`, `LIBRARY`, `OUTSIDE_WORK`) is not recorded there:
it changed nothing and holds no longer than that work. The window says it
without the relay's mark (`said.rs` `in_words`) and lets go of it for good
(`environments/work.rs` `weigh_refusal`) once the environment is stopped,
Docker stops answering, something else is asked of it, or the sessions seen
in it since the refusal have ended. A sign-in or a process outside Luna's
sessions is on no board, so a refusal for one of those alone stays until one
of the other three.
While Docker does not answer, the line over the panel is the one message
about it: no page repeats it or shows what failed because of it, and the
output of Docker's CLI is left out.

Docker's pull CLI offers no structured byte count when its output is piped.
Luna uses a quiet pull with a one-hour deadline for Create and five minutes
for Update, Refresh, and Recover. A create can cancel only
its own pull, through the same bounded process capture and Windows job
cleanup as a deadline. Docker ends the pull when that client disconnects.
Cancellation is available until the pull ends, before the registry entry
or containers are created. [Docker image pull](https://docs.docker.com/reference/cli/docker/image/pull/#cancel-a-pull)

The authenticated image floor is checked before any
provisioning writes, after the pull, so a newer offer for another
environment can proceed during the download.

A lost relay first triggers a fresh Docker status check. The window waits
for the coordinator's answer while the connection stays up. Each Docker
command in the check has its own deadline. An unreachable engine or a
restarting container shows progress for a 30-second startup grace. The
next completed failing check reports the Docker error or restart guidance.
A failure to read the registry or grants leaves the last relay state
intact and reports the read error in the panel.
A live registry entry under provision shows the operation's phase. A fresh
stopped receipt displays Stopped.
When Docker returns with a running container, the relay gets the same
connection grace as it does after Start.

Update, Refresh and Recover are an expected disconnect too, because they
replace the container, but the guest comes back by itself. The coordinator
waits up to 30 seconds for the target lock of such a request, retrying the
whole `Target::open` on the `store::BUSY` refusal alone so no lock is held
between tries, and stops for a Quit or when the requesting window's
connection has closed. Stop, Remove and Start still refuse at once, and the
request is checked against the record read after the wait. A Start is
muted the same way, since the guest's core takes a moment to answer. While
a replacement or a Start runs, the native window publishes no guest state
but `up` for that target (the `Effect` of the busy entry). After it
succeeds the target shows as starting with no error, except that one
updated while stopped, which runs from then on, reads as stopped until
its link is up. For 60 seconds, the new link's
failed attempts (`down`) stay hidden. A core mismatch passes at once, and
`up` ends the grace. When the grace lapses or the operation fails, the link
publishes its current state. An unreachable engine remains a pending
Docker check. `guest_state` applies the same rules for a window that asks.
The monitor withholds that target's `controlError`,
the proxy's included, for the whole 60 seconds even once the link is up,
since the proxy may come back after the core. It is keyed by environment ID
because an update changes the receipt and so replaces the observation, and
publishes `environment://delivery` itself when the period ends, so a long
observer backoff cannot delay it. Logs, power holds and other targets are unchanged.
`controlError` sends a person to Docker Desktop, except for the errors known
not to be Docker's (`monitor.rs` `not_dockers`): a closed guest relay, an
environment other work holds or changed, and what `docker exec` passes on of
the guest. Those are told as no contact. An exposed port 2375 and a paused or
restarting container are told as what they are. The page leaves it out at a mismatch,
which the link explains. A start whose core turns out to be of another build
has succeeded: its failure is dropped with the link's word. One that reached a
core of this build that refused, or of another identity, keeps its failure
(the window's `models.rs` `reached`). The link to such a core is no mismatch,
as no update helps: it is `down` with the core beside its reason
(corelink/guest.rs `unusable`), so the page says that there is no contact and
why, and does not promise another try. While a replacement settles, that is
told at once, as a mismatch is, and not held back as a failed try
(native/environments.rs `replacement_quiet`).
The window shows the operation's label through the guest's
`expected_shutdown`, and the environment's page shows no alerts while its
update runs. The panel's `Store` watches each guest link while it holds the rows and asks for
offers again, once per link revision, for a row that is a mismatch without
an offer. An offer belongs to one registry entry, by its fingerprint, and goes
as the entry changes, which it can do with no event of its own (a proxy made
again just after a rollback). The `Store` asks once more for each entry that it
has not asked for, and reads a row again whose offer came for a newer entry.
Per-target native busy entries and the coordinator's
target lock exclude competing maintenance. Quit still uses the coordinator's
existing shutdown admission and recovery journals.

The panel loads the registry first and requests each Docker status
independently. The native core shares an overlapping request for the same
ID until its read finishes. Reading status does not take the guest's
inspection lock. The `Store` applies its timeout and retry backoff per row.
Attach gets its name and position from the registry and verifies its
own container during preparation.

The native adapter stamps all environment list replies with the captured
coordinator revision. Grant changes return the refreshed rows through
that same path. Replies to approval questions acknowledge the answer.

`environment_open_terminal` is a Windows x64 native window command.
It accepts a registration and the displayed full container ID at the
current coordinator revision. The driver rechecks the ID, engine,
container and volume receipts, and running state. It admits the launch
through the same gate as the attach-only relay and checks the committed
receipt again at the gate. The driver's Docker executable, private config
and explicit local engine endpoint carry into Windows Terminal or a new
console. The fixed argv selects user `agent` and an interactive Bash login
shell in `/home/agent/projects`. Terminal processes and their descendants
carry `LUNA_TERMINAL=1`. The maintenance process scan exempts those
processes, including survivors of a closed Docker client, so they end with
the container. Maintenance admission checks processes and Stop checks again before
signaling the entrypoint. Other hosts omit the button.
See [Windows Terminal command-line arguments](https://learn.microsoft.com/en-us/windows/terminal/command-line-arguments).

Remove normally refuses pending updates. The lost-candidate recovery path
checks a ready original for pending Library edits before cleanup, just as
ordinary Remove does. A failed export requires explicit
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

Forget only retires the registration and local chat list. A lasting receipt
or resource mismatch must block cleanup, such as a replaced data volume
after removal was journaled. Under the target lock, the host rechecks the
original engine and verifies that the recorded guest, initializer and update
replacement are stopped or absent. It also checks their exact names for
unrecorded containers. A paused or running container on the original engine
keeps the registration and its monitor. When the current engine answers with
a different ID, Forget can retire the registration without checking the old
engine. If Docker is unavailable, only a missing receipt before the first
volume checkpoint allows Forget. Neither exception gives Luna authority over
any Docker resources.

The monitor looks for an unrecorded update replacement by exact name.
A running replacement keeps the power and Quit hold. The lookup never
records it or opens a control connection.

Explicit Remove can clean up verifiable resources after an interrupted
creation. A verified cutover can already have removed the original. Confirm
its absence by full ID before discarding the stopped replacement. During
probing, a missing original prevents rollback. Record `MissingUpdateOriginal`
and preserve the unverified candidate for inspection. When Docker reports
that a container pins a volume, Remove reports the retained resources.

The window freezes and flushes the guest workspace writer before sending
either action. It retires the writer only on success or confirmed absence.
After the checks and any Docker removals, the native core
deletes `window/environment-<id>` and the environment's two draft files
(`library-draft-<hash>.json`, `account-settings-draft-<hash>.json`, by the
hash of its ID) through a held directory before removing
the row. Window exit cannot interrupt this step. A cleanup error retains
the row for retry. A crash before publishing the registry can leave a row
whose local chat list is already gone.

## Terminal attachments

[ADR-0042](../adr/0042-window-link-carries-environment-attachments.md)
uses the guest UI link for the bytes and the layout 3 home volume for
storage. Refresh reuses that volume and keeps completed batches.

`guest_attachment` is a Call command on a matching guest UI connection.
It checks the live PTY generation before opening or advancing a transfer.
The guest stores chunks in a held private directory and publishes the
completed batch with a directory rename and replies with its paths.
The terminal sends the verified paste on the ordinary input lane, where
the core checks the supplied generation. One worker owns the transfer state
and handles storage and cleanup through a bounded queue. The request
reader can revoke a ticket immediately and continues to dispatch keystrokes
while the worker is in a filesystem operation. Cancellation, EOF or expiry
removes staging. The window sends its remaining Begin wait in milliseconds.
The core caps it at ten seconds and starts the deadline on its monotonic
clock when it receives the request. The worker checks it before staging
and again before handing back the ticket. Startup sweeps staging
left by an interrupted core. Quota scans identify completed batches by
their directory names and include files added afterward. They skip entries
outside the store's layout without logging names. Successful publication
evicts the oldest completed batches above 1 GiB or 1,024 batches. Active
transfers can use extra space. The window can cancel a published batch
before sending the paste. If the window is gone, the batch remains subject
to the quota. Chat deletion removes the chat's copies.

## Codex sandbox preflight

Only a core with a validated environment volume probes namespaces. It
runs `/usr/bin/unshare` from the Debian base image under the core's
container profile. Success and a confirmed permission denial are cached
for that core. A missing, timed-out, or inconclusive probe leaves
launches to Codex and can be retried on the next start.
[Debian's util-linux file list](https://packages.debian.org/trixie/amd64/util-linux/filelist)

The guest reports a definite result in its core state. New chat uses it
to disable unavailable choices and uses the defaults response to show
the Codex-owned outcome. Quick Chat opens that dialog before creating a
chat when its saved settings require an unavailable sandbox.

When namespaces are denied, Luna refuses a known sandbox. The defaults
reader classifies Codex-owned modes as full access, sandboxed, or unknown
using the system, account, trusted project, and managed layers. New
worktrees are checked using the main checkout and launch trust. An
unknown result leaves Codex's launch arguments alone.

On resume, a bounded scan picks the newest rollout by timestamp and
rollout UUID, matching Codex's filesystem lookup. Codex can also use its
state database. Luna reads the metadata and a bounded tail, skipping
large image records. A mismatched directory or incomplete history leaves
the result unknown. An owned settings checkpoint can survive an interrupted
turn. Sends check before queueing or interrupting.
The common PTY start covers Quick Chat. Recognized Codex namespace
failures during thread open return the canary watch. The helper error
explains the retry options, and the window offers its existing retry.

## Limits

The legacy socket grants the guest real authority over Docker Desktop, including
other engine resources, configured Windows shares on Docker VMM, and all
Windows drives on WSL 2. Either backend can reach host services exposed at
`host.docker.internal`. Luna installs no Docker pre-tool hook.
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
