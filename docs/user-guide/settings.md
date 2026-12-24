# Settings

Open **Menu → Settings** in the title bar. Settings starts at General.
Scroll the right side to read all four sections. The highlighted item on the
left follows the scroll position. Click an item to jump there, or use Tab to
focus it and Enter to open it. Esc and the close button dismiss a pending
rollback question first, then close Settings.

Each setting is a row: its name and a line on what it does on the left, its
control on the right.

The core that runs your chats also owns their CLI installs, trusted folders
and helper settings. The title bar, sound and editor preference stay with
the desktop. App installation and power actions are available only on
**This PC**.

On Windows x64, Docker environments require Docker Desktop installed for
all users in Program Files, with Linux containers on Docker VMM or WSL 2.
Luna does not use a per-user Docker Desktop installation.

## When the settings cannot be read

Luna keeps these settings in `settings.json` in its data folder. If that file
is damaged as Luna starts, or a newer Luna wrote something in it that this one
does not know, Luna cannot tell which accounts you closed to agents, how many
helpers you allow or which skills you keep from them. So it starts nothing: no
chat, new or resumed, no helper and no sign-in, and Accounts lists none. Changes
to the settings and the Library are refused too.

A red line across the top of the board says so, with the file and what is wrong
with it:

- **Open the file** opens it in the editor set under **Editor** (Windows Notepad if
  that is blank).
- **Try again** reads it again. Luna also looks by itself every second.

Once the file reads, the chats on the board start, helpers with work waiting
go on, and the line goes. Luna does not need a restart. Nothing that waited is
lost meanwhile, such as an answer a chat is owed.

If you move the damaged file away or delete it, Luna still starts nothing: the
line says the file is gone. Put a repaired one back, or choose **Start with the
defaults**. Then Luna goes on as on its first start: no account is closed to
agents, and what you set here is gone. This holds after a restart of Luna or the
PC too: Luna remembers that it could not read the file.

What it cannot know of is a file it never saw damaged. If that one is missing as
Luna starts, because it was deleted or moved away, Luna takes it for a first
start and begins with the defaults without asking.

If the file is damaged or goes while Luna runs, Luna keeps to what it read last.

## Sections

### Environments

On supported builds for Windows x64, **Settings → General → Environments**
shows the state of each environment alongside **This PC**. Enter a name
and choose **Create** to add one. Luna connects to running environments
automatically. A stopped one stays stopped until you choose **Start** in
Settings, the sidebar or [New chat](chats.md#creating-a-chat).
Each environment keeps its own sign-ins and account settings in its home
volume and its projects in a separate volume. The shared Library has
an editable copy in every environment. Changes from an environment
reach This PC after you accept them in [Library Review](library.md#edits-from-docker-environments).
Edit an environment's local skill rules in Library, under **Folders** on the
skill's page, by choosing a folder in its `~/projects` directory. When you rename a This PC account, Luna names the environments whose own
folder rules may need review.
Release builds do not offer environments until Luna ships a
verified baseline for the production image channel.

**Running** and **Stopped** describe the container. **Connected**,
**Connecting** and **Unavailable** describe the window's connection to
the core inside it. If that link drops, Luna retries automatically. You
can keep working elsewhere. Choose **Attach** to try again or to start a
missing core in a running container. For a version mismatch, finish the
guest's work and choose **Update** or **Refresh**, whichever the row
offers. Attach never upgrades a core. Settings can list saved environments even with Docker Desktop down.
Control errors and recovery steps appear under the affected environment.

You can close Settings, use another environment, or change other settings
while Luna works. The affected row shows progress and the result. Luna
sends a notice when the operation finishes while Settings is closed.
Reopening the window reconnects to the core and shows the latest Create,
Update, Refresh, or Recover it accepted. Stop and Remove failures also
stay in the registry. A verified stopped container clears a Stop failure.
A new Remove attempt or successful removal clears a Remove failure.

The first image download is large and may take several minutes. During
Create, the row shows when Luna is downloading the image, creating the
environment, or starting the guest. Choose **Cancel download** while the
image is downloading. Create becomes available again when cancellation
finishes. A Create pull has up to an hour. Update, Refresh, and Recover
pulls have a five-minute limit.

Rows receive their status independently. While Docker Desktop starts or
Luna checks or connects to an environment, the row shows progress. A
Docker check that still finds an unavailable engine or restarting
container after the 30-second startup grace shows the problem and how to
retry. A verified stopped environment shows **Stopped** and offers **Start** when
its configuration supports it. An interrupted create can still ask you to
retry with the same name after Luna checks its receipts.

On Windows x64, **Open in Terminal** opens a login shell as `agent` in
`~/projects` in the running environment. Luna verifies the recorded
container again when you click. It uses Windows Terminal when available
and opens a console window otherwise. **Stop**, **Remove**, **Update**,
and **Refresh** close open environment terminals and the work launched
from them. Terminate any unrelated process named in a refusal before
trying the action again. Outside processes can block these maintenance
actions. Luna's idle status, power checks, and **Quit** follow Luna's
sessions, helpers, removals, and pending starts.

When Luna starts, it checks running containers and starts missing guest
cores so helpers can resume. A guest that exits normally stays down until
needed or until the next time the native Luna core starts. After tray
**Quit**, even a fresh Luna waits until you choose **Attach** or **Start**
for a guest that confirmed its exit. After an
unexpected loss Luna tries one recovery start. Choose **Attach** to try
again. Luna connects to a replacement container automatically.

Before resuming work, each guest checks the settings it receives from
**This PC**. Changes to helper limits, delegate compaction, blocked agent
accounts, copy-on-select and shared library choices also reach running
guests. Account locations, trust, folder paths and power settings stay
local. Edit an environment's folder skill settings in **Library**, under
**Folders** on the skill's page.

**This PC** owns what it sends. In an environment's `settings.json`
(`/home/agent/.luna/settings.json`), these are overwritten by every delivery,
so change them on **This PC**:

- `agentBlockedAccounts`, `maxHelpers`, `delegateAutoCompactTokens` and
  `copyOnSelect`
- in `library`: `skills` (which accounts get each skill), `instructions`,
  `noInstructions`, `audience` and `runsOn`
- `keepAwake`, which is always off in an environment

The rest stays as the environment has it, its folder rules
(`library.folders`), `accountsRoot` and `codexTrustedRoots` among them.
Nothing written by hand is combined with what **This PC** sends: a skill
placed in the environment's own `library.skills` is removed, or takes This
PC's accounts. When a delivery drops or changes a value set in the
environment, its log (`/home/agent/.luna/luna.log`) gets one line naming the
settings and entries, such as `library.skills "deploy"`, without their
values. A change made on **This PC** writes no such line. `keepAwake` is not
reported.

If **Attach** reports that the guest needs **Update** or
**Refresh**, choose the one the environment's row offers. Luna can check an
older crashed guest without starting helpers. Signs of unfinished sessions or unexpected
processes still prevent maintenance.

**Settings → Environments** shows delivery of shared Luna settings and
the Library. Use [Paste from in Accounts](accounts.md#paste-settings-from-another-account)
for a one-time copy of Claude Code or Codex settings.

- **Start** starts the container and checks the guest core without switching
  windows. It requires an environment that supports idle shutdown.
  **Stop** works only when the guest confirms it is idle. Finish chats,
  sign-ins, helpers and pending removals first. If the guest core exited
  normally, Luna can check the container and stop it without reopening
  your chats. If the check fails, Luna leaves the container running.
  If Luna reports an unexplained loss of the guest core, choose **Attach**
  to reconnect. Let any remaining work finish and try **Stop** again.
  The same check applies to **Refresh** and **Remove**.
- **Older environment layout** means the environment was made by an older
  Luna version. Back up anything you want to keep, remove the old
  environment in Settings, and create it again. The old entry stays
  visible with its volume name. You can stop a verified running older
  environment. Start and Attach require a current environment.
- **Remove** asks you to confirm the exact Docker volume. It permanently
  deletes the environment's containers, volumes, accounts, projects, Luna
  data and the chat list for this environment on this PC. The shared image
  stays. Luna stages pending Library edits on This PC for review first.
  If the export fails, repair it and retry or choose
  **Discard unsaved Library edits**.
  If interrupted, check the volume again and choose **Resume removal**.
  If the container was deleted in Docker Desktop, **Remove** is still
  available when Luna verifies the remaining volume and confirms the
  container is gone.
- **Forget** deletes the registration and local chat list. The dialog
  names the Docker containers and volumes that stay in Docker Desktop.
  Luna offers Forget when a lasting receipt or resource mismatch blocks
  cleanup and the original engine confirms the guest and any replacement
  are stopped or absent. A running or paused guest keeps its registration.
  If Settings reports **Different Docker engine**, Forget clears the
  local registration while the listed resources may remain on the previous
  engine. Luna cannot check whether anything is running there. If Docker
  is unavailable, Forget is available only for a missing ownership receipt
  before the first volume checkpoint.

If a replaced volume blocks **Resume removal**, Forget can clear the
registration after Docker confirms the guest is stopped or absent.
The replaced volume stays in Docker Desktop.

When Luna verifies a newer image, that row shows **Image update
available**. Choose **Update** to replace the environment's container.
**Refresh** replaces the guest core on the same image. Both actions keep
the home and projects volumes, including account sign-ins, trusted folders,
and transferred attachments. Let its chats, sign-ins,
helpers, and pending removals finish first. An update does not close them
for you. If an interruption leaves **Update needs recovery** on the row,
choose **Recover** before attaching again.

After rolling back Luna on **This PC**, **Refresh** in **Settings →
Environments** can install the matching guest core while keeping the
environment's volumes. Use it if the row reports a core mismatch or if
an environment created with the development startup seed version 5 asks
for Update or Refresh when started. Choose **Update** if the row offers
it for a newer image.

If an image check reports another operation in progress while Luna is
creating or updating a different environment, wait for that operation to
finish and check again. Luna can save a new image offer once the other
operation has finished using the previous one. **Update**, **Refresh**,
and **Recover** wait up to 30 seconds for an environment that another
operation is still using, then report it as busy.

Replacing the container ends the guest's connection on purpose. While
**Update**, **Refresh**, or **Recover** runs, the row shows its progress
and the sidebar says **Updating…**, **Refreshing…**, or **Recovering…**
instead of an error. Afterwards the environment shows **Connecting…** for
up to a minute while its core starts, as it does after **Start**. If it is
still not connected then, its real state and error appear without further
action. A failed operation
shows its own error at once, and a core of another build found afterwards
is still reported as a mismatch. When a guest turns out to run another core
after Settings has listed its rows, Settings asks for the matching
**Update** or **Refresh** offer by itself.

Use **This PC** to install an app update or use the PC's power
controls. The guest's own Claude Code and Codex updates remain separate.

| Section | Settings |
| --- | --- |
| General | Editor for the file viewer, window scale (80% to 250%, on top of the display's scaling and Windows' text size), notification sound, and G-SYNC status (Windows with an NVIDIA driver). See [The window and panes](window.md). |
| Chats | Git worktree (offered by the new-chat dialog only in a folder in git) and Luna tools, as the new-chat dialog starts them; copy on select, for Claude Code and Codex chats (Off, On, As the account has it) |
| Agents | Helpers per chat, delegates' auto-compaction (CLI default or Custom), and Codex trusted folders for This PC and each environment. |
| Updates | Luna's version and update status, the core's status and restart action, and each CLI's version, check, and rollback. See [Updates](updates.md). |

Window scale and the Git worktree and Luna tools defaults apply to This PC
and all environments. Zoom shortcuts change the whole window from any board.

- **Trusted folders** in **Agents** has a list for each target. Choose
  **Add folder...** in that target's group. The environment picker shows
  guest paths and can make a new folder under `~/projects`. An unavailable
  environment's group shows why and becomes editable when its core connects. A new
  environment starts with `~/projects` trusted for Codex. Removing it
  keeps it removed through updates and refreshes. Codex loads the
  project settings and automatically approves eligible project hooks
  under these roots when automatic hook trust is on. Each target has its
  own **Trust hooks in trusted Codex folders** switch. Claude Code uses
  its own per-account folder trust, including the trust choice in New chat.
- **New chats start with** sets the defaults for a folder with no choices
  of its own. A change in the dialog applies to that chat alone.
- **Editor** sets the command for **Open in editor** in the file viewer and
  for **Ctrl+G** in a chat on This PC, which opens the prompt you are writing
  ([chats](chats.md#terminal-input-and-clipboard)).
  Choose a graphical editor. Luna launches it without a console, so a
  terminal editor has nowhere to draw. Enter a program name on PATH or the
  full path to its executable, followed by any arguments. Put double quotes
  around a program path or argument containing spaces, as in
  `code --profile "My profile"`. Luna uses the PATH it started with. After
  installing an editor, restart Luna or enter the full path. On Windows,
  include the extension on a full path, for example `...\bin\code.cmd`.
  Bare names on PATH also support `.cmd` and `.bat` launchers.
  Press **Save** or Enter to apply the setting. A blank field uses Windows
  Notepad for files on This PC. On macOS and Linux, a blank field hides the
  button. Luna adds the viewed file's path as the final argument.
  For Ctrl+G the editor must not return before you close the file: Visual
  Studio Code needs `code --wait`. Without it the prompt comes back as it was,
  and what you write in the editor is lost to it. A new command counts from a
  chat's next start.
- **NVIDIA G-SYNC** shows whether G-SYNC is off for Luna and offers **Turn off**
  when Luna can change the setting. See [the manual steps](window.md#g-sync-and-other-variable-refresh)
  if Luna cannot change it.
- **Copy on select** (both CLIs): Off by default. A Codex chat is told at
  every start (`never` or `always`); Off and On are written into each Claude
  Code account's `.claude.json` before its next chat starts, where it differs.
  As the account has it passes nothing to Codex and leaves Claude Code's file
  alone ([accounts](accounts.md#what-luna-passes-at-every-start)). It is kept in
  `settings.json` in Luna's data folder, as `copyOnSelect`.

Gone: the cap on helpers' privilege and a helper's default mode,
the waiting marker, Codex hooks without asking, the wait guard, the worktree fetch and delete defaults, auto-handoff for leads, the
CLIs' channels, Use, marks, known-good list and Keep it. Long work says where
it is in words (Checking..., Downloading 0.171.0: 50%), and a time is the clock
time it happened. Auto-tile is on the title bar ([the window](window.md)). The editor command,
sound, G-SYNC notice preference, and the new chat's boxes are kept in
`window.json` in Luna's data folder. The window scale is kept with the chat
list (`window\chats.json`), and Ctrl+=, Ctrl+- and Ctrl+0 change it too
(Cmd on macOS).

**Roll back** asks once, naming the CLI and both versions ("Roll back Claude
Code from 2.1.330 to 2.1.328?"), and then says what it did ("Rolled back Claude
Code: 2.1.330 → 2.1.328.") or why it did nothing, in the core's words. If the
current version is no longer the one you saw (a check installed another), it
says so and the versions on the page are read again; look and press it again.
Running sessions keep their version ([updates](updates.md#the-clis)).

## Repairing Windows data folder permissions

Luna logs the path when Windows denies a data folder permission change.
Legacy objects can inherit permission to modify or delete them while
their ACL can only be changed by an administrator. Run this repair as the
ordinary Windows account that runs Luna.

1. Quit Luna, its core and its managed CLIs, and keep them closed until
   the repair finishes. Back up the dedicated Luna data folder. It needs
   a protected, private NTFS ACL that gives your account Full Control
   and passes it on to files and folders. The script checks this before
   changing anything. Keep other users and processes from writing there.
   The process check is a snapshot. File sharing rules refuse a copy
   when the source is open for writing and can refuse a busy rename.
   They cannot prevent Luna from starting after the check.
2. Use **PowerShell 7.4 or later** (`pwsh`). On a Windows PC with WinGet,
   install it with `winget install --id Microsoft.PowerShell --source winget`.
   The [PowerShell installation guide](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows)
   also explains the MSI option.
3. Save [repair-windows-data.ps1](../../scripts/repair-windows-data.ps1) from
   a trusted checkout or release source outside the data folder. Preview
   the changes before applying them. Replace the example path with the
   data folder named in the log.

   ```powershell
   pwsh -File .\repair-windows-data.ps1 -Data 'C:\path\to\Luna'
   pwsh -File .\repair-windows-data.ps1 -Data 'C:\path\to\Luna' -Apply
   ```

The script refuses Apply from an elevated shell. Set-aside locks at
the data root, including any old settings lock, stay in place. A single
set-aside log is saved as `luna.log.old`. If that name is already taken
or there are several set-aside logs, archive those logs under distinct
names before retrying.

For a loose `agents` directory the script copies the contents of regular
notes into a fresh private directory and replaces the original directory.
The dated `agents.old-*` backup keeps the entire original directory,
including links, subdirectories and notes with named streams. If a
swap was interrupted, the script stops and names its `.agents-repair-*`
staging folder. Keep Luna closed. If `agents` is missing, restore the
reported original `agents.old-*` folder to that name. Move the staged
copy out of the data folder before rerunning the repair.

A provider with exposed storage is moved whole to a dated
`claude-cli.old-*` or `codex-cli.old-*` backup in the data root. This
retains its binaries, state, and lock chains. Each move is a single
rename. If the provider's live name is already absent, the move is
complete. Once the repair succeeds, start Luna normally. Its downloads
create new provider directories that inherit the protected root ACL.
Check the dated backups before removing them yourself.
They keep their original permissions and may remain exposed.

## Developer tools in an environment

A new environment includes Git with Git LFS, GitHub CLI (`gh`), Node.js LTS
with npm and pnpm, Python with pip, venv and uv, Go, Rust with Cargo,
rustfmt and Clippy, GCC, G++, make, unzip, xz, OpenSSH and mise. Chats,
helpers and shells run as `agent` in the environment.

The environment does not share Git or GitHub sign-ins with This PC. Run
`gh auth login` once in an environment shell. Git then uses gh's token for
`https://github.com` remotes, so `git clone`, `git fetch` and `git push`
need no separate sign-in. A remote such as `git@github.com:...` uses SSH
instead and needs an SSH key in the environment. Set the commit author
once with `git config --global user.name` and
`git config --global user.email`. Settings from your Git configuration on
This PC, such as commit signing, do not carry over, so commits made in the
environment are unsigned. To sign them, create a key in the environment and
add it to GitHub as a signing key. New repositories start
on `master`, and symbolic links in a checkout work without extra settings.
gh keeps its token in a file in the home volume, readable by every chat,
helper and shell in that environment.

Use the package manager as usual. `npm install -g`, `pnpm add -g`,
`pip install --user`, `uv tool install`, `cargo install` and `go install`
put user executables in the home volume. Luna reuses this volume when it
updates the image. Use `python -m venv .venv` for dependencies specific to a
Python project. Bundled Python stays on the same minor version within an
image line. If a later image line changes it, reinstall packages you
installed with `pip install --user` and tools you installed against the
bundled Python with `uv tool install`. Recreate virtual environments made
with the old bundled Python and reinstall their dependencies.

To select another tool version for a project, run `mise use node@22`
from the project directory. The project records the selection in
`mise.toml`, and mise keeps the downloaded version in the home volume.
`node --version` uses that version inside the project. Outside the
project, the bundled Node.js is the fallback unless you choose another
version. The image already puts the mise shims on PATH, including in
noninteractive shells.

When a cloned project's `mise.toml` needs trust, for example because it sets
environment variables, a noninteractive shell using a mise shim exits with
an error saying the config is untrusted. Review the file, then run
`mise trust mise.toml` in the project and retry the command. A file that
only pins ordinary tool versions can work without a trust step.

## CLI sandboxes in an environment

Codex's Linux sandbox needs unprivileged user namespaces. Docker's default
profile blocks them. When an environment cannot create one, Luna refuses
Codex chats and helpers that use `read-only` or `workspace-write`. With no
sandbox picked, Luna refuses only when it can determine that Codex will use
a sandbox, including Codex's default when no sandbox is configured.
Known full access and settings Luna cannot resolve are left to Codex.
This applies to Quick Chat, worktree chats, resumes, and helper turns.
[Docker's default seccomp profile](https://docs.docker.com/engine/security/seccomp/#significant-syscalls-blocked-by-the-default-profile)

New chat disables sandbox modes the target has confirmed it cannot run, and
says so with a way to pick `danger-full-access` where the chat would need one.
With none picked, it says whether Codex's own settings come to full access, a
sandbox, or something Luna cannot tell. Quick Chat opens that dialog if they
need a sandbox the target lacks.

Choose `danger-full-access` explicitly to run within the environment's
container limits, or start the work on **This PC** with the sandbox you need.
For a helper, you can pass `sandbox: "danger-full-access"` at spawn. For a
refused chat or a recognized namespace failure during startup,
**Retry with danger-full-access** saves that choice for the chat and keeps
its conversation. The chat's other settings stay as they are: beside the
button Luna says which approval goes with it, for example "approval_policy
never, from the account's config.toml". Codex policy can
still require a sandbox.

Claude Code's optional Bash sandbox needs bubblewrap and socat, which the
environment image does not bundle. Bubblewrap also needs namespaces that
Docker's default profile blocks. Claude Code ordinarily falls back to running
Bash outside its own sandbox if that sandbox is unavailable. Set
`sandbox.failIfUnavailable` in Claude Code's settings to require a working
sandbox. See [Claude Code's Bash sandbox setup](https://code.claude.com/docs/en/sandbox-setup).

## Docker commands in an environment

Use `LUNA_DOCKER_ENVIRONMENT_ID` in a script or project instructions to
recognize an environment shell. It holds the environment's ID in Claude Code
and Codex chats, quick chats, helpers, and environment terminals. Luna leaves
it unset on This PC.

Guest bind sources must be under the **projects** folder. For tools that
create temporary directories and bind mount them, create a directory under
projects and point `TMPDIR` there before running the tool.

New environments get a filtered Docker socket. For a risky operation
you may see **Review held Docker request**. Check the environment, image,
command and requested access. The window shows how long the question has
been open and whether the command is still waiting. You have ten minutes.
**Allow once** sends that request if the command is waiting. If the
command ended, approval lets the same user retry the identical request
once within ten minutes. Python and Testcontainers clients may receive
instructions to retry while the question is open. Changing the command
can trigger another question. Denying, closing the dialog, losing the Luna
connection or letting the question expire grants nothing.

Under **Settings → Environments**, each environment starts with an empty
**Host-read folders** list. Containers started from that environment can
mount a listed folder or its contents read-only without asking you to
approve the mount. The grant creates no mount in the environment itself,
so a chat there cannot open the Windows path. If your Docker Desktop
setup limits file sharing, allow the folder in Docker Desktop too.
[Docker Desktop file sharing](https://docs.docker.com/desktop/settings-and-maintenance/settings/#file-sharing)

To give a chat a file, copy it in Explorer and paste it into the chat, or
drop it onto the chat's terminal. Luna copies the file into the environment
and pastes its Linux path. See [The terminal](window.md#the-terminal) for
transfer limits. You can also run `docker cp` from This PC. For example,
`docker cp .\notes.txt work-luna:/home/agent/projects/` copies a file into
the projects folder. Substitute your environment's container name or ID
from Docker Desktop. [Docker copy reference](https://docs.docker.com/reference/cli/docker/container/cp/)

Other verified Windows binds open **Review held Docker request** with
the real path. Use **Remember for this environment** to allow the request
and add the listed folders.
For a file the dialog shows its containing folder before you approve.
Read-write binds require a one-time approval each time.

Drive roots, your Windows profile, Luna's data directory, and known CLI
account folders, including the test build's accounts, are always refused.
A mount also fails if it would expose any of those locations or if Luna
cannot verify the source. A writable bind cannot overlap another host bind
in this Luna installation's environments on the same engine. Luna rechecks
host bind sources on Docker start and restart requests. If a source changed
or the container predates host bind identity checks, recreate it. A direct file
bind is refused if the file has multiple hard links. A granted project
folder can still expose credentials such as its `.env` file and the
contents of existing hard links inside it. Removing a folder from the list
affects new requests. Remove existing containers to end their access.

An environment's container can join a user-defined This PC bridge when
you select **Allow and save network access** in **Review held Docker
request**. This applies when creating a container with that network or
running `docker network connect` using its known name or ID. Every
container on that network can reach the joined container, and it can
reach their services, including unpublished ones. If two environments
have grants for the same network, their joined containers can reach each
other through it. The review shows the names and images of containers
Luna could verify on the network. Allowing the join also approves any
other risks listed in that request once.

A joining container's name and hostname must both start with the
registered environment name followed by a hyphen and fit in a DNS label
of at most 63 characters. Use a short environment name for network joins
and avoid the reserved `luna-env` and `luna-seed` prefixes. Luna uses the
container name when a direct join at create omits a hostname.

For `external: true`, get the grant before starting Compose. From an
environment named `work`, ask to join `pc-services` with a temporary
container. After approval, remove the temporary container. Its removal
keeps the network grant. Once `docker network ls` shows the granted bridge,
Compose can discover it.

```sh
docker create --name work-network-approval --network pc-services nginx:alpine
docker rm work-network-approval
```

Set a prefixed Compose project name in `compose.yaml` or pass
`-p work-project`. Use hyphens in service names because underscores in
the generated container name fail the hostname rule. Keep the
environment's own network in the service's network list if its services
should resolve each other by plain name.

```yaml
name: work-project
services:
  app:
    image: nginx:alpine
    networks: [default, pc]
networks:
  pc:
    name: pc-services
    external: true
```

Luna adds the `work-` prefix to aliases on the joined network that lack
it. Services can still reach each other by plain service name over the
environment's own network. Luna refuses the join if the name, hostname or
rewritten aliases clash with an existing container on the shared bridge.
A This PC container that takes a conflicting name later can still shadow
those DNS records. If you plan to use
`docker network connect` after create, set a prefixed hostname and drop
`NET_RAW` at create. Recreate containers configured to join before Luna
enforced these checks if Luna refuses their start. Luna also refuses a
start or restart request if a recorded network ID changed or disappeared.
Docker-managed restarts bypass that check.

**Approved network joins** in **Settings → Environments** lists the
grants. A grant belongs to one environment and one Docker network ID.
If This PC removes and recreates the network under the same name, the
next join requires approval. Granted networks appear in Docker list and
inspect with their configuration and only the environment's own endpoints.
**Revoke** blocks future create and connect requests for it and hides it
once the discovery snapshot refreshes or expires within a few seconds.
Containers already configured to use the network keep
that configuration, including stopped containers. Use `docker network
disconnect` to detach a container the environment owns.

The proxy handles Docker approvals. Luna adds no Docker hook
to Claude Code or Codex. Both CLIs keep their ordinary permissions.
Docker and Compose explain refusals in their output. Classic builds, image
loads and uploaded imports skip approval. Choose free output names. A
classic build can silently replace a shared base tag another client uses.

An image can be pulled by digest, such as `docker pull
cgr.dev/chainguard/minio:latest@sha256:<digest>` or a Compose `image:`
pinned that way. Docker stores it under the digest only and leaves the
tag in the name alone. You can run it, inspect it and build `FROM` it
with that same name. It is not the environment's own: `docker image rm`
or `docker tag` of the pinned name answers "not found". While an image is
pinned by digest, the environment cannot remove it even under a tag of
its own. Remove it from This PC. A digest must be `sha256:` followed by
64 lowercase hex digits. Registry names must be lowercase, IPv6 registry
addresses are not supported, and tags must start with a letter or digit.

`docker volume rm -f` succeeds if the volume is missing or outside the
environment. Removing an environment volume that is in use still fails.
On a Swarm manager, the filtered socket refuses to delete owned volumes
or prune volumes.

Use `docker run --network container:<name-or-id>` or Compose's
`network_mode: service:<name>` to share another container's network. The
target must already exist, belong to the same environment, and use a
network namespace other than the host's. The target must be running when
Docker starts the container that shares its network.

Docker publishes ports on host loopback by default. An empty or unspecified
host address such as `0.0.0.0` or `::` uses `127.0.0.1`, as does `-P`.
Publishing on a non-loopback address opens **Review held Docker request**.
Containers created before this policy keep their configured bindings on
restart. Recreate them to apply the new policy.

On Docker VMM, reach published services from the environment at
`host.docker.internal:<port>`. The guest's `127.0.0.1` belongs to the guest.
Access through `host.docker.internal` has yet to be verified on WSL 2.
For Testcontainers clients that default to the container's gateway for
mapped ports, set `TESTCONTAINERS_HOST_OVERRIDE=host.docker.internal` in
the environment running the tests. The override follows the upstream
guidance and has yet to be verified live in Luna.
[Testcontainers documentation](https://java.testcontainers.org/supported_docker_environment/continuous_integration/dind_patterns/)

A container the environment starts joins the environment's own network
unless you name another, and the guest is on that network too. To reach a
server the guest runs, such as a dev server, have it listen on `0.0.0.0`
rather than `127.0.0.1`, and address the guest by its hostname. Expand
it in the guest shell before you pass the URL on, as in
`http://$(hostname):5173`. `host.docker.internal` leads to This PC, not
to the guest. A browser container started this way can open or
screenshot the server. Mount a folder under /home/agent/projects into it,
for example `-v "$PWD":/work`, and save screenshots under that mount's
path in the container; the scratchpad under /tmp cannot be mounted. Pass
`--shm-size=1g` to `docker run` for Chromium instead of `--ipc=host`,
which is held for approval. This route was checked in an environment on
Docker VMM on 2026-12-19, with Playwright's screenshot of a server in the
guest; on WSL 2 it has yet to be.

`docker run -v <name>:/path` creates the named volume if it does not exist,
as Docker does elsewhere. Volume names are shared with This PC and other
environments, so a name already used there is refused: choose another.

A container can keep a folder in memory with `--tmpfs`, Compose's `tmpfs:`
or `--mount type=tmpfs`. Its size, inode count, mode and owner can be set,
along with `rw`, `ro`, `exec`, `noexec`, `nosuid` and `nodev`. Other options
are refused.

Docker and Compose can bind paths under /home/agent/projects, the starting
folder. Compose accepts relative paths within projects and absolute paths
under that folder. The rest of /home/agent is private. Other host paths
may require approval or be refused. A read-only socket still allows requests.
If Docker Desktop exposes TCP port 2375, turn off **Expose daemon on
tcp://localhost:2375** before starting an environment. This does not change
how sessions running on This PC use Docker.
