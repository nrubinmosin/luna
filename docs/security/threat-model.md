# Luna threat model

Scope: the Luna desktop app as built from this repository (the Rust app in
`src-tauri/src`, its native window in `src-tauri/crates/window`). Line
references are to the tree this document is committed with; commits are those
of the phase 1 security work on `refactor/phase-1`. Method: data-flow diagram,
trust boundaries, STRIDE per boundary, then the status of every finding and
what is accepted.

What Luna answers for, and what it does not
([ADR-0030](../adr/0030-scope-of-0-20.md), amendment of 2026-11-20): Luna is a
runtime for the CLIs that imposes as little of its own as it can, plus the
conveniences around them (the three roles with Luna's tools, the library).
Its own surfaces are in scope: the hub's tokens and who it admits to which
tool, a session's reach over the sessions under it, Luna's files and their
ACLs, the link between the window and the core, the updater and the CLI
downloads. **The CLIs' own security is not**: their permission modes,
sandboxes and network are theirs, and Luna guarantees nothing about them. A
session runs in the mode it asked for, or, where nothing asked, in what its
CLI's own settings say. One thing about the modes is Luna's to answer for
([ADR-0046](../adr/0046-authority-is-one-bit.md)): through Luna's tools a
session that does not run unrestricted neither starts a helper that does nor
allows a helper's permission, unless the operator lets it. What was measured
of the CLIs is kept as observations in
[CLI compatibility](../cli-compatibility.md), not as Luna's claims.

## 1. System overview

Luna is a single-user desktop app that runs Claude Code and Codex CLI sessions
on the user's behalf. Two OS processes of the same executable cooperate:

- the **window process** draws the native window (`crates/window`) and
  answers its commands (`native.rs`), passing the sessions' on to the core;
- the **core process** owns every running session, the hook/MCP listener and
  the state that must outlive a window (`coreproc.rs`).

```mermaid
flowchart LR
  subgraph host["One OS user session"]
    W["Window process<br/>native window (crates/window),<br/>native.rs, corelink.rs"]
    C["Core process<br/>coreproc.rs, corecmd.rs, agents/"]
    H["Hub: loopback HTTP<br/>hub.rs (hooks, /mcp)"]
    S["CLI child processes<br/>claude / codex<br/>pty/, background/"]
    D[("Luna data dir<br/>core/ (core.json: pid, endpoint),<br/>hooks/, mcp/,<br/>settings, logs, agents.jsonl,<br/>managed CLI binaries")]
    A[("Account folders<br/>CLI credentials, settings,<br/>skills")]
    P[("Project folders<br/>and worktrees")]
  end
  GH["GitHub Releases<br/>latest.json + signed bundle"]
  API["Anthropic / OpenAI APIs"]
  VR["Vendor CLI releases<br/>downloads.claude.ai,<br/>github.com/openai/codex"]

  W -- "named pipe / Unix socket,<br/>peer attested by the OS,<br/>ipc.rs frames" --> C
  C -- "spawn argv + env, pty I/O" --> S
  S -- "hook POST (per-chat secret)<br/>MCP POST (bearer token)" --> H
  H --> C
  C -- "reads/writes" --> D
  C -- "library sync, OAuth refresh,<br/>trust + settings edits" --> A
  S -- "reads credentials" --> A
  S -- "reads/writes code" --> P
  C -- "reads: .git files, git check-ignore" --> P
  S -- "HTTPS" --> API
  W -- "HTTPS, minisign-verified" --> GH
  C -- "HTTPS; Claude Code: manifest signed by a pinned key,<br/>Codex: sha256 from the same origin,<br/>and on Windows the publisher's Authenticode<br/>cli.rs, claude/cli.rs, codex/cli.rs" --> VR
  C -- "install, then exec<br/>(the managed copy only)" --> D
```

## 2. Assets

| Asset | Where | Why it matters |
| --- | --- | --- |
| CLI credentials (OAuth tokens, API keys) | account folders, e.g. `.credentials.json` (`claude/oauth.rs`) | account takeover, spend |
| Access to the core's endpoint | a named pipe on Windows, a socket in `core/` elsewhere (`endpoint/`), named in `core/core.json`; no credential anywhere, the OS's word on the connecting process is the key ([ADR-0021](../adr/0021-core-endpoint-by-os-identity.md)) | full control of the core: spawn any session in any mode |
| Hub run key (256 bits, `hub.rs mint_key`) and the per-chat secrets derived from it (`hub.rs chat_secret`) | key in core memory only; a Claude Code chat's and a Codex chat's in its CLI's environment, `LUNA_HOOK_URL` (`claude/launch.rs` and `codex/launch.rs` `chat_args`), readable by every process the session runs, as `LUNA_MCP_TOKEN` is, never in a settings file, on its command line, in what Luna says it applied or in `luna.log`, and stripped from what a CLI inherits (`pty/spawn.rs` `INHERITED_SESSION_VARS`); its hooks post it to loopback alone (unless a settings `env` sets `LUNA_HOOK_URL` itself, where curl posts the bodies to that destination: R12), by the curl at an absolute path found at the launch (no project folder searched, as cmd would: on Windows System32's alone, elsewhere only PATH's absolute entries, with symlinks resolved to regular executable files). Writers of an absolute PATH entry or its resolved target are out of scope, as for git: they choose what the person's own shell runs. The core probes curl without inherited environment variables (only `SystemRoot` on Windows), so Luna session secrets and provider credentials do not reach the probe. Hooks use `-q` (no `.curlrc` adding a proxy or a trace) and `--noproxy "*"` (no inherited proxy variable taking the URL or the body off the machine) (`codex/hooks.rs` `command`, test `the_command_stays_on_loopback_quiet_and_names_the_variable_not_the_url`; a Claude Code chat's the same curl command with a zero exit, as exit 2 would block its prompt, and shell-level output suppression on Unix (`claude/launch.rs` `hook_command`). On Windows a deleted or killed curl can leave a shell diagnostic on stderr with exit 0. Claude Code 2.1.330 uses only stdout for model-facing success content); a helper gets none | forge that chat's hook events |
| Per-session MCP bearer tokens (160 bits, `agents/registry.rs`) | the `LUNA_MCP_TOKEN` environment of each tooled session (`codex/launch.rs:269`, `pty/start.rs:87`, `claude/launch.rs:103`); never on disk | act as that session through Luna's tools |
| Source code and git state of the user's projects | project folders, worktrees | integrity, confidentiality |
| The approved hooks: their versions and the index of approvals and ticks | `<data>/library-hooks/`, owner-only (`library/hooks/store.rs`) | a command that every session of the ticked accounts runs without asking |
| Prompts, transcripts, agent history | CLI transcript dirs; `agents.jsonl` (`agentlog.rs`) | may hold pasted secrets |
| Integrity of the Luna binary | install dir, updater | code execution as the user |
| Availability of the PC and sessions | `power/`, `agents/` kill/delete | lost work, forced shutdown |
| Docker environment identity and data | private host `docker-environments/registry.json` and the selected engine's named volume | starting foreign workloads or losing access to guest code, settings and accounts |
| Docker Desktop engine access | its host named pipe and guest Unix socket | control over engine workloads and host files shared with Docker |

## 3. Actors

| Actor | Capability assumed | Trusted? |
| --- | --- | --- |
| Local user | drives the UI, owns the OS account | yes |
| Agent session (CLI child) | runs as the user; may be prompt-injected by repository content, web pages, tool output or another session's text | partially: whatever its CLI's own mode or sandbox holds (the CLI's, not Luna's), and with Luna's tools by the trust contract below |
| Other process of the same OS user | can read the user's files and process environments, connect to loopback | no defense intended: same-uid is the OS trust boundary (R3) |
| Other local OS user (multi-user Unix, shared Windows host) | can connect to 127.0.0.1, can read what file modes or ACLs let them | no |
| Web page in a browser on the same machine | can send simple cross-origin requests to 127.0.0.1 | no |
| Network attacker | on-path for HTTPS; can host content agents fetch | no |
| Release-signing key holder | signs updates | yes (single maintainer key, R7) |
| CLI vendors' release infrastructure | publishes the Claude Code and Codex binaries Luna downloads | Claude Code: its release key, pinned in Luna, not the bucket that serves it. Codex: yes off Windows; on Windows its program files must also carry the publisher's Authenticode signature (F10) |
| Docker Desktop Linux engine | resolves local resource identities, reports mount and container configuration, starts containers | yes, its CLI comes from Program Files (B8) |
| Guest process or other Docker client | can use the engine socket or modify guest-writable volume contents | not trusted to tell the host what to execute, open or delete (B8) |

### Trust contract for Luna's tools

Enabling Luna's tools for a session grants it **orchestration authority over
the sessions under it**: what it spawns, it sends to, answers for, stops and
deletes, with the account and guide reads of section 5; a person's chat also
has the cross-chat, notification and power reach listed there. Luna does not
rank the CLIs' modes (the 2026-11-20 amendment of
[ADR-0030](../adr/0030-scope-of-0-20.md)). It tells one thing about them
([ADR-0046](../adr/0046-authority-is-one-bit.md)): whether a session runs
**unrestricted**, in Claude Code's `bypassPermissions` or in Codex's sandbox
`danger-full-access`, whatever its approval. Every other mode is held.
The code meets this contract within the limits in section 6.

- A helper it spawns runs in the mode the spawn names; where it names none,
  in what its CLI's own settings say for that account and folder, or in the
  CLI's Auto where they say nothing. It runs unrestricted, or in settings Luna
  cannot read, only if its parent runs unrestricted or the operator allows
  that spawn (`agents/authority.rs`). No helper is rooted in, inside or above Luna's
  data folder (`agents/admission.rs` `reaches_luna`), whatever its mode: that
  is Luna's own files.
- Every helper runs in the background, in the core. A chat the window runs is
  the person's own and never anyone's descendant (`ensure_*_session` registers
  it with no parent), so no agent interrupts, stops, deletes or approves for
  it. The one exception is an answer to a model's question in another of
  the person's chats, asked with `scope: "all"`: Luna presses the keys that
  answer that dialog, or, for a question with no dialog, types the answer as
  a message opened `[From session <id> via Luna]`; never a permission dialog
  or a CLI's own list (`agents/answer.rs` `answer_reach`, `answer_message`).
- A helper the person opens as a chat is handed over to them for good
  (`agents/handover.rs`): from one registry hold on, its former parent can no
  longer send to, read or wait on it as its own, stop or delete it, and is owed
  nothing by it; while it is being opened its parent can neither stop nor
  delete it. With `scope: "all"` it reaches it as any of the person's chats.
  A delete and an opening exclude each other per helper (`background::claim_delete`,
  `promoting`), and no turn starts under either, so a delete that checked
  ownership and idleness removes what it checked, and a removal
  that finds a taken-over chat refuses. A send whose text went in just before a
  handover registers no debt on the person's chat (`owe_from_at`, the handover
  count), and a notice's delivery and the handover of a session it tells of
  exclude each other (notifier `hand_off`), so a notice is either in before
  anything changes hands or not typed. A confirmation said twice hands over
  once. Waits re-check
  their `scope` on every look and before handing anything over, a `wait_many`
  returning a revoked session as `refused` with nothing of it; history stops at
  a link's current owner and at a run the log records as taken over. An opening
  survives a core restart held (`helpers.json`), the window settles it with
  retries, and one never settled goes back to the parent after 15 minutes with
  a notice; until then a pane cannot start a helper's id.
- `luna_session_answer` with `allow`, or an answer to a list the CLI holds its own
  screen on, works only on the caller's own helpers (and theirs). An `allow` of
  a permission counts from a caller that runs unrestricted; any other's goes
  to the operator, whose yes goes as far as the CLI takes an answer to that
  ask, which the dialog says (`agents/answer.rs` `may_allow`,
  `background/ask.rs` `reach`). A deny is free.
- Text a CLI reads as a command (`/` slash command, `!` shell mode) goes only
  into the caller's own helpers (and theirs), never into a person's chat or
  another's helper (`agents/admission.rs` `command_reach`).
- Stopping a turn (`luna_session_send` with `interrupt`) works only on the caller's own
  helpers and theirs, of either provider, as kill and delete do (F12).
- A helper, one spawned with tools (a lead) included, reaches only its own
  subtree: every tool refuses it `scope: "all"` and any session not under it,
  its parent and the person's chats among them, and it neither notifies the
  person nor sets the PC's power
  ([ADR-0025](../adr/0025-a-helper-reaches-only-its-own-subtree.md)). An
  injection into a helper stays in its tree.
- From a person's chat, reading and waiting on other sessions, and sending
  plain text to and answering a model's question in the person's other chats,
  stays open (R1), as that is how the person's chats hand work to one another,
  but only when the call says `scope: "all"`; text sent so, an answer
  typed in as a message included, arrives opened `[From session <id> via
  Luna]`, not as the user's own words.
- Text and answers go into a helper only from the sessions above it: its
  parent, a lead between, the chat at the top
  ([ADR-0028](../adr/0028-writes-into-a-helper-come-from-above.md)). Another
  chat, a sibling and that chat's helpers are refused, `scope: "all"` or not,
  and a helper with no chat above it takes no agent's writes; reading and
  waiting stay open.
- A helper reaches out of Luna only as far as its spawn asked: it gets Luna's
  MCP server only when spawned with `tools: true`, and starts without its
  account's MCP servers and connectors unless spawned with `connectors: true`;
  every helper always starts without memory, Claude Code's auto-memory and
  Codex's memories alike (F13; how far a Codex helper's run can be kept from
  its servers is section 6's).
- Every argument a tool is called with is checked against its schema before
  it runs: what it does not know or cannot take is refused, never passed over
  (F14).

## 4. Trust boundaries and STRIDE

### B1. Retired: the WebView page

Through 0.19 the window was a WebView, and B1 was the boundary between its
page and the window process: script in the page, the Tauri IPC commands it
called, the capabilities and the application manifest that held it to them
(F9), the plugin permissions, the link opener and the Content Security Policy
(H3). Release 0.20 replaced that window with a native one
([ADR-0030](../adr/0030-scope-of-0-20.md)), and all of it went with the page:
the window runs no page script. The terminal draws CLI output as text and
answers terminal queries back into that session. An explicit modified click
can open a local file, and the native viewer renders Markdown with its own
link and image policy. B2 covers that boundary and the window's other
commands. B5 covers the library editor's writes and the folder checks.
B1 is not reused.

### B2. Window process to core process (the core's endpoint, `endpoint/`, `ipc.rs`), and the window's own commands (`native.rs`)

Incident timing uses the admitted `write_session` send and its session's
output stream. Matching builds can correlate the numeric send ID with
optional, bounded timing metadata. A malformed timing value is discarded
while valid output bytes still reach the pane. The existing guest event
allowlist and frame bounds apply. New `DIAG` lines use fixed activity and
error kinds, counters and durations. Key text, output, error text,
attachment paths and names, and settings keys stay outside the new
incident records.

`project_folder_create` uses the Call lane and requires the matching
guest UI handshake. It has no MCP entry. A bounded absolute parent
path and directory identity come from the folder browser. The core
admits creation only in the projects mount and walks each component
through held directories without following links. It checks the
parent identity and creates one new component with `mkdirat`, which
refuses an occupied name. Renaming a held parent within the mount does
not redirect the write. A post-create identity check catches a moved
parent before the window uses the returned success. The admitted
same-user peer limit in R3 also applies to the guest UI role.

The Library editor and shared settings bind to This PC. The guest UI Call
lane admits `library_folder_overview`, `library_set_folder`,
`library_set_folder_skill`, and `library_widen_folder` for its own folder choices.
`library_move_folder_rules` carries confirmed skill renames to a guest
without changing its account rules.
Only the selected target's captured attachment can receive its folder writes.
The relay checks a bounded, typed overview or widen reply, including the
shape of guest folder paths. A stale attachment cannot use a delayed reply
or picker choice. Guest replies are displayed as text and guest paths
stay on the guest. The desktop and guest command allowlists keep shared
Library writes on This PC. Guest sessions use their local MCP tools to
read or propose changes. The separate control link stages proposals for
Review under B10, where the native window owns the decision. Where an item
runs (`library_set_runs_on`) is one of the shared writes a guest refuses.

The Windows test build's opt-in background ProviderProbe exposes one
operator sign-in prompt at a time in a private local directory. Only the
test driver can request it, for the focused, identity-bound login of a
named disposable account on the expected guest. The test parser bounds
OSC payloads at 64 KiB, retains the latest challenge across redraws and
stops before submitting a reply. It reports overflow after 128 KiB of PTY
output without a challenge. The app
checks Claude's exact HTTPS origin and authorize path on the OSC 8
destination or Codex's device page and code. It keeps prompt text out
of the driver and log, creates
`out.txt` exclusively and accepts one bounded, private, single-line
`in.txt` for the same Claude challenge (`native/probe.rs`,
`term/probe.rs`). No endpoint or MCP command exposes these operations.
The operator must verify the provider and intended guest. Same-user
processes can read the handoff and a killed harness can leave files
behind. See [the probe procedure](../testing.md#background-probe-on-windows).

Account, Library and CLI management, including settings reads and writes, are
available to admitted same-user peers. They use the Call lane only. Requests
are bounded by the endpoint frame limit and deserialized in `corecmd.rs`.
The endpoint has no unbound `library_write` or `delete_account` command.
Settings editor text has a separate decoded 4 MiB limit. Account arguments
are checked against the receiving core's listed accounts or bound to the
named account and its held identity by the operation. Desktop launchers and
the private window drafts are not endpoint commands. MCP reaches none of
these commands. A person's chat on This PC reads Luna's own settings through
`luna_settings_get` (B3, section 5), never an account's settings file, a hook
or a sign-in, and changes a few of them through `luna_setting_set`, never so
that a session gains by it without the person's click. The lane, malformed argument and path refusal
tests cover both the old and new names.

[ADR-0040](../adr/0040-one-window-for-all-targets.md) describes simultaneous
links. Throughout this model **planned** rows describe controls still to
come. The Library panel uses This PC. A guest launch receipt cannot
select an entry there. Guest processes still use their own local socket.

The window keeps its native link and a separate UI link to each running
environment. The receiving link chooses the destination model.
The Call-only `coordinate_environment` protocol operation requires an
admitted `ui` peer with matching version and fingerprint on a supported
native core. The window checks both fields too. As with other B2 commands,
an admitted local peer can claim that role and build. The endpoint
refuses stop-only and guest UI connections. The core parses a closed
operation enum, checks the build gate and looks up target IDs in its
registry. Neither generic window dispatch nor MCP exposes the operation.
B8 covers the receipt and confirmation checks.

The coordinator exposes an in-memory work snapshot and cancellation of an
active Create download through the same Call-only operation and matching
native UI admission. Cancellation names a core-issued serial on the
current connection. The core checks that the serial belongs to a Create
still pulling its image. It can stop only that operation's bounded Docker
child, before any provisioning writes. The snapshot contains environment
names, phases and command outcomes. It carries no process handles,
credentials or Docker arguments and has no MCP entry.
The same native admission lets the window acknowledge a settled work serial.
Acknowledgment only records whether the outcome has been presented.

The window's `environment_open_terminal` command has no endpoint or MCP
entry. The native command accepts only the registry ID, full container ID
and coordinator revision. The driver checks the committed running receipt,
engine and pinned volumes again, and checks the receipt under the relay
gate before launch. The Docker executable, config and engine come from the
driver. Arguments select a fixed non-root guest user, directory and shell.
Windows Terminal gets individual arguments, and paths with its action
separator use the direct console path. The launch uses no session secrets.
An allowlist of standard Windows system and profile directories supports the
Windows Terminal app alias. An early launcher error falls back to a console.

Each guest host adapter refuses local file reads, local openers,
native pickers, app updates and power actions before calling a desktop
handler. Guest output does not share the native output sinks. The desktop
starts a file or image transfer only after a person's paste or drop into a
terminal pane. The window reads only the selected inputs and sends bytes over
that pane's existing guest UI attachment.
The host chooses this policy from the inspected attachment, not from an
event or a path sent by the guest. An old NVIDIA sync offer cannot turn
off the host's setting through a guest adapter.

| STRIDE | Guest UI attachment threat | Status |
| --- | --- | --- |
| S, E, I | A guest initiates a desktop clipboard or file read | The terminal's local paste and drop handlers are the entry points. The command is Call-only and direction remains window to guest. It requires a matching guest UI hello, and the core refuses it on ordinary and shutdown-only connections. MCP has no such tool. A same-UID guest process able to claim the guest UI role can store its own bytes in its guest. It gains no desktop read. |
| T, E, I | Guest output replaces the desktop clipboard or asks for its contents through OSC 52 | The focused environment pane grants one write for 250 ms on a reported selection release or on one press of a copy key after that release and before other local input. The copy keys are Ctrl+C in both CLIs and Ctrl+O in Codex. Ctrl+C is also the interrupt, so the press counts only by what Luna saw itself: a drag or multiple click reported from this pane. A press with none, a second press, a key repeat, and a press after other input or a loss of the keyboard reach the CLI and grant nothing. Such input is also any mouse button pressed or wheel turned anywhere in the window, and any motion with a button held since elsewhere, whether or not the CLI's mouse mode reports it: the pane hears them before the part of the window they are for, a board divider included (`a_gesture_elsewhere_in_the_window_takes_the_copy_keys_grant_back`). Motion of the pointer with no button held is not: it grants nothing and takes nothing back, since both CLIs ask for every motion and keep their selection under it (`osc_copy_ctrl_c_grants_once_and_only_straight_after_a_selection`). A drag that begins in the pane and ends outside it counts, reported to the CLI as ending at the last cell: a selection dragged past the edge is the person's own. The live sink carries unfinished escape framing across reattach and consumes the grant even for an invalid clipboard request. The worker checks attachment before opening the clipboard, then checks focus evidence, revocation and expiry at publication. This PC and replay output are ineligible, and queries receive no reply. See R17 for substitution, focus and relay races. |
| T, E | A reply inserts a false path or control sequence, or a stale action goes into a different chat | The window checks the request binding and every path against its expected chat, batch and sanitized filename. Its transfer belongs to the chat on the board and that live process generation through focus changes. The core publishes only the batch whose declared bytes arrived. The window sends the verified paths through the ordered input lane with the original generation, which the core checks at the PTY. No filename can supply a terminal control character. Provider image recognition is the CLI's. Tests reject a forged path, a traversal name and an old generation, and fence a late answer after reconnect. |
| T, I, D | A path redirects writes, an upload fills storage or failed chunks leave partial files | The core refuses link and mount traversal and creates private directories and files. It checks the original directory and file handles before and after a no-replace move, and records the directory inode in a private index before publication. Cleanup checks the inode and current home mount. The window verifies every returned path against the ticket and ordered sanitized names. One chunk per window transfer is outstanding, and one worker with a bounded queue isolates disk work from keystrokes. Begin has a deadline and rejects an unsafe destination before upload. Cancel, disconnect, expiry and startup sweep staging. Published copies in both layouts expire after five days. The core sweeps at startup and about hourly. It records pending short-batch removals before unlinking, and retains the record while the public root is unavailable. Legacy expiry deletes recognizable numbered files and leaves foreign files. The CLI's transcript can retain anything the CLI read. The 1 GiB and 1,024-batch quotas account for both layouts. Unreadable entries count at measured size, or zero when measurement fails. They cannot veto a paste or eviction of other batches and are logged once per scan. **Accepted residual:** expiry can remove a replacement put in Luna's private attachment storage by the same guest UID if the replacement has the legacy layout, reuses the recorded inode, or is empty and swapped in after the identity check. That process could itself delete what it placed there. Tests exercise replaced entries, device renumbering, interrupted removal, missing public storage, malformed records, quotas, expiry, cancellation and relay input during uploads. |

The host checks ownership against the registry and local engine before
starting the relay. The guest hello's environment ID, revision, platform,
flavor, version and fingerprint are consistency checks, not authorization.
The two sides refuse work on mismatch. The host can close and reap only
its own Docker CLI child. No reported guest PID reaches a host process
lookup, termination, or native installer hold.

The window accepts only typed terminal, helper, removal, CLI, account
health and Docker approval question events from a guest. It accepts a
question only for the receiving environment and stamps the relay revision
itself. An answer cannot go to a different or reconnected relay and never
runs the command on the host. Notifications, file opens, update events,
power events and lifecycle events are not accepted. The reader bounds the
frame, the event and terminal output sizes. The mailbox bounds queued
events by bytes and count, and checks their attachment again at delivery.
PTY sinks belong to their attachment. Replies must correspond to pending
requests, whose count is bounded and whose original transport is closed
on replacement. Native and guest dispatch do not fall back to each other's
connection. A window workflow keeps the attachment that supplied its
inputs through checks, writes, confirmations and delayed retries. An
explicit recovery can act on durable rows read from a new attachment,
but a delayed action cannot inherit that attachment. Account permission
and shared-settings controls use the attachment that supplied their rows.
An app update can stop or release only the core named by its confirmation,
even when that core reconnects. Only This PC may request or issue desktop
toasts. For a guest chat the window derives a waiting notice from its own
catalog and an admitted session poll. A guest `ui://notify` is refused.
The label comes from the registered target and grants no routing authority.
The Windows worker checks both desktop and source bindings before display.
Activation and delivery check that the target remains registered.
A click conveys only navigation to a chat still in that catalog, so
replacing the reader cannot redirect it to a different target. Sidebar Start uses the native coordinator's status,
revision and fingerprint after a workspace flush. A helper's request names
the incoming target and keeps that binding through a focus change. Checks cover wrong-version hello, a
stalled or dead relay, a queued request on an old attachment, forged
desktop events and reuse of a session ID in another workspace.

The Linux guest relay is a stdio transport for an already authorized
guest exec. It opens no listener and uses no discovery credential. Its
guest-local socket is held to the same server PID check as the native window
(`corelink::connect_verified`). Before connecting, the relay validates the
endpoint name and matches the live process's kernel boot ID and start ticks
against private, bounded discovery. Readable evidence of a reused PID
counts as stale even if signaling that process would be refused. A missing
or unreadable live identity or a wrong server PID sends no bytes and does
not trigger a replacement. A stale record or no record allows
a seeded start under the singleton lock through the coordinator's
`relay-seeded` (B10). In a guest volume, `relay`, `relay-ui` and
`relay-control` are attach-only. The server checks the connecting
process's OS facts before reading the hello. That process is the
relay, not the host client. A process confined inside the guest does not
become less confined by invoking the relay directly. An actor already able
to launch an admitted guest exec with its own stdio can speak the core
protocol through the relay, just as an admitted local peer can (R3). Host-side
selection and handling of guest data are outside this entry point.

The host provisioner (B8) chooses the installed relay path from the
volume and checks the engine and container first. Its probe keeps relay
stdin open until one bounded Welcome arrives. It does not process guest
events or dispatch any other request.

The core's existing first-frame bound and admission deadline still apply.
The relay adds bounded startup and first-response deadlines and fixed-size
buffers in both directions. It refuses an invalid first response header
without writing any of it. On EOF it drains readable bytes in both
directions with a deadline and checks for unfinished frame boundaries,
even when only one side closed. A failed write stops reads only in that
direction and reports the error after draining the other direction within
the same deadline. An unfinished drain or incomplete frame reports
truncation on stderr and exits unsuccessfully. Tests cover invalid
discovery and endpoint names, missing
identity, PID reuse across UIDs, wrong server PID, invalid and partial
hello headers, and drain success and truncation under backpressure. The
Linux process test holds two contenders before startup, checks one core
and EOF on both detached stdout pipes, and reattaches to the same live
session.

The pane header's `pane_repository` and `open_pane_folder` are window-owned
calls (`native/pane_folder.rs`). A call supplies a chat ID. The host resolves
the saved launch folder and any CLI-reported worktree from that chat's
launch record. Unknown IDs and path arguments are refused. The host uses
a reported worktree only after verifying its registration to the saved
folder's own repository under B5's local-drive and link policy. The lookup
returns the display label, launch path and worktree flag. The window keeps
at most two lookups in flight, including across board switches.
Opening repeats the resolution and the derived path check and passes a
directory to the desktop file manager as one path. The host returns the
resolved description so the tooltip can show the same target. A user-selected saved
folder can be opened as chosen. The file manager opens by pathname after
the check, so a process able to replace a component can race that open
(B5). These calls are outside the core and MCP command sets.

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, E | A guest claims This PC authority while the native link is also live | **Mitigated.** The inspected UI link supplies the origin. Guest routing labels are refused. Desktop commands and notifications remain restricted to This PC. The focused board never determines a frame's authority. |
| S, T, I | Identical account or session IDs, delayed events or consent cross targets or survive reconnect | **Mitigated.** Pending requests stay on their original connection. Mixed-board places, focus requests, terminal caches, PTY routes, helper openings and usage generations include the target. Guest layouts can supply only IDs in their own catalog. A malformed guest place never falls back to a local chat. Missing guest models block New chat and Accounts. The Accounts selector replaces the panel entity. Rename questions retain the selected and native bindings, delete and editor requests retain the selected binding. `account_selectors` and `move_account_selectors` use the Call lane only on This PC. The guest route and guest dispatch reject these commands. Tests include `a_selector_answer_cannot_follow_either_link_to_a_replacement` and `guest_account_editor_and_delete_do_not_follow_a_switch`. A pending quick chat keeps the target that checked trust. Switching New chat targets replaces the dialog entity and all consent. Only This PC receives Start after checking a fresh receipt. Tests include `changing_target_discards_consent_models_and_late_answers_even_on_a_round_trip` and `closing_before_a_fresh_receipt_cancels_the_start`. Keyboard input requires the active place, including after a late import moves a peek. An unreadable guest list cannot authorize pruning or complete migration. Regression tests include `cold_guest_pane_cannot_type_into_the_visible_native_terminal`, `late_guest_merge_keeps_the_peek_and_its_keyboard_on_the_same_chat`, `quick_fallback_keeps_the_catalog_that_checked_trust`, `mixed_board_keeps_colliding_terminals_separate_through_loss_and_removal` and `damaged_slots_do_not_discard_neighbors_or_route_a_guest_as_local`. Calls and events check the attachment generation, process incarnation and connection revision. Each target has separate workspace models and polling. Guest bindings include the coordinator incarnation and target generation. A new coordinator can reconcile a healthy UI reader without transferring old consent. At delivery, queued events take the current coordinator stamp only on the same guest reader. Replaced readers lose their events. PTY generations and offsets remain in force. Helpers' requests already in the dialog layer, picker results and consent keep their original binding. A lost removal reply keeps writes frozen until a fresh registry snapshot confirms the outcome. |
| T, I, E | A source environment substitutes a setting or gets a command or policy installed on This PC without consent | **Mitigated.** The window binds both attachments and account directory identities. The guest relay checks reply shapes against the operation. The window classifies the inventory and parses the exact selected payload locally. It requests the destination values by selected key and revision, then classifies those values under the same policy. The destination receives the payload only after confirmation and checks the manifest, portability, protected fields, inbound secret policy and revision before writing. Guest-to-PC review shows the whole new key and value, except for a fixed list of plain scalar credentials. Other suspected secrets are refused in that direction. Credential-like keys are refused in every direction and stay out of select, current and apply requests. In other directions, suspected secret values stay hidden whole and start unchecked. The preview bounds rows and values, escapes invisible Unicode classes, and shows an ASCII spelling for executable or unknown settings containing non-ASCII text. Secret and path recognition is heuristic. The initial guest inventory describes what the guest claims to have, and a guest controls what it does with a confirmed write sent to its own core. The same-user endpoint and external edits retain the limits of B2 and B5. Payloads and raw parse errors stay out of logs, drafts and notices. No MCP authorization row changes. |
| D | One guest exhausts the window queue | **Mitigated.** The mailbox serves ready links in turn. This PC has an independent 256 events and 4 MiB. Guests share 1,024 events and 16 MiB, capped at 256 events and 4 MiB each. Each target can queue up to 16 requests of helpers. Event overflow clears only the requesting reader’s queue before resync. Output is limited to 256 MiB and 65,536 pieces per target through parsing, including across reconnects. Together guests can hold at most 1 GiB and 262,144 pieces. Neither guest aggregate includes This PC. Excess output is dropped and counted by the pane. Host link state bypasses the budget. Each guest catalog can produce at most one waiting toast per 30 seconds across reconnects. Chat names in these notices are stripped of control characters and limited to 80 characters. The three-link workspace test checks isolation during overflow and recovery. |
| S, E | Any local process opens the core's endpoint and drives it | mitigated ([ADR-0021](../adr/0021-core-endpoint-by-os-identity.md)): no secret; the endpoint lets in only this user's unconfined processes. Windows: a named pipe whose protected DACL names the user and SYSTEM (and Administrators, below), with a medium no-read-up, no-write-up label, remote clients rejected (`endpoint/win.rs` `pipe_sddl`, `Listener::instance`). Unix: a socket in `core/` (`0700`), itself `0600` (`endpoint/unix.rs`). Before anything is read the core reads who connected (`peer/`, `coreproc.rs` `serve`) and refuses, fail closed, another user, and on Windows a token below the core's integrity; the refusal says nothing back and is logged with the pid, image and reason. Dispatch is an explicit allowlist (`corecmd::COMMANDS`). Tests: `peer/mod.rs` `another_user_is_refused_and_an_administrator_may_only_stop_it`, `peer/win.rs` `a_low_integrity_client_cannot_open_the_pipe`, `an_anonymous_client_is_refused` |
| S | A process takes the endpoint's name first, or serves it as well, and a window talks to it | mitigated: a fresh random name per core; on Windows the first instance is made with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a name already held is refused, and every later instance must read back the first one's DACL and label, so the core never joins a pipe of someone else's (`endpoint/win.rs` `Listener`); on Unix `bind` refuses a name with anything at it. The window checks that the endpoint's server is the pid `core.json` names before it sends a byte (`corelink.rs` `hello`), and opens the pipe at identification level, so a server that is not the core can act as nobody. Codex's Windows sandbox could not make an instance of the name (0.167.0, measured). Tests: `a_squatted_name_is_refused` (both), `an_endpoint_served_by_another_process_hears_nothing`, `names_are_fresh_and_nothing_else_is_opened` (a remote pipe or a path out of `core/` is never opened) |
| E, T | The window passes on a command the core does not take from it (the protocol's `shutdown`, a keystroke command as an answered call), or a path of a caller's making reaches a command | mitigated: the window's commands are calls inside the window process, made by its own code alone (`native.rs` `dispatch`): there is no page, IPC or script to make one. Of them, only the commands of `corecmd::COMMANDS` go to the core, each on its lane (`corelink.rs` `passes`); the core holds each frame to the same table: its endpoint takes a command only on its lane of `COMMANDS` (the protocol's `info` and `shutdown` as calls), so a call sent as a SEND frame is dropped with a log line, never run on the connection's reader thread, and a send-lane command or a name `COMMANDS` does not list sent as a request is answered with an error (`coreproc.rs` `off_lane`, in `requests` before anything but a stop-only peer's refusal, which comes first so such a peer learns nothing of the commands); a frame of a kind no client sends (`RES`, `EVENT`, any other) ends the connection unanswered (`frame_lane`); the log line names a command the core has, never a peer's other text; and `dispatch` refuses a name `COMMANDS` does not list. A peer gains no command by the lanes; the window's own run by name from `OWN` and `OWN_SENT` (`native.rs`, `native/panels.rs`, `native/dialogs.rs`), none of them a name of the core's. Every account path argument is an `AccountPath` and every folder path an `AbsPath` (`boundary.rs`: absolute, no `.` or `..` part, no device or verbatim prefix, no stream suffix), checked as the arguments are read, in the window's own commands as in the core's. An `AccountPath` (the commands that write account config, use credentials, set trust or may run a CLI on the account, such as `codex_models`, `codex_defaults`, `claude_models`, `claude_defaults`; and `saved_title`, read-only but read under the folder named, as `OrEmpty<AccountPath>`: an empty path answers no title, reading nothing) is a folder directly in a provider's folder under the accounts root, a valid account name, no trailing separator, neither it nor the provider's folder a link, junction or mount point, and resolving (`canonicalize`, handle-based on Windows) to that folder under the resolved root by the very name given, so `name.`, `name `, 8.3 and case spellings are refused. `sessions_meta` takes a list of chats and holds each entry's account path to the same check inside the function (`pty/probe.rs`, `AccountPath::try_from`, once a path a call), before anything under it is read: an entry refused answers no meta, nothing under its path read, and does not fail the others. **Residual**, what any same-user process the endpoint admits can do (section 6, R3): every command of `COMMANDS`, each on its lane, among them start a chat in any folder in any mode (`ensure_claude_session`, `ensure_codex_session`), type into any running session (`write_session`), stop, kill (`kill_session`; `kill_orphan`, held to the session's start: its generation and the core's random mark) or delete sessions and helpers, arm or disarm the PC's power-off (`arm_power_off`) and keep it awake, mark a folder trusted for a Claude Code account, or start a Codex chat with a `trustFolder`; say `role: "ui"` in its hello and be sent every event the core sends a window, every session's terminal output (`pty://output`) among them (`coreproc.rs` `serve`, `broadcast`); and ask the protocol's `shutdown`, refused only while an update's stop holds the core for another window (`agents::admit_shutdown`), which stops every session the core runs (`leave`, `wind_down`). The window's own commands (`OWN`, `OWN_SENT`) run in the window process and are not reachable through the endpoint. Tests: `corelink.rs` `the_window_passes_on_nothing_the_core_does_not_list`, `coreproc.rs` `each_command_is_taken_on_its_own_lane_alone`, `a_frame_on_the_wrong_lane_is_dropped_or_answered_with_why`, `a_frame_of_a_kind_no_client_sends_ends_the_connection`, `native.rs` `every_command_the_window_names_is_dispatched`, `corecmd.rs` `bad_paths_are_refused_before_anything_runs`, `every_listed_command_is_answered_and_nothing_else_is`, `boundary.rs`, `pty/probe.rs` `a_saved_title_is_not_looked_for_outside_lunas_accounts`, `a_chat_on_a_refused_account_is_not_looked_at_and_each_account_is_checked_once`. Moved in part from B1 with 0.20 (F9) |
| T | A peer has the core lift the freeze an update's stop of every session put on the chats' ties (`update_called_off`), so a save writes down what the stopping did: the turns it interrupted recorded as ended, which the next core then does not take up | mitigated: never takes effect while the sessions are still being stopped for the update: said then, it is kept and lifts the freeze only as `stop_all_sessions` returns (`agents/persist.rs` `call_off_update`, `UpdateStopping`); the window's own call comes only after that, as its install fails, or as it lets go of a stop it waited on (Call off, `STOP_LIMIT`): a call off read after a stop's request but run before that stop freezes (each request runs on a thread of its own) is counted, and the stop, stamped with the count as its request was read (coreproc.rs `requests`), is refused as it would freeze, so no freeze is left over an update the window let go (`freeze_for_update`). Nothing lifts it by the clock; besides the call-off, only a panic in the stop and a `ui` hello naming the core's own build (`Hello.fingerprint`) once the window process that asked for the stop is gone (`window_came`) lift it, never the freeze of the core's leaving or of a PC shutdown. Lifting it opens the start gate too (`starts.rs`), so helper turns and panes may start again. Residual: whoever calls it, or says such a hello (the window, or any same-user peer the endpoint admits), has the first save after the stop returns record the interrupted turns as ended, so a core the install starts does not resume them, and may have work start again while the install runs; that gives it nothing beyond what an admitted peer can do already (R3): every command of `corecmd::COMMANDS`, `kill_session`, `stop_all_sessions` and starting chats among them. Tests: `pty/control.rs` `an_update_called_off_while_its_sessions_are_stopped_waits_for_the_stop`, `agents/persist.rs` `an_update_called_off_during_its_stop_is_called_off_as_it_returns`, `a_call_off_that_beats_its_stop_to_the_freeze_refuses_that_stop`, `an_updates_stop_stands_until_a_window_of_this_build_comes_with_the_asker_gone` |
| I, T | The window's read-only view of a helper (`background_transcript`) names a file to read, or reads without bound | mitigated: the window names only the helper's id; the file is the one the helper's own record leads to (`background/rows.rs:468`, `background::transcript`), and a `file` the window passes back only says whether its cursor still applies. A look returns at most the newest 200 messages, each cut at 20,000 characters (`VIEW_MESSAGES`); the window draws it as text (`crates/window` `dialogs/helpers.rs`). The person's helper delete is held in the core too: a helper at work goes only with a yes of its own (`delete_by_user`, `agents/teardown.rs`); its folder is not looked at, as Luna removes no worktree since 0.20 (B5); from a chat's Delete dialog it is refused for a helper that hangs from another chat by then (`of_chat`). Tests: `the_view_of_a_helper_tails_its_conversation_read_only`, `the_persons_delete_spares_a_working_helper_unless_told` |
| I, E, T, D | Terminal text becomes a file path at the native window's host boundary | mitigated (`native/files.rs`, `crates/window/src/term/links.rs`). Hover parses terminal cells and touches no filesystem. Local file URIs have strictly checked components and the window wraps the escaped resolved target. A modified press and release on the same target runs one off-thread `read_text_file` call. The viewer shows the resulting text or read error. The same window-owned call serves an explicit click on a supported local Markdown link, outside the core and MCP command sets. The Markdown renderer disables raw HTML and image loading, replaces its URL launcher, and accepts only local file URIs and paths. It refuses network authorities, decoded separators, and a climb above the filesystem root. It strips fragments, resolves parent segments lexically within the root, and passes the normalized path to the held reader. The host refuses special namespaces, streams, parent traversal, UNC and nonfixed or mapped Windows drives. It suppresses Windows drive dialogs. On Unix it refuses known automount roots and refuses automount and network mounts where the filesystem type or flags identify them. Directory and regular-file lookups are relative to held folders, with symlinks and reparse points refused and Windows delete sharing enabled. The reader displays at most 2 MiB and can probe one extra byte through the checked handle to reject a file that grows during the read. It rejects NUL after recognizing UTF-16 BOMs and returns only to the window. The viewer polls modification time by looking up the admitted file name in the parent handle retained by the click-time read, without resolving the path again or reading content. Reload repeats the explicit click-time admission. `open_text_file_folder` checks the parent of the named file through the held directory walk on an explicit click, then passes that parent alone as a pathname to the desktop file manager. The file manager resolves the pathname again (B5). The window test `rendered_links_only_dispatch_left_clicks_and_rendering_fetches_no_images` checks the real Markdown click handler and spies on URL opens, file reads, and image fetches. Other tests cover no host calls on hover, click refusal, full escaped previews, literal and ambiguous URIs, misleading labels, invisible characters, wrapped viewport cuts and history eviction, name refusals and junctions, delete sharing, and text size and encodings. See R16 for the Windows drive-letter race. |
| T, I, E, D | A file link in an environment's pane, or the environment's answer to it, reaches This PC's files, programs or memory | mitigated (`corecmd/guest_file.rs`, `native.rs` `read_text_file`, `native/target.rs`, `crates/window/src/viewer.rs` `valid_guest_file`). The path goes only to the environment whose pane was clicked, on the link it has at the click, and a failure there is the answer: This PC's reader is never tried with it. Reload and a link in the text are clicks of their own: they take the link the same environment has by then, and are refused once the window shows another target. The window reads the path by Linux rules on every host, so no spelling of it becomes a drive, a share or a file of This PC, and a link in rendered Markdown resolves by the same rules within the same environment. `read_guest_text_file` and `guest_text_file_modified` take the Call lane, have no MCP entry, and need the matching guest UI handshake and a core with an environment volume, so the core of This PC refuses them. The guest uses the reader of the row above: a regular file reached through no link on a local filesystem, text only, 2 MiB. That is not a boundary inside the environment: the core reads what its user can, which the sessions there can read already, and the scope is not narrowed to `~/projects`. The core answers four of these calls at once, and one at a time for the same file and question. The window waits 15 seconds for a file and 5 for a check, asks again after a failed check at twice the interval each time, up to a minute, takes only the reader's own fields with a size within the limit, text no longer than that size can decode to in the encoding it names, a line count that fits the text, a time and a known encoding, and shortens an error to 512 characters. The text is displayed and never run: raw HTML, images and URL opening stay off as in the row above. Open folder and Open in editor are not offered for such a file, the viewer sends neither, and the host refuses both for an environment. A guest process of the same user can impersonate its core (B10, R3), so what the viewer shows is the environment's word for the file. **Accepted residual:** the filesystem is checked once the file is open, so an open that hangs (a share that stopped answering) keeps its thread and slot in the guest core until it returns or that core restarts. Its sessions go on, but an image update of that environment is refused as busy meanwhile. One file holds two slots at most; two such files hold all four, and the viewer then shows no file of that environment. Tests: `only_an_environments_window_asks_for_its_files`, `a_guest_file_is_read_with_the_viewers_limits`, `reads_beyond_the_cap_are_refused_until_one_ends`, `a_stuck_file_never_takes_every_slot`, `a_guest_check_that_fails_is_asked_again_ever_later`, `a_file_outlives_the_link_it_was_read_on`, `the_viewer_of_an_environment_reads_and_checks_over_its_own_link`, `an_answer_too_long_for_the_link_is_refused_in_words`, `guest_files_are_read_only_over_the_bound_relay_and_not_for_ever`, `guest_paths_never_reach_local_openers`, `a_guest_file_has_the_shape_and_size_the_viewer_reads`, `terminal_file_links_follow_the_rules_of_the_machine_with_the_file`, `markdown_links_stay_on_the_machine_with_the_file`, `a_guest_files_links_and_actions_stay_in_the_guest`, `a_guest_file_shows_no_button_of_this_pc`, `a_guest_panes_file_links_are_read_by_the_guest` |
| I, E, T | The native window launches an operator-configured editor on an agent-chosen path | mitigated (`native/files.rs` `open_text_file_editor`, `native/files/editor.rs`). Only an explicit click calls this window-owned command: Open in editor, whose only input is the viewed absolute path, or the core banner's Open the file, whose path is Luna's own `settings.json` as the core names it (`settings/unread.rs` `settings_unread`). The host repeats the reader's local held walk through the regular file, refuses elevated launch, and takes the executable and extra arguments only from window preferences in a private file owned by the operator. The re-check carries R16's drive-letter race. Other settings can still be read from legacy files, but neither a load nor an unrelated save adopts an editor command from those files. The path is one final argument and leaves the working directory alone. On Windows, a blank or privately unreadable editor setting selects Notepad from System32. Windows resolves other bare names through PATH and PATHEXT and starts the editor suspended with breakaway required and resumes its primary thread only after confirming the process has left every job. The previous suspend count must be one, or Luna terminates the child and reports a startup error. Rust std escapes batch arguments for cmd.exe and returns a spawn error when it cannot. Luna refuses percent signs and carets in the resolved batch launcher pathname before handing it to the pinned standard library. Luna otherwise passes the argument vector to the OS process API and strips Luna environment variables and the inherited CLI session variables stripped at CLI launch. Unix uses posix_spawn with the resolved executable pathname to avoid execvp's shell fallback. The operator chooses what program processes the file and how it treats its arguments. An ANSI editor can best-fit map fullwidth quotes in a Unicode filename to ASCII quotes, changing how that editor parses the argument. The residual pathname race is in B5. Tests: `file_viewer_bounds_reads_and_preserves_non_utf8_bytes`, `file_viewer_refuses_devices_and_network_names`, `editor_argv_puts_file_last_as_one_argument`, `editor_windows_resolves_batch_and_preserves_its_file_argument`, `editor_windows_refused_job_never_runs_the_child`, `editor_windows_primary_thread_requires_one_suspension`, `editor_windows_refuses_percent_and_caret_in_batch_programs`, `editor_unix_returns_exec_format_error_without_a_shell`, `editor_setting_never_loads_from_or_preserves_a_shared_file`, `editor_button_defaults_on_windows_and_dispatches_only_on_click`, and `editor_opens_binary_from_both_actions_and_reports_host_refusal`. |
| I | `core.json` readable by another OS user | fixed (F4); it holds no credential anyway (pid, creation time, protocol, endpoint name; `ipc.rs` `Discovery`, test `discovery_carries_no_credential`) |
| S, E | A CLI session confined by its sandbox opens the core's endpoint and drives it | fixed (F3, ADR-0021). Windows: Codex's unelevated sandbox (0.167.0, `read-only` and `workspace-write`) is refused the pipe's open by its DACL, measured live; were a sandbox's token let through, the core reads the token the pipe was opened with (`ImpersonateNamedPipeClient`, identification level, reverted at once) and refuses it when it is restricted or an AppContainer (`peer/win.rs`; test `a_restricted_client_that_passes_the_dacl_is_refused_by_its_token`). Linux: the core refuses a peer in another user namespace than its own (bubblewrap, Codex's sandbox), with `no_new_privs` set where the core's is not (its seccomp filter, Landlock), or under a stricter seccomp state than the core's (a higher mode, or more filters: a lineage heuristic that catches filters added on top of the core's own chain, as a sandbox Luna launches has, and proves nothing between launch contexts), read from `SO_PEERCRED` and `/proc/<pid>`, with a pidfd (`SO_PEERPIDFD`) holding the pid, any failure to get one refusing but `ENOPROTOOPT` from a kernel before 6.5, where the pid alone is checked and a recycled pid is a residual (`peer/unix.rs`; tests `only_a_kernel_without_the_option_goes_on_without_a_pidfd`, `a_peer_reaped_before_it_is_read_is_refused`, `a_client_with_no_new_privs_is_refused`, `a_client_under_a_stricter_seccomp_than_the_cores_is_refused`, `a_client_in_another_user_namespace_is_refused`). A core started with `no_new_privs` (Flatpak, systemd's NoNewPrivileges, a container) cannot refuse for the bit, which a window started in the same context carries too: it still refuses another namespace or an added seccomp filter, but a client confined by Landlock alone in its own namespace under its seccomp state is let in, since the kernel shows no Landlock domain to procfs or any other process; the core says so once at its start (`peer::note_launch`; test `under_a_core_with_no_new_privs_a_namespace_or_seccomp_still_refuses_and_landlock_alone_does_not`). Live: `live.rs` `the_core_endpoint_refuses_a_sandboxed_codex_and_welcomes_a_plain_process`, `the_core_socket_refuses_a_sandboxed_codex_and_lets_a_plain_process_in`. One exception, for F11: a core run as administrator, which does no work, lets a plain lower-integrity client (not restricted, not an AppContainer) in to send `shutdown` and nothing else, so an ordinary window can stop it; an elevated administrator of another account may do the same (through 0.11 Administrators could read the token and do anything); a sandboxed client is refused there too (`peer/mod.rs` `verdict`, `coreproc.rs` `turned_away`). Residuals: a deputy, below; macOS Seatbelt is not seen at the socket (macOS not tried); on Linux, a client from another launch context with as many seccomp filters as the core or fewer is let in whatever its policy, if its user, user namespace and `no_new_privs` match the core's, and a window from a context with more filters than the core's (an allow-all filter included) is refused (ADR-0021; accepted while Linux is not a released platform) |
| S, E | A deputy: a plain process connects for a confined one | mitigated in part: the endpoint is no TCP port, so a loopback proxy or forwarder that happens to run reaches nothing. Against 0.11.0, measured on Windows with Codex 0.167.0: a client in `codex sandbox` (`read-only`, `workspace-write`) read the token and, through a plain loopback TCP forwarder, was welcomed and answered `info`, while its direct connection was refused. Residual: a relay written to open the pipe or the socket for someone else, run unconfined; COM, WMI and the task scheduler as brokers are untried |
| D | Connection floods, slow-loris hello, large first frame | fixed (H2): 32 connections at once before their hello, hello within 5 s and 4 KiB against one deadline, on the endpoint's own overlapped deadlines on Windows (`coreproc.rs` `STRANGERS`, `HELLO_DEADLINE`, `HELLO_MAX`; `admit.rs` `Deadline`); the rest are closed unread. Tests: `coreproc.rs` `a_silent_or_trickling_stranger_is_let_go_at_the_deadline`, `an_oversized_or_truncated_hello_is_refused`, `admit.rs` `a_trickling_peer_on_the_endpoint_is_cut_off_at_the_deadline` |
| T | A window of Luna 0.11 (protocol 1) meets a 0.12 core, or the reverse | the 0.12 window reads a `core.json` with a token as a protocol-1 core's and uses the token for a hello and, when the core has no session, a shutdown, nothing else; with sessions it shows the mismatch banner (`corelink/v1.rs`; test `a_protocol_1_core_hears_a_hello_and_a_shutdown_and_nothing_else`). A 0.11 window cannot read the new `core.json` and shows the core down until the newer core is stopped |

The account settings editor uses `native/panels.rs` to adapt Read, Check,
Format and Save to the core's Call lane and standard endpoint admission.
A same-user admitted peer can
make the same bounded save, consistent with R3. No MCP route exposes it.
The core bounds the decoded text to 4 MiB, checks the provider, account
name and folder identity, and reports syntax errors without excerpts.
See B5 for file access.

The list of an account's hooks adds three calls to the same lane,
`account_hooks`, `account_hook_effects` and `change_account_hook`, with the
same checks of provider, name and folder identity. The last writes a command that the CLI runs
later, which the settings editor's save already could, so an admitted peer
gains no reach (R3). No MCP tool calls any of them. A change names one of the
CLI's fixed files, an event Luna knows or the hook's own, and text of one line
within bounds. The core writes the text as a JSON or TOML string and reads the
result back, so it cannot become other settings (test
`text_of_a_hook_never_becomes_syntax`). Luna never runs a hook's command and
never writes Codex's approval of one. Codex keeps approvals and "off" by a
hook's place, so a removal could turn off a guard behind it. The core works out
those effects, and makes the change only if the person was told of the same
ones, each by name (tests
`a_change_tells_what_codex_does_to_the_hooks_that_take_other_places`,
`every_hook_that_changes_is_told_or_the_change_is_refused`). That includes a
new hook that runs without a review, since Codex still trusts its hash at that
place. A file
made to exhaust the core is refused by a count of its brackets before it is
parsed, for the sync warning too (test
`a_crowded_parent_or_child_is_not_parsed_for_the_sync_warning`), and rows, matcher hashing and key checks are bounded (test
`a_hostile_file_is_listed_and_changed_in_little_time`). A listing from a guest
core is held to its shape and bounds (`account_hooks.rs` `valid_listing`,
`valid_outlook`). The window escapes control and invisible characters in the
list and in questions. The form's fields hold the text as it is, for editing,
with the escaped text below a field that has such characters.

The Library's hooks ([ADR-0049](../adr/0049-shared-hooks-run-only-what-the-person-approved.md))
add twelve calls to that lane, `library_hooks` and `library_hook_*`. A core in an
environment refuses all of them, and the window sends none to one
(`corecmd.rs` `shared_account_command`). `library_hook_approve` carries the
form, the digest that `library_hook_view` answered, the interpreter's path and
what the view said of each account. The core works out all of it again and
refuses the yes where any differs. So the yes holds for just the bytes, the
program and the accounts it names, whatever changed since the view (tests
`a_yes_is_to_what_was_shown_and_nothing_else`,
`a_yes_and_a_deletion_name_every_account_they_reach`).
`library_hook_delete` is held to `library_hook_reach` in the same way. That a person saw
them is the window's to see to: **Let it run** opens at the script's end, and
keys typed for something else neither bring it there nor press it
(`dialogs/keys.rs`, B3). The core does not know whether a view was asked
for, and an admitted window can work out the digest itself. An account that is
not there cannot be ticked. `library_hook_accounts` can name an environment
instead of This PC: then it changes only which accounts of that one the hook is
ticked for, by names the environment itself told (B10). A yes and a deletion name
those accounts too, and are refused where they are others by then (test
`a_yes_or_a_deletion_that_another_environment_joined_is_refused`).
`library_hook_script` and `library_hook_share` read one
script of at most 64 KiB, a plain file on a local drive with no link on the
way, and answer its text to the window. An admitted peer of the same user can
approve a hook of its own, as it can write the account's file itself (R3).

Session Properties adds the read-only `session_properties` call to B2.
It takes a bounded Luna ID, resolves only known sessions, and supplies no
raw argv, credentials, or environment. Git HEAD is read through the
bounded, no-follow checkout marker reader. The reader checks ancestor
directories and then opens the marker by pathname. A same-user writer
that swaps an ancestor between those steps can redirect the read. The
returned value remains limited to a validated HEAD marker. The window-local
`open_session_folder` command takes a checked `AbsPath`, walks plain local
directories through held handles, and passes the validated path to
the platform file manager as one shell item on Windows or one argument
on macOS and Linux. As with other user-invoked file manager opens,
the final pathname is subject to replacement by a same-user writer.
Values are drawn as plain text in read-only inputs. Copy uses the redacted
record on the desktop clipboard when the person asks.
Launch model and effort values must match the launch account's catalog to
be shown verbatim. Other requested values show only their byte length, and
the command copy omits them. Provider-reported answer and reroute models
come from the provider's observation stream. The window preserves exact
Library entry names and the user's MCP server and plugin names where
shown. These config table keys are treated as labels. A secret put into a
name can be displayed or copied. Credential values and provider error
details remain subject to redaction.

The window's account settings draft commands stay in the window. This PC uses
`<data>/account-settings-draft.json` and each guest attachment uses its own
file named by the SHA-256 of the stable target ID. Each file is
read as a bounded private regular file and replaced with the private
writer. Automatic restoration binds the draft's original revision to
the same provider, account folder identity, and path. An explicit review
can display and copy the occupied slot even after its account goes away.
Discard is bound to the reviewed draft contents. Save still checks file
identity, revision, and syntax.
The draft may hold the config's secrets and is private like the file it copies.

Image maintenance adds a host-only Settings request tied to the native
connection revision, original container ID and the authenticated digest.
It is not a guest command, event, or MCP operation. The existing guest
peer check runs before the dedicated maintenance hello is read. An idle
maintenance request closes guest command admission, drains starts, and
holds the singleton until the container exits. The probe hello accepts
no session commands and restores no work. Progress is a host reply bound
to the originating target. A Welcome's session count does not authorize
container replacement.

### B3. Agent sessions to the hub (`hub.rs`, `mcp/`)

Docker approvals do not pass through the hub: the proxy asks through the
native link (B11).

| STRIDE | Threat | Status |
| --- | --- | --- |
| I, E | Aggregating the window extends an agent's authority across targets | **Planned invariant for simultaneous links.** Each core keeps its own hub, token registry, session lookup and dispatch. Even `scope: "all"` ends at that core. Neither the UI nor guest control forwards MCP requests to other targets. |
| I, E | A guest reads the native Library queue or an agent claims authority to decide returns | **Implemented.** Only tooled This PC sessions discover the two tools. The dispatcher checks the core volume independently of arguments and scope. No tool gets a review token. Native Review, its Accept all plan and acceptance, and the pending count remain on the coordinator's window connection even without Docker support. Guests cannot dispatch the coordinator's Library operations (`coordinator.rs` `allowed_on`, `native/environments.rs` `LIBRARY`). See section 5. |
| I, E | A session without Luna tools reads the Library, or a guest chooses a different proposal source | **Mitigated.** The MCP dispatcher checks session admission before arguments. List, get and propose use the calling core's Library. The schemas accept no source, target, submitting session or decision. The guest control connection supplies the target to the native inbox. See section 5 and B5. |
| I | A session reads how Luna is set: closed accounts, trusted folders, who gets which skill | bounded ([ADR-0050](../adr/0050-a-chat-gives-nothing-without-a-click.md)). `luna_settings_get` answers a person's chat on This PC alone (`persons_chat_only`; an environment has no such tool, `mcp/tools.rs` `NATIVE`), and only while Settings → Helpers lets it: `agentSettings`, on by default, read from the file on each call, so off holds at once for a chat that was offered the tool. A file that does not read refuses too. The rows hold names, folders, versions, the person's waiting texts and why a CLI's update failed, which can name a local path or an OS error; no account's settings file, hook, sign-in or key. The folders set as trusted for Codex, those an account's `.claude.json` marks as trusted and those with Library rules of their own are paths of the person's projects: a full answer has only the names to ask by, a row comes for its whole name alone and says what it lists, Claude Code's for one account in a request (`one_claude_account`), so that a chat that looks up something else is not handed them. An account closed to agents is not among those names and is refused, in the words for one there is not, before anything of it is read (`Around::now`), as `luna_account_get` refuses it. Such a list has at most 200 folders and none over 1,000 characters, a whole answer at most 30,000 bytes, which both CLIs take uncut, the rest as a count; a name with characters that do not show or turn the text around is spelled out (`legible`). Of an account's `.claude.json` only the names marked trusted leave it; nothing on them is opened, and a config that does not read is an error that quotes neither it nor its path. The account is found by its name among Luna's own and held to `AccountPath`. A field added to `Settings`, or to a struct in it that is this file's own (`settings.rs`) or `WaitingTexts`, does not compile until `mcp/settings.rs` says whether it is shown; an account's block record is left out whole. A file that does not read is told by its name, without the parser's words. The folders are Luna's own: the rows for accounts and Library items list the same folders as `luna_account_list` and `luna_library_list`, and no path comes from the caller. Residual: a chat can ask for one account after another; a session that can read this user's files reads `settings.json` and each `.claude.json` whatever the switch says, and one that can write them, or reaches the core's endpoint as this user, can turn the switch on (R3). Tests: `folders_are_given_only_by_their_whole_name`, `a_whole_answer_is_held_to_what_a_cli_takes`, `a_chat_reads_the_folders_one_claude_account_trusts`, `a_list_of_folders_is_held_to_a_size_and_says_what_it_leaves_out`, `the_switch_takes_the_tool_away_from_a_chat_that_has_it`, `settings_that_never_read_offer_no_tool`, `a_helper_reaches_only_its_own_subtree_in_every_tool`, `guest_never_sees_or_calls_incoming_tools`, `guest_cannot_call_either_library_tool_even_with_all_scope` |
| T, E | A session changes Luna's settings to widen what it or another session may do, or a misled chat does it for one | mitigated ([ADR-0050](../adr/0050-a-chat-gives-nothing-without-a-click.md)). `luna_setting_set` has the callers of `luna_settings_get` and its switch, and changes seven kinds of row; every other name is refused, the switch, trusted folders, hook trust, where an entry runs and instructions among them. The direction decides, never the caller or its mode: a higher helper limit, an account opened to agents, a skill in reach of one more account or role waits for the operator's yes in Luna's window, the harmless changes of its list with it (`mcp/settings/set.rs` `Change::gives`, `library/reach.rs` `moves`, `agents/operator.rs` `ask_for_settings`), so nothing taken away comes back without one. The request is Luna's words alone, with each name whole and in a box of its own, and no reason of the chat's; the accounts an environment has of its own are named there as the others of their provider. Its yes counts for the list as shown: under the lock the caller's token and standing, and that the call has not been given up on, are asked again, and what the changes come to is worked out once more. A chat has one such request up at a time; one whose value moves, whose chat goes or whose call is given up on is taken back, and no answer is a no. A list that comes up within half a minute of one withdrawn while it was being read says so and keeps its Allow closed for five seconds, so that a click on its way to the first does not allow the second (`dialogs/approval.rs` `ARM_AFTER`). Changes that were allowed and then refused are said to the person in the window, in fixed words. Name, value, the value the chat read and the direction are checked on the settings under their lock, and one that fails leaves all as they were. A list edited into the file by hand that Luna would not write is left to the person: what it gives now cannot be weighed. Each change is a line in `luna.log` with the chat and the value before. What only takes away shows nobody more while copies are still in the accounts: a copy the ledger notes is hidden from each session the settings do not give it to, whatever the removal waits for (`library/folders.rs` `hidden_here`), and a change that would push a skill a rule keeps out off Codex's 3 KB list is refused (`no_room_to_hide`). The core says that settings changed as soon as they are saved, and an open Library page takes no click from when that arrives until it has read again. **Residual:** a click on that page made before it arrives sends the page's whole old list for one skill, over the chat's change; it is the person's own, as they saw it. A chat's change is weighed against that list for This PC's accounts, not an environment's: there a skill may lose its place on it, which that core logs (`library.hidden-trimmed`). A copy hidden only because it waits to be taken out comes last on the list and may stay visible, to a Codex session that saw it before. Rows the person changes in the window are not weighed against Codex's list, which says there how many skills stay visible. A misled chat can take away at once: lower the limit, close accounts to agents, take skills out, let the PC sleep. That stops work and widens nothing. An unconfined session can write the settings file itself (R3). Tests: `what_gives_more_waits_for_a_click_on_the_whole_list`, `nothing_taken_away_at_once_comes_back_without_a_click`, `a_question_is_over_once_what_it_shows_is`, `a_yes_is_good_for_nothing_once_its_call_or_its_chat_is_gone`, `a_yes_does_not_reach_an_account_or_a_skill_that_came_or_went_meanwhile`, `an_accounts_name_is_shown_apart_from_the_words_beside_it`, `a_long_name_in_a_request_about_settings_is_there_whole`, `a_list_in_place_of_one_that_was_being_read_opens_its_allow_later`, `what_the_person_allowed_and_was_not_made_is_said_until_dismissed`, `a_library_changed_between_the_look_and_the_save_refuses_the_list`, `a_yes_to_one_list_is_none_to_another`, `a_chats_changes_to_the_settings_are_allowed_as_one_list`, `a_value_that_moved_changes_nothing_and_the_error_has_it_as_it_is`, `what_is_no_change_a_chat_may_ask_for_is_refused`, `a_list_that_needs_repair_is_not_a_chats_to_change`, `a_reach_widens_by_the_accounts_it_takes_in_and_not_by_its_entries`, `skills_for_no_account_wait_for_the_user_and_show_to_nobody`, `a_copy_that_waits_to_be_taken_out_is_hidden_from_whom_it_is_not_for`, `a_copy_that_could_not_be_taken_out_is_hidden`, `roles_that_would_overfill_codexs_hide_list_are_the_users_to_set` |
| S | A local process or web page posts forged hook events or MCP calls | mitigated: loopback only (`hub.rs:79`); every hook carries its chat's secret, in its URL's path or as a bearer token, none or a wrong one answered 403 (`hub.rs` `route`, F7); MCP needs a per-session bearer token, looked up by its SHA-256 (`agents/registry.rs`, H1); a browser cannot set `Authorization` cross-origin without a preflight the hub never answers |
| S | One session posts hook events as another chat | fixed (F7) |
| T, D | A hook a session posts with its own secret (a prompt-injected session reads it off its environment, `LUNA_HOOK_URL`, which its shell tools inherit) says its turn is over (`Stop`) while it works, so its lifecycle record reads ended and an armed power-off fires under it | **residual**, bounded: only that session's own record moves (F7); its registry saying busy keeps it active against the hook for as long as it says so (a Codex chat's hooks end no turn at all: its rollout does), and every hook moves the activity stamp, so the quiet window and the countdown must then pass whole with no session active; what its turns started is not looked at ([ADR-0044](../adr/0044-the-cli-says-what-holds-the-pc.md)), so nothing else contradicts a forged end; what a session fakes about itself cuts off only its own work. A forged `StopFailure` does the same, within the same bounds. Every other way a record can be wrong errs active: a state not read is `unknown`, which holds the PC and the rule ([ADR-0031](../adr/0031-one-lifecycle-record-per-session.md)) |
| E | Session A acts on session B through MCP | see the authorization matrix (section 5) |
| E, I | A prompt-injected helper (a lead with tools above all) reaches past its own subtree: types into the person's chats or its parent, reads another line's transcripts, notifies the person or arms a shutdown | fixed ([ADR-0025](../adr/0025-a-helper-reaches-only-its-own-subtree.md)): only a person's chat says `scope: "all"` (`scope_all_in`), a helper is refused every target outside its subtree (`beneath`, `ids_in_reach`), hears in a spawn's `sameFolder` of none past it (`count_neighbors`), and is refused the person's notifications and power (`persons_chat_only`). A helper is not offered those two tools or a `scope` argument either (`mcp/tools.rs` `tools_for`), which only spares its context: the refusals above are the check. Tests: `a_helper_reaches_only_its_own_subtree_in_every_tool` (the refusals, with the list it is offered), `a_lead_gets_no_persons_tool_and_no_scope`, `reaching_past_ones_own_takes_scope_all`, `lineage_and_reach` |
| I | What Luna writes to a file for one session (a long message, a helper's answer, what an answer has no room for) is read by another as a file | held by Luna's own rules, no OS boundary: each file goes to a folder of the session it is for (`agents/said.rs` `note_file`, `agents/delivery.rs` `notes_of`), a file to each where several are told, and a Claude Code chat or lead is let read that folder alone without being asked (`claude/launch.rs` `notes_rules`); any other session's is a file outside its folder to it, which its mode decides on. Whoever may read a session's messages (`authorize_view`) is given the words of one it was sent as a file, not the path (`agents/delivery.rs` `spilled`: only a message file in that session's own folder, whatever path the text names). What no session is to hear of goes to a folder that is nobody's, for the log to name. What stays open: a session that runs commands or reads files unasked reads these as any file of the user's, and Codex's sandboxes read the whole disk; and a Claude Code conversation begun before the last of the files straight in `<data>/agents/` was written, when there were no such folders, may read them all, whoever they were for, until the sweep has taken them, a week after each was written; one begun since may read none. Tests: `a_lead_reads_its_own_notes_and_no_other_lines`, `a_session_is_let_read_its_own_notes_and_what_is_left_of_the_old`, `what_two_are_told_of_is_a_file_to_each_in_its_own_folder` |
| T, E | A person's chat, prompt-injected or confused, steers another chat's helper: text or an answer lands in a session working under another parent's brief, constraints and account, which that parent neither sees nor hears of | fixed ([ADR-0028](../adr/0028-writes-into-a-helper-come-from-above.md)): `luna_session_send` and `luna_session_answer` into a session that is not a person's chat take the caller to be a strict ancestor of it, checked by one function (`write_reach`, `agents/registry.rs`) at the tool's gate (`in_scope`, `agents/registry.rs`, for the `send to` and `answer` verbs) and at the write (`authorize_send`, `agents/registry.rs`); a target that is a person's chat now is judged as one, whatever it was before; a helper with no chat above it takes no agent's writes; the dev caller keeps its standing for the person. A person's chat refused is told whose the helper is. A helper is told it is outside its subtree. Tests: `writes_into_a_helper_go_only_from_above_it`, `reaching_past_ones_own_takes_scope_all`, `another_chats_helper_is_written_into_only_from_above_it` (a model question and a permission, the ask still held), `an_interrupt_stops_only_the_callers_own`, `text_to_a_session_not_the_callers_says_whose_it_is` |
| E | A helper's token outlives its handover to the person: held by something it left behind, it acts as the person's chat | fixed (F17): the token is revoked as it changes hands (`agents/handover.rs` `change_hands`) and looked up again after a request's body is read (`hub.rs` `mcp_answer`); a call that runs on decides its rights by the token it came with, under the lock they are decided under (`registry::presenting`, `stands`), and a cancel reaches only the calls its own token made (`mcp::call_key`); the chat's pane gets a fresh one at its start (`registry::register`) |
| T, E | A parent (a person's chat or a lead) allows a helper's permission request it could not read: the command cut short with no mark (seen: a Bash command ending `…; do rm -f`, the `rm`'s target gone), padded so the notice's part hides what follows, or made by a native subagent of the helper whose call is in no transcript the parent reads | fixed (#74): `ask.detail` (`luna_session_get`) keeps the input's one field that says what the tool would do (a command, a path, a URL) whole up to 8 KB; past that it is cut on a character's boundary and ends `… [N more characters cut]`, for both CLIs (`Ask::permission`, `agents/ask.rs`). The notice line quotes 200 characters of it, each line's whitespace runs made one space and each line break shown as `⏎`, and marks a longer one `[shortened; luna_session_get's ask.detail has it whole]` or, past 8 KB, `has its first 8 KB, cut there with a mark` (`Ask::line`). `ask.source` names who made the call where Claude Code says so: the hook's `agent_id` / `agent_type` for a terminal, the stream message that made the call (by its `tool_use_id`) for a background helper (`background::events::made_calls`). A Codex terminal's approval is read from every row the dialog draws the command on, not the `$ ` row alone, anchored to the dialog (its option block, the `$ ` row under its heading), and says in the detail where the screen holds only part of the command (`codex_command_on`); it is the person's to answer, not a parent's (`presses_for`). `detailCut` (`luna_session_get`) counts what the 8 KB cap left out, so a whole command that itself ends in the cut's words is told from a cut one. Residual: past 8 KB the parent reads the head and the count only, and should refuse what it cannot read; the detail is one field, not the whole input (an `Edit`'s new text, a `Write`'s content, a `Task`'s prompt are not in it; the guide says so); the notice's collapsing covers whitespace, not invisible characters that are not whitespace (zero-width ones, a braille blank), so padding of those can push the end out of the 200 characters, but the line is marked shortened then and points to the detail; a Codex dialog laid out unlike the fixture's (a reason line between command and options) shows that line as part of the command; a background helper's call whose stream message has not been read yet names no source until it is; a Codex dialog is read as drawn, each row trimmed and wrapped rows apart by line breaks. Tests: `a_numbered_row_of_the_command_is_not_its_end`, `a_stale_dollar_row_above_the_dialog_is_not_the_command`, `a_codex_command_taller_than_the_screen_says_so`, `the_notice_shows_a_line_break_as_one`, `a_cut_detail_says_how_much_in_a_field`, `a_long_command_is_never_shown_cut_without_a_mark`, `multi_byte_text_at_the_cap`, `an_ask_names_who_in_the_session_made_the_call`, `a_codex_command_is_read_whole_off_its_rows`, `a_held_permission_names_the_subagent_that_made_the_call` |
| T, E | A misspelled or mistyped tool argument is passed over and the tool runs on a default that widens it (`read_only` for `readOnly`: a helper that writes) | fixed (F14): `arguments_fit` holds each call to its tool's schema before it runs (`mcp/args.rs:26`) |
| T | Request smuggling or parser confusion | mitigated (H2): head parsed by `httparse` in its strict default; body framed by `Content-Length` only, digits only, repeats equal; any `Transfer-Encoding` is answered 400 and closed (`hub.rs:297-312`) |
| D | Thread or memory exhaustion | fixed (H2): 64 connections still sending their head (16 KiB, 5 s), then separate lanes of 32 for hooks and 128 for MCP; bodies 64 KiB (hooks) or 4 MiB within 30 s; 503 past a cap, 413 past a body cap (`hub.rs:42-75`, `admit.rs`). Helper turns capped per line at the places the person sets (1 to 64, `agents/spawn/mod.rs:30`), checked where each is claimed (`background/places.rs`): a spawn past them is refused, any other turn waits queued for a place; Luna's own notices to a lead pass, so its helpers' answers cannot deadlock it; helpers between turns are not capped, each a registry entry with no CLI process |
| E, T | Luna's `settings.json` cannot be read from the core's start (cut short, broken by hand, a newer Luna's), and the defaults stand in for it: an agent spawns on an account the person closed to agents, past the helpers they allow, with skills kept from its role; the default folder's accounts are listed and changed | fixed: a process that has never read the file knows that (`settings/unread.rs`), and three gates stand on it: every start (`starts.rs` `refusal`), the accounts root and list (`accounts.rs`), every library write (`library/mod.rs` `lock_or`). A spawn is refused before an account is chosen (`agents/spawn/mod.rs`), and `luna_account_list` errs rather than list. A file that breaks or goes after a good read leaves what was read in force, and an environment is sent no defaults in its place (`settings.rs` `look`, `snapshot`). One that did not read and then goes is no first run: the defaults wait for the person's click in the window (`settings_defaults`, a window command no agent's tool reaches), refused while there is a file, and drawn away from where Open the file stood. A marker beside the file (`<data>/settings.unread`, private) tells the next core the same, so closing Luna, its idle exit or a reboot between does not end it; one that cannot be removed only asks again. The error an agent gets, also in `luna.log`, names the file and the parser's reason, which can quote a whole value that did not parse, such as a path; the settings hold no secret. **Residual**: a file no core ever saw broken that is missing as one starts is a first run, with the defaults and no click: one deleted or moved away whole, or broken and gone again with no core looking in between, or whose marker could not be written or went too. So whoever can delete the file and restart the core, already the person's own user, resets the limits. Tests: `the_next_core_knows_that_a_gone_file_was_never_read`, `a_good_read_ends_the_marker_and_a_later_break_leaves_one`, `a_marker_that_stays_asks_again_and_no_more`, `a_core_starts_with_its_settings`, `a_broken_file_that_goes_is_no_first_run`, `a_file_gone_after_a_read_leaves_what_was_read`, `a_link_to_no_file_is_no_first_run`, `an_environment_gets_no_defaults_for_unread_settings`, `unread_settings_refuse_a_spawn_and_list_no_account`, `unread_settings_refuse_a_chat_new_or_resumed`, `unread_settings_refuse_a_turn_and_keep_what_it_was_for`, `no_account_or_library_folder_is_taken_for_the_persons`, `a_file_never_read_is_unread_until_it_is_repaired`, `no_file_is_a_first_run` |
| R | Who did what through MCP | every tool call is logged with caller, target and selected steering arguments, never the `prompt` or `text` argument, and a search's `q` by its length alone (`mcp/dispatch.rs` `steering`); a call whose arguments do not fit is logged by the argument's name and what is wrong, never the value, and one of a tool there is not without the name it gave (`mcp/args.rs` `Misfit`; test `a_call_that_does_not_fit_is_logged_without_a_word_of_it`); up to 300 characters of any other failed call's error can appear, which may repeat a name or a path the call gave, with fixed words for those `luna_session_answer` errors that quote the command or the question a session waits on (`why_failed`, `agents::QUOTING`; test `an_answers_refusal_keeps_the_ask_out_of_the_log`); of a result, the line has numbers, ids and single words as they are and the length of any other text (`outcome_said`; test `a_results_field_is_logged_only_where_it_is_no_text`), and of a failed turn that a wait tells of its kind (`Call::failed_as`; test `a_wait_on_a_failed_turn_logs_its_kind_and_not_its_words`); spawns and exits go to `agents.jsonl` |

The window-owned `set_delegate_auto_compact_tokens` command is listed in
`native/panels.rs`. It accepts a `u32` and writes the bounded setting to
Luna's settings file through the existing settings writer. It accepts no path
and has no core endpoint or MCP route.

The MCP request path also records the last authentication time in the
current session entry. It rechecks the bearer and records the time under
the same registry lock after reading the body. Registering a new token or
handing over a helper clears the old time. The MCP authorization matrix
continues to use the existing token, caller, and subtree checks.

### B4. Core to CLI child processes (`pty/`, `background/`)

A provisioned Linux guest sets the Docker environment identity on core
startup. The core refuses to start with only part of an environment's setup:
its identity, its volumes and the filtered socket come together or not at all
(`environments/mod.rs` `check_core_setup`, tested by
`a_core_in_a_badly_set_up_environment_refuses_to_start`). It strips the
startup markers before launching a CLI and adds no Docker hook for either
provider.

Model lookups requested over the endpoint use the same managed binaries and
validated account paths as the window's launch flow. Sign-in still starts
through the PTY, with the account path and the identity of a newly created
account checked by the core.

The layout 3 image places system commands before home-volume bin directories
on PATH. Mise shims and home bin directories precede the bundled languages.
The guest core gets that order directly from Docker and passes it to Claude
Code and Codex chats and helpers. Debian's login profile restores the same
default for tool shells. The core uses the image's absolute Git and hook
curl paths, and CLI launches use held managed executables. The image test puts writable copies of Git, curl and
Docker in every home bin directory and checks that the image copies still
resolve.

The native core launcher removes both guest startup markers. On Windows,
where no guest core starts, the desktop shell token path removes
the guest volume marker from the merged profile environment.
Only the process that holds the core singleton lock starts CLI refresh and
account settings sync. Relaying or reattaching cannot start another pass.

The Codex preflight uses a fixed image command to check namespace availability.
Where namespaces are denied it refuses known sandboxed modes. Unknown
Codex-owned modes proceed with the original launch arguments. The window's
explicit retry changes the saved chat through the existing start path.

Guest core startup from `relay.rs` uses the running executable and fixed
arguments, with no shell or privilege change. It strips inherited session
variables and separates the core process group. A seeded launch uses
a private socket on stdin to exchange the envelope and acknowledgment
(B10). Probe stdin and all core stdout and stderr go to the null device.
The relay does not hold a session job, transfer
CLI credentials, or change either provider's launch rules. Losing the relay
does not stop the core or its sessions.

For a provisioned container, B8 fixes the user, group and capabilities.
The relay passes the driver identity marker to its core, and both
providers' CLI launches strip it. It is not a token or an IPC credential.

The test flavor alone accepts `luna-test-fake-cli.json` under the executable's
own accounts tree, provisioned explicitly by `luna-test-fake-root`. A
different core data directory, any custom accounts root, or a linked
ancestor cannot be used for fake selection. Parent and child derive the
same root from the executable's location. A Windows core copy must be
under the launcher's exact `core/<copy key>` directory. With environments
enabled the key includes the release version. A different build directory
is refused (`mismatched_core_data_dir_cannot_nominate_a_fake_root`).
The harness must create the
account directory and record its filesystem identity outside the account
tree. It refuses to adopt existing folders and refuses both providers'
credential filenames without reading their content. The marker names a
fixed provider and scenario, never an executable or arguments. The fake
retains the normal launcher, elevation check, environment and arguments.
Interactive launches, helpers and
model probes use the same test-only selector. The child checks the account
again before opening its transcript or registry (B5), and refuses linked
account roots, provider folders, accounts and transcript directories. The
marker and those checks are for disposable test data, not protection against
a concurrent same-user replacement of the tree. On Unix the recorded
identity is the device and inode, which a filesystem may reuse after a
deletion: a recreated directory holding a copied marker and no credential
file could then qualify. That is accepted, since such a directory holds no
credentials. Release binaries contain neither the selector nor the fake
entry point.

The fake's status hook and MCP call use only the session's configured Luna
loopback endpoints and existing session credentials (B3). It does not execute
project hook commands, log credentials or grant any new MCP reach. The smoke
checks the authenticated caller, rejects another live chat's token despite
that token's visibility into the requested listing, and checks HTTP 401
for an unknown token. It observes hook delivery after the hub authenticates
the chat and checks refusal of a corrupted secret. The status hook's
fail-open continuation is not evidence that the hub received it.
An explicit offline request stops managed downloads even if the provision
fails validation. Such a failure refuses launch visibly instead of trying an
installed provider CLI. This behavior is test-flavor only (B7).

Provider account admission uses structured Claude Code evidence from the
bound session's transcript or assistant stream. A hook alone cannot change
account admission. An OAuth hold is recorded only after matching the account
folder and credentials against those used for the refresh request.
The stored reason is an allowlisted code and timestamp
keyed to the launch's account folder identity. The window and MCP receive a
fixed reason and time through existing account listings. Transcript text,
verification URLs and organization identifiers are excluded. An actor who
can write a CLI's transcript can affect admission on that account, within the
account-folder trust boundary (B5).

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, I | A sign-in pane uses another target's account or sends the user to a callback on the wrong host | **Mitigated.** The selected link owns the login PTY and account directory. Cleanup keys include the target and session ID. Switching or losing the target closes the login view. The guest core tags login PTYs with the admitting UI socket. Disconnect stops its logins, including starts racing registration. A stale connection cannot kill a login on a replacement reader. Tested by `guest_ui_disconnect_ends_only_its_logins_and_refuses_a_late_start`, `guest_ui_disconnect_stops_a_device_login_pty` and `switching_or_losing_accounts_cancels_the_login_on_its_own_link`. Guest Codex uses `login --device-auth` and guest Claude Code keeps code paste. Native login stays local. Neither requires relaying credentials between cores. |
| D | The power-off barrier fires after the notifier claims an eligible place refusal but before its write enters power admission | mitigated: the outstanding refusal remains pending through the typing claim (`agents/notifier/mod.rs` `places_pending`), and admission counts the write itself (`power/admission.rs`). Test: `an_unread_answer_allows_countdown_but_a_place_refusal_holds_it` |
| T, E | Shell or argument injection through spawn parameters | mitigated: children start from an argv vector, never a shell (`pty/spawn.rs:196`); modes and sandboxes are checked against fixed lists, spelled exactly, models against the account's catalog, and with no catalog a model is passed as its own argument; an effort is held to no list, only to one word of ASCII letters, digits, `-` and `_`, at most 32 long and not opening with `-`, so it is no option and cannot leave its quotes in Codex's `-c` (`agents/spawn/background.rs` `background_spec`, `effort_word`); text Luna types is refused if it holds control characters (`agents/admission.rs` `plain_text`) |
| E | Luna pre-approves a tooled session's spawn of a helper in a wider mode | mitigated: Claude Code omits spawn from the allow list and follows permission mode changes live. Codex requests spawn approval unless Luna passes `never` and can rule out managed policy changes (`codex/config.rs`). Account config alone cannot qualify. Luna's default for a helper, `on-request`, also keeps the prompt. Helpers replay the policy reported by their thread once its first turn starts. A replacement thread drops the saved policy and its spawn exception, then reports its own policy. An implicit or managed `never` can reject a spawn requiring approval without full disk write. **Residual:** Codex fixes its spawn exception at launch. A chat whose launch pre-approved spawn keeps that approval after the person switches to Ask for approval in `/permissions`. The person answers CLI prompts in the pane, and a helper's ancestor answers using the current ask ID. A spawn its CLI let through is still held to its caller's authority (the next row) |
| E | A held session gets unrestricted work done by a helper: it names `bypassPermissions` or the sandbox `danger-full-access`, or leaves the mode to a config that says so | mitigated ([ADR-0046](../adr/0046-authority-is-one-bit.md)): the spawn needs a caller that runs unrestricted now (`agents/authority.rs` `of_spawn`, `lets_itself`), an unreadable or unknown setting counting against the spawn, and otherwise goes to the operator. A project's own Claude Code settings cannot make a chat count as unrestricted, or a helper: Claude Code ignores `bypassPermissions` and `auto` there, and Luna reads them the same way (`claude/defaults.rs` `in_force`). Their yes is to the spawn as shown, settled again afterwards (`agents/spawn/mod.rs` `through_operator`). Each turn asks again whether the parent the helper has now still gives that leave, after a restart or a hand-over too, and starts held where it does not or where Luna cannot tell yet (`hold_to_parent`): only in the second case is its own mode kept, for the first turn that finds the leave borne out. A config, agent definition or managed policy that says so at a later turn is caught by what the CLI reports (`background/events.rs` `runs_in`). Tests: `a_named_mode_is_unrestricted_or_held_and_only_an_unrestricted_parent_gives_the_first`, `a_mode_left_out_counts_as_the_config_has_it`, `a_projects_own_auto_or_bypass_is_not_in_force`, `a_config_luna_cannot_read_counts_against_the_helper`, `a_spawn_the_operator_must_let_goes_on_with_their_yes_alone`, `a_turn_starts_held_once_nothing_lets_it_run_unrestricted`, `a_restart_holds_helpers_only_until_the_chat_has_said_its_mode`, `a_restart_holds_helpers_for_good_once_the_chat_is_known_to_be_held`, `a_resumed_chat_that_goes_by_its_settings_lets_its_helpers_on_without_a_hook`, `a_resumed_chat_whose_settings_changed_meanwhile_holds_its_helpers_for_good`, `a_chat_that_was_moved_and_is_yet_to_start_holds_its_helpers_for_now`, `an_automatic_resume_waits_for_the_parents_mode_but_not_for_long`, `a_thread_that_opens_unrestricted_without_leave_is_ended_before_its_turn`. **Residual:** R18 |
| E | A held session has a helper ask for what it could not do itself, and allows it | mitigated: an `allow` counts only from a caller that runs unrestricted, at any depth. A helper has that say only once its CLI has reported the mode in the turn running now, never from a mode Luna could not read. The say and the token end with the process, a new turn or a hand-over (`agents/registry.rs` `Standing`, `revoke`), and the say is read again as the answer lands on the ask (`agents/answer.rs` `may_allow`). Where no session above that may allow has been told of the ask, it goes to the operator by itself; one that has been told holds them off for 30 s while idle and 120 s at most (`agents/escalate.rs`). A session that loses its bit takes the say of what runs under it on its leave (`agents/authority.rs` `leave_lost`), and a chat back after a core restart has none until it is started in a mode Luna passes, or, for one left to Claude Code's settings, its transcript says that it comes back in the mode they name now, or a hook reports it. Tests: `a_background_answer_is_checked_against_the_ask_it_lands_on`, `a_held_sessions_allow_is_the_operators_to_settle`, `a_helpers_say_is_what_its_cli_reports_of_the_turn_running_now`, `a_launch_that_is_over_or_replaced_allows_nothing`, `a_held_helpers_permission_reaches_the_operator_by_itself`, `one_that_was_never_told_does_not_hold_the_operator_off`, `a_chat_that_is_held_from_now_on_silences_what_runs_under_it`, `a_chat_back_from_another_core_gives_leave_by_its_launch_or_once_it_has_reported_its_mode`, `a_resumed_chat_counts_by_its_settings_where_its_transcript_bears_them_out`, `a_resumed_chat_that_may_be_in_another_mode_has_to_say_which`, `a_chat_resumed_in_the_same_core_is_judged_the_same`, `a_resumed_codex_chat_counts_by_the_sandbox_saved_with_its_thread`, `a_read_that_does_not_end_is_not_waited_for` |
| S, T | The operator allows more than they saw: a request leaves out the directory, an argument or the patch, is cut, holds for longer than the dialog says, or its text or a name in it imitates the dialog's own lines | mitigated: the request carries every field of the CLI's own (`background/ask.rs` `covered`, `background/appserver.rs`), and one past 192 KB, or whose CLI did not say what it covers, is refused unseen (`agents/operator.rs` `too_long`, `Verdict::Unshown`), as is a Codex file change with a `grantRoot`, whose reach Codex leaves open. Each says how far a yes goes, by the answer Luna gives its CLI (`background/ask.rs` `reach`), and the button names it: once, for the turn, leaving plan mode, or the helper. One without a reach the window knows is no request to it. The dialog spells out line breaks, control and hidden characters (`kit::text::unsafe_text`, which Review goes by too), right-to-left letters, whose drawn order is not always the text's, and long runs of spaces (`kit::text::show`). Its labels have a column no text reaches; names of sessions and helpers and the asker's lose their runs of blanks and stand cut on one line on a ground of their own. Allow opens only after the end of the request has been in view and 500 ms after the dialog came up, so a double click does not carry over to the next (`dialogs/approval.rs`). Tests: `a_request_is_shown_with_all_its_yes_covers`, `a_request_of_unknown_reach_is_denied_unseen`, `what_cannot_be_shown_whole_is_not_shown`, `allow_says_how_far_a_yes_reaches`, `a_name_stays_on_its_line_and_is_cut`, `a_long_request_is_allowed_only_once_read_to_its_end` |
| S, T | An agent answers the operator's request itself, or its text passes for something else there | mitigated: the answer is a window command (`corecmd.rs` `helper_approval_answer`) no tool offers, by a random id that goes to windows only. The dialog shows who asks by name and id and spells out characters that show as nothing. The keyboard can allow as the mouse can, under the same half second and end of the list, and what a person types for a chat as the dialog comes up allows nothing and reads no list (`dialogs/keys.rs`). This is the one rule for each question whose yes gives something and that can come up under a person's hands or has to be read first: a held Docker request (B8) and the approval of a shared hook (B5) go by it too. What is drawn behind a dialog while it is up gets neither the focus nor a key (`dialogs/mod.rs` `keep_keyboard`), so that the keys for one request never answer another under it. The dialog's keyboard is asleep as each request comes up and wakes only once no key has gone down for 500 ms; asleep, every key but Esc does nothing and starts that time again. Awake, it starts with no button in focus, Tab reaches Deny first and passes Allow while that is closed, and Allow takes a press only when no key at all, Tab and the scroll keys included, went down in the 500 ms before it. A press is a key gone down afresh and let go of on the button in that dialog. A key that is none of the dialog's, one of the window's own chords included, takes the focus off the buttons and puts the keyboard to sleep, as do the repeat of a key that did not go down while it was awake and a window that was left; only the wheel, the scroll bar and keys pressed awake bring a list to its end. On Windows the times are those of the presses, from the message in hand (`diagnostics/keys.rs` `message_age`), so a window that hung is no pause. Residual: someone who types for a chat without looking, and pauses for 500 ms before the first and before the last of the very keys that allow (Tab, Tab, Enter); on Linux and macOS, where GPUI tells no time of a key, a window that hung for 500 ms counts as such a pause; on X11, which does not tell a repeat from a press, a key held since before the request can count as pressed where its first repeat comes 500 ms or more after the request. What a session writes to its terminal reaches the pane, never the window's keys. The notification carries no agent's text. Tests: `an_operators_answer_requires_the_window_role`, `a_request_shows_what_hides_and_keeps_every_language`, `a_helpers_request_is_allowed_by_an_explicit_click_alone`, `a_request_is_answered_from_the_keyboard`, `a_long_request_is_read_and_allowed_from_the_keyboard`, `a_chats_mode_switched_and_its_draft_sent_allow_nothing`, `keys_typed_for_a_chat_read_no_list`, `a_key_meant_for_something_else_allows_nothing`, `a_key_that_waited_for_a_hung_window_came_when_it_was_pressed`, `a_request_drawn_late_sleeps_from_then`, `a_messages_age_holds_across_the_clocks_wrap`, `the_ring_goes_with_the_keyboard`, `a_docker_request_goes_by_the_keys_of_every_request`, `keys_typed_on_let_no_hook_run_and_read_no_script`, `a_request_over_the_approval_has_the_keys_alone`, `an_approval_drawn_under_a_request_takes_no_keys`, `what_is_behind_a_dialog_takes_no_keyboard`. A same-user process admitted to the core's endpoint could answer (R3) |
| D | Requests to the operator pile up, or one nobody answers holds a session | mitigated: 4 open a session and 16 a core, each Docker environment having a core and so limits of its own. Past them a spawn is refused unseen and a helper's ask waits for room for 120 s at most, then is denied, logged once each time. Each request ends in a no after `OPERATOR_WAIT` (120 s), waiting on a thread of its own with no lock held (`agents/operator.rs`, `agents/escalate.rs`; tests `one_session_cannot_flood_the_operator`, `an_ask_that_finds_no_room_is_denied_in_the_end`). None runs out unseen under another dialog: it comes up over a popover, and a banner with its time stands over a dialog that has something begun in it (`dialogs/mod.rs`). A session can ask again and again: each is in the log |
| E | A config's `auto_review` answers for a person | out of scope since the 2026-11-20 amendment of [ADR-0030](../adr/0030-scope-of-0-20.md): who answers a Codex session's approvals is its CLI's settings. A helper asks by the approval its parent named, or by its config's (`agents/spawn/background.rs` `background_spec`), and its asks reach that parent (`background/appserver.rs`); with `approvalsReviewer: "auto_review"` in the spawn, or a model reviewer set in config, a reviewer model answers instead. Luna's own default for a helper passes the reviewer `user` |
| S, T, E | A Codex helper's `codex app-server` channel (ADR-0032): something else speaks on it, or what the server sends makes Luna act beyond the turn | mitigated: the channel is the child's own stdio pipes, made by Luna at the spawn (`--listen stdio://` and Codex's per-process remote-control disable marker). The 8 MiB frame cap and handshake deadline bound the config exchange. A configuration exchange failure closes stdin before the thread opens. Both replies must arrive in order before the deadline. The frame cap lifts after Luna validates the configuration. Resumed thread history can exceed the config limit. Test: `the_helper_caps_config_frames_but_keeps_large_thread_replies`. Luna reads only its own requests' answers and the server's notifications into that helper's record, and of the server's requests holds only approvals and questions, as that helper's asks, answerable by its parent and the sessions above it as any helper's (`agents/answer.rs`); a helper whose current process was launched with Luna's server can hold a form elicitation for a registered Luna tool with Codex's `mcp_tool_call` marker as permission, bounded by the existing detail, count and time limits. The fallback spawn question is matched to its open MCP item and held as permission, with a one-shot Allow or Cancel reply. The relay recognizes Codex's server and tool names. A managed layer can change the endpoint named `luna` (R11). The URL and bearer-token variable in Luna's request take precedence over ordinary account and project values. Other keys can merge into the registration (F13). Other elicitations are declined and any other request (a dynamic tool call, a token refresh, an attestation) refused (`appserver.rs` `server_request`); an answer is the reply to that request alone, built from the ask's own params, never text the server sent run or written anywhere; a `serverRequest/resolved` received before Luna sends a reply removes the pending request and discards any answer still held for it. A reply already sent into the stdio channel can cross a server resolution in transit. The approval and sandbox a helper's parent named go typed in its thread's request, and a thread that answers with others does not run its turn (`appserver.rs` `settings_differ`), so a thread's saved settings cannot override them. Luna supplies its MCP server in the thread request after the config read, with its token in `LUNA_MCP_TOKEN` (`background/command.rs`; test `golden_headless_codex_helper_with_tools_gets_luna_mcp`). Residual: the protocol is experimental, so a changed shape breaks the turn rather than widening anything (the live suite on each new Codex) |
| E, I | A helper inherits its account's MCP servers and connectors (claude.ai's Gmail, Slack, CRM tools that send and write; Codex's apps), so a brief or an injected prompt acts in the person's name outside Luna; a helper writes the account's memory (Claude Code's auto-memory, Codex's memories), which every later session reads | fixed (F13) for Claude Code: `--strict-mcp-config`, `disableClaudeAiConnectors` and `autoMemoryEnabled: false` in its settings file, `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` in its environment and that file's `env` (`claude/launch.rs:119`, `background/command.rs:68`; every helper starts there). A Codex helper reads the app-server's active layers before it opens a thread. By default Luna sends `features.apps=false`, sets each loaded server off by name, and disables non-library plugins with `plugins._default` off for unlisted plugins. A legacy managed source above the thread overrides that sets MCP, plugins or apps refuses the turn. Luna passes the three memory-disable switches with either connector choice. Legacy managed config can override those switches. `connectors: true` retains the account's connectors. Luna starts the helper app-server with `features.plugins=false` to suppress startup plugin maintenance, then restores the configured feature choice in the thread request. Legacy managed settings can override the startup switch. Codex applies feature requirements separately from the returned layers. A required `plugins=true` can allow startup plugin maintenance and a required `apps=true` can leave ChatGPT apps available in a connectors-off thread (R11). Tests: `a_turn_waits_for_config_before_start_resume_or_replacement`, `the_conflicting_trust_spellings_follow_the_layers_codex_actually_loaded`, `suppression_uses_loaded_layers_and_policy_above_overrides_refuses_it`. Residual: F13 and section 6 |
| E | Luna widens a Codex chat or helper through what it reads of the account's and project's approval and sandbox: an approval it does not know (`untrusted`, a `granular` table, a typo) or a `config.toml` that will not read or parse taken as its stock, `never` with `danger-full-access`, so the start became `--dangerously-bypass-approvals-and-sandbox`; the window's own fallback (the core not answering) was the same bypass | **fixed** (F15): Luna no longer resolves Codex's approval and sandbox. **A chat** is passed only what the person picked for it ([ADR-0048](../adr/0048-chats-run-on-the-clis-own-settings.md)): what Luna reads is only shown, a file it cannot read is named, and no reading of Luna's can widen the start. `pty/start.rs` takes what the window asks through `chat_modes`: empty is none, and an approval that is no Codex setting closes both, `on-request` and `read-only`. A chat saved in Luna's old words is carried to Codex's with the same effect, one that says nothing to that closed pair (`carry_settings`, the window's `state.rs`). **A helper** whose spawn names no mode uses Codex's own if a config layer, including a managed layer or a project layer Codex may distrust, selects one (`modeFrom: "cli"`), else `on-request` in `workspace-write` (`modeFrom: "luna"`). Where any layer Codex might read, trusted or not, will not read or parse or names an approval, a sandbox or a permission profile Luna does not know (`untrusted` among them), it gets `on-request` and `read-only` (`modeFrom: "closed"`), passed explicitly, on Windows too. A config whose `untrusted` Codex surely reads refuses the chat by the key and the file (`refuses_untrusted`), and where a project layer might go over it the chat starts. Tests: `what_the_config_sets_is_shown_as_it_is_written`, `what_luna_cannot_read_closes_a_helper_and_is_said_to_a_chat`, `every_project_layer_counts_for_closing_and_trusted_ones_for_what_is_shown`, `a_chat_starts_in_what_was_named_or_closed`, `an_untrusted_approval_is_refused_only_where_codex_surely_reads_it`, `codex_helper_modes_follow_the_spawn_then_config_then_luna`, `the_words_luna_made_up_are_refused_with_what_to_pass`, `golden_headless_turns_whose_spawn_named_no_mode`, `golden_codex_approval_and_sandbox_pairs`, `golden_codex_chat_with_nothing_named_passes_no_setting`, `golden_codex_chat_passes_only_the_settings_named`; the window's: `saved_settings_are_carried_to_the_clis_words` (`crates/window/src/state.rs`), `a_config_luna_cannot_read_is_said_and_nothing_passed_for_it` (`dialogs/tests.rs`). A failed config read ends the helper turn. Residual: what Codex's own config lets through is Codex's (scope), for a chat also where Luna could not read it: Codex 0.179.0 refuses a file that does not parse and a value it does not know |
| I | The record of what a start applied holds a session's token, a hub secret or sensitive launch arguments | mitigated. The core retains a display record derived from final argv at spawn (`applied/properties.rs`), with fixed CLI names and an allowlist of public argument spellings. Config paths, inline overrides, prompts and other argument values default to redacted. Raw environments do not enter the record. The applied ledger names secrets by purpose, and its export also removes known secret environment values and the hook secret. Free-form constraints and helper prompts are omitted from the launch ledger. Every launch golden checks that the ledger carries neither a token nor a hub URL. Negative tests exercise argv, marked env values and hook secrets. No launch record is written to disk. The 0.19 ledger of account writes (`applied-ledger.json`) is removed by `applied::drop_0_19_ledger` |
| E, T | A project obtains Codex hook trust through Luna | By default Luna refreshes project hook grants at every launch in folders trusted by the Codex account or under Settings roots. A helper's per-run folder trust alone cannot qualify it. A linked worktree uses the registered main checkout's declarations (B5). A relative command can select a different script there. A grant pins the Codex key and the hash of the normalized declaration in one argv table alongside any Luna status hooks. Codex reads trust state from the user and session-flags layers. Luna issues no global bypass and persists no grant in the account. An edit that changes the normalized declaration cannot match the earlier hash. Codex leaves a field it does not know out of that hash and runs the hook, so Luna grants no hook with a field it does not know, on the handler or its group, and names the field. Codex owns configuration reload and execution. It can keep a previously loaded handler and the declaration hash covers its command string, so referenced scripts and other runtime inputs can change independently. Tests: `a_field_luna_does_not_know_is_never_granted_and_is_named`, `the_fields_that_change_what_a_hook_does_are_in_its_hash`, `a_hook_edit_needs_a_new_hash_and_keeps_the_account_file_untouched`, `only_a_saved_isolated_worktree_can_reuse_the_trusted_main_checkout_pin_outside_the_roots`, `golden_codex_worktree_starts_with_the_main_checkouts_hook_hash`, `a_new_worktree_needs_a_main_checkout_and_a_resume_needs_the_same_folder`, `the_linked_checkout_uses_the_main_checkout_hook_key`, `every_hook_is_given_and_trusted_by_one_table`. |
| E | Luna writes settings into an account's files for its own features (0.19's recommendations), changing what the CLI does there for every session, Luna's or not | mitigated by there being no such write: what a CLI needs inside Luna (`tui: fullscreen`, `CLAUDE_CODE_NO_FLICKER`, Codex's update check, notifications and copy-on-select as Settings has it) is passed at each start (`claude/launch.rs`, `codex/launch.rs` `TUI_NOTIFICATIONS`, `copy_on_select_override`: a fixed `-c` per value), never written. What 0.19 wrote stays, an account's files being the user's. The writes that remain are Claude Code's trust mark for a folder the person ticked, the library's copies (its own ledger), the settings sync the person asked for, and Claude Code's `copyOnSelect`, which no start can reach (ADR-0030's note of 2026-11-23): as the person set it in Settings (`copyOnSelect`, off unless changed, `account` writing nothing), before each chat's start, that key alone and only where it differs, under the same locks as the trust mark, Claude Code's own `.claude.json.lock` among them, never into a missing file, never over one that is not a plain JSON object within 32 MiB, not through a link or junction found at `.claude.json` when it looks, just before the read (one swapped in after that look is not caught: a same-user race, which the account folders' precondition below already leaves to their writer), through a temp file of a new name made with `create_new` (no link followed) and given the old file's mode on Unix (`claude/config.rs` `edit`, `read_for_write`, `replace`; tests `copy_on_select_*` there, among them `copy_on_select_does_not_write_through_a_link` and `copy_on_select_stands_aside_for_the_clis_own_lock`, and `account_settings` `no_shared_lock_means_nothing_is_written`); a settings.json that does not read writes nothing, and a failed write starts the chat all the same. On Windows one file more, Luna's own: `themes/luna.json`, in the row below |
| T, E | Luna's theme file (`claude/theme.rs`, ADR-0030's amendment of 2026-12-24) is written through a link, over a file of the person's, or carries something of a caller's into the account | mitigated: only under Windows, only in an account whose own `theme` is `auto` or exactly `custom:luna`, which names this very file, only for a chat's start on that account or while one of its CLIs runs. The name is fixed and the content one of two constants; the window's `follow_theme` carries one Boolean and names no account, so another admitted peer can at most turn the running chats' colors. The account folder, `themes` and the file are opened as themselves and held (`held.rs`), a link, junction or anything not plain refused, and the write is a new temp file renamed inside the held folder, so a link swapped in meanwhile is not followed. A file that is not one of the two contents, or over 4 KiB, is left alone and the theme not named. An account folder that is gone is not made again. A failure is logged and the chat starts without the theme, as it does where the folder has not answered within 2 s or its settings do not read; a refused change is tried again for about 15 s, on a thread of its own. A temp file Luna left there is removed once 5 minutes old, by its exact form of name, as a plain file with one link. Tests in `claude/theme.rs`: `a_linked_themes_folder_is_not_written_through`, `a_link_or_a_folder_at_the_files_name_is_refused`, `a_file_that_is_not_lunas_is_left_alone_and_not_named`, `a_failed_write_leaves_everything_as_it_was`, `only_an_account_at_auto_or_lunas_theme_gets_the_file`, `an_old_temp_file_goes_with_the_next_write`, `a_start_does_not_wait_for_a_folder_that_does_not_answer`; for a sign-in and a helper `a_login_start_writes_no_file_of_its_own` (`pty/start.rs`) and `a_claude_turn_gets_no_theme_of_lunas` (`background/command.rs`). Residual: the file outlives the account's choice and Luna itself, inert unless a session or the account names it |
| E, T | A command nobody approved runs as one of the Library's hooks, in Codex without its own review | mitigated ([ADR-0049](../adr/0049-shared-hooks-run-only-what-the-person-approved.md)): the grant is made for one process, from the account's files read after the Library's pass, and only for a hook that is ticked there, whose entry is found once with just the approved values (or, while a newer version waits to be written, those of the yes before it), whose script and `hook.json`, read through held handles without following links, still give the approved digest, in a file Codex loads, not switched off, with **Trust hooks** on. It is the entry's key and the hash of its declaration, so a neighbor or an entry changed later is not covered. Nothing is written into the account, and nothing is pinned: each start grants what holds then. The Library's grants come first in the 8192 bytes; the project's pin and `tui.resume_cwd` are worked out without them. What does not run is named in the session's settings (`skippedLibraryHooks`). Residual: a script or an interpreter changed between the check and the run (R3), and an interpreter that a confined session can write, which the view shows by its path. Tests: `codex_is_told_to_run_just_what_was_approved_and_is_there`, `the_librarys_hooks_go_first_and_a_pin_does_not_know_of_them`, `a_version_is_only_the_files_that_were_approved` |
| T, E | A Codex trust grant reaches another project or chat, or becomes account-wide | mitigated: the window saves the approved project key, resolved path and filesystem identity where available. The existing window-to-core start accepts that record as `trustFolder` and resolves its own key from the checked launch folder. It compares the resolved path and available identity without opening paths from the grant. A mismatch drops the grant and records it in What Luna applied. Null starts carry no chat grant; the core only uses its copy in `SavedChat` for the chat's own launch snapshot, and chat deletion clears both records. Older booleans confer no grant. Luna sends the resolved key as a TOML table in a separate argv element, with no Codex account write. Linked worktrees inherit the main repository's key only after bounded reads and checked paths verify the Git registration (`checkout.rs` `registered_repo_of_linked`). Registration requires Git's literal admin directory layout, checks each path from the root down for links and reparse points, and opens the marker files without following links or waiting on pipes. Luna's chat config readers use the launch key. The helper's app-server reads config with its run-scoped trust override. Tests: `an_approved_project_cannot_widen_or_be_replaced`, `linked_registration_refuses_unrelated_markers_and_a_linked_gitdir`, `projects_toml_round_trips_punctuation_and_separators_in_the_key`, `trust_in_luna_survives_a_core_restart_for_that_chat_only`, `golden_codex_trust_in_luna_goes_to_start_and_resume_without_writing_the_account`. With no stable filesystem identity the grant uses the resolved path. On Unix the identity is the directory's device and inode, which a filesystem may give to a new directory made at the same path after the old one is deleted: such a replacement keeps the grant, which matters little, as whoever can replace the folder can write into it. Codex's per-hook approval and the precedence of its account and managed trust decisions are its own |
| I | `luna.log` keeps a hub secret: a helper turn's line gives its CLI's arguments, and a start that passed its chat's hook URL, secret and all, in a `-c` override would put it there | fixed: the line puts the chat's hook URL as `<hook-url>` (`background/run.rs` `args_for_log`, test `the_log_gets_no_hub_secret`; a Codex helper's role layers go in its `thread/start` request, not its arguments, and a Claude Code one's in a file, so neither reaches the line); lines written by 0.15.0 and before keep the secrets of their core's run, which a restart of the core retires (the run key lives in its memory only) |
| S, T | A Claude Code helper's asks and Luna's interrupt travel on the turn's own stdout and stdin (`--permission-prompt-tool stdio`, the `interrupt` control request): a process the turn started that inherited its stdout writes a line Luna reads as the CLI's, a forged `can_use_tool` putting an ask before the parent that no tool call made | **residual**, bounded to that helper and to the same OS user: the pipes are anonymous and handed only to the turn's process, but any process of the person's account can reach them (`/proc/<pid>/fd` on Linux, `DuplicateHandle` on Windows), as it can every other process of that user (R3); what a forged line can do is what the stream's other events already could (a `result` read early): an ask shown to its own parent, answered through `luna_session_answer` under the same reach as any (`answer_reach`, `write_reach`), the answer written to the turn's stdin under an id its CLI never issued. Bounded: an ask is held only while its turn's stdin is open and only for that turn (`take_ask` under the registry's lock), one naming a tool call only about a call that turn's stream showed before it (an order check: the forger can write that line too; an ask naming none, and the sandbox's network ask, are held as they come), eight at a time at most, one the CLI withdraws gone at once, the rest denied at once, with no thread per ask; a request id held already is passed over. What Claude Code does with an answer to an id it never issued was not seen |
| T | An answer's text, a parent's note or a question's own words, written into a helper's stdin, becomes a control line of its own (an interrupt, an answer to another ask) | mitigated: each line Luna writes there is one `serde_json` value, its strings escaped, ending in one newline (`background/ask.rs` `reply_on`, `control.rs` `ask_to_stop`); Luna's interrupt's id is its own (`luna-interrupt-<claim>`). Test: `ask.rs` `an_ask_on_its_stdout_is_answered_on_its_stdin` (a note holding a newline and a control line goes as one line) |
| I | `luna.log`'s line for a helper's failed turn (`background/run.rs` `log_failed_end`) keeps what its CLI said, which can repeat the conversation or hold a secret | fixed: it has the kind of failure (a `result`'s subtype, the API's status, `codexErrorInfo`), the exit code, Luna's own words and the number of lines on stderr; the CLI's words stay in the helper's record in the core's memory, read by whoever may read the helper (test: `a_failed_turns_log_line_has_none_of_the_clis_words`). The end of its stderr that the canary reads, and what a Codex server says before its thread is open, have what may be a secret taken out before anything is cut (`redact_lines`; tests `a_clis_words_are_kept_without_what_may_be_a_secret`, `a_turns_stderr_is_redacted_before_it_is_cut`); no Luna secret is on a helper's command line or in what Luna gives it to print (its MCP token by environment, F3; a Claude Code helper has no hook URL). Residual: a helper's later stderr is in its record as the CLI wrote it, for its caller too; lines written by an earlier version keep what they had until the log rotates |
| I | `luna.log` keeps what a person or a session wrote for a session: a helper's `constraints`, a spawn's prompt or a title made from one, what a lost subagent was for | mitigated: these lines say how many or where, not what. A helper taken over is logged with the number of its constraints (`agents/handover.rs` `taken_over_line`), a spawn that never completed with its request's number and the path of the private file that holds its prompt (`agents/spawn/settle.rs` `never_completed`), subagents lost with a turn by their count (`background/mod.rs` `keep_unrecorded_ends`). Tests: `a_codex_helper_taken_over_is_said_to_carry_what_it_was_started_with`, `a_spawns_prompt_stays_out_of_the_log`. A session is named by its id, with its name only where a person or a caller gave it, not one that Luna or a CLI made of what was asked (`agents::label`, `Registry::given`; `agents::for_log` for a text that has names in it; test `a_name_made_of_a_prompt_stays_out_of_the_log`). Residual: a caller can give a name that says as much; a chat opened from a helper by an earlier version counts as named by a person; lines written by an earlier version keep what they had until the log rotates |
| I | A session inherits Luna's or a parent session's identity variables | mitigated: inherited CLI session variables are removed (`pty/spawn.rs:206`, `pty/spawn.rs:506`) |
| T, E | A session's role layers (ADR-0026) — a role text the person overrides, a library entry, a calling agent's `constraints` — reach the CLI's argument parsing or config, or another session | mitigated: Claude Code gets them as a file, `hooks/<id>/CLAUDE.md`, written owner-only (`secret::write_private`) in the private `hooks/` at every start and turn (`pty/start.rs` `claude_instructions_dir`), a helper's or lead's turn refused where it will not write (`a_claude_turn_whose_role_layers_will_not_write_is_refused`), a chat started without them and saying so; a Codex chat as one argv element, `developer_instructions=` and the value encoded as a TOML string (`toml_edit`, `library/role.rs` `codex_developer_args`), the argument held to 24,576 characters of the command line as Windows gets it, TOML escapes and quoting counted (`command_line_units`): over that, the layers go whole into a file in the private `<data>/role-layers/` (`write_spill`, owner-only, a link refused) and the value names the file, with the constraints again where they fit; nothing is cut, and only where the config's own value leaves no room even for that is the chat started without them, saying so (`codex_developer_instructions`; test `codex_gets_the_stack_s_value_first_and_a_file_for_what_a_command_line_cannot_hold`). A Codex helper gets them whole as its thread's `developerInstructions`, a JSON value on its own channel (`background/command.rs`; test `a_codex_turns_role_layers_go_whole_however_long`). Constraints are plain text, capped, and go only to the sessions under the spawn that set them (`constraints_are_plain_text_within_their_caps`); the person's chat carries none, and one taken over passes none on to the helpers it starts (`a_callers_constraints_reach_its_helper_and_the_person_taking_it_over_drops_them`). A Claude Code one taken over is told a chat's layers from its next start; a Codex one is not: `codex resume` keeps the developer message its thread started with, so its role and constraints as a helper stay in that conversation until a compaction. Luna does not claim otherwise: the pane resuming that thread says so (`role.layers-kept`, `agents/handover.rs` `carried_into`; test `a_codex_helper_taken_over_is_said_to_carry_what_it_was_started_with`), and a new chat drops them. Residual, accepted: until then the person's chat keeps its former callers' constraints and the helper role's text (that its task comes from an agent); the person is told, and a new chat is the way out. Rebuilding take-over on a fresh thread is not done. The note after a task is one line without brackets (`check_override`), so it cannot close its own and fake what follows; the readers take off only a note Luna served (`without_note`, `<data>/notes-served.json` written owner-only) |
| D | The model ask's Claude Code (`claude/models.rs` `from_cli`, run by the window on an account) outlives Luna: it is let go behind its answer and given 10 s to exit by itself, since a kill could cut the save of a renewed token (issue #75), so its Job Object is untied (`procs::KillJob::untied`, not ended by Luna's death) and on Unix it leads a process group of its own; a managed hook it starts (safe mode leaves those on) could run on, and the account's `.claude.json` lock and the CLI version's lock go with Luna | mitigated: created suspended and let run only once in its job, taken down and the ask refused if the job cannot be had or it will not resume (`Asked::spawn`, test `a_cli_not_held_in_its_job_never_runs`); stdin closed at the answer or after 20 s, its tree swept 10 s after that (`let_go`: the job ended; on Unix `kill_tree` from the CLI and `killpg`); every way out of the window (the event loop's end, an update's install, Restart Manager) starts no more asks, has one waiting for its answer take its grace at once, and waits up to 12 s for every sweep (`wait_for_asks`; test `luna_s_exit_has_an_unanswered_ask_take_its_grace_now_and_waits_for_its_sweep`), the install's wait refusing asks only while it lasts, so one that the install never follows leaves none refused (`wait_for_asks_before_install`; tests `the_wait_before_an_install_lets_asks_start_again_once_it_returns`, `an_exit_during_the_wait_before_an_install_stays`). Residuals, accepted: an ask started between that wait's end and the install's end of the process is not waited for; a Luna killed outright (a crash, Task Manager) leaves the CLI and its job's members running, the CLI itself leaving once it reads the end of its stdin; on Unix a descendant that made a session of its own and was orphaned before the sweep escapes it, as from any session's cleanup; a shutdown or sign-out does not wait and the OS ends the CLI, which may cut a save as before |
| E | Luna started as administrator (or root) hands its elevated token to the core and so to every CLI | fixed (F11): see below |
| D | A chat's CLI exits while processes in its job run on, and cleanup could affect another launch | the Windows regression `a_chat_cli_exit_ends_the_child_it_left_in_its_job` checks that the live leftover is ended, another job survives, and the CLI's exit code is kept. The Unix PTY regression `a_pty_exit_is_swept_before_the_first_waiter_reaps_it` checks that the group child is ended before reap, a detached process and its unmarked descendant are ended, and the new launch's marked process and a detached display process survive. `an_account_sign_in_pty_leaves_its_child_on_both_providers` exercises both provider entry points and their sign-in exemption. See R15 for the limits of Unix membership and signaling |

**Residual risk.** A hook an agent writes in a trusted folder can run
outside Codex's sandbox in the next session without a question. Even the
next turn of the same helper or a resumed chat can run it. The default-on
switch in Settings → Trusted folders (`trustCodexHooks`) controls this. With it
off, Luna grants only under Settings roots and limits each chat or helper
to its original eligible hashes across resumes and restarts. A new session
under such a root can still trust a changed declaration.

#### Windows helper job handoff

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, T | A stale receipt names a reused pid or a file planted outside Luna's data | Mitigated. The successor reads a bounded, owner-only receipt from the private `kept-jobs/` folder, refuses a linked receipt folder and reads the file without following a reparse point. It checks the Windows boot and logon-session identifiers and the exact creation time on the pinned process. It verifies the duplicated job before signaling the anonymous event. The core needs no process termination access. Tests cover a boot change, a logon change with the same boot, a reused pid, a missing receipt, and installed-folder classification. |
| I, E | A keeper receives unrelated core configuration, credentials, or a launch path supplied by a helper | Mitigated. The keeper runs the core's executable with its normal Windows token, a cleared environment except for `SystemRoot`, and that directory as its working directory. Its input is two unnamed handle values on stdin and a release event. Its only output is the inherited receipt file. It opens no listener. |
| D | Overlapping exits start multiple keepers, a crash leaves a stale tie claim, or a slow keeper delays startup | Mitigated. A single shutdown claim covers the idle exit and requests. The core saves an untied record before it clears the kernel tie. The successor can list a reopened job immediately and retains every outstanding keeper receipt across successive handoffs. It records the tie only once all known keepers have exited. A new turn attempts to arm the tie before it starts, including while keepers are still releasing. Windows ends a tied job on the last handle close, which can be later than the core's death if another handle remains. |
| T, D | A process running as the same Windows user, including the helper's own CLI, interferes with a keeper | Residual (R3). With `PROCESS_DUP_HANDLE` it can take or close the keeper's handles or signal the release event. A handoff that loses the job handle without a verified empty receipt or a boot or logon change falls back to unknown activity. The core can retry while the recorded keeper process is still alive. A same-user copy can delay kill-on-close, and the successor cannot prove it is the only remaining handle owner. |

### B5. Core and window to account folders and project folders

The guest's first settings write defaults Codex trusted roots to its own
`/home/agent/projects`. This authorizes eligible, verified declarations in
projects placed there to run with Codex's hook permissions, as with a
trusted root chosen on This PC. The guest can clear the list. Subsequent
shared settings delivery preserves it. Host-supplied roots and the host's
automatic hook trust switch stay local. The window binds each roots
read and write to the selected core; a changed attachment invalidates
pending picker results. The existing hook eligibility checks still apply
to linked directories, project layers, and changed declarations.
A checkout in `/home/agent` enclosing `~/projects` is owned by the same guest
user who already controls its project configuration.

The guest core derives its private `luna/accounts` tree and Library source
from the engine-visible volume the driver supplies. It ignores saved
overrides in overview, editing, sync, and session launch.
The Library's held root open does not follow a link at the source. Guest
account enumeration holds the provider and account directories on the
volume without following links, ignoring unrelated names and vanished entries
without treating an inaccessible account as absent. Guest settings sync
records account identities, then reopens and checks the destination under
the usage hold and edit lock. Guest sync checks device, inode and Linux
`STATX_BTIME`. The provider-directory watch invalidates the snapshot on any
removal, move-out, or move-in, regardless of the event's spelling, even if a
replacement reused the inode within the same birth-time tick. Luna's create,
rename and delete invalidate outstanding snapshots under the edit lock.
Copies without verifiable continuity through admission fail with a
redacted status, including if the edit lock cannot be taken, birth time is
unavailable, the filesystem's notifications are not known to be local, or
the watch loses events. Each guest parent sync holds one destination at a time for bounded,
no-follow file reads and replacement. An external rename after
admission can leave the admitted directory at a new name when the write
commits. Sync rejects multiply linked settings files. The native sync still
uses its existing path and link policy. Direct
project paths are checked on that core's OS. The folder browser lists
directories through a held Linux directory within the volume and refuses
parent traversal, symlinks along the walk and filesystem crossings. Each
call scans at most 16,385 entries and returns at most 128 names and 32 KiB.
Folder placement takes an absolute path on the receiving core and writes
the receiving core's settings under the Library pass lock. The selected
project path is a scope and receives no files. The widening command
checks the repository parent on that core outside the pass lock.
This is not protection from competing writes by the volume owner, who can
already change that core's files (R6).

The pane's Git lookup walks through held directories and reads `.git`,
`commondir`, and the registration's `gitdir` relative to held directories.
Each read is bounded and checks the file and volume through its handle.
For a CLI-reported worktree, the host compares the project named by
its marker with the saved project's held directory before opening the
registration. It checks the common directory and backlink's parent
against the held Git and checkout directories. The backlink names the
same `.git` marker read from that checkout.
The walk refuses symlinks, junctions and other reparse points, UNC paths,
mapped network drives, and volumes the existing viewer check recognizes
as network or automount filesystems. Unix filesystems outside that
detection can still be reached. Opening a derived path checks each
directory component again. The saved folder can be opened through a
link or share the user chose, which can delay the off-thread operation.
The desktop shell resolves a pathname after the directory check, so an
actor with write access to a component can race its resolution. Tests cover
foreign worktrees, forbidden registration targets, links in ancestors,
missing folders, files in place of directories, and UNC share spellings.

The viewer's Open folder action checks the file's parent using the held
local-directory walk in B2. Like the pane's folder action, it hands a
pathname to the platform file manager. An actor who can replace a path
component after the check can race the file manager's resolution. This
residual is accepted for the explicit Open folder gesture. The file reader
and modification check use held handles throughout their operations.
The file manager reads the folder's contents, and `desktop.ini` or `.lnk`
icon paths can contact a network host, as with the pane's folder action.

Open in editor also passes a pathname to a separate process. Luna holds
the parent and checked regular file through spawn, and the editor resolves
the pathname independently. An actor able to replace a path component can
race that resolution or change the file contents the editor processes.
This residual is accepted for an explicit click using the editor the
operator configured. The editor and its plugins handle the opened content.
The same command goes to a chat's CLI as `VISUAL`, for Ctrl+G (`editor.rs`
`for_chat`), on This PC alone. The program is named by the full path Luna
found for it on its own PATH or the operator gave, so a file of that name in
the project is not run. A Claude Code settings file Luna cannot read may set an
editor of its own, so then Luna passes none. The chat's agent runs its commands with that variable
in their environment, which tells it nothing it could not read anyway. Tests:
`a_command_goes_by_its_full_path_and_splits_into_the_same_words_again`,
`golden_a_chat_is_given_the_editor_for_ctrl_g`.
The editor command lives in the data folder and shares its trust with the
CLIs downloaded there. Startup repair establishes current ownership and
ACLs without vouching for the command or binaries written when others
could write there (F4).

The window's account settings editor
([ADR-0038](../adr/0038-edit-cli-account-settings-in-luna.md)) derives one
fixed filename from the provider. It validates the account name and uses
`accounts::held_local_account` to open the account inside the configured
root. On Windows the editor requires a
fixed local drive and rejects UNC and mapped network roots before opening
them. It checks the volume of the held root. Resolving a root junction can
contact its target in order to check that it is local. On macOS the held
filesystem must be marked local and must not be automounted. On Linux
`fstatfs` checks the held filesystem against a denylist that includes
autofs, proc, sysfs, FUSE, and known network filesystem types. Linux
accepts unclassified filesystem types. The provider and account are opened without
following links or junctions, and the account's held identity must match
the selection. Settings files are opened relative to the held directory,
with symlinks, junctions, hard-linked files and non-regular entries refused.
Tests cover traversal, wrong identity, links and both providers' file selection.

The core holds the account against starts while saving and refuses an
account a Luna CLI process is using. The shared settings lock serializes
Luna's writes, account renames and deletions, and changes of the accounts
root. The revision covers contents, identity, and access metadata
and is checked before staging and immediately before rename. Windows uses
the staged file's handle to rename. Unix verifies the source identity by
handle and renames between held directory descriptors, with the source in a
private directory. A same-user process can still change either name after
the final checks (R3). The replacement preserves Unix owner, group, and
ordinary permission bits or Windows DACLs, with inherited-only DACLs left
to inherit. Unix saves refuse access metadata they cannot preserve and
report a directory sync failure after successful replacement separately.
External CLIs and editors can still race the final destination check. A
link put there in that interval cannot redirect the rename. Force covers
syntax alone. See the negative tests in `account_settings/editor.rs`.

The hooks list reads and saves `settings.json`, `config.toml` and Codex's
`hooks.json` through the same target, with the same refusals (test
`a_linked_hooks_file_is_neither_read_nor_written`). To mark a missing script
the core looks at a path taken from a hook's command, which may have come from
another account or an environment through Paste. It asks only for metadata of
a plain absolute path. On Windows it refuses UNC and device paths by their
text, any drive but a local fixed disk by its device name and type, and stops
at the first link or junction on the way, so that a listing
does not offer the user's credentials to a host the file names. On Unix a
network mount is not told apart: a lookup there may touch it, and the time
limit bounds the wait. The check and the lookup are apart, so a
same-user process can swap a folder between them (R3). Each lookup runs on
its own thread, 16 at once at most, and the listing stops waiting after a
second (tests in `account_settings/editor/hooks/script.rs`).

With automatic hook trust on, the working folder and source can qualify
through Codex's saved system and account decisions for the directory,
project root or repository root. A registered worktree with a local
`.codex` can use its main checkout's trust. Settings roots independently
qualify even if an account refusal is superseded by the launch override.
Both routes require the effective project layer to be trusted.
For Settings roots, the working directory must also be under a trusted
root except for the isolated chat case below. Luna checks
directory identity through held, plain directories and opens plain files
relative to those handles. It refuses links and reparse points in the walk.
Luna releases those handles before Codex loads its configuration. Each grant
binds the source key, including event and handler position, to a SHA-256 hash
of the normalized declaration. Codex can accept the same key and hash from an
identical replacement reached through a link at load time. A replacement with
different normalized content fails that comparison. A script named by an
unchanged command can still change independently. These are properties of
Codex's own declaration trust as well.

For a new `--worktree` chat, Luna checks the launch folder and hook source
in the trusted main checkout. Codex 0.177.4 uses that source's keys in the
worktree it creates, which can be outside the roots. Luna pins the main
checkout's resolved path and available filesystem identity with the grants.
Every chat resume with grants requires a known rollout directory matching
the requested folder and uses Codex's current-directory resume mode.
For Settings roots, an isolated chat may resume outside the roots only
in that account's saved worktree with a verified Git registration back
to the same trusted main checkout. Only redirected declarations from
trusted layers qualify. An older pin without this identity cannot
authorize the exception. Helpers never use it.

The account's saved trust remains Codex's input. A helper spawn returns a
bounded `skippedProjectHooks` result. Skipped handlers carry `event`,
`command` and `reason` for folder or source location, layer trust, a field
Luna does not know, the launch size limit or the session pin. Such a field's
name comes from the project's file, so the reason holds at most 64 characters
of it, with control and other unprintable characters escaped. A diagnostic carries only `reason`
when a path, file or declaration could not be inspected.
`skippedLibraryHooks` carries the name of a hook ticked for the session's own
account and why it does not run, in fixed words of Luna's with no path and
nothing of the script (test `what_an_agent_reads_of_a_skipped_hook_has_no_path`).
An authorized `luna_session_get` can show later skips in the session's settings.
Luna submits that text only as result data. It leaves declarations behind
links unread and refuses a whole hook file when a known event is malformed.
Tests cover sibling prefixes, nested repositories, registered worktree
redirects, escaping links, linked roots, Windows case and separator variants,
and refused verbatim, share and trailing-dot paths. The Windows alias test
also exercises 8.3 names on volumes that assign them.

| STRIDE | Threat | Status |
| --- | --- | --- |
| T, I | Configuration delivery transfers login or trust state or overwrites the wrong account | **Implemented.** Guest parent sync checks held account identity and continuity under the settings edit lock and takes the Codex usage hold. Startup sync takes the guest maintenance admission guard. Paste reuses the checked editor save, refuses an unconfirmed guest helper exit for both providers, and requires idle for Codex. It compares all TOML comment tokens before and after merging and refuses if any would be lost. See B2 and B10. Only a confirmed move on This PC changes shared rules on rename. The question covers both names and rules already on the destination. The window checks the revision again before a guest rename. The native writer checks a revision covering the approved names, blocked accounts and Library settings. A guest receives no selector decision. The window uses only the approved names after the bound guest rename succeeds. The two writes are separate. Failure of the native move leaves the guest rename in place and raises a notice. Tests include `selector_choice_is_bound_to_both_names_and_the_current_rules` and `failed_shared_move_still_follows_the_guest_folder_and_warns_after_panel_close`. |
| T, E | Guest content reaches host prompts or writes outside the Library | **Partial.** The list tool brings labeled untrusted guest data into This PC agents’ context without a click. A model may follow instructions there. This PC owns the source. Helpers edit a guest copy outside Luna data. Hold directories on both ends and reject links, invalid types, excessive sizes, Windows name hazards and case collisions. Guest edits take effect locally at once. Stage returns outside the host source for acceptance or rejection in Library. A single Accept or Reject takes the target and every page of the diff on screen first. Accept all does not show diffs: its one confirmation names each edit's target, item and files, and reading the text is left to the person (they can open any edit first). Only acceptance permits host layout and distribution. |
| T, E, I | An environment runs, receives, changes or removes a Library item that is only for This PC, or a rule of its own brings one back | **Mitigated** ([ADR-0047](../adr/0047-where-library-entries-run.md)). `library_set_runs_on` is a shared operation: a guest core refuses it, no exchange message carries a place and no MCP tool changes one (`luna_library_list` and `luna_settings_get` read it). Each core takes its own place from where its volume is (`library/runs_on.rs` `here`), never from the settings, and strips what runs elsewhere before reaches, folder rules, audiences and the choice of an account's instructions (`settings.rs` `LibrarySettings::at`; tests `no_folder_rule_brings_back_what_does_not_run_here`, `the_place_comes_before_the_choice_of_an_account_s_instructions`). This PC does not count on that: such an item, its reach and its audience are left out of the exchange and the shared settings (`exchange.rs` `Manifest::for_environments`, read from the settings file at that moment, an error offering nothing; `environments/seed.rs`), so a core that does not know the setting is given nothing new to lay out. Its absence in an environment is no deletion, and a returned delete, rename, item of its name or edit that does not name This PC's current version as its base is refused on Accept and in Accept all, not only in the window (`exchange/host.rs` `Row::refused`; tests `an_environment_cannot_delete_rename_or_replace_what_runs_only_on_this_pc`, `an_edit_of_an_older_version_cannot_replace_what_runs_only_on_this_pc`). An environment that never had the text cannot name that digest. Accept all holds an edit that does name it, with the reason. Copies left while the last ones wait for confirmation are hidden from sessions by what the ledger says Luna laid out, so a rename or a deletion does not show them again (`left_behind`; test `a_copy_left_of_a_skill_renamed_or_deleted_is_hidden`). Residual: environments see such items' names in the settings, not their text. One that is not connected keeps an earlier copy until it is, and an edit it makes meanwhile can be accepted by itself. Until its Refresh, an environment with an older core does not hide copies that wait for confirmation, and keeps an item with an unsent or undecided edit, which its own folder rule can still give. An account's instructions file is read until its removal is confirmed, and one edited by hand stays and is read after that too. Codex takes 3 KB of hidden paths, and copies past it stay visible to its chats. A same-UID guest process can lay out whatever it has in its own volume (R6). |
| T, I, D, E | An MCP Library key or path escapes its item, a stale proposal overwrites a newer edit, or an agent floods or spoofs Review | **Mitigated.** The exchange validates portable names, path components, links, sizes and the whole patched item under the Library lock. A stale base is refused with the current digest. The session ID comes from MCP admission. The native proposal uses a reserved inbox source and the guest can edit only its own working copy. Both retain proposal attribution in their exchange journals. The window shows the connection-bound target and escapes the untrusted session label and reason. A guest UID can misreport its own attribution. Each session has eight pending proposals per target and still shares the exchange's overall limits. Acceptance remains bound to the native Review view and its operator action. Accept all (`exchange/batch.rs`) is one operator action over a plan whose token hashes the source revision, the settings, accounts and ledger layout goes by, and every row's view and reason; a change to any of them refuses the batch whole. It takes only rows a single Accept could take without a further check (no conflict, exclusion, binary file, nothing new that runs or is allowed without asking, pending session request, second edit of the item or a name differing only in case), orders the writes so that the Library is within its limits after each one, holds what has no room, and holds the edits that would make layout stop to confirm removal, judged by the same units and ledger copies a pass uses (`overview.rs` `LayoutCheck`). It archives the previous versions before any write. It goes forward only: each edit is written as single Accept writes it and its row leaves the inbox on disk before the next; a failure stops it, names each accepted edit and leaves the rest pending, and nothing is undone, so no write of someone else's is taken back. A failed inbox save or layout after it adds to that report and never replaces it. A journal written before the first edit lets recovery, which runs before every layout and inbox update, take out of Review the rows whose edits a core exit or failed inbox write left on This PC, matched by content and by the exact spelling on disk, so a rename of case alone is not taken for done before it is. While the Library is already past its limits a batch takes nothing, since any edit could change which items fit. A write that was cut short is finished, or its previous version put back, before the inventory is judged and only in the source the ledger is bound to; recovery makes none of the Library's folders. While neither works no layout runs (`exchange/recovery.rs` `unfinished`): the accounts keep their copies of its item, and Library names it, the reason and the way out. Tests cover traversal, link refusals, session admission, stale bases, supersession, limits, control and bidirectional characters, and Accept all's holds, layout check, limits and write order, stale token and reach, bounds, archive, stop, report and recovery (`exchange/tests.rs` `accept_all_*`, `layout_waits_*`, `a_cut_short_*`, `a_pause_*`). |
| S, T | An agent substitutes items or claims the operator already approved an edit | **Implemented.** Only the matching native window can submit a decision. Bind the click to the target, operation, current source and item, diff and requester. After 120 seconds an unanswered request expires. The item stays pending. |
| T, D | A stale acknowledgment, duplicate return, seed or removal loses edits | **Implemented.** Journal whole items by source incarnation, operation ID, base manifest and submitted hash. Compare under lock and retain pending versions through the decision. Match the acknowledged hash to the current copy before replacing it. Reconcile before seeding, preserve pending returns before Remove and bind last-item removal to guest inventory. |
| T | Library sync follows a planted symlink or junction out of the account folder | mitigated: links are refused on read and write at a copy and below it (`library/files.rs` `read_at`, `read_dir_files`; `library/folders.rs:251`), and above it: every folder between the account's folder (for a Claude Code folder copy an earlier Luna left in its own `library-folders/`, Luna's data folder, so `library-folders/` too; for a copy an earlier Luna laid into a listed folder outside every account's and the data folder, that folder, never one inside them, and none, so no removal, for one in a folder no longer listed) and the copy is looked at before the pass backs it up, writes it or takes it out (a copy no longer wanted, as Luna wrote it or changed there: the note stays for a later pass), and the folders those leftovers leave empty are pruned through no link (`library/folders.rs` `prune_folder_dirs`, the copies' own layout alone), a link or junction there refused before anything is read through it, a link to nothing included, and a path with a `..` below its top refused too, a note in `library-folders/` of any other shape than a copy's place kept and never followed (`library/pass.rs` `folder_copy_place`) and named in the place's problem or the log (`library/files.rs` `no_link_between`, `top_of`; tests `library::pass::tests::a_linked_folder_above_a_copy_is_neither_written_nor_emptied`, `library::pass::tests::nothing_is_taken_out_through_a_link_on_the_way`, `library::pass::tests::a_leftover_behind_a_linked_library_folders_is_not_taken_out`, `library::folders::tests::a_linked_library_folders_is_not_pruned_through`, `library::pass::tests::a_link_to_nothing_above_a_copy_keeps_its_note`, `library::pass::tests::a_note_in_library_folders_that_leads_elsewhere_is_refused`, each a symlink on Unix and a junction on Windows). The account folder itself may be the person's link. Account names reject `.` and `..` (`accounts.rs:49`). Check-then-use remains (R6) |
| T, S | A new account's first sign-in runs on another folder: the accounts root (a link) retargeted, or another folder put at the account's name, between the create and the login, or a live login of the same name on another folder attached to | mitigated: `create_account` makes the folder through the provider's held handle and answers its identity on the drive (`CreatedAccount`); the login carries it (`accountId`), the core starts the CLI only while the folder at that path is still that one (`still_the_account`), and attaches only to a live session whose own folder had that identity as it started (`pty::spawn` `same_account`, `accounts::folder_identity`). Residual, accepted (R10): the CLI opens the folder by path after the check, and a same-user process can retarget the root in that window; it already reaches every account folder (R3). |
| T, D | An account's deletion is led elsewhere: its provider's folder or its own planted as a link or junction, a mount inside it, or the folder swapped between the question and the yes | mitigated: the folder is held to `boundary::account_in` first (neither the provider's folder nor the account's a link or junction, and the account inside the accounts root once both are resolved). Then, under the library's lock, the accounts root in Settings is checked to be the one the deletion started from, and the folder is removed through handles (`held::Dir::remove_tree`, `accounts.rs` `remove_account_dir`): the root opened as it leads (a link of the person's choosing), the provider's folder and the account's opened relative to it as themselves (on Windows any reparse point, not only a link, is refused; on Unix `O_NOFOLLOW`, and both on the root's device), the account's emptied relative to its own handle (a link or junction inside removed as itself, never followed; on Unix the whole tree is checked first and a folder on another device refuses removal before anything goes; Linux also checks mount IDs on held directories, including same-device bind mounts) and then removed. The native window's Delete... names the folder by path and identity on its drive (`account_identity`: volume serial and file id, or device and inode, reached through the same handles), and its yes removes only the folder whose handle has that identity (`delete_account_checked`): one made again at the name is refused with nothing deleted. On Windows the account's folder is held without delete sharing, so it is neither renamed nor deleted by anyone else while it is emptied. Tests: `a_deletion_goes_through_no_link`, `a_deletion_takes_only_the_folder_asked_about` (a folder made again between question and yes; a junction or symlink and a read-only file inside), `held::tests::a_tree_goes_as_held_and_no_further`, `held::tests::another_device_is_not_removed_into` (the device decision; no mount is made in a test), `a_root_changed_under_the_lock_deletes_nothing` (the root looked up again under the lock). Residuals: on macOS a mount is found by its device (`st_dev`) alone, so a same-device mount can still lead deletion into the mounted tree; on Unix, between the last look at the emptied folder's name and its `rmdir`, another empty folder put at the name goes instead and the emptied one stays (R6); a change of the accounts root in Settings is not itself under the library's lock, so one made after the recheck changes the settings but not which folder goes |
| T, E | A Claude Code session's folder-skills plugin — a folder Luna writes and hands the CLI with `--plugin-dir`, whose skills the model then follows — is changed by another user of a shared data folder, or a link or junction planted where it goes leads Luna's writes or removals out of the data folder | mitigated: it lies in `<data>/session-skills/<session>/` (`library/session_plugin.rs`), a name of Luna's own (`paths.rs` `OWN_NAMES`, so the data folder's protection covers it), made through `boundary::private_chain` from `session-skills` down (each folder a folder, no link or junction, this user's, private; the data folder itself is never reapplied an ACL, so a shared one keeps the person's, test `the_data_folders_own_access_is_not_touched`) and every file through `secret::write_private_as`, so another user can neither add to it nor change it. Writes and every removal (a start, a start with none, a chat's or a helper's delete, the sweep) look first at `session-skills` and the session's folder and do nothing, logged, where either is a link or junction (`plain_chain`; tests `a_link_at_session_skills_is_left_alone_by_every_path` and `a_link_at_the_session_folder_is_left_alone_by_every_path`). It is made afresh at every start and turn and never read back; a refusal starts the session without its folder skills and says so (`library.skills-off`, to a helper's parent too). It holds only copies of library skills the session is given (read with no link followed: `skill_files`, `read_dir_files`), and is taken away with the session (`drop_plugins`). A leftover of a core that died or a refused launch is swept once its session is neither running nor a helper and the folder is ten minutes old (`pty/probe.rs`). Residual, accepted: the folder is read by the CLI as the same user, so a process running as that user can change it, as it can the library itself |
| T, E | A file in the Library's folder, by an editor, a session or a `git pull`, becomes a hook that runs | mitigated: the folder is only compared and shown. What runs is a version in `<data>/library-hooks/<digest>/`, private to this user, made by a yes in the window alone. A version whose bytes differ is written again only from bytes with the approved digest, else its entries come out (tests `what_the_library_folder_holds_does_not_run`, `a_version_is_only_the_files_that_were_approved`). `luna_library_propose` and a return from an environment know no hooks (test `neither_side_takes_what_was_not_asked_for`) |
| T, E | A skill that a session proposes, or an environment returns, carries what runs or is allowed without asking: hooks, a Claude Code plugin, `allowed-tools`, a command in its text, an MCP server for Codex | mitigated (`library/skill_runs.rs`, [ADR-0049](../adr/0049-shared-hooks-run-only-what-the-person-approved.md#amendments)): the whole folder is compared with the copy it would replace. Added or changed hooks (in any `SKILL.md` of the folder) and plugin files (with `.claude-plugin` at its top) are refused to the session, and Review offers only Reject for them, checked again when the person decides. The rest is named above the diff and held from Accept all, and where the names do not fit in the window, Accept waits until their end has been in view (`accept_waits_until_a_long_notice_has_been_read_to_its_end`, `accept_all_takes_no_edit_that_runs_something`). The front matter is parsed as YAML, and what two parsers could take differently (anchors, tags, merges, a key given twice, a line at the margin that starts no key, a comment after a value that allows something, unusual line breaks) counts as unreadable: refused to a session that adds or changes it, named to the person, and a script changed beside it is named too. Nothing is cut from the list: changed files past six are counted, and an edit with more than 64 other things is refused. Where the list does not say all that a file brings (a long value, one with something in it spelled out, front matter that cannot be read, servers), the diff shows every line of that file, those the edit left alone too (`what_an_edit_runs_is_all_in_the_text_where_the_notice_cuts_it`). A command keeps its lines, each drawn behind its number, so a comment cannot seem to take in the command after it (`a_value_stands_as_it_runs_or_is_spelled_out`). Luna's words, the quoted path and the skill's text are drawn apart, invisible characters escaped, so a file name or command cannot pose as Luna's. Tests: `skill_runs.rs`, `a_session_cannot_propose_hooks_or_a_plugin_and_can_edit_beside_them`, `a_session_in_an_environment_cannot_propose_hooks_either`, `hooks_from_an_environment_can_only_be_rejected`, `what_an_edit_runs_is_named_and_waits_for_a_single_accept`, `a_script_changed_beside_front_matter_that_cannot_be_read_waits`. Residual: a tool that allows `git`, `ls` and the like is named itself, but a script changed later beside it is not, though unusual options of `git` can start one; with a tool that allows any file to be run, such as `Bash(sh *)`, a changed Markdown file or picture is not named, though a shell can be given one; a process of this user that can write the Library folder puts them there without Review (R3), and the skill's page then names them; text that merely tells a model to run something is the person's to read; a later CLI may run something this check does not know (the `cli-upgrade` skill) |
| T | A hook of the Library changes or removes a hook of the person's, or runs beside a copy of itself | mitigated: Luna's entry stands in a group of its own and is changed or taken out only where it is found once with just the values the index has, noted before and after each write. Anything else is left and asked about, for the file's revision that was shown. A removal that moves other hooks to places Codex has approved or switched off is made only once the person was told of just that. The account's own equal hook is replaced in one write, and one with more than the form holds is left. Shared settings and Paste leave out whatever names a script of the Library's and keep the target's. A kept hook goes back in with all its fields, or the copy is refused and names it. A version is one hook's alone, so no entry is two hooks' to take out. Tests: `ticking_again_asks_about_whatever_runs_a_script_of_the_librarys`, `a_version_is_one_hooks_alone_and_a_rename_moves_only_its_name`, `a_sync_spreads_no_kept_hook_and_takes_none_away`, `a_copy_leaves_a_kept_hook_with_all_its_fields`, `paste_over_an_events_hooks_leaves_a_kept_one_of_the_librarys`, `an_entry_changed_by_hand_is_the_persons_to_say`, `a_write_cut_short_leaves_no_doubt_whose_entry_it_is`, `codex_keeps_its_word_on_the_hooks_behind_one_that_goes`, `an_accounts_own_hook_gives_way_to_the_shared_one_and_never_runs_beside_it`, `a_copy_of_an_accounts_settings_carries_no_shared_hook` |
| D | A guard goes without a word: its entry is taken out over a file that does not read for a moment, or its script is swept while an account still names it | mitigated: an entry comes out only where its files are read and proven wrong, or for a Claude Code on record that would misread it, and the log says so. A version is swept only once the hook files of every account are read and none names it. An update that has to be asked about leaves the version before running. A script name that PowerShell would not run is refused. Tests: `a_read_that_fails_takes_no_guard_out`, `a_file_beside_an_intact_script_that_does_not_go_takes_no_guard_out`, `a_version_that_an_account_still_names_is_not_swept`, `a_version_stays_for_the_accounts_of_a_folder_before`, `codex_keeps_its_word_on_the_hooks_behind_one_that_goes` |
| E | A path in a hook's command is read by a shell as more than a path | mitigated: the command is one interpreter from a fixed list and one script, both by full paths that hold no quote, control character or anything a shell expands, and the script's name is letters, digits, `.`, `_` and `-`. Claude Code gets them as `args`, without a shell; one on record before 2.1.139, which would start the bare interpreter, gets no entry (test `each_cli_gets_one_program_and_one_script`). Residual: such a Claude Code started outside Luna |
| T, E | In an environment, the agent changes a hook's script, its entry or the interpreter | accepted, and said on the page: the agent's user owns every file there, so a shared hook guards against mistakes, not against the agent. Where a session of Codex is confined and cannot write there, the checks of This PC hold: Codex's grant is for the entry and script that match the version This PC sent alone (test `a_script_altered_inside_gets_no_grant_and_is_sent_again`). What is done there stays there: no hook, script or tick comes back to This PC (B10) |
| E | An account made anew under a deleted one's name runs the hooks that one had ticked | mitigated: a deletion, a rename onto the name and a creation in Luna each drop the name's ticks and record under the accounts' lock, and are refused where the index cannot be read (test `the_index_follows_an_account_by_its_name`) |
| T | The library's pass writes over or takes out a file that is not Luna's copy, or loses a person's edit of one without a trace | mitigated ([ADR-0030](../adr/0030-scope-of-0-20.md): the library overwrites what Luna manages and leaves foreign files alone): only a destination the ledger names (`<data>/library-state.json`, written owner-only: a copy Luna wrote, one it adopted as byte for byte the library's, the whole folder so) is written over, put back or taken out; anything else where a copy goes is `taken` and left as it is, and a place Luna marked as the person's (`disowned`) is never adopted, whatever it comes to hold. In a skill's folder only the files Luna wrote and the library's are looked at (`luna_part`): what a person or a tool adds beside them is never compared, backed up or removed, and the folder goes only if that leaves it empty. A copy an earlier Luna laid into a listed folder itself loses its note once changed there, and the file stays as it is. A note of a place in no account listed now, nor a listed folder, nor `library-folders/`, is kept and nothing there touched; one in `library-folders/`, a Claude Code folder copy an earlier Luna left, is taken out whatever account it was for, changed there or not, a listed folder around it notwithstanding (backed up first), and only the folders of its layout that this leaves empty go. What a change there had made is written to `library-backups/` (owner-only files; refused where that folder is a link or junction, `backups_are_lunas`) before the library's goes over it or it is taken out, a backup that will not write leaving it as it is; each file of Luna's part is looked at again right before its own write, rename or removal, and the copy put back as it was and left for the next pass where one changed meanwhile or a step failed (`write_over`, `take_out`); a link inside a copy is read past, never followed or removed; each is logged with its path and its backup. A write that stops partway notes as Luna's only what is now the library's (`noted_after_failure`). The 30-day sweep takes out only folders of Luna's own slot naming, never a link (`sweep_backups`); 0.19's `library-blobs/` goes only at the first save of 0.19's ledger, a link there as itself (`drop_old_blobs`); a Codex plugin manifest goes only where the ledger notes Luna wrote it, and neither it nor a copy is touched through a link anywhere below the account's folder (`codex_manifests`, `no_link_between`); nothing under 0.20's marketplace folder `plugins/cache/luna/` is touched but the skill copies the ledger notes there, which go as copies no longer wanted: its manifests and folders stay, inert, for the switch to 0.21 to remove by hand; a skill is deleted from the library only where neither `skills` nor its folder is a link (`library_delete_skill`). (`library/pass.rs` `pass`, `library/files.rs`; tests `library::pass::tests::what_luna_did_not_write_is_left_alone`, `a_copy_changed_or_deleted_there_is_the_librarys_again`, `unwanted_skills_go_and_edited_account_instructions_stay`, `a_changed_copy_is_not_written_over_without_its_backup`, `what_others_put_in_a_skill_folder_is_left_alone`, `a_copy_saved_while_the_pass_writes_it_is_left_for_the_next`, `a_refused_rename_leaves_the_copy_as_it_was` (Windows), `a_write_left_partway_notes_only_what_it_wrote`, `a_link_inside_a_copy_is_read_past_and_left`, `an_account_not_listed_keeps_its_notes`, `an_old_copy_changed_in_a_listed_folder_is_left_to_the_folder`, `a_listed_folder_inside_an_account_keeps_a_changed_copy`, `a_folders_changed_copies_are_written_over_and_taken_out`, `library::folders::tests::copies_an_earlier_luna_left_for_claude_sessions_go`, `only_the_copies_own_folders_are_pruned`, `library::pass::tests::a_changed_leftover_under_a_listed_folder_is_backed_up_and_taken_out`, `a_ledger_with_0_19_s_kept_copies_loads_and_leaves_them_be`, `library::files::tests::backups_are_kept_and_swept_in_luna_s_own_folder_alone`, `the_old_blobs_go_with_0_19_s_ledger_alone`, `library::folders::tests::only_a_manifest_luna_wrote_is_taken_out`, `a_manifest_behind_a_link_is_left_alone`, `library::reach::tests::a_rename_on_0_19_s_ledger_keeps_its_kept_copies_the_persons`, `library::commands::tests::a_skill_is_deleted_only_from_the_librarys_own_folder`, `library::audience::tests::chats_copies_laid_out_before_go_once_as_luna_wrote_them`, `a_chats_copy_edited_there_is_the_person_s_and_said_once`, `an_edited_chats_copy_is_not_written_over_by_every_session_s_instructions`, `a_chats_copy_in_an_account_not_listed_waits_for_it`, `a_chats_copy_goes_with_a_session_on_its_account_and_one_saved_meanwhile_is_left`, `a_chats_copy_held_open_goes_at_the_pass_after_it_is_let_go` (Windows), `a_link_in_a_chats_copy_s_place_is_left_alone`). Account instructions no longer wanted are removed only when their bytes match the ledger's hash. An edited copy stays, including a copy of a deleted entry or while the instructions folder fails to list. The pass drops its ownership note and records its path as the person's (`disowned`), so later syncs leave it there even if its bytes match what the library wants. The log records the change once (tests `a_chats_copy_rewritten_without_the_line_is_the_person_s_while_its_note_tells`, `old_chats_copies_use_the_hash_when_the_library_listing_fails`, `old_chats_copies_use_the_hash_when_the_library_entry_is_deleted`). When an every-session entry wants the same path, `audience.rs` `edited_chats_copy` recognizes an edited old chats-only copy by its opening line or the hash of that line plus the matching library text. With the line removed, recognition can fail if the matching text changed, was deleted, cannot be read, or the instructions folder cannot be listed. If recognition fails and the pass has a usable every-session replacement, it backs up and replaces the edited copy. Residual, accepted: some editors briefly leave a path empty during an atomic save. If a pass sees that gap at a wanted path, it clears the disowned mark and records ownership when it lays down the library copy. If the editor then saves its version, the next pass backs it up and replaces it. An edit of a copy still managed by Luna in an account lasts until the next pass (before every session start: Claude Code's `/memory` on the account's `CLAUDE.md` and skill-creator's edits of a laid-out skill are undone so), kept in the backups for 30 days; a file put in the place of Luna's copy while its note stands is written over as Luna's, backed up too; the look again before each file narrows a CLI's save racing the pass to the instant between it and that file's rename, not to none (R6); a file a person adds byte for byte what the library later adds is taken for Luna's; foreign content placed in Luna's own data folder under `library-blobs/` or named as a backup is taken for Luna's; ownership goes by the path, so a different account registered later at an account's old path is managed as that one; the backups have no size cap; a same-user process that can write the ledger can make Luna claim a file (R3) |
| T | Luna deletes a worktree it should not, or one a session or helper is in | **closed by removal** (0.20, [ADR-0030](../adr/0030-scope-of-0-20.md)): Luna creates, inspects and removes no worktree; no chat's delete, helper's delete or sweep touches one, and `luna_session_spawn` and `luna_session_delete` refuse the `worktree` and `dropWorktree` arguments (`mcp/args.rs` `worktree_instead`). What Claude Code makes under `<folder>/.claude/worktrees` and Codex under `<CODEX_HOME>/worktrees` is the user's, 0.19's included. What stays is a read: `checkout::project_of` and `root_of` read a `.git` file and run `git check-ignore` to tell which project a session's folder belongs to (no write, nothing deleted), and a chat's Git worktree box is a flag to the CLI (`--worktree`), for a folder in a git repository only. An existing worktree is classified only after bounded, no-follow reads verify its Git registration and check each path component on a plain absolute path (`checkout.rs` `registered_repo_of_linked`, B5). The Git subprocess and its residual are covered below (R13). Was F6 and the sweep's `Hold`/`Look`/`entering` machinery of 0.19 |
| I | OAuth refresh exposes tokens | fixed (F5); errors are logged without token values |
| T, E | The settings sync copies one Codex account's hook trust (`hooks.state`: each reviewed hook's source and hash, 0.169.0) into every other, so hooks nobody there reviewed run there, and drops the account's own | **fixed** (F16): the sync keeps the child's `hooks.state` and never writes the parent's, as it keeps its trusted `projects`; the hooks themselves, taste, still travel; the child's kept tables go under headers of their own whatever form it wrote them in, and the copy is parsed before it is written (`account_settings/sync.rs` `CODEX_KEEP_UNDER`, `headed`; test `a_sync_keeps_each_accounts_own_hook_trust`) |
| T, E, I | The list of a Claude Code account's trusted folders, or taking one back, writes outside the account, widens what it trusts, hides a trust, or looks where the config leads | mitigated: the account is an `AccountPath`; `claude_untrust_folder` takes a name of the list as text, opens no path by it and can only remove that entry's mark (`claude/trust.rs`), under the CLI's lock and never through a link (`claude/config.rs` `edit`). A config that will not read is an error, never an empty list. What decides whether another folder keeps one trusted (`claude/trust/rule.rs`), for the list and for New chat, is looked at only where its text is a plain path on a disk of this machine, link by link from the drive down, so a name in the config, a link on the way, a `.git` that is a link, the pointer in a `.git` file and the `commondir` it leads to cannot lead to a share or a mapped drive; there, and wherever Luna is not sure, the answer is that it is not known, never that Claude Code will ask. An answer takes 3 seconds at most. Tests: `a_trust_taken_back_takes_the_one_mark_and_nothing_else`, `a_config_that_will_not_read_is_no_empty_list`, `a_trust_is_not_taken_back_through_a_link`, `a_name_the_cli_does_not_use_is_told_from_one_not_looked_at`, `what_leads_to_another_machine_is_not_looked_at`, `another_spelling_of_a_marked_folder_is_not_known`, `a_look_that_hangs_holds_up_no_answer`. Residual: another trusted folder can leave one trusted after its mark is gone, which the list says (`without`); a folder replaced by a link between the check and the look is followed, by someone who can write in a project the person trusts |
| T, D | A refused refresh wipes a login that still works: the tokens blanked over a newer one a CLI or a login saved meanwhile, over a refusal that was no verdict on the token, or after the locks went stale mid-exchange and a CLI rotated the token; or a sign-out leaves the file half written | mitigated: Luna blanks `.credentials.json`'s tokens, as Claude Code does, only on a 400 or 401 `invalid_grant` not marked `account_on_hold` (as a string or an object `error`, `claude/oauth.rs` `refusal`), under the CLI's two locks, only if the refusal came back within 30 s of reaching for them (half their 60 s stale window; the exchange's own deadline is 20 s, `SIGN_OUT_WITHIN`, `EXCHANGE_DEADLINE`), and only if the file re-read there still holds the refused token; every other field is kept, and the file is replaced through a private temp file and a rename only, never written in place (`sign_out`): a rename refused leaves the file as it was. Tests: `a_refusal_through_refresh_signs_out_only_while_sure` (the production refusal arm: blanked; a newer token left alone; a refused rename leaves the file and posts the token no more; a late refusal touches nothing), `a_refused_token_still_on_disk_is_blanked_and_nothing_else`, `only_a_bad_grant_is_a_sign_out`. Residual: a writer that ignores the locks between the re-read and the rename is overwritten, as with a renewal |
| T, E | Another OS user who can write an account folder steers its CLI: its config (`settings.json`, `config.toml`), its credentials, its hooks and skills, or Codex's `cap_sid`, which names the capability SIDs its Windows sandbox grants itself on each writable folder and is reused unchecked (0.167.0, [cli-compatibility](../cli-compatibility.md)), so a SID of theirs written there is granted Modify on what the chat's sandbox may write | **precondition, not mitigated by Luna**: the account folders, and the accounts root above them, must be writable by this user alone. They are the CLIs' own, not Luna's data folder: Luna neither makes them private nor checks their ACL, and reads no `cap_sid`. Where another user can write them, they hold that CLI whatever Luna does |
| T, D | The library panel's edits (the system texts' overrides, which tell every lead, helper and chat Luna starts its role, [ADR-0026](../adr/0026-session-roles-at-memory-level.md); a skill's SKILL.md; an instructions file) are led out of the library's folder through a link, a junction or a FIFO planted in it, or lose a save to a change made meanwhile | mitigated: The window's commands for them (`library_check_system`, `library_system_compare`, `library_system_reset`, and `library_read`/`library_write_checked` with `{"system": name}`) take only a system text's name (`library/system.rs` `text_of`), reach only `<library>/system/<name>` and Luna's backups, refuse a link or junction anywhere below the library's folder on the way (`system/`, the override's folder, anything in it) or at `library-backups/` (checked a private folder of this user's, `boundary::private_chain`, before anything moves), check that what is there resolves inside the library (`inside`, on `boundary::walk_down`), refuse anything but plain files and folders in a folder they move (a FIFO there would hold the library's lock) and a save over its kind's cap (8 KB a role's text, 4,000 bytes a note); Back to Luna's moves the folder whole into the backups by a rename (across volumes: renamed aside within its own volume, copied, removed only once the copy has the same files and hashes, else kept aside and named in the window). The library's folder itself may be a link of the person's choosing. A skill's SKILL.md and an instructions file, read and saved by `library_read`/`library_write_checked` and made by `library_new_skill`/`library_new_instructions`, are walked down from the library's folder the same way (`inside`), opened relative to held folders without following a link or waiting on a FIFO (`held::Dir::open_file`) and written over nothing but a plain file, so a `skills/` or a skill's folder planted as a junction to an account's leads no save there (`the_editor_reads_and_writes_nothing_through_a_link`, `a_fifo_in_the_editor_s_place_holds_nothing_up`). `library_write_checked`, the editor's save, goes further: it is bound to the library's folder by its identity on its drive as read and writes through a handle held to it, the folders below opened or made relative to that handle as themselves, the file's revision checked through the handle before the temp file is written and again right before it is renamed onto the name (made only where nothing is, where nothing was read), so a library folder that is a link retargeted, or a folder made again at its path, between the read and the save gets nothing, Overwrite included (`held.rs`; `a_save_holds_to_the_file_and_the_library_it_was_read_from`, `a_save_goes_into_no_folder_but_the_one_read_from`, `a_library_not_there_when_read_is_made_by_the_save_alone`, `held::tests::a_held_folder_is_the_one_opened_whatever_the_link_does_after`). The exception is Overwrite, offered once a save found the file changed: it skips both revision checks and replaces whatever plain file is at the name, or makes the file where nothing was read, still through the held folder and refusing anything but a plain file (`library/commands.rs`, `force`). Residual: a program that writes the file without Luna's lock can change it between that last check and the rename and lose its change (R6). The skill rename (`library_rename_skill`) refuses a link, a junction or anything but plain files and folders in the skill, and moves it without replacing what is at the new name (`rename_no_replace`; `a_skill_is_renamed_whole_or_put_back`, `a_move_never_replaces_what_is_there`). Tested by `no_name_but_a_system_text_s_reaches_anywhere`, `a_link_on_the_way_is_neither_read_nor_written_through_nor_taken_out`, `a_link_above_what_is_changed_is_refused`, `a_fifo_in_the_way_is_refused_without_waiting` (Unix), `an_oversized_override_is_not_saved_and_one_too_large_to_edit_not_opened`, `back_to_luna_s_keeps_all_of_the_folder`, `a_reset_across_volumes_loses_no_save_made_while_it_copies`. Residual: across volumes, a write through a handle already open on a file of the override's folder that lands after its copy is checked is lost when the folder is taken out (a same-user program's, as in R6). `library_open` hands the file manager the library's folder or a skill's, by a checked skill name, and nothing else. Moved from B1 with 0.20 |
| I, D | A folder check reads files a project controls or is held up by the folder: the new-chat dialog's look ahead of Create (`chat_folder_check`), every chat start and every spawn (`pty/folder.rs`) | mitigated: the folder must be an absolute plain path (`AbsPath`, boundary.rs) before anything is looked at, a spawn's named one at the MCP edge before its arguments are read, where one whose text names a network share is refused too (`mcp/dispatch.rs` `folder_arg`, `boundary.rs` `agent_folder`, B5); the check opens no file and runs no git, it only asks whether the folder is one and whether it or a folder above it has a `.git` (`folder_check`, `in_git_repository`); the dialog's look runs off the window's thread; what goes back is a refusal or whether the folder is in git, no file content. Tests: `mcp/dispatch.rs` `a_spawn_s_folder_is_typed_before_anything_is_made`, `an_omitted_folder_is_held_as_a_named_one`, `pty/folder.rs` `a_folder_that_is_not_there_is_refused`, `a_worktree_needs_a_git_repository_and_is_offered_only_in_one`. **Residual**: a folder on a network share that does not answer (the person's, or a drive letter mapped to one) holds the look with no deadline; off the window's thread, it holds only that dialog's answer (Create waits), that start or that spawn. Moved from B1 with 0.20 |
| D | Reading what an account's and a project's Claude Code settings say holds a start up: the new-chat dialog's defaults (`claude_defaults`, `claude/defaults.rs` `resolve`, `read_settings`), a helper's spawn and `luna_account_get` (`claude/defaults.rs` `flags`), and every Claude Code chat's and helper's start (`pty/start.rs` `claude_settings_dirs`, for `permissions.additionalDirectories`) read the account's `settings.json` and the project's `.claude/settings.json` and `settings.local.json` | mitigated: each, and the managed settings file, its managed drop-ins, the account's `settings.json` for the model restrictions (`claude/models.rs` `restrictions_in`) an account's settings file the settings sync copies (`account_settings/sync.rs`), and every Codex `config.toml` read through `codex/config.rs` `read` (the sync's child, the new-chat defaults' and a session's server layers, the project's among them) and Codex's `rules/*.rules` beside them (`codex/rules.rs`, up to 256 entries and 1 MiB a folder, parsed and never run, only whether one may allow told), is read by `boundary::read_settings_file`: opened without waiting (`O_NONBLOCK` on Unix), read only where the opened handle is a plain file, so a FIFO or a device at the name, or one a link leads to, is refused at once, and no further than `SETTINGS_MAX` (4 MiB, a real file being a few KB), a larger file refused whole; for model and effort, a refused file says nothing, and New chat names it as unread. For permission mode, a refused file or a `permissions.defaultMode` that is no plain word prevents Luna from applying Auto (`claude/defaults.rs` `read_layers`). A link at the name is followed to a plain file, as Claude Code follows it (a settings file kept with dotfiles is a link): it leads to nothing the folder's writer could not put there as a file. The account and folder are typed first: the window's as `AccountPath` and `AbsPath` (B2); `luna_account_get`'s account is one Luna lists, picked by its name, and a `folder` it names is an `AbsPath` checked at the MCP edge (a blank one is none named); that folder, or the caller's own where none is named, is refused in or above Luna's data folder as a spawn's is, before any account or settings file is read, though a link in the folder is still resolved as it is looked at (`mcp/dispatch.rs` `folder_arg`, `agents/admission.rs` `refuse_luna`). On Windows a folder either tool is named whose text names a network share, in any spelling (`\\server\share`, `//server/share`, `\\?\UNC\…`, `\\.\UNC\…`; `boundary.rs` `agent_folder`, `share_host`), is refused, with word to map it to a drive letter: looking at it, Luna would connect, as the user, to an SMB host the caller named, and Windows would offer that host the user's NTLM credentials. A spawn naming no folder can look for a worktree at its caller's shell folder (`agents/spawn/folder.rs` `caller_worktree`). The shell folder is looked at only as a plain absolute path on a share its caller's folder is already on, or on a local path, and is taken for none otherwise (`boundary.rs` `derived_ok`: no device or verbatim form, `\\?\GLOBALROOT\…`, `\\.\…` and `\??\…` among them, no relative path or `..` part, then `foreign_share`); so are a helper's saved cwd as it is taken back after a restart (`background/persist.rs` `home_of`, which then takes the helper's folder) and a Codex rollout's cwd (`codex/session/rollouts.rs` `in_folder`); a caller's shell folder in Luna's own folder is none too, before its `.git` is read; a spawn refuses Luna's folder before it reads the folder's `.git`, and the project that file leads to after; a spawn started afresh after a restart holds a kept folder other than the caller's own to `agent_folder` again, its caller told why (`agents/spawn/settle.rs` `named_folder_holds`). An existing linked worktree must also pass registration checks, which refuse UNC paths before opening any marker. A drive letter mapped to a share is taken: the person mapped it. The window's own folders, the person's choice, are not held to this. **Residual**: the check is of the text; a link inside an accepted folder (a symlink or junction such as `sub`, `.claude\settings.json` or `.codex` leading to `\\host\…`) is followed by `refuse_luna`'s resolve and by the settings reads. That is within the project writer's reach, which is the project's (ADR-0030), and the CLI started there follows the same link. What it and a spawn take of a Codex config's `model` (`codex/defaults.rs` `flags`) goes on only as a model id, at most 256 ASCII letters, digits and `-._:/@+` (`model_id`), else as none, so a project's file does not come back as text. Tests: `mcp/dispatch.rs` `an_account_s_folder_is_typed_before_anything_is_read`, `a_folder_on_a_network_share_is_refused_by_both_tools` (Windows), `an_omitted_folder_is_held_as_a_named_one`, `boundary.rs` `a_share_and_its_host_are_told_by_the_text`, `checkout.rs` `a_worktree_pointing_at_a_share_leads_to_no_repository` (Windows), `a_worktree_s_repository_is_taken_only_as_a_plain_path`, `boundary.rs` `a_derived_path_is_looked_at_only_as_a_plain_one`, `background/events.rs` `where_a_helper_works_does_not_follow_its_shell`, `agents/spawn/settle.rs` `a_kept_folder_no_agent_may_name_is_refused_on_the_restart`, `codex/defaults.rs` `flags_pass_on_a_model_only_as_a_model_id`, `boundary.rs` `a_settings_file_is_read_only_as_a_plain_file_within_its_cap`, `a_fifo_in_a_settings_file_s_place_holds_nothing_up` (Unix), `claude/defaults.rs` `a_project_settings_file_too_large_or_no_file_says_nothing`, `pty/start.rs` `a_settings_file_too_large_or_no_file_adds_nothing_and_holds_no_start`, `codex/config.rs` `a_config_too_large_or_no_file_does_not_read_and_holds_nothing_up`. Residual: Claude Code's own state files in the account (`.claude.json`, `.credentials.json`, the model catalog) and the Codex lookup files read by `read_or_empty` or the new-worktree role mirror are still read whole with `read_to_string`, a link followed and, on Unix, a FIFO waited on; each holds only the thread it runs on and writes nothing |
| I, D | A Codex project steers the core's auto-compaction estimate to a catalog at a relative path, share or device | mitigated: the chat mirror reads catalog settings from the system, account, trusted project and managed layers (`codex/config.rs` `compaction`). The helper takes the app-server's merged config (`codex/snapshot.rs` `compaction`). It refuses relative paths, share and device spellings before opening the catalog (`codex/compact.rs` `local_catalog_path`). The bounded settings reader supplies catalog data, and the pane's context meter tooltip shows only a derived estimate. Tests: `the_project_catalog_needs_codex_trust`, `catalog_paths_refuse_share_and_device_prefixes_before_a_read`, `the_config_stack_and_the_catalog_are_read_where_codex_reads_them`. A local filename can still lead through a link, as for settings above |
| S, T, E | Inherited Git overrides or a project's Git config steer the core's worktree classification or start a program as the core | mitigated (`checkout.rs`): the executable comes from an absolute `PATH` entry. The core scrubs inherited Git overrides and runs `check-ignore` with explicit worktree and Git directory arguments. Luna builds that directory under its private core directory, with Luna's config and an empty index and object directory. Only bounded data from the checked common directory's `info/exclude` and the user's global excludes is copied. Worktree `.gitignore` files supply per-directory rules. The query has private home paths even on older Git and reads only Luna's config. A separate global-only lookup parses checked copies of personal config files with Git's include processing disabled. It follows bounded unconditional include edges and skips repository-conditional targets. The lookup follows checked personal exclude links outside the worktree. Relative settings and absolute paths below the worktree are read without following links within the checkout. An empty `GIT_ALLOW_PROTOCOL` and `GIT_NO_LAZY_FETCH=1` add defense in depth. A tracked path in an ignored directory counts as ignored. An absent sparse `.gitignore` from the index is not seen. A repository override of `core.ignoreCase` can differ from Luna's platform default. The query uses the user's global excludes in place of the repository's core.excludesFile and any repository includes. Missing Git, an error, stderr, a deadline, or indeterminate excludes fall back to the checkout. The core sweeps private probe directories left by an earlier core after acquiring its instance lock. Tests compare the isolated and ordinary Git answers and verify that the ordinary probe runs a fixture FSMonitor hook while the isolated probe does not. Residual: R13. |
| T, D | A missing, replaced or unreadable library source or ownership ledger causes Luna to remove its account copies | mitigated: the pass reads inventories and files relative to the held source directory and rechecks its identity at the configured path. Layout pauses when a required inventory or the ownership ledger cannot be read. The ledger binds the configured path and directory identity on selection or layout. A mismatched path or identity pauses layout and new session content until explicit source selection or confirmation of a replacement with a token tied to both bindings. Launches read role and note overrides through the confirmed root, use bundled texts while it is unconfirmed, and keep account skill hiding in effect. Invalid account instructions reaches freeze affected destinations and their ledger records until repaired. Confirmation of removal of all copies of a kind uses a separate token tied to the source directory and the set of old destinations. These tokens are deterministic: a token for the identical state can confirm it again. The panel sends a token only for the corresponding confirmation action. Automatic layout on opening the panel sends no token, so the existing source and removal checks still apply. Creation works through held folders and cannot recreate a missing tracked inventory. A ledger that will not parse is taken from the copy kept at its own save, never from one older than it, which could claim a file that is the person's by now (the files' times say which is older, so a clock set back between a save here and one by an earlier Luna, then a power cut, can pass an old copy; an edit it writes over is backed up). Without such a copy a bad plain ledger is renamed within the data folder without replacement, keeps its access, and blocks future layouts until restored (`library/overview.rs`, `library/commands.rs`, `library/skills.rs`, `Ledger::for_layout`). Tests include `a_retargeted_library_is_not_the_root_that_was_read`, `deleting_the_last_entries_removes_their_copies_only_after_confirmation`, and `a_corrupt_ledger_is_quarantined_and_layout_stays_paused_until_it_is_restored`. Residual under R6 applies to entries moved individually while the inventory is read |
| T, D | Two cores migrate old note overrides in one library, or a link is planted at the source lock | mitigated: startup holds the data-folder library lock and then the private `<library>/.luna-note-merge.lock` through recovery, discovery and backup. A link at the lock path is refused and a lock failure leaves the old notes in place (`library/system.rs` `lock_note_merge`; tests `two_merges_at_once_lose_nothing` and `a_link_at_the_merge_lock_leaves_the_old_note_in_place`). The source folder itself can be the person's link. R6 still applies. |

### B6. Window process to update server

| STRIDE | Threat | Status |
| --- | --- | --- |
| T, S | On-path attacker or compromised release host serves a malicious build | mitigated: HTTPS endpoint on GitHub Releases and a minisign public key pinned in the app (`src-tauri/updater.json`, compiled into `desktop/updater.rs`, which the release scripts read too; Luna 0.19 pins the key in its updater plugin); an unsigned setup is refused, as Tauri's plugin refused one |
| T | Signing key theft | reduced: the key is a secret of the `release` environment, handed only to the release workflow's sign job on a `v*` tag after a reviewer approves ([releasing.md](../releasing.md)); a leak is still accepted (R7) |
| T, E | A dependency's code (a build script, proc-macro or frontend tool in the build, or a crate the signing ran) reads the signing key, or gives it away through what it signs | mitigated (audit finding, High; the nonce channel, 0.20): the build job holds no secret and signs nothing (`build-windows.ps1`). The sign job, on a fresh runner with only the signing files checked out (the release scripts and `updater.json`) and the bundle held to the build job's checksums, runs no dependency's code, no build and no container: the key is handled by the runner image's own OpenSSL (Ubuntu's `/usr/bin/openssl`, a 3.x; for `release.ps1 -Local` on Windows the one Git for Windows carries, a 3.x or a 4.x, found under the `InstallPath` its installer registered in `HKLM\SOFTWARE\GitForWindows`, which only an administrator can change, never through `PATH` or by running `git`; `Get-OpenSsl -ForKey`, `Get-GitForWindowsOpenSsl`) and the release scripts' own PowerShell alone (`release-sign.ps1`, `release-lib.ps1` `Invoke-ReleaseSign`). OpenSSL derives the scrypt stream that opens the key (libsodium's and minisign's parameters, a key past what the Tauri CLI and minisign make, p over 64 or N over 2^20, refused on purpose, `Get-MinisignScryptParams`, `Get-ScryptStream`), makes its public half and signs, Ed25519 as RFC 8032 has it, deterministic; the scripts check the key's BLAKE2b checksum (`Get-Blake2b`) and that the public key it carries is OpenSSL's of its seed (`Read-UpdaterSecretKey`), hold it to the public key the signature is checked against before anything is signed, compose the trusted comment as the installer is signed (`New-UpdaterSignature`), and hold each signature's S to the one RFC 8032 makes for that key and message (`Assert-Rfc8032Signature`). With OpenSSL's verification under the pinned key that holds R to the RFC's nonce: a valid Ed25519 signature whose nonce r someone knows gives them the key (a = (S - r)·k⁻¹ mod L), so a signer that chose its nonces could leak the key in signatures no verifier refuses, and here none passes; the same bytes always sign the same. The key reaches OpenSSL on its standard input, or in a file encrypted under a random password made for the call, that one by the name of a variable in OpenSSL's own environment (`-passin env:`); the key's own password goes on OpenSSL's standard input as its UTF-8 bytes (`-pkeyopt_passin pass:stdin`), the bytes the Tauri CLI and minisign derive the key from, where Git for Windows' OpenSSL reads an environment variable through the ANSI code page; one OpenSSL could not take whole that way (a control character, more than 1023 bytes) is refused. Neither is ever on a command line, and OpenSSL is the only process the scripts start while they hold the key, every run with the release environment's key variables taken out of its environment. Every message is fixed text, with nothing of the key's or of what OpenSSL printed, whose error output is dropped unread (`Invoke-OpenSsl`). The `.sig` is then held to its exact form in printable ASCII, every trusted-comment field to an exact grammar (`timestamp:` the date signed, `file:` this installer's name, `version:` this version, `core_fingerprint:` this core) and nothing more (`Assert-UpdaterSignatureForm`); OpenSSL verifies the Ed25519 signature over the installer's BLAKE2b-512 and the global signature over that signature and the trusted comment under the pinned public key, and must refuse the same check over one changed byte (`Assert-UpdaterSignatureVerifies`); and the bundle must be file for file, hash for hash, what it was before the signing (`Get-BundleState`). Only then does the `.sig` go into the bundle and `latest.json` take it; a draft is checked the same way, with no build (`Assert-ReleaseSignature`). A rotation's key is made the same way (`New-UpdaterKey`: the key by OpenSSL, the file in the Tauri CLI's form, readable by its owner alone from its creation: mode 600 on Unix, on Windows a protected DACL of the user, SYSTEM and Administrators, as `secret.rs` gives Luna's private files, `New-PrivateFile`, a volume that keeps no permissions, FAT or exFAT, refused, `Test-PersistentAcls`). `release.ps1 -Local` builds an export of the commit, never the checkout that signs, runs nothing the build made on the host (the core fingerprint is the file build.rs writes; artifacts reached through a link are refused), and signs on the host as above. Tests: `release-lib.test.ps1`, on real OpenSSL, on CI's Ubuntu runner and, run by hand, on Windows with Git for Windows' (the Tauri CLI's keys with and without a password, and one minisign 0.10 made with a password past ASCII and any ANSI code page; a wrong one, or another key, refused before anything is signed; the fixture signature made again byte for byte; minisign's hedged signature by the same key, valid, refused by the RFC 8032 check; the key and its password never on a command line, the password only on OpenSSL's input; the OpenSSL found with nothing on `PATH` and no `git` run; the rotation key's DACL; each refusal in fixed words); `updater.rs` `the_release_signings_signature_checks_out_here_and_in_0_19` (0.19's check, step for step, on the crates 0.19 locks). Residual: the same build code can still alter this release's installer, which is then signed and attested (one bad release, not a stolen key). The runner image, its pwsh and its OpenSSL among it, holds the key while it signs, as it holds the secret in its environment: it is the one party trusted with it. For `-Local` on Windows the folder Git for Windows' registry entry names is trusted as installed: one a user can write to (Git installed outside `Program Files`) lets whoever writes there replace the OpenSSL that gets the key. A failed signing still tells one bit, that it failed. Locally, the Docker cache volumes every build shares carry what one build plants into the next build, again into an installer, not to the key, which no container sees |
| S, T | A key rotation's bridge release is checked against the wrong public key | mitigated: the signature is checked against the public key the release embeds unless the releaser gives the old one (`UPDATER_TRUSTED_PUBKEY` in the `release` environment, `-TrustedPubkey` locally), never one taken from the build. The environment always defines the variable (`embedded` otherwise), so its value outranks a repository variable a collaborator could create; an empty value stops the sign step. Residual: with the environment's variable deleted, a repository one is used; a wrong key fails closed, stopping the release |
| T, E | The native updater of release 0.20 (`desktop/updater.rs`, behind the native window's `update_check`, `update_download` and `update_install`, native/desktop.rs, which take only the release the last check offered and the setup the last download staged, never a URL or a path from the window: each offer has a number, a download is kept only while its offer is still the one on offer and an install takes only the current offer's, one download runs at a time (released however it ends, a panic included), and an install goes only while no other way out holds the exit, the tray's Quit and Restart window and another install doing nothing meanwhile, `lifecycle::leave`, a refused claim leaving the holder's as it was; from that claim until its setup has started the offer is held as it is, a check that would change it, a download and a second install refused, `Updates::begin_install`, and a failed install takes back only the exit reason its own token names, `lifecycle::Noted`) starts something other than the signed setup: a file named, or typed, by the URL in `latest.json`, which is not signed; a file changed between its check and its start, or reached at its start through a link retargeted since; a release no newer than the one running; a setup staged on, or started from, a share or a drive someone else controls | mitigated: only an `https://` URL is taken (`fetchable`); the setup is checked before anything is written, signature (with the version in its trusted comment) and an NSIS setup's layout, an x86 PE stub with NSIS's first header where its sections end (`check_setup`, `is_nsis_setup`; that what it installs is AMD64 is held at build time, `build-windows.ps1`), and staged under the app's own name, `rm-luna_<version>_x64-setup.exe` (`file_name`), in `<data>/updates/`, under a data dir that is no reparse point and belongs to this user, Administrators, SYSTEM or TrustedInstaller, checked by its path before the download and again at the install (`check_root`), and on Windows on a local fixed drive as Windows resolves the data dir through any link above it (`fixed_drive`, `GetDriveTypeW`; a share, refused before the network is asked, a mapped network drive or a removable one refused, and said in the log as `updater: download failed: <data dir> is on a network share: …`). After the download the data dir is opened as itself (a reparse point at its name is opened, not followed; on Windows shared for reading and writing, not deletion) and everything up to the written file's check goes through that handle and the one on `updates/` (`Stage`), never through the data dir's path again: the data dir's checks again on its handle (a folder, no reparse point, the owner, a local fixed drive by the path the handle resolves to); `updates/` opened, or made, relative to that handle (`NtCreateFile` with `RootDirectory` and `FILE_OPEN_REPARSE_POINT`; on Unix `mkdirat` and `openat` with `O_NOFOLLOW`), refused where it is a link, a junction or another reparse point, not a folder, on another volume than the data dir, or owned by someone other than this user, Administrators, SYSTEM or TrustedInstaller (on Unix, this user), then given the private DACL through its handle (0700 on Unix); the setup written as a new file of a random name made relative to that folder's handle, private as it is made, then renamed onto its name relative to the same handle (`NtSetInformationFile`, `FILE_RENAME_INFORMATION` with `RootDirectory`; `renameat`), which replaces the entry there and writes into nothing it named; and taken only as a private file of Luna's that is the one at its name in the held folder (on Windows the path its own handle resolves to is that folder's and its name; on Unix the file reached by name from the folder's descriptor, by device and inode). What holds: the setup is written into the `updates/` of the data dir that was checked, as that folder stood when it was opened, whatever a link or junction above the data dir is changed to afterwards; on Windows neither folder can be renamed or deleted while held. What does not: the download keeps the path `<data dir>/updates/<name>` and `install` opens the setup by it again, so a link above the data dir changed between the download and the install leads that open elsewhere, where only a private plain file of Luna's whose bytes check out again is taken (below); nor does the hold keep a process of this user's from changing the file once it is written, which `install` refuses. A data dir that is itself a reparse point, a OneDrive folder's (files on demand) among them, disables self-update: `updater: download failed: <data dir> is not a plain folder (a link, a junction, another reparse point such as a OneDrive folder's, or a file is there): no update is staged under it`. `install` opens it as itself, a link at its name not followed, sharing reads alone, so nobody may write, rename or delete it while it is open; holds it to a private plain file of one name (`secret::private_file`); checks the bytes read through that handle again; and starts it with `ShellExecuteExW` (`SEE_MASK_NOCLOSEPROCESS`, `SEE_MASK_NOASYNC`) before the handle goes, by the path Windows resolves that handle to (`final_path`, `GetFinalPathNameByHandleW`), which passes through no link or junction and must be on a local fixed drive (`fixed_drive` again); while the file is open neither it nor a folder on that path can be renamed, so the path the shell opens names the file checked (`hold`, `launch`). Neither `download` nor `install` takes a version not newer than the running build (`newer`). As the window starts, a thread clears what earlier updates staged (`clear_downloads`) through handles, as the staging writes: the data dir and `updates/` opened as themselves and checked (a reparse point at either refused, never followed), the names read from the folder's handle, each file opened relative to it and deleted through its own handle (on Unix unlinked from the held folder's descriptor), and only a setup Luna staged: a name `file_name` gives with the record staging writes beside it (`<setup>.staged`, `Stage::stage_setup`), both private plain files of Luna's (a private ACL alone proves nothing, as a file can inherit one), staged an hour or more ago and open nowhere else without sharing deletion, its record deleted with it; so neither a folder swapped in between nor a folder of that name beside a copy of Luna started elsewhere, nor a setup a person keeps there, loses anything. Tests: `updater.rs` `the_start_clears_only_lunas_own_setups_staged_long_ago`, `only_the_names_file_name_gives_are_taken_for_staged_setups`, `the_staged_installer_stays_what_was_checked_until_it_starts` (a write, rename and delete refused while held; a changed file refused; a link not followed), `the_setup_is_started_by_the_path_its_handle_resolves_to` (a junction above the data dir not on the path; the folders on it not renamed while held), `nothing_is_staged_under_a_data_dir_that_is_a_link`, `only_a_local_fixed_drive_takes_an_update`, `a_staged_file_goes_into_the_held_folder_privately` (private, in place of what was at its name, no temporary left; the folder not renamed while held), `a_link_in_place_of_updates_is_refused` (nothing written where it leads), `a_link_above_the_data_dir_changed_after_the_hold_leads_the_write_nowhere_else`, native/desktop.rs `the_update_commands_check_and_download_what_was_offered` (a local server, a test key), `a_download_counts_only_for_the_offer_still_on_offer`, `a_download_that_panics_lets_the_next_one_start`, lifecycle.rs `one_way_out_holds_the_claim_until_it_goes_or_fails`, `an_update_is_checked_before_anything_is_written_and_staged_privately_under_the_apps_name`, `only_an_nsis_setup_passes_for_one`, `real_nsis_setups_pass_for_one` (0.19's setup and the native one). Residual: a redirect from the https URL may lead to plain http (the signature still holds the bytes); a process of this user's could change the file before `install` opens it, which the check then refuses (R3); the folders above the data dir are not checked, only the data dir itself and what is in it, at each step, so someone who may write one of them can swap the data dir between the download's steps and the install, but not while a step holds it (`Stage`, `hold`) and not past the next check (a folder of theirs, a link, a file not Luna's private one); on Unix the held folders can still be renamed, and what is written still goes into them; a drive Windows calls fixed may still be a virtual disk someone else can change, which is theirs already |
| T, E | The native installer (`windows/installer.nsi`, release 0.20) restarts Luna after an update elevated, or in the updating Luna's environment; or reads the restart's arguments as options of its own, or hands Luna some of them cut short | mitigated: Luna is started through the desktop shell, `IShellDispatch2::ShellExecute` asked of explorer, so it runs as the shell runs, in the shell's environment (`LunaRunAsUser`), as Tauri's template did with its helper DLL, but only when the shell's own token is not elevated (`TokenElevation` of the desktop window's process, `LunaElevation`; an administrator's explorer with UAC off is elevated). Otherwise it is started directly only when the setup's own token is not elevated; when it is, or either token cannot be read, Luna is not started at all, which the details say: the restart is unelevated wherever it happens, not "de-elevated" from an elevated setup. An update that is refused starts Luna the same way (`LunaStartAgain`), only an exe whose version resource reads as Luna's. The setup's options are read from the command line before the updater's ` /ARGS` only, and the tail after it is handed to Luna as it stands (`SplitCmdLine`); the native updater passes on only arguments without a `"`, a leading `/` or a control character, which NSIS's own start-up would read differently from Windows (`updater::survives`, test `only_arguments_that_reach_luna_as_they_are_are_passed_on`), and none at all when the setup's whole command line would not fit NSIS's 1024-unit string with a unit to spare, so that the setup never takes a whole line for a cut one (`parameters_for`, `SETUP_CMDLINE_MAX`, test `the_restart_arguments_go_only_when_the_whole_command_line_fits`); a command line that fills that string, 1023 units, restarts Luna with none (the setup's `ArgsCut`), and makensis refuses a smaller one. Residual: NSIS's start-up reads the whole command line, tail included, for `/S`, `/NCRC` and `/D=` before the script runs, knowing quotes but not Windows' backslash escapes; a 0.19 window's updater (tauri-plugin-updater) passes its own arguments on unfiltered, so one holding a `"` can put the rest of its tail within reach of that reading (a `/D=` there would choose the install folder). From 0.21 neither a 0.19 nor a 0.20 updater gets a setup that far: 0.21's `.onInit` refuses an update where 0.20's install record names an exe that is there, or where no install of 0.21's names (its uninstall key, and its exe in the folder) is (7.1). The ordinary 0.19 update carries no such tail: Luna is started with no arguments, or `--after <pid>` after the tray's Restart, and only a 0.19 Luna started with such an argument by whoever started it, who already runs as this user, carries one. Built with makensis and its warnings as errors. Run on Windows in the 0.19 to 0.20 rehearsal (2026-11-20, test flavor): up to then the restart was asked from `.onInstSuccess`, where a setup with a window (`/P`, every update's) may make no COM call to another process (`RPC_E_CANTCALLOUT_ININPUTSYNCCALL`), so the shell was never asked and Luna always started as the setup's child, unelevated but in the updating Luna's environment; it is now asked from the end of the install section, on the install thread (test `the_restart_after_an_update_is_asked_of_the_shell_from_the_install_section`, a text check of the script; the start itself is seen only in a rehearsal) |
| T | `coreFingerprint` in `latest.json` is not signed: a manifest that names the running core's fingerprint for a release that carries another core makes the window keep the sessions running (`updates::keeps_sessions`), so their stop before the install is skipped and the installer replaces files under live sessions | mitigated (0.20): the release's signer writes the core fingerprint into the signature's trusted comment (`core_fingerprint:`, after Tauri's `version:`; `release-lib.ps1` `New-UpdaterSignature`, from build.rs's `core-fingerprint.txt` through `latest.json`, the `.sig` held to it at signing by `Assert-UpdaterSignatureForm`), and the updater takes it only from the downloaded setup's comment once its signature checked out (`updater::verify` → `Downloaded::core_fingerprint`, `update_download`'s `coreFingerprint`), in build.rs's form or not at all; the window decides whether the sessions stop on that one alone (`Vitals::proceed`), and the host starts an install that kept them (`update_install`'s `keep`) only where the setup's signature names the fingerprint of the core they run in (`check_kept`). `latest.json`'s, unsigned, only words the confirmation beforehand, and what the confirmation said holds. The install goes only on the confirmation as it was drawn (`Vitals::install`, `Confirmation`: the core it was worked out against and the sessions the core's board listed then, by id), so a click on a panel drawn for another core starts nothing and the panel is drawn again, and a panel that cannot say what runs (no core up, or its board not heard yet) promises nothing and offers no install; nothing is stopped beyond what it showed: the stop names its core and the sessions agreed to (none where it said they keep running or none runs), the window asks it only where it sees no other core and no session the panel did not count (else the update fails, the offer kept, and the confirmation is shown again), the host sends it to that core alone (`CORE_CHANGED` for any other, corelink.rs `stop_all_sessions`), and the core, its start gate closed and the launches under way sealed off, refuses it before stopping anything where it would end a session or a helper's turn not confirmed, or a launch is still under way past its wait, calling the update off (pty/control.rs `stopped_for_update`), and then stops only the helpers' turns it listed, by claim, not one claimed since, which the gate refuses (`background::stop_for_update`), while with no session running a stop breaks no word and goes ahead; Retry and Install anyway, after an install that could not write first, go only in the core the sessions were stopped or kept in (`Vitals::core_changed`), else the update is called off, the sessions stopped for it start again, and the confirmation is shown again; and the host refuses an install that kept the sessions with `CORE_CHANGED` where the core they were kept in is no longer the one up, so the window lets the offer go. A signature with no core fingerprint (one Tauri's signer made) stops the sessions. Tests: `updater.rs` `the_core_fingerprint_comes_from_the_signed_comment`, `the_release_signings_signature_checks_out_here_and_in_0_19`, `the_signature_the_real_plugin_took_checks_out_here_with_its_core`; `native/desktop.rs` `a_download_answers_with_the_signed_core_not_the_manifests`, `sessions_are_kept_only_over_the_core_the_setup_was_signed_for`; `status/tests.rs` `the_signed_core_decides_and_one_latest_json_misstated_is_asked_again`, `a_promise_to_keep_the_sessions_holds_the_stop_to_nothing_when_the_core_is_gone`, `the_install_goes_only_on_the_confirmation_as_it_was_drawn`, `a_panel_that_cannot_tell_what_runs_offers_no_install`, `a_session_started_during_the_download_is_not_stopped_without_asking`, `a_core_replaced_during_the_download_has_nothing_stopped`; corelink.rs `a_stop_goes_to_the_core_it_was_confirmed_for_alone`, `the_core_is_handed_the_sessions_confirmed`; pty/control.rs `a_stop_refuses_a_session_its_confirmation_did_not_count`, `a_pane_launch_that_outlasts_the_update_stops_wait_refuses_the_stop`; background/control.rs `a_turn_claimed_after_the_updates_stop_looked_is_left_to_the_gate`; `with_no_session_running_a_stop_breaks_no_promise`, `a_retry_looks_again_at_whether_the_sessions_must_stop`, `a_retry_after_the_stop_stops_nothing_in_another_core`, `install_anyway_after_the_stop_stops_nothing_in_another_core`, `install_anyway_keeps_no_promise_made_in_another_core`. Residual: a 0.19 window still takes the fingerprint from `latest.json` (it ignores the new field, tauri-plugin-updater 2.14.1 reading `version:` alone), so the update from 0.19 keeps the accepted residual it had there: it takes a validly signed installer of another core and control of the manifest, and gains skipping the sessions' stop, never another setup |
| T | The native window's installer starts while a core other than the one the sessions were stopped in (or kept in) runs: a restart asked before or during the install, or a core replaced while the writers drain, runs on under the files the installer replaces, its sessions not stopped | mitigated: the window offers no restart while an update holds the core (`Vitals::core_held`) and names the core the stop's answer gives (`desktop::CoreId`: pid, start and build, by process, so the same core found again after a reconnect is still it) in `update_install`; the host holds the core from the install's admission, refusing every `core_restart` and every way back (`rejoin`) to another core until the setup has started or the install is off (corelink.rs `hold_for_install`, `admit_restart`, `make_current`), and last, after the setup's own checks and right before `ShellExecuteExW`, takes it only if the core it is connected to is that one and no restart admitted before the hold is under way (`CoreHold::check`, asked by `updater::install`), else refuses with `CORE_CHANGED`; that check keeps the hold's lock until the setup has started, under which every connection is made current, so no core comes between (`corelink::Checked`); the window names the core the stop answered from whatever its own lagging view of the link says, the host deciding; the stop itself goes only to the core the confirmation named (`stop_all_sessions { core, confirmed }`), a connection to any other, found at once or once a core still starting is up, refused with `CORE_CHANGED` before anything is asked; a stop is asked, first or again, only under the lock a call off takes, so none goes out after one, and one whose connection ended before its answer is asked again of the same core only (`stop_all_sessions`). Tests: corelink.rs `an_install_holds_the_core_against_a_restart_until_it_is_let_go`, `a_restart_admitted_before_the_hold_is_refused_at_the_installers_start`, `the_installer_starts_only_under_the_core_held`, `a_stop_whose_connection_ended_is_asked_again_of_the_same_core_alone`, `a_stop_called_off_before_it_is_asked_is_never_asked`, `a_way_back_to_another_core_waits_for_the_install_to_be_off`, `no_core_comes_between_the_last_check_and_the_installers_start`, native/desktop.rs `an_installer_starts_only_under_the_core_the_install_names`, updater.rs `the_callers_go_ahead_is_asked_last_and_its_refusal_starts_nothing`, `a_stop_goes_to_the_core_it_was_confirmed_for_alone`, window status/tests.rs `an_install_is_refused_when_the_core_changed_since_the_stop`, `a_core_replaced_during_the_download_has_nothing_stopped`, `the_install_goes_by_the_stops_answer_whatever_the_link_says_after`. A `shutdown` asked of the core from elsewhere while an update's stop stands (another window, a restart from it, `luna --stop-core`) is mitigated too: the core refuses it, answering an error the caller reads (the window's Quit or restart logs it and goes on, not waiting for the core to go, corelink.rs `stop_as`; a window of another build that meets the refusal leaves the core alone, `meet`), unless it comes from the asker, the window process whose `stop_all_sessions` froze the chats (by pid and creation time, on any of its connections; a stop asked again while the freeze stands, by anyone, does not change it, `freeze_for_update`), until the stop lifts in any of its ways (agents/persist.rs `admit_shutdown`, coreproc.rs `requests`). The `shutdown` and the stop are decided under one lock and exclude each other: one admitted first has the stop refused, so the window installs nothing over a core that is leaving. `--stop-core` refused exits non-zero, and the uninstaller then keeps the core's folder, `core.json` and lock with it, so the core left running is still found (windows/hooks.nsh). Tests: agents/persist.rs `a_core_held_for_an_update_stops_only_for_the_window_that_froze_it`, `only_the_stop_that_freezes_names_the_asker`, `a_shutdown_admitted_first_refuses_the_updates_stop`, `a_newer_build_is_another_build_of_a_newer_version`, coreproc.rs `a_shutdown_while_an_update_holds_the_core_is_answered_and_the_core_stays`, `the_uninstaller_keeps_the_folder_of_a_core_still_running`, corelink.rs `a_core_that_refuses_a_stop_if_left_only_is_left_running`. An elevated core never holds an update's stop (it serves no `stop_all_sessions` and restores none), so its `StopOnly` exception is untouched, and the core's own idle exit and the PC's shutdown or sign-out are not the command. A compatibility exception stays: a caller whose hello names another build of a newer version (`Hello.version`, `newer_build`) is let stop the core, as the window the update installs replaces it that way; that is the caller's word, not proof the install came, and a newer dev build says the same. Residual: a same-user process can still end the core outright, or claim a newer build in its hello, which the endpoint cannot tell (B2); an uninstall of the same build during the update leaves the core running, with its folder, until it leaves by itself ten minutes after its last window; off Windows a process's creation time is not read (`procs::created_ms`), so a kept asker's pid given to another process after a core restart passes for the asker (Linux and macOS are not released platforms); a core that dies between the check and the setup's start leaves none running, which the setup does not mind; the WebView window's update (tauri-plugin-updater) is not held this way |
| T | An older signed release replaces a newer installed Luna: the updater compares a release with the Luna that runs it, so an older copy run from elsewhere (a portable one) is offered a signed release older than the installed Luna, whose setup then replaces it | mitigated: a copy that is not the installed one, by the record the setup goes by, downloads and installs no update (`desktop/registration.rs`, test `only_the_installed_copy_updates_itself`); a 0.31 or earlier copy still does, so in update mode (`/UPDATE`, the updater's) the native installer reads the installed version before it changes anything, a running Luna's stop included, from what the install folder holds (`LunaInstalledVersion`, windows/version.nsh): the ProductVersion string of its `rm-luna.exe`, pre-release included, where its numbers are the exe's numeric version; else the uninstall key's `DisplayVersion` where its `InstallLocation` is this folder and its numbers are the exe's; else the exe's numbers alone. It refuses a setup older by SemVer 2.0.0 precedence (`LunaSemverCompare`, so rc.1 never replaces rc.2), and where only the numbers could be told a pre-release of them too; says so and exits with code 2 (`LunaRefuseDowngrade`, installer.nsi). One setup at a time runs from that check through the copy and the uninstall key's record (`LunaOneSetupAtATime`, a mutex in the session's namespace), so two cannot both pass the check before either copies. Tested: the comparison and the reading of an exe's version under Wine (37 cases, SemVer's own order among them), not on Windows. Residual: a setup run by hand, without `/UPDATE`, installs what it is, a downgrade a person chose; two setups in different sessions (per-user installs into one folder by two signed-in users) are not serialized; an exe whose ProductVersion string is missing or disagrees with its numbers falls back to the key or the numbers |

The Windows host checks its own token before it downloads a confirmed
update and again before starting Setup. A refusal at download leaves the
workspace and its sessions alone. An update-mode Setup refusal tells the
person to start Luna again if an earlier version already stopped sessions.

The Linux environment executable crosses B6 independently of the Windows
installer and does not change `latest.json` or installer admission. For
local releases its fresh host-created output is a sibling of the Windows
export, not a path inside it that build code can redirect. The output's
whole path is checked for links before Docker mounts it. An anonymous target
volume isolates compiled dependencies from previous releases and test builds.
The Cargo registry still has the shared-cache residual described above.
The local release writes Linux notices in a separate directory never mounted
by the builders. It takes only the checked executable from the Linux build
output into the bundle, with links refused even on `-SkipBuild`. Tests in
`release-lib.test.ps1` leave links at both names and check that the host
targets are unchanged.

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, T | Replay a different release, architecture or artifact purpose | The host constructs the GitHub release URL from its compiled version and the only supported target, Linux x86-64. The ELF header, public key, framed digest and exact trusted-comment fields must pass (`environments/artifact.rs`). The signed bytes are a fixed purpose domain followed by SHA-256 of the file, not raw executable bytes. Even 0.19's check with signed versions optional rejects a core signature on a raw file. Installer and image-purpose claims cannot authenticate a core, and `latest.json` is never consulted. Tests: `exact_release_only`, `rejects_installer_signature`, `rejects_wrong_target`, `refuses_wrong_key_bad_claims_and_truncated_bodies`, `a_linux_core_signature_is_not_an_installer_signature_even_in_0_19`. |
| T, I, D | Replace or redirect the cache, race a second download, or make the host read an unbounded asset | Downloaded signature and body are bounded, with connect, read and total deadlines. A held directory rejects links at the data root and cache folder, and names are opened relative to its handle. A private regular file of one name holds signature and bytes, replaced as one record after verification. A failed transfer cannot replace a verified record. Both cache reads and the exact byte snapshot returned for copying are checked. Test-only staging accepts a plain, owned file immediately beneath the held staging folder, and the guest Welcome must match the host version and fingerprint, which includes test flavor. Tests: `rechecks_cached_bytes`, `failed_download_preserves_verified_copy`, `cannot_read_a_hard_link_as_cache` and `test_override_stays_in_its_staging_directory_and_guest_must_match`. A process of the same OS identity remains outside this guarantee (R3). |
| T, E | Leak the updater key or create an unusable key rotation | The Linux loader check stays in the no-secret build. Only the protected sign job on GitHub checks and signs the bundle with system OpenSSL, without running any artifact. It deterministically signs and verifies both purposes. A bridge signs the installer with the old trusted key and the core with the newly embedded key. Tag dry runs still require the protected sign job, and local dry runs use their configured keys. Branch dry runs use only a throwaway key. The B6 build-code and R7 key-compromise residuals apply to the core too. |

Luna reclaims stale Linux cache partials on acquire, even on a cache hit.
It recognizes only the generated partial names and works through held
handles. On Windows deletion cannot open a partial the writer still holds
without delete sharing. On Unix both writing and cleanup use an exclusive
file lock. The verified record is not a partial. The cache is also a known
Luna-owned path for whole-install ACL repair. On Luna 0.19 the cryptographic
check would accept the small framed digest itself, but the Windows installer
parser rejects it as neither an EXE, MSI, nor ZIP.

Environment image maintenance cannot choose the Linux core's version,
source, or signature key. A core refresh uses the same B6 artifact
verification as provisioning, stages by verified hash, and leaves the
previous executable in place. The candidate's B2 relay must return the
matching version, fingerprint, flavor, and environment ID before commit.

### B7. Core to vendor CLI releases (managed CLI downloads)

Automatic CLI refresh starts once in the process holding the core lock.
Manual refresh and rollback accept a provider, not a URL, executable path
or download destination. They use the same verification and version floor
as automatic refresh.

Luna downloads and runs its own copy of each CLI (`cli.rs`): Claude Code from
`downloads.claude.ai` (`claude/cli.rs`), Codex from `github.com/openai/codex`
releases (`codex/cli.rs`), both over HTTPS, certificates checked against the
system's trust store (`http.rs`). On Linux a client reads the store once, when
it is made, and is kept until Luna exits: a CA removed from the store is still
trusted for these downloads until the next start.

**What is verified.**

- Claude Code: `manifest.json` against its detached OpenPGP signature
  (`manifest.json.sig`), checked against Anthropic's release key pinned in
  the app (`claude/manifest_sig.rs`: RSA 4096, fingerprint
  `31DD DE24 DDFA B679 F42D 7BD2 BAA9 29FF 1A7E CACE`, as the
  [setup docs](https://code.claude.com/docs/en/setup#verify-the-manifest-signature)
  give it; a test derives the fingerprint from the pinned modulus). Only a v4
  RSA/SHA-512 document signature, one packet, armored as served or binary, is
  accepted. Its hashed subpackets are held to: a creation time is required,
  not before the key's and not ahead of the clock by more than a day; a
  signature or key expiration it gives is honored; an unknown critical one is
  refused. Unhashed subpackets and the digest's two-byte prefix are unsigned
  and skipped unread. The manifest must name the version it was fetched for,
  and that version must not be below the floor (`cli.rs` `floor`, compiled
  into the release per provider). Then the exe's sha256 and size from that
  manifest.
- Codex: the package tarball's sha256 from the release's
  `codex-package_SHA256SUMS`, the same origin as the tarball. Then two passes
  over it through a cap on the decompressed stream (`codex/cli.rs`,
  `unpack_capped`): the first reads the headers raw and refuses a metadata
  record (PAX, GNU long name) past 64 KiB before the tar reader would take it
  into memory, a PAX `size` override, a link, device, pipe or sparse entry,
  and more than `MAX_ENTRIES` entries or `MAX_BYTES` bytes; the second
  unpacks, budgeting each entry's size as the reader writes it, and refuses,
  before an entry is written, any path that is not plain and relative (a
  root or a drive, which the tar reader would strip and write anyway, `..`,
  a `:` or `\`, a Windows device name such as `NUL` or `COM1.dll`), one
  spelled in two cases, or a second entry for a file. Each unpacked file is
  then held to its size, and its sha256 as unpacked goes into the install
  record.
- Both: the staged folder must hold nothing but the files the package lists
  (`cli.rs` `validate`, `unlisted`), links included, before it is promoted
  whole: a file the list leaves out would be installed with no check of its
  size, hash or signature. A version already on disk that is rolled back
  to, reused by an update pass or taken back after a lost record is held
  again to every sha256 its record kept and to the same rule, its record
  the one file more (`reverify`); one that fails is not used: a rollback is
  refused saying which file, a reuse fetches the version afresh, and a lost
  record's rebuild leaves it out.
- Both: the version taken is what the unsigned release pointer names
  ([ADR-0030](../adr/0030-scope-of-0-20.md), `cli/choice.rs` `plan`), never
  below the floor compiled into the Luna release (`cli.rs` `floor`, raised
  only by a release), never older than the version current here (no step
  down), never one turned away (rolled back from, or failed by the probe,
  while the pointer names it). Nothing below the floor is installed, made
  current, rolled back to or started: a launch refuses a current version
  below it, with no fall back to PATH (`launch_in`). Before a
  version becomes current, the offline probe runs it (`cli/probe.rs`:
  `--version`, each command's `--help`, Codex's `features list` with Luna's
  overrides) in a scratch home under `staging/`, with the CLI's own variables
  pointed there and the session variables stripped (`pty::clean_env`), never
  in an elevated process (the pass runs in the window, which may be: there
  it holds off, F11), each run bounded to 30 s and 1 MiB of output per
  stream, everything it started ended after (on Windows a kill-on-close Job
  Object of the probe's own, the CLI created suspended and never run outside
  it, every member terminated, windowed ones included; on Unix its own
  process group); one whose answers are wrong is turned away while the
  pointer names it and swept, while one that could not be asked (not run,
  out of time, output unread or past its cap) is not turned away, and is
  asked again. The only ways back to an older version are the canary's
  rollback, in the core, and the person's Back to (`cli_roll_back`, a
  command of the `main` window), both `cli.rs` `roll_back_by`, to the folder
  the record keeps to go back to, not below the floor, once every file matches the
  sha256 its record kept (a record without one per file is refused).

**The installation protocol** (`cli.rs`, `install_in`; detail in
[providers.md](../architecture/providers.md#cli-binaries)): fetched into
`<root>/staging/`, held to what the source vouched for (`validate`), every
file and the completion record `luna-install.json` flushed to disk, held in
use and renamed into `versions/` under a name no folder has, probed, then
made current in one write of the tree's record, `<root>/state.json`
(`cli/state.rs`), which holds what is current, the one to go back to, the
versions turned away and the canary, every change of it one write (temp
file, flush, rename over the old) under `state.lock`, by the window's pass
and the core's canary and rollback alike. The rename replaces the file
atomically where it is let happen; on Windows a program holding the file
without delete sharing can refuse it (the change fails whole, and is made
again), and Windows cannot flush the folder, so a power cut there may undo
the latest change: no power-loss durability is claimed beyond "the old
record or the new". An install found already in `versions/` is
held to every recorded sha256 before it is taken up. A version runs only with
its completion record intact; a folder without one is run only as the
migration found it current in a tree from before records. Cleanup and the
sweep check every component below the CLI root for a link before deleting
(`link_free_below`), and the sweep takes no folder an in-use lock covers
(`cli/in_use.rs`: a shared lock per running process, and per promotion from
before its rename to its flip, on `in-use/<dir>`, made private and never
through a link, and never removed, so a start waiting through a sweep holds
the same file every later sweep locks) nor one the record names when read
afresh, under its lock, once the sweep holds the folder (a flip may have
named it since the sweep began). The record is written private like the
files it replaced. One lost or not parsing is rebuilt from the versions on
disk whose every file matches its recorded sha256, the newest at or above
the floor current (`cli.rs` `recover_in`); nothing is written where nothing
verifies, and nothing is swept while there is no record. Its marks are lost
with it: a release turned away may be tried once more, under the same probe
and canary. Luna 0.19's files are read into it once and removed; no canary
of then is carried over.

**What an origin compromise gets.** The bucket or its CDN alone: no new code
runs. A replaced exe fails the signed checksum, a replaced manifest the
signature, a signed manifest of another release served under this one's URLs
its version check, and an older signed release pointed to by the unsigned
`latest` the floor, or the version already current. It can withhold updates,
and hold a fresh install at any signed release from the floor up to the
newest (since 0.20 there is no list of checked versions to keep it to).
Anthropic's
release key: everything, as for any user of the official installer. The
`openai/codex` releases (a maintainer account or the release workflow):
binary and checksum replaced together, installed and run off Windows; on
Windows the program files must also pass the publisher check, the unsigned
bundled `rg.exe` held to the package checksum alone (F10).

| STRIDE | Threat | Status |
| --- | --- | --- |
| T, S | Claude Code's bucket or CDN serves a forged exe or manifest | mitigated: the manifest is verified against the pinned release key before its checksum is used (`claude/manifest_sig.rs`), must name the requested version, and must not be below the floor (`cli.rs` `floor`, compiled into the release) |
| T | A release pointer names an older version | mitigated: one below the floor is refused, installed or not; one below the version current here is not taken (no step down); nothing below the floor runs (`cli.rs` `floor`, `launch_in`, `cli/choice.rs` `plan`). Residual: on a fresh install the pointer picks any release from the floor up, as there is no list of checked versions since 0.20 (ADR-0030) |
| T, D | A same-user process writes `state.json`, or makes a new version's first sessions fail, to keep Luna off newer versions | accepted with R3: it can only turn versions away (while the pointer names them) or roll back to the version kept before, never below the floor, never to a folder whose files no longer match their recorded sha256 (`cli.rs` `roll_back_by`, `reverify`); a caller of `cli_roll_back` (one of the window's commands, B2) gets no more than that (one step to the kept version, by the same checks, taking only the provider and the version it rolls back from, which must still be current); a newer release is still taken |
| T, E | A version rolled back to was altered on disk since it ran | mitigated: the rollback holds every file to its recorded sha256 first, and refuses a record without one per file (`cli.rs` `reverify`) |
| D | A new version breaks every session started on it | mitigated: an offline probe before it becomes current (`cli/probe.rs`), a canary over its first sessions (`cli/canary.rs`) that rolls back on its own to the previous version, always kept, and turns the failed one away while the pointer names it (ADR-0030); a trip a core went away before rolling back from is rolled back by the next core before any session (`cli.rs` `finish_rollbacks`). Exits whose failure (a helper's error, a pane's last line) says a sign-in, a usage limit, the network or the API, in the CLI's own words, do not count (`canary::cause_outside`); a spawn that failed is not counted, a signal's death is a failure. Residual: early failures of another cause that is not the version's roll back too, until the pointer names a newer release; the version gone back to then stays even if its own sessions fail |
| T, D | The window's update pass and the core's rollback change the tree at once (a flip over a rollback, a sweep taking the version being probed or rolled back to, a crash between two writes) | mitigated: what changes together is one record (`cli/state.rs`), each change one atomic write under `state.lock`, so a crash leaves the old state or the new one; the rollback re-checks the record in its write and the flip refuses a version turned away since the pass chose it; a version is held in use from before its promotion's rename to its flip, and the sweep judges each folder by the record read afresh under its lock once it holds that folder, so a flip that named the folder after the sweep began is seen; a probe that could not run turns nothing away. Tested: a flip and a rollback cut before and after their write, the sweep's re-read with a hook between its listing and its hold, a rollback target turned away between its hash and its write (`cli.rs` tests). Residual: on Windows a power cut may undo the latest change of the record (the folder cannot be flushed), and a program holding the file can refuse a change, which is then made again later |
| D, E | The sweep deletes a version folder under a running session (Unix: a Codex session's helpers) | mitigated: a shared lock per running process, the sweep only under the exclusive one (`cli/in_use.rs`); a launch whose lock cannot be had is refused, never started unheld (`cli.rs` `launch_in`) |
| E | The update pass, in a window started as administrator, runs a new CLI for its probe elevated | mitigated: `probe` refuses through `elevation::guard`, and an elevated window's pass fetches, probes and marks nothing (`cli.rs` `held_for_elevation`) |
| D | A probed CLI hangs, writes without end, or leaves a process holding its output | mitigated: one deadline over the run and its output, 1 MiB kept per stream, its whole tree ended (`cli/probe.rs` `run_within`; on Windows a mandatory `procs::KillJob`, terminated whole, the CLI created suspended and taken down unrun if it will not resume in it) |
| T | A Luna release raises the floor, and the version current is below it | mitigated: no launch of it, no PATH stand-in, and the next pass takes the pointer's version at or above the floor whatever ran before (`cli.rs` `launch_in`, `pass_in`, `cli/choice.rs`) |
| T, D | Codex's tarball, matching its checksum, unpacks without bound (a gzip bomb, a PAX size override, a huge metadata record) | mitigated: the stream, each metadata record, the entries and their bytes are capped, a PAX size override refused (`codex/cli.rs`, `unpack_capped`) |
| T, S | Codex release origin compromised: binary and checksum replaced together | mostly mitigated on Windows (F10): every program file of the package (`.exe`, `.dll` and the like, or any file opening with `MZ`) must carry a valid Authenticode signature, chaining to a root the machine trusts, whose certificate's subject has one CN, plain text with no NUL in it, and it is "OpenAI OpCo, LLC" (a subject with no CN or several is refused) (a bundled runtime DLL may be Microsoft's; `codex-resources/voice/bin/vcruntime140.dll` alone, by its exact path as shipped, may also carry "Microsoft Windows Software Compatibility Publisher", as 0.169.0 and 0.171.0 ship it: Microsoft signs third-party submissions with that certificate, so it is taken on no other file, and the package's sha256 against `codex-package_SHA256SUMS` still holds first), checked with `WinVerifyTrust` before the version is made current (`cli/authenticode.rs`); the attacker needs the publisher's signing key, or a code-signing certificate issued under that CN by a CA the machine trusts (the name is compared, not a pinned certificate or issuer). Residual: ripgrep's `codex-path/rg.exe` ships unsigned, is the one name excused, and is held only to the checksum beside the package, so whoever controls both the archive and its checksum can swap that one file; no revocation lookup; nothing is checked off Windows |
| T | Local replacement of the managed binary or its version record (`state.json`) | same user: accepted (R3); another OS user: the data dir's mode on Unix, its protected DACL on Windows (F4) |
| T, E | Archive extraction writes outside the version folder, or fills the disk | mitigated: a Codex entry whose path is not plain and relative (rooted, drive-prefixed, `..`), spelled in two cases or repeated is refused before it is written, links are refused, entries and bytes are capped (`codex/cli.rs`, `unpack_capped`); Claude Code is a single file renamed after the hash check; for both, a staged folder holding any file the package does not list is refused before promotion (`cli.rs` `validate`) |
| T, D | A crash or power cut mid-install leaves a version that runs incomplete | mitigated: only a recorded version runs; files and record are flushed before the rename that publishes them (`cli.rs`, `persist`) |
| T, E | A link or junction planted below the CLI root turns a cleanup into a delete outside it | mitigated: `link_free_below` on every path deleted, `remove_tree` removes a link as itself (`cli.rs`). Check-then-use remains (R6) |
| T, E | Before the first download completes, or with its managed copy damaged, a session runs the bare name from `PATH`, which no signature, checksum, probe or floor has checked, and which a lookup may find in the session's working directory | fixed (0.11.0): only the managed copy `current` names is started (`cli.rs` `launch_in`); nothing installed yet and a damaged copy (`current` unreadable or naming no version directory, files missing from its record, no record in a tree Luna installed) are each refused with what they are, never replaced by the CLI on `PATH`. Tested: `cli.rs` `nothing_installed_or_a_damaged_copy_starts_nothing`. The live suite's test executables take the CLI its script resolves, by its full path (`live_cli`, `#[cfg(test)]` only) |
| T, E | A release that changes only the CLI policy (a floor) keeps the core's fingerprint, so its window attaches to the old core still running (`corelink.rs` `verdict`), which goes on allowing the old minimum | fixed (0.11.0): the fingerprint hashes every file compiled into the core, the policy included (`src/`, where the floors are since 0.20, and `fingerprint.rs` `INPUTS`, run by `build.rs`, which reruns on each). Tested: `fingerprint.rs` `a_policy_only_change_is_a_new_core`, and `every_file_the_core_compiles_in_is_fingerprinted` holds each `include_str!`/`include_bytes!` outside a test to `INPUTS` |

The managed CLI sweep skips names ending in a generated quarantine
suffix (F4). The startup privacy pass checks the actual inherited grants
on provider storage and warns with the repair link if it remains exposed.
The repair requires a protected, inheritable private data root and moves
the affected provider tree intact to a dated backup. The next download
creates a fresh root, private from its creation (`secret::own_dir`), and
staging, versions, and in-use directories that inherit its ACL (`cli.rs`
`make_in`). Existing executable and state-file ACLs
and owners stay as they were in the backup. Residual: until this repair
is run, a legacy installation can keep downloading into exposed storage
as it did previously. The warning does not block downloads.

### B8. Host provisioner and guest to the Docker Desktop engine

The [Docker driver](../architecture/docker-environments.md) owns the
management container, data and projects volumes, bridge, sidecar and its
three volumes. The Environments panel lists owned environments and can
create, attach to, update, recover, start, stop, remove or forget one in an
enabled Windows x64 build. These are B2 host-only commands. No MCP tool exposes
these operations. The B2 relay is long-lived, keeps the guest's OS peer
checks, and validates identity before session calls. Its bounded event
and reply paths are scoped to one attachment. The native UI link stays
available even if the registry is unreadable.
The host neither opens a guest Unix socket nor uses a guest PID in a local
process operation.
Settings status reads the committed receipt and observes Docker without
claiming the guest inspection lock. It confers no authority to attach a
reader or manage a container. Those actions recheck the receipt under
their own gates. A confirmed Stop or Remove with a stale window revision
can save a bounded refusal for the existing registration. The revision
check still prevents the operation from reaching Docker.

On Windows x64, the window can open a terminal for the verified running
registration. This exec uses the same fixed local Docker endpoint and
receipt checks as the relay, under the per-target launch gate. It runs
as `agent` in the projects mount. An external engine client's race after
the receipt check has the same full-ID/name fallback residual described
below for ordinary exec. The shell runs directly through Docker.
`LUNA_TERMINAL=1` drops the maintenance protection of the marked process
and its terminal descendants only. Registered Luna work retains its own
admission checks. A detached child that removes the marker can still veto
a stop once its original ancestry is gone. Idle, power and Quit use the
state of Luna's sessions, helpers, removals and pending starts.

An `ssh-agent` drops it as well. It makes itself non-dumpable, so its program
and environment cannot be read by its own user, and the scan goes by what is
left (`environments/update.rs` `ssh_agent`): the kernel's word that it cannot be
read and runs as the guest's user, and its name, in `comm` and its whole first
argument. The kernel does not vouch for the name. **Accepted residual:** another
program of the guest's user passes as one if it hides itself and takes both
names, or if its file is named `ssh-agent` and may be run but not read: that
takes nothing of the program itself, as the kernel hides such a process and
running it gives both names. The scan keeps work from being ended by accident
and is no boundary against the guest's user, who can waive it for any process
with `LUNA_TERMINAL=1`; what passes gains only its own end with the container.
An accident needs that very name on a file its own user cannot read, and the
guest's log names the pid as the environment stops. Any other program that
cannot be read refuses the stop by name, and one that can is held to what it
runs. A pidfd held across the reads keeps them to one process and says when all
its threads have ended. Tests in `environments/update.rs` run a real
`ssh-agent`, alone and with a command, programs with one of the names, both
names and neither, one that becomes another during the look, and one whose first
thread is over.

**Accepted residual:** nothing keeps a program from starting after the last scan
has passed and before the init child is signaled, as by a `docker exec` from
outside Luna or a process that forks. It ends with the container, unnamed. The
seal keeps out all that Luna starts itself, and the scan runs again right before
the signal, so the gap is the rest of that scan, which gives up after two
seconds, and a few file writes. What gets a pid the scan had looked at falls in
it too, and so does the command of an `ssh-agent command` that begins after the
scan has read that name for the last time: the program that hid itself as the
agent becomes the command under the same pid.

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, T | A foreign or opposite-flavor resource shares a Luna name or the daemon changes | mitigated for accidental collisions and stale state: fixed local Linux named pipe, verified Docker Desktop Linux x64 and root layout, rechecked engine ID, private registry and full container IDs recorded from Luna's own create responses. Never use an unrecorded resource. For sidecar cleanup, a lost stopped guest or initializer receipt, or an unpublished Update candidate, require the exact reserved name plus environment, role and flavor before removing an orphan. New volume stamps include a random creation label. Older timestamp-only receipts cannot distinguish same-second replacements with copied labels. Accepted residual: the checks and operations run on separate CLI connections. Moby looks up a full container ID first, then falls back to an exact name when no container has that ID. A full ID is a valid name, so if the verified container disappears after the check, a later operation can act on a different container named with that ID. This includes Update's maintenance `exec` on the original, rollback `stop` and `rm` on the candidate, `rm` on the original, and the final candidate `rename`, as well as ordinary start and exec. The ownership checks do not protect against a concurrent engine client, which already has full control of the engine and can act on Luna's containers and volumes directly. |
| T, E | A replacement container grants additional mounts, user privileges or host namespaces | mitigated: exact selected image ID, layout-specific mount set, socket source and access mode, expected user and groups, all capabilities dropped, no-new-privileges and private namespaces, checked against daemon inspection before use |
| T, D | A volume is swapped between lookup and allocation, or a crash leaves a partial tree or executable | mitigated: create a stopped holder with copy-up disabled, verify the volume through the holder, and start the socketless initializer by ID. Its verified mount stays pinned through management-container creation. The initializer adds only missing directories, and the executable installer hash-checks before a no-replace rename. Tests cover a replacement after lookup, a partial tree, and retries after recording the container ID, after seed removal, and after installing the executable. Residual: before pinning there is no Docker volume ID, so a replacement indistinguishable by name, labels, creation stamp and mount metadata is not detectable. |
| I, E | Host account or Docker configuration leaks into the guest, or a CLI launch chooses someone else's Docker | mitigated: B4's guest identity is unprivileged, and the host CLI uses absolute argv, protected Program Files, a known working directory and no inherited environment or user Docker configuration. B5's accounts for both providers stay under the guest volume's own `luna/accounts`, without a configurable override or a host account mount |
| D | A Docker CLI operation hangs or floods host pipes | mitigated: operations bound both pipes and share a deadline. The quiet image pull has an hour and can be canceled during Create. Cancellation and timeout close the same Windows job and reap its child. A canceled attach cannot start the container after inspection. The long-lived relay bounds its hello and stderr and is canceled on detach. The Windows job contains the local relay and its descendants before any can run, including descendants retaining pipes after the leader exits. |
| T, D | Updating races a session start, misidentifies a rollback target, or discards the data volume | mitigated within Luna: guest admission and PID namespace verification precede the old container's exit. With starts sealed, the core refuses active keeper ties and reaps only its own empty keeper by closing its pipe. The process scan still refuses unexpected processes, including unverified keepers, and lets go an `ssh-agent` told by its name (above). The host journals full IDs and phases before operating on the replacement and requires a verified stopped container at the check before removal. A rollback first verifies the unpublished candidate has only its expected probe processes before stopping it. Recovery is bound to the displayed journal, and a canonical name lookup can veto a rename but cannot confer a receipt. A missing receipt never authorizes adoption or cleanup. No volume is created or removed by update. The concurrent Docker-client residual above applies to every check followed by a destructive call. |
| T, D | A stale row, active guest or substituted resource leads to permanent deletion | The host checks the native connection revision, the target ID, the locked registry fingerprint and explicit volume confirmation. Only a Start, which deletes nothing, is asked again by the window with the fingerprint of a fresh list; the core runs all its checks on it anew. Running guests must admit idle maintenance. The removal journal keeps original receipts and requires fresh confirmation to resume. Forget requires a lasting cleanup mismatch and positive stopped or absent container evidence from the original engine under the lifecycle lock. A timeout, pause or running guest keeps the registration and its monitor on the original engine, including a running replacement found by exact name without a receipt. A confirmed different engine or an unavailable engine with a missing receipt before the first volume checkpoint permits registration-only Forget without Docker inspection of the old guest. Forget clears only the local registration and host workspace, including when a replaced volume blocks removal. The window freezes and flushes the target writer before the request and retires it only on success or confirmed absence. The core removes only the validated ID's host workspace through a held directory before clearing the row. Accepted residuals with a concurrent engine client: container removal adds another use of Moby's full-ID/name fallback above. After the last holder goes, Docker has no atomic conditional volume removal. A replacement after final verification can be deleted. Luna verifies again immediately before each removal, never forces it and never retries automatically. The engine and its clients already control these resources. |
| T, I, E | A guest with the raw socket acts as an independent engine client | **Legacy ADR-0039 exposure.** Existing raw sockets give access to other resources and Docker-shared host files. Layout 3 blocks older layouts from start and attachment and removes the guest's engine mount and group 0. Only a networkless sidecar with its own UID, group 0, read-only root, dropped capabilities and no new privileges gets the raw socket. Group 0 is primary on the proxy so the 1000:1000 work helper loses it on exec. For filtered environments the host checks both loopback families and refuses start if TCP 2375 answers. The probe misses a daemon.json listener inside the VM, a different port or interface, and listeners enabled later. |
| T, D | A UI reconnect starts work during maintenance or revives an obsolete layout | The native core owns lifecycle and explicit preparation. UI relays only attach and recheck the original container ID from committed receipts. A changed ID ends retries. Detach and connection loss revoke pending preparations. Maintenance invalidates start claims after acquiring the target lock. A per-target gate excludes relay launches during maintenance. The guest acknowledges a seal over commands and pending starts or attests coreless idle under both locks (B10). Refuse start and attachment on older layouts. Schema 6 makes an older reader refuse the registry before acting on a layout 3 receipt. |
| T, I, D | A nested mount or obsolete layout leads to data exposure or loss | Older layouts are retained for explicit removal by verified receipts, without starting their old cores or copying their volumes. Provisioning stops on a volume whose creation receipt is missing. Update and Refresh mount the same two stamped volumes. The guest core opens home and projects as held directories and verifies distinct Linux mount IDs with the core data on the home mount. The folder browser permits the one projects mount transition and refuses any other mount change. |
| T, E | A session replaces the proxy or reaches the engine while it is down | **Implemented on filtered layouts.** A socketless installer writes the verified Linux core into a private volume. Check SHA-256 on install and launch and mount the executable read-only. Journal installer, runtime, volume and network receipts. The guest sees the socket directory read-only and has no access to the private binary or state volumes. Require readiness before start and two failed health probes before replacement. Retire on confirmed idle exit and native shutdown. Ask the proxy to deny pending holds before retirement. A draining listener fails readiness even across a native restart. Proxy loss interrupts access until recovery. The guest has no raw fallback. |
| T, E | The proxy and daemon interpret a request differently | Mitigated in the [proxy](../architecture/docker-proxy.md) for modeled v1.45 requests. Reject ambiguous framing, unknown, repeated or mis-cased fields. Serialize typed requests on fresh upstream connections. Relay upgraded attach and exec. Reframe tar uploads with explicit lengths. Send an image load as an archive rebuilt from the entries the proxy read, and take its names from that archive. Model classic builds. Terminate h2c on `/grpc` and allow only checked Solve, scoped Status, ListWorkers, Info and required LLBBridge operations. Relay the reverse FileSync, auth and secrets channel on `/session`. Reject engine-wide ListenBuildHistory, Prune and DiskUsage calls and all entitlements, including network.host and security.insecure. |
| S, I, E | A client reads, modifies or impersonates another workload | The proxy checks private receipts and ownership labels under a lock, resolves full IDs and refuses 64-hex names. It filters lists and events and deletes individual owned resources on prune. A network or volume event without labels uses the receipt ID alone. An external client reusing a volume name can cause a misattributed event. Image reads are shared. Check every Solve exporter, classic tag, pull, named import and tag destination against free names or private name and digest receipts. A pull by digest is sent as the parsed repository and digest alone, writes no tag and takes no receipt; a `name@digest` reference is never a tag source or deletion (an image ID or bare `sha256:` digest is, for an image with an owned tag), and no deletion, by ID or by an owned tag, goes ahead while a digest reference pins the image, since the engine would remove that reference with it. Another client can pin the image between that check and the deletion. On the graph store a digest pull never moves another client's pin; a pull resolving to another image fails with `cannot overwrite digest`. Inspect results before recording ownership. Require owned sources for tag and deletion. Use image events only for notices because they lack caller identity. Retire the receipt of a network, volume or tag another client removed only on the engine's complete list and then its answer for that object, never on an error, a partial list or an answer older than a creation in flight, and for a tag never on another image store. A tag removed and put back on the same image between two passes is not noticed and stays the environment's. `/version` and `/info` give only the fields the clients need. Allow load and import without asking. Reserve every Docker name and, for each OCI descriptor, the one name the engine takes, and inspect results. No load grants ownership. An independent retag or unexpected engine resolution can change a tag before detection. Never try to roll it back. Restrict platform queries on classic builds and pulls to native values. Dockerfile FROM can independently request another platform. Accepted risk on both stores. Classic builds are allowed without approval. A platform pull can silently replace another client's base tag, including a locally built containerd tag superseded by a registry index. Record the inspected ID after a clean pull. Reject reserved image labels on create, preserve the requested name and verify the resulting image ID before granting ownership, including on recovery. Request removal on a create mismatch. |
| T, E | A workload gains host privileges or mounts private data | The proxy restricts options, namespaces, devices and capabilities. A verified full sidecar ID on private tmpfs lets the proxy execute only its fixed directory helper as the work owner. Relative paths are data. Descriptor-relative traversal rejects symlinks. No change to existing project modes is needed. Scope session shared keys by environment. Prefix the ResolveImageConfig session ID and preserve the client's store ID within that session. Refuse oci.session and oci.store on ResolveSourceMeta and raw LLB sources. Other embedded session references rely on unguessable IDs. Reject cgroup parents, ulimits and shm-size frontend options. Check raw Solve definitions and frontend inputs for cgroup parents, ulimits and sized tmpfs at /dev/shm. This imposes no memory limit. Unsized tmpfs at /dev/shm and sized tmpfs at other unambiguous absolute paths remain allowed. Require bridge networks and plain local volumes. Create a missing volume named by a container create with our label and receipt first, after any approval, and refuse a name held outside the environment. Allow a container's tmpfs with size, inode, owner, mode, access and exec options only: it is the container's memory and names no host path. Have the engine rotate every container's log at 30 MB in all or less, where a file can pass its size by one record, and refuse other log drivers and options. Rewrite socket binds and check receipts for other volume sources in both mount forms. Refuse runtime roots, the WSL subtree and binds below approved writable host paths. B11 questions show the supplied host path and warn that the engine follows symlinks. Under ADR-0043 the Windows host instead resolves every host bind to its real path before a grant or a question, shows the resolved path, forwards it forced read-only where read-only was granted, refuses a writable host bind that overlaps any existing host bind, and rechecks host binds at each proxy-controlled start. A writable host bind that overlaps any pending or existing host bind on the engine is refused across environments, through reservations the host core keeps, limited per environment and in total so that the shared registry has room for the others, updates and removals; residuals: restarts Docker makes itself (restart policy, daemon or Docker Desktop restart) skip the recheck, separate Luna cores on one engine do not see each other's reservations, and a host process can still change a path between the check and the engine opening it. Only modeled exceptions can go to B11. The default bridge and socket volume are per environment. The proxy rewrites projects binds to the separate projects volume with VolumeOptions.Subpath. It refuses home and its ancestors or other descendants before offering any exception. Open components relative to held directories without following links. Even a change during engine resolution cannot select a sibling Luna directory outside that volume. Workloads sharing work can affect one another. |

**BuildKit access to the default bridge is an accepted risk pending
operator confirmation.** A default `RUN` on Docker VMM reached an HTTP
listener on `docker0`. Refusing host networking and isolating workload
bridges cannot redirect the engine's build network. Forcing offline
builds would prevent ordinary package downloads.

**Frontend-generated LLB remains a risk pending operator confirmation.**
A frontend image chosen with `# syntax=` can set cgroup parents, ulimits
or shared memory overrides in operations sent directly to BuildKit.
Only client-supplied definitions cross the proxy.

On Windows with WSL 2, Docker Desktop has no File sharing list. A client
holding the socket can bind-mount from any Windows drive and from WSL
distribution files available to the engine. On Docker VMM only configured
Windows shares are reachable.
The [proxy](../architecture/docker-proxy.md) enforces policy
at the engine boundary. No guest Docker hook runs. B11 limits a late
approval to one identical retry from the same Unix identity for ten
minutes. External engine clients retain the management races above.

**[ADR-0043](../adr/0043-environments-share-images-not-objects.md) status.**

| Change | What it adds |
| --- | --- |
| Images shared, objects not | **Implemented.** Images are shared and writes require free or owned names. Object operations such as exec, attach, archive, stop and removal are restricted by ownership receipts. `volumes-from` and volume mounts cannot access another owner's objects. `container:` networking is limited to verified containers owned by the environment and refuses host networking and This PC network attachments along the donor chain. |
| Host reads by grant | **Implemented.** The Windows host core resolves junctions, links and alternate spellings to the real path. Drive roots, the user profile, Luna's data folder and all known CLI account folders are refused, including `test-build/accounts`. Other host binds are held unless the resolved source is inside a grant and the proxy forces the bind read-only. Only read-only approvals can be remembered. Writable overlap is refused across environments managed by the same core. Proxy-controlled starts and restarts recheck the resolved path and file identity. |
| Accepted risks | A granted folder's other files, such as `.env`, are readable by every session in that environment, and the environment can send them out over its internet access. |
| Ports | **Implemented.** Omitted and wildcard publish addresses and automatically published ports use host loopback. An explicit non-loopback address is held. Existing bindings remain in effect when a container is restarted. |
| This PC networks | **Implemented.** Creating or connecting a container on an eligible This PC bridge is held. Grants belong to one environment, engine and full network ID. The proxy pins joined endpoints to that ID and verifies it again on proxy-controlled start and restart. The environment's own networks are pinned by ID as well, so a This PC network that takes the name of a deleted one before a container's first start is not joined; an endpoint with no recorded ID is refused at start. Daemon-managed starts bypass the recheck. List and inspect expose granted network configuration and only owned endpoints, with no request-time native lookup. Membership-dependent filters are refused while grants can affect discovery. Revocation hides the bridge on snapshot refresh or expiry, affects later joins and leaves existing attachments in place. The registered environment name prefixes name, hostname and aliases. The native core rejects collisions with existing bridge members. Concurrent joins outside the same proxy and later This PC names or aliases can still collide. Static addresses, MAC addresses, renames while attached and raw network capabilities are refused. The environment can detach its own container. Other environments' networks, Luna infrastructure and the built-in host, none and default bridge networks are refused as join targets. Containers on an approved network can reach each other both ways, including unpublished services and workloads from other approved environments. |
| Clean-up semantics | **Implemented.** `volume rm -f` of a missing or foreign volume returns success without deleting it. An in-use owned volume still fails removal. Volume removal and prune are refused on a Swarm manager, where Moby could fall through to a cluster volume. |

The [acceptance case](../testing.md#docker-environment-acceptance) uses one
throwaway test window, signed test fixtures on a loopback registry, and a
networkless Compose service. After Stop, Start and Stop succeed, Settings
confirms removal of the disposable environment, including its named volume.

What a live run still has at its end, or had when it was killed, the scripts
remove (`scripts/environment-leftovers.ps1`), also with `--force` and while
it runs: its guests hold fakes. They act on the engine the run's ledger names
and prove each object again right before its removal:

| Object | Removed only when |
|---|---|
| Container | it carries the run's random ID, or the test build's label with an environment ID from the run's registry or ledger; and its ID is in that registry, it has the exact name the script gave it, or its image does not have that label (a container started by hand from the run's image does) |
| Network | it carries the same labels, which come from its creation alone |
| Volume | its name and label are the test build's; its owner, role, random creation stamp and creation time match the receipt in the registry or ledger; no container uses it |
| Image | it carries the run's ID, every tag is, whole, a name the scripts give with that ID, every digest is of such a tag or a reference the run wrote in its ledger when it published the image, and no container uses it |
| Buildx builder | its name holds the run's whole ID; the run's own Buildx configuration removes it |

Whatever fails a proof stays, and is printed with the reason and the command
that would remove it. A ledger that is torn, names no known case, or was
written in another folder removes nothing, and neither does one of another
engine. The scripts take a registry that cannot be read, or is not the run's,
for no proof at all. The run with real accounts is held apart: nothing of it
goes unless its guest stopped through sealed idle maintenance, and its
volumes never do. The Windows core of a run that passed ends through the same
idle check; that of a failed or killed run is ended by pid, found by its path
in the run's folder.

These checks do not protect against a concurrent engine client: Docker
removes a volume by name alone, so one that takes the name between the look
and the removal goes. Nor do they make guest-writable volume contents
trustworthy, or stop a program of this user that forges a ledger, which could
as well call Docker itself.

### B9. Host image selector to the environment channel and registry

The host refuses every environment command before registry or engine access
in a keyless release. Release Settings also requires a supported local
Docker Desktop Linux engine on Windows x64. Creation uses the host image
selector. An interrupted creation can resume only with its recorded image
descriptor, verified again under the signing key and rollback floor. It
does not consult the channel first or substitute a new image. Settings
reports a failed authenticated update check without blocking attachment.
Neither that selector nor the installation path is exposed to guests or MCP.
Its signing key cannot sign an app update or Linux core. This boundary is
independent of B6's app-latest endpoint and precedes B8's engine checks.

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, T, E | A registry, locator, or app signature substitutes image code | mitigated: bounded envelope, separate compiled Ed25519 key and signing domain, signature checked before claims, one exact repository/platform, schema and Luna floor. Pull and create by the signed platform manifest digest. Check the registry-qualified digest and OS/architecture on image inspect, and the engine's immutable image ID and requested reference before starting the container. Release builds with no authenticated baseline fail closed. The separate Linux core asset also binds purpose, exact app version, filename and target under B6. |
| T, R | Build output or an unrelated attestation reaches the signing key | mitigated: package-write build and OIDC provenance jobs have no signing key. The protected tag-only sign job runs no build code. It checks out the reviewed source SHA, reads the registry manifest/config, and checks verified SLSA provenance against the exact subject, repository, workflow, tag and commit before it signs. Publish has contents write alone. |
| T | The package mirror or an upstream release host substitutes a dependency during the image build | mitigated: HTTPS, APT's Debian signature checks, and exact snapshot `InRelease` hashes verified for all suites before package installation. Each upstream archive and additional license download is checked against its pinned SHA-256 before use. The release attests a scan of the tested image to the same platform digest as its build provenance. |
| T, D | A stale publish, replay, interrupted update, or concurrent Luna process rolls back the image | mitigated: the publisher retains numbered releases independently of order. The pointer advances only to larger tags and compares the previous blob SHA. The whole baseline descriptor uses the same target-version claim checks as downloaded descriptors. Selecting it offline and accepting remote candidates both advance the private version and digest floor atomically under the registry lock and an exclusive private image floor lock. Concurrent creates and replacements pin the floor with shared locks. Equal version with a different digest and invalid state fail closed. |
| I | Image discovery discloses a token or account path | mitigated: fixed public endpoints, no request credentials, no account/project paths. The Docker guest makes no discovery request on the host's behalf. |
| D | The service withholds new descriptors or registry content | accepted: no hard expiry for offline use. The locator can be frozen or unavailable, and a new installation cannot infer the latest release number. The bundled floor/baseline bounds replay, and existing installations retain the last verified compatible descriptor. This does not make registry content available offline. |

Key theft remains a separate image supply-chain risk, including the risk of
an arbitrary accepted version preventing recovery on an affected host. The
receipt is not a defense against tampering by the same OS user who owns
Luna's files or an independent client that controls the entire Docker engine.
See the bootstrap and rotation procedure in
[Releasing](../releasing.md#releasing-the-docker-environment-image).

### B10. Native core to guest core

The native core initiates a control link per environment independently
of B2. A guest shares its UID with sessions. Its reports describe its
own work and carry no authority to operate the host or other targets.
The text of a guest's file for the viewer does not take this link: the
window asks for it over the guest UI link (B2).

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, E | A guest acts as the window or sends arbitrary host commands | **Implemented.** OS admission precedes a dedicated `guest-control` opening frame. Control v1 and v2 bind one inspected guest and both process incarnations to a host-initiated pipe. Opening messages tolerate extra fields. Bounded directional frames, strict requests, numbered replies and deadlines follow admission. Status, seal, unseal, stop and idle-only wind-down are available in both versions. V2 also accepts bounded settings transfers and a revision-bound account status query for this guest and negotiates activity, closure and explicit wind-down. Peers that advertise Library support exchange bounded offers and receipts. No response selects an OS action or a host command. Any same-UID guest process can also use those verbs against its own core, including stopping its own container, and occupy all four slots. A newly admitted peer displaces the oldest connection. This PC holds two of the slots, its observer's and the Library's, and a stop or an update takes a third for its moment. A hostile UID can still disrupt its own availability and force repeated Docker CLI launches on the host. A short-lived connection does not reset exponential retry delays (up to 60 seconds). This protocol does not authenticate the host to the guest. Reserved operations have no payload or authority. No desktop, MCP or ordinary command fallback. B10 cannot submit a Docker decision or originate a B11 question. Negative socket and parser tests in `environments/control.rs`. |
| T, D | Stale settings or pending starts race restoration, power or maintenance | **Implemented in part.** Creation, guest preparation and lifecycle operations exclude native idle exit and replacement. Per-target locks serialize starts and maintenance. Prepare and Cancel check the native process incarnation. Prepare consumes its connection's generation before fallible setup and checks for revocation again at spawn. **Implemented.** An acknowledged seal excludes ordinary calls and waits for pending launches. Connection loss or expiry releases it. Coreless `inspect` checks start and singleton locks, discovery and keeper ties without restoration. Both stop paths verify the process namespace under seal. Only a locked coreless stop can disregard a stale regular discovery file after checking for keeper ties. Older inspectors are supplemented with a verified hash-named executable. A temporary inspector checks the file identity against its own executable before unlinking it under seal. **Implemented for shared settings and Library content.** Start and maintenance share target exclusion. Launch uses power admission. An envelope binds environment, coordinator, random start ID, settings revision and the required Library manifest hash. The singleton checks previous jobs before account writes. Each guest helper, tie and pending record carries its own kernel boot, PID namespace and init start time. A stale retirement file cannot clear later jobs. A new container start retires stale records without acting on reused PIDs. Unconfirmed jobs block account settings writes and automatic helper resume on affected accounts or all accounts if unidentified. The relay commits a verified receipt before automatic work. The core verifies the settings file and private snapshot before automatic work. Failure returns through the same exec. The host excludes account credentials, local trust and machine-local roots. Bounded live updates reject superseded connections, stale revisions and incomplete transfers. A busy writer vetoes automatic shutdown. Hard refusals back off per revision. Failed discovery launches back off to five minutes even on writer contention. A settings transfer near the 512 KiB limit can exhaust its 12-second deadline. Tests in `environments/seed.rs`, `control.rs`, `monitor.rs` and `tests/relay.rs`. **Implemented for drain.** An odd rule epoch installs provisional drain before restoration. |
| T, I, D | A guest return escapes its source, injects a prompt or authorizes itself | **Implemented.** Typed directional control chunks, bounded sizes and time, held single-component walks, regular single-link files, checked portable names and source identity. No extraction of guest archives. The native core stores content outside the Library and returns plain, paged, escaped diffs. For a single Accept the window requires binary checks and all pages of the diff. The list tool exposes labeled untrusted previews without a click. The MCP and guest control paths cannot install the reviewed item. The native window can install it after the reviewed click, subject to the same-user endpoint exception in B2 and R3. Accept all requires neither: it installs guest returns after one confirmation that shows no text, only each edit's item, target and files with what is done to them (100 at a time and at most 1 MiB of paths in a reply; the totals count every file, and the rest are listed on request), and holds back binary files, conflicts, exclusions and pending requests for a click of their own. A guest's sizes do not set its cost: the plan reads each staged version once however many edits share it (at most 16 MiB of them per target), keeps names and digests rather than content, takes 200 edits a batch and names 500 held ones; what a bound leaves out stays in Review with that reason or is counted, and a plan that cannot be made is said. Remove reads a stopped volume in a separate read-only container without network or engine socket and stages outstanding edits. A guest UID can misreport or destroy its own data. A guest can fill its share of storage or occupy the review queue. Trust environments with Library contents, including any embedded secrets. See `library/exchange/tests.rs` and `environments/control.rs`. |
| T, I, D | Shared delivery leaks account preferences, trust, or credentials | **Mitigated.** Seed v4 and live settings control v3 carry shared Luna settings and the Library. The shared document excludes parent choices and account file contents. Older peers need Refresh for settings delivery. Existing account settings stay local. The window uses independent UI links for explicit paste. Each source sends the selected values to the window. The window reviews the values locally and sends them to the destination with the confirmed write. See B2 and B5. |
| T, S | A guest's answer about the Library's hooks brings a hook to This PC, puts text on the page or claims what is not so | mitigated: control v6 carries the hooks ticked for this environment (id, name, digest, accounts), then each script it lacks, only to a core whose hash is on record with that capability. Back come account names, digests and one code of a fixed list per hook and account (`library/hooks/wire.rs` `Report::read`): an answer over 512 KiB, or with a digest that the list does not have or a word that is none of the fixed ones, is dropped whole. A hook that This PC did not send there, or text put beside a word, is left out of it. No path, script or message of the guest's is in it, and nothing in it changes a hook, a tick or a file outside `library-hooks/environments/`. Account names are held to the rules for one and drawn as text. Residual, accepted: a guest can say that a hook runs which it does not run; the page's word is the guest's own. It can also mark entries of an account as the Library's, which leaves them out of that account's own list in the window, but only where the hook's page has a line for the account. Tests: `neither_side_takes_what_was_not_asked_for`, `a_connection_that_breaks_never_leaves_a_word_that_it_runs` |
| T, D | A hook that was unticked goes on in an environment, or an update leaves a gap | mitigated: the list is a message of its own and removes first, so no script can hold a removal back, and it is in the start's envelope, before the first session. The version before stays until the new one arrived whole with the digest the list names. Entries are filed by an id that a hook keeps under every name, so a name that goes from one hook to another takes no entry along, and each copy of one comes out. A failed or lost transfer never reads as "Runs", and what was sent and not answered stays on the page and in a deletion's list. The waits of one message end within the 12 s after which This PC cuts the connection, and those at a start within its receipt's 16 s, so neither a held lock nor a full list fails a start. Tests: `a_script_that_does_not_get_there_leaves_the_version_before`, `what_is_unticked_or_deleted_comes_out_and_is_listed_until_then`, `a_hook_that_takes_a_deleted_ones_name_takes_nothing_else_of_it`, `every_copy_comes_out_whatever_left_it`, `it_runs_only_while_the_newest_answer_says_so`, `what_may_have_got_there_stays_on_the_page`, `the_longest_list_fits_into_its_share_of_a_start`. Residual: a session opened in the first moments after a start can miss a new hook; an entry changed by hand, or one whose removal would change Codex's mind about other hooks, stays until the person takes it out there, and the page and a deletion say so; on an account where a helper's exit is unconfirmed, an unticked hook goes on until that helper is known to have ended or the environment restarts, and the page and a deletion promise no removal (`an_account_that_must_be_left_alone_promises_nothing_and_is_done_once_it_is_free`); an entry found without a record, of no hook on the list, that cannot be taken out is shown only among that account's own hooks, not on a shared hook's page |
| S, E | A session that its CLI confines sends the environment's core a list of hooks of its own | mitigated as for every other call on that socket: `coreproc.rs` `serve_mode` checks the peer (`peer::admission`) before it reads a frame, and refuses one in another user namespace, as Codex's Linux sandbox makes, or under a stricter seccomp filter, also where the core itself runs with `no_new_privs` as in a container (tests `under_a_core_with_no_new_privs_a_namespace_or_seccomp_still_refuses_and_landlock_alone_does_not`, live `the_core_socket_refuses_a_sandboxed_codex_and_lets_a_plain_process_in`). Residual, accepted: a process confined by Landlock alone gets through, and could already act as the window there (ADR-0021); an unconfined process of the agent's user can send a list, and owns every file that the list could change |
| T, D | A Library delivery goes on in a guest that is sealed, stopping or was replaced, or holds up its stop | mitigated: the delivery has a control link of its own beside the observer's (`environments/monitor/library.rs`), shut before a closure, an idle check, a wind-down, Quit's guest part and every lifecycle operation. An exchange counts until its returns are on This PC's disk. Where it has not ended after 2 s, a closure, an idle check, a wind-down and Remove are refused, and Stop and Update leave it to the guest's seal. In the guest it holds the command admission that a seal needs, begins no item once a seal asks for it, and only one is at work at a time. Past a shut gate nothing is sent and no return is saved, and no turn begins before the operation is over. A relay is ended without a wait for its process. Tests: `a_seal_waits_only_a_moment_and_nothing_is_sent_or_saved_after_it`, `a_library_that_does_not_end_holds_up_no_heartbeat`, `maintenance_ends_the_exchange_and_none_begins_until_it_is_over`, `a_removal_is_refused_while_the_library_is_on_its_way_and_a_stop_goes_on`, `an_exchange_lasts_until_what_came_back_is_saved`, `removal_saves_the_edits_of_an_environment_whose_delivery_was_broken_off`, `a_relay_is_ended_without_a_wait_for_its_process_to_go`. Residual, accepted: a core of 0.32.0 or older holds no admission for it, so a Stop or an Update there can still come into the middle of a delivery that takes longer than the 2 s, which the next one finishes; a guest's own periodic pass over its Library holds no admission, so a stop can come into it as a crash would, and the next pass goes on from its journal; a layout that hangs on the guest's disk holds the admission for as long, so every Stop is refused meanwhile, and stopping the container in Docker Desktop is the way out |
| T, D | A lost report or a new start permits premature shutdown | **Implemented for core lifetime.** The native core counts pending, sealed, active and unknown environments from startup, including stale heartbeats and unavailable engines. A higher registry schema of the same flavor disables operations and observation so a compatible core can replace this build. Idle exit and automatic replacement require fresh inspection or an acknowledged seal under shutdown admission. The coordinator probes inactive containers before requesting live seals and discards queued wind-down requests after their deadline. Explicit native Quit, Restart core and `--stop-core` can proceed with unknown guests. **Implemented for power.** A newer registry vetoes PC power decisions even while permitting core replacement. `power/targets.rs` and `environments/monitor/power.rs` count uncertainty as active. The host names targets and checks incarnation, rule epoch, increasing sequence, stamp, counts and bounded text. Admission freezes receipts. A fresh closing lease blocks starts, input and answers even without drain. Guest keystrokes before commitment invalidate the lease, disconnect its owner and require retyping. After OS consent each guest commits the exact epoch on that pipe under its input lock. Further input cannot revoke that lease or claim cancellation. The same links must answer again before the OS call. The host checks every pipe after the slowest reply, retains the Windows awake request through suspension and checks again immediately after asking for shutdown or restart. A lost closure resets quiet time and preserves drain. A loss inside the OS call requests cancellation before session cleanup. A changed receipt, activity, expired lease or timeout cancels the decision. Dropping the pipes releases leases. Only OS consent starts session wind-down. Tests include `a_fresh_quiet_lease_is_required_even_without_drain` and `only_the_owner_can_upgrade_drain_to_closure_and_release_it`. A compromised guest can lie about its own work or keep the PC awake. Its report grants no right to arm a rule. A transport failure takes time to reach the host. An accepted suspend cannot be withdrawn and the OS can refuse cancellation of a pending shutdown. |
| S | Guest text in the message of a refused or failed operation reads as Luna's own | mitigated: Luna says the kinds it knows in its own words and never passes on others as they are (`environments/said.rs`). A program's name and any other text of the guest's stand in quotes that they cannot end, named as the environment's, cut, on one line and with hidden characters spelled out, gaps other than a plain one included. A refusal is known only by the relay's mark at the start of a failed command's output, and a quote never holds what a later pass looks for. Residual, accepted: which known kind is said, and what stands in the quotes, is the guest's word. Tests in `environments/said.rs` and `environments/control.rs`. |
| T | Guest text in a power report looks like an instruction to the calling agent | **Implemented.** In `luna_power_set` the host labels the target itself, places guest names, reasons and processes under `quotedData` with `guestAuthored` set, and quotes guest entries in summary lists. These values grant no authority. Tests in `power/commands.rs`. |
| D, R | Build skew or a missing control link hides work or an incomplete Quit | **Implemented for control.** Independent protocol negotiation works across app builds and UI mismatch still requires Refresh. Incompatible links prevent automatic exit and replacement. Only old receipts use the old guest's fixed maintenance verb. **Implemented.** A same-user peer on a `ui-quit` connection can request `quit_all` with a matching claimed version and fingerprint. These claims do not authenticate the window executable. A dedicated Quit connection accepts only shutdown calls and never receives held frames. Refusal or timeout falls back to local shutdown and reports unconfirmed targets. Discovery retains admission through connection and Quit runs behind current polls. Guests persist the marker before cleanup and report delayed cleanup as unconfirmed. The coordinator freezes starts and retries, requests a bounded writer flush and waits for guest wind-down in parallel before stopping locally. The log names UI-only, missing and unsupported replies as unconfirmed. A guest UID can stop its own sessions and suppress automatic restart by writing its own Quit marker. Tests cover endpoint refusal, partial replies and deadlines. Docker EndToEnd checks both cores, container survival and startup. |

An older guest process runs as the same user as its inspector and can change
the inspected executable between verification and execution, just as it can
impersonate its own guest core.

Control v5 sends advisory launch facts from the verified target's host
registry row. A capability tied to the installed core hash selects the
extended seed, which supplies the same facts before startup restores
sessions. Only that ID, name and a bounded Host-read list cross for the
facts block. The version gates preserve older peers. The receiving guest checks
the ID and connection order before replacing its bounded private cache,
`core/environment-facts.json`. Reads validate the cached ID and reject links
and non-private files. The cache and its display do not participate in
Docker policy. B4 sends the data as part of Claude Code's role-layer file
or Codex's encoded config, spill file, or thread request. Escaped paths
occupy quoted data lines and are labeled as data. Names that require
escaping are marked as display only. No path is used as a command, opened by this
feature, or included in launch receipts. B5 uses the existing checked
system-text override mechanism. The MCP authorization matrix is unchanged.
A same-UID guest process can misstate its own facts. A disconnected guest
can have old advisory data, and a CLI can retain the text in its context
or transcripts. Tests cover wrong IDs, old connections, bounded and
escaped paths and version negotiation.

### B11. Native core to Docker proxy sidecar

Host path-policy refusals use the same unresolved reply on the sidecar link.
The native folder picker alone explains the protected folder category.

| STRIDE | Threat | Status |
| --- | --- | --- |
| S, E | Guest code supplies an approval or misrepresents an exception | The proxy checks the control peer UID on a private tmpfs socket outside the shared directory and supplies its own field descriptions, image, target, command and environment ID. Classic builds, uploads and imports need no approval. Foreign destinations block admission. Loads require manifest.json and forbid repositories. The native core opens a separate exec pipe to the verified sidecar by ID. It checks the environment on every listing and supplies the registered name to the window. Guest links cannot send these events or answers. |
| T, R | An answer authorizes different bytes or a later retry | The proxy binds the answer to the listing link, random ID and deadline, revalidates the prepared request and consumes approval once. The native core rechecks the receipt, request ID, deadline and originating native window before sending one answer over the same pipe. A same-user client with native window authority remains trusted. After a client leaves, a late approval permits one matching request in the next ten minutes. Bind SHA-256 of the canonical input, path, query and prepared request including resolved IDs to the environment and peer UID and GID. Sort object keys and query pairs for the hash. At 128 approvals the oldest is evicted. Processes sharing that Unix identity could race to consume the identical retry. Neither provider receives a Docker hook in layout 3. Provider permissions remain separate. |
| S, E | A guest or session adds to an environment's host-read grants | **Implemented.** Grants are stored by environment ID in the host's environment registry. Only the window's Environments command and an operator's Remember answer on a read-only question write them; the folders saved are the ones the host resolved for that request, not the sidecar's list. The control link only reads them. Removing the environment removes its grants. Pre-existing hard links inside a granted folder expose their content; a file bind with more than one link is refused. |
| S, E | A guest or session adds to an environment's network grants | **Implemented.** The native core inspects the full network ID on the verified engine and caches the eligible targets for the matching held request. Only an approval from the window that received that request saves those IDs under the environment and engine. There a yes takes a click or a key only once the request has been up for 500 ms and in view to its end, and no key typed for something else (`dialogs/held.rs`, `dialogs/keys.rs`, B3). The environment's page in Environments takes grants back, also from one whose removal broke off, and removing the environment removes them. The core publishes a short-lived discovery snapshot over the private control link and rechecks the registry for each join. |
| D | Questions accumulate or survive a disconnect | The proxy admits one hold per environment with a five-second interval, a ten-minute deadline and per-peer-UID denial backoff up to five minutes. Client disconnect releases the request bytes and leaves the question open with its age and waiting state. Known short-timeout SDKs receive retry instructions after 45 seconds. User-Agent changes wait duration only. Denial, expiry, proxy exit or loss of the claiming link grants nothing. The native core caps claims at 16 overall and one per environment. Losing the window, changing a receipt or stalling the control pipe closes the claim. A new worker cannot reuse an old answer. |

B11 does not prompt for the default build network. Access from
BuildKit to services on `docker0` is an accepted risk pending operator
confirmation, in the same class as `host.docker.internal` (B8).
Build operations generated by a frontend inside the engine are also
outside the approval path, pending operator confirmation (B8).

## 5. MCP authorization matrix

Callers are sessions holding a Luna MCP token, which only a session with
Luna's tools holds: a background Claude Code helper's permission prompts come
on its own stdout, not through the hub (B4), and one without tools has neither
a token nor Luna's server (`agents/spawn/background.rs`, `agents/persist.rs`
`tie_back`). Every call's arguments are held to its tool's schema
first (`arguments_fit`, `mcp/args.rs:26`). A helper's helper never gets tools (`agents/spawn/mod.rs:43`,
`agents/spawn/mod.rs:456`); a line (a person's chat and every session under it) has at most the places
the person sets for helpers at work (a turn claimed or running) and spawns under way, 16 by default, 1 to 64 (`agents/spawn/mod.rs:30`, `background/places.rs`). Only a person's chat (no parent, not
an orphan, not run in the background) or the dev caller reaches past its own subtree
(`persons_chat_in`, `agents/registry.rs`; [ADR-0025](../adr/0025-a-helper-reaches-only-its-own-subtree.md)):
a helper's `scope: "all"` is refused in every tool (`scope_all_in`, `agents/registry.rs`), and every
other target outside its subtree too (`beneath`, `agents/registry.rs`; `ids_in_reach`,
`agents/list.rs`). Into a helper only the sessions above it write, `scope: "all"` or not
(`write_reach`, `agents/registry.rs`; [ADR-0028](../adr/0028-writes-into-a-helper-come-from-above.md)).

For get, send, message list, report get and wait, `resolve_session`
(`agents/list.rs`) checks each candidate's reach before looking up its CLI
session ID and again before naming any matches. Out-of-reach CLI IDs stay
unknown. The same tool checks below apply to the resolved Luna ID.
List searches only the selected rows for a CLI ID prefix and returns all
matches in reach. A Codex subagent view must name the retained thread as
its parent. Claude Code's `SessionStart` can suppress an old ID but cannot
establish a new one without registry confirmation. The call log uses the
resolved Luna ID, including on a keyed replay. Tests in `mcp/dispatch.rs`
cover ambiguous targets, replays and IDs outside the caller's reach.
`pty/control.rs` covers the
intervals before a new thread's rollout exists and before the Claude Code
registry confirms a resume.

In an environment where namespace creation is denied, Codex spawn and
follow-up calls reject a known sandboxed launch before starting or
interrupting a turn. Codex applies its own policy when Luna's result is
unknown. Caller, subtree, and folder checks still apply.

| Tool | May target | Check | Tested |
| --- | --- | --- | --- |
| `luna_library_incoming_list` | Native incoming Library queue, returning target, item and diff | Only This PC sessions with Luna tools. Hidden and unavailable in guests. | `mcp/tools.rs`, `mcp/dispatch.rs`, `library/exchange/tests.rs` |
| `luna_library_incoming_decide` | Request acceptance or rejection of one queued item | Same native-only scope. Requires the operator's click in Luna's window (B5). No direct apply or rejection by MCP. Timeout leaves the edit pending. | `mcp/tools.rs`, `mcp/dispatch.rs`, `library/exchange/tests.rs` |
| `luna_library_list`, `luna_library_get` | Read the Library inventory and one file belonging to an item | Sessions with Luna tools. The core fixes the target and the exchange validates and holds all paths. The returned Library text is untrusted data. | `mcp/dispatch.rs`, `library/exchange/tools.rs` |
| `luna_library_propose` | Stage a versioned item change in the native inbox, or apply it to the caller's guest copy for exchange | Sessions with Luna tools. Authenticated caller and core fix the session and target. No decision or view token in MCP. Only a native Review click applies to This PC. Hooks are refused as an unknown kind, and in a skill's folder as what no session may add or change. | `mcp/dispatch.rs`, `library/exchange/tests.rs`, `library/exchange/tools.rs`, `library/skill_runs.rs` |
| `luna_session_stop`, `luna_session_delete` | own descendants, every one a background helper; never one the person is opening as a chat (`promoting`); a helper the person took over refuses its former parent (`taken_over`); a delete holds the helper from its first check to its removal and asks whose it is again under that hold (`background::claim_delete`) | `authorize` (`agents/registry.rs`) | yes |
| `luna_session_send` | own descendants (from any ancestor: parent, a lead between, the top chat); from a person's chat with `scope: "all"` the user's other chats too, whether or not they have Luna's tools (the gate looks at the caller, not the target: `agents/registry.rs` `write_reach`), the text opened `[From session <id> via Luna]` (`agents/delivery.rs:350-356`); never another's helper, a sibling or a helper with no chat above it, `scope: "all"` or not, the dev caller aside ([ADR-0028](../adr/0028-writes-into-a-helper-come-from-above.md)); `interrupt` only own descendants, both providers, and never a chat's terminal (`agents/delivery.rs`); `/`- or `!`-led text only into its own helpers, checked again where queued or kept text is typed (`agents/admission.rs` `command_reach`, `command_reach_now`, `background/queue.rs:84`); a helper never past its subtree | `in_scope` (`agents/registry.rs`), `authorize_send` (`agents/registry.rs`), `write_reach` (`agents/registry.rs`), `is_mine`, `command_reach` | yes (`writes_into_a_helper_go_only_from_above_it`, `another_chats_helper_is_written_into_only_from_above_it`) |
| `luna_session_answer` to a question a model asked | own descendants (from any ancestor); from a person's chat with `scope: "all"` the user's other chats too, with or without Luna's tools; an answer typed in as a message (a question with no dialog) opened `[From session <id> via Luna]` (`agents/answer.rs`, `answer_message`); never another's helper, a sibling or a helper with no chat above it, its model's question or a permission alike, the dev caller aside (ADR-0028); a helper never past its subtree | `in_scope` (`agents/registry.rs`), `authorize_send`, `write_reach` | yes (`another_chats_helper_is_written_into_only_from_above_it`) |
| `luna_session_answer` with `allow`, or on a CLI's own list | own descendants (`agents/answer.rs` `answer_reach`); `allow: true` on a permission only from a caller that runs unrestricted, else on the operator's yes to that ask (`may_allow`, `operator_allows`), which Luna asks for by itself where no session above may allow (`agents/escalate.rs`). A spawn permission requires the current `askId`, which includes a per-core epoch. A permission in a chat's terminal is never pressed for (`presses_for`) | `answer_reach`, `may_allow` | yes (`an_on_request_leads_spawn_waits_for_its_parents_decision`, `a_held_sessions_allow_is_the_operators_to_settle`) |
| `luna_message_list`, `luna_report_get`, `luna_session_wait` | own descendants; from a person's chat with `scope: "all"` any session but itself, a helper never past its subtree; a `wait` holds to its `scope` on every look and before it hands anything over, so one any ancestor has out on a helper the person takes over ends with nothing of it (`wait.rs`, `in_scope`) | `in_scope` (`agents/registry.rs`), `authorize_view` (`agents/registry.rs`), `beneath` | yes |
| `luna_session_spawn` | a new background helper in any account not on the denylist `agent_blocked_accounts` (empty by default, `agents/spawn/account.rs` `allowed_account_dirs`; no spawn while the settings that hold it were never read, B3), in a folder named that is an absolute plain path (`AbsPath`, checked at the MCP edge: `mcp/dispatch.rs` `folder_arg`; a blank one is none named) whose text names no network share (Windows; `boundary.rs` `agent_folder`: Luna would connect to the SMB host the caller named and could leak the user's NTLM credentials to it, B5), or with none named in the caller's own folder or the worktree its shell is in, that shell folder taken only as a plain absolute path on no share the caller's folder is not on and outside Luna's folder, before anything there is looked at (`agents/spawn/folder.rs` `caller_worktree`, `derived_ok`); either way except Luna's data dir, what is in it and what holds it, links resolved, a worktree's project folder checked as well as the worktree, checked before the folder's `.git` is read and again on the project it leads to (`agents/admission.rs` `reaches_luna`, `refuse_luna`, `agents/spawn/mod.rs`); a spawn started afresh after a restart holds a kept folder other than the caller's own to `agent_folder` again (`agents/spawn/settle.rs` `named_folder_holds`), in the mode it names, spelled exactly, or with none named the effective default: the mode its CLI's settings set, else Luna's Auto (Claude Code) or `on-request` in `workspace-write` (Codex), closed where Luna cannot read a Codex layer (B4) (`agents/spawn/background.rs` `background_spec`); unrestricted only under a caller that is, or on the operator's yes (`agents/authority.rs` `of_spawn`); a Codex one with the approval named, `never` or `on-request`, what it asks reaching the sessions above it unless the reviewer is `auto_review`. A model it names is passed on as given, held to the characters of a model's name (`model_id`), so that it is no option of the CLI's. The calling CLI applies its spawn approval policy before the call reaches the hub (B4). The test-build-only dev caller reaches the hub directly. Its `constraints` add to the caller's chain only, plain text within 4 KB a spawn and 16 KB a chain (`agents/spawn/mod.rs` `constraints_for`), and are told to the helper as instructions: no right comes or goes with them (§6) | `agent_folder` (`folder_arg`, `named_folder_holds`), `derived_ok`, `reaches_luna`, `background_spec`, spawn cap, `constraints_for` | yes, including protocol tests for both providers' approval replies |
| `luna_power_set` | the whole PC (shutdown, restart on Windows, hibernate, sleep; or cancel the user's), from a person's chat on This PC only; `quietSec` the saved quiet window unless given, held to 30 s to 6 h; `drain: true` refuses agents' spawns and sends and lets an answer only address a pending ask, stop and delete staying open | `persons_chat_only` (`mcp/dispatch.rs`), then `power/commands.rs` | the gate (`a_helper_reaches_only_its_own_subtree_in_every_tool`), drain admission and the action check (`power/admission.rs`, `power/commands.rs`); what a person's chat may arm, R4 |
| `luna_session_list`, `luna_session_get`, `luna_run_list`, `luna_account_list`, `luna_account_get` | from a person's chat, every session's metadata (state, turn count and parent where different in list; get adds folders, settings and transcript paths when requested with `include`); from a helper, its own subtree's only (`ids_in_reach`); another's `ask` and `task`, and others' past spawns with their prompts and last replies (`luna_run_list`), only with `scope: "all"` (`agents/list.rs`, `mcp/dispatch.rs` `runs_in_scope`: a run's lineage goes by each link's owner now while it is known, and stops at a run the log records as taken over by the person); `luna_account_get`'s `folder`, where one is named, an absolute plain path whose text, on Windows, names no network share (Luna would connect to the SMB host the caller named and could leak the user's NTLM credentials to it; B5), and the folder it reads, named or the caller's own, outside Luna's data folder | `scope_all`, `own_or_self`, `ids_in_reach`, `agent_folder` (`mcp/dispatch.rs` `folder_arg`) and `refuse_luna` | yes |
| `luna_settings_get` | Luna's settings on This PC, read only, from a person's chat there, while `agentSettings` is on | `NATIVE` (`mcp/tools.rs`), `persons_chat_only` (`mcp/dispatch.rs`), then the switch (`mcp/settings.rs` `allowed`) | yes |
| `luna_setting_set` | the keep-awake, copy-on-select and auto-compaction settings; the helper limit, accounts helpers and leads may use, and a skill's accounts and roles, where somebody gains only on the operator's yes; from a person's chat on This PC, while `agentSettings` is on | as `luna_settings_get`, then `ask_for_settings` for what gives, then `make` under the settings' lock (`mcp/settings/set.rs`) | yes (`mcp/settings/set/tests.rs`) |
| `luna_notification_send`, `luna_guide_get` | notify the user under the chat's own name (from a person's chat only, once in 10 s a chat, a body of at most 300 characters), or read the guide | `persons_chat_only` for the notification; tools only for the guide | yes |

Arguments that bound what a row grants:

- `requestKey` (spawn, send, delete): a key stands for one call's arguments,
  by caller, handover generation and tool; a duplicate still running is
  refused and a finished result replayed while it is kept, an hour at most and
  never past a core restart, 64 a caller and 1,024 in all, whole results kept
  to 16 KiB each and 2 MiB in all (past either, the outcome alone); a failed
  call keeps nothing (`mcp/dispatch.rs` `keyed`).
- `luna_session_delete` takes `id` or `ids`, each target checked and answered
  on its own; a run that ended in the caller's own history answers
  `already: "deleted"`.
- `askId` on an answer to a background helper picks the pending ask, and the
  answer is checked against that ask as it is recorded (none named: the first
  pending for asks other than spawn permissions). A chat's answer goes to
  the dialog Luna reads once it holds the typing slot (`agents/answer.rs`, `background/ask.rs`).
- `luna_session_wait`: 600 s unless `timeoutSec` says otherwise, 1 to 1,800 s;
  `ids` up to 16 distinct targets, each checked, `mode` `any` or `all`, no
  `afterTurn` with them.
- Every tool's answer holds to 30,000 bytes and an error to 8,000
  (`mcp/size.rs`). What has no room is written owner-only to the caller's own
  folder, where the notices' answers to it are (`said::note_file`, B3), swept
  with them after a week (copies of what a conversation holds sooner, where
  they pass 1 GiB together, `agents/keep.rs`), and the answer names the file: it holds nothing its
  caller was not being given.
  `luna_settings_get` writes none: folders it has no room for are only counted.
- `luna_report_get` with `ack: true` collects only an answer owed to the
  caller, once the whole report is read and the debt, turn and transcript
  still match; a canceled response puts the debt back (`agents/read.rs`).

## 6. Limits of Luna's own admission

Luna's admission (who reaches which session, what text goes in) is a policy
inside Luna, not an OS boundary, and the CLIs' modes are theirs. What it does not cover:

| Limit | Consequence |
| --- | --- |
| The CLIs' modes are theirs | Luna passes the mode a session asks for, records it, and compares none: it does not weigh allow rules, skills, hooks, extra writable roots or a config's network, and the pane's chip shows the mode picked, not the one the CLI ends up in (a Claude Code chat started in Auto whose CLI falls back to Manual still shows Auto). A mode holds only as the CLI honors it: Claude Code before 2.1.323 could start `--permission-mode auto` (which Luna spawns and inherits, and starts a chat in when the person picks Auto) in a mode that allows more where auto mode was unavailable, and skipped some `lsof` and `rm` prompts; before 2.1.325 some compound Bash commands ran without asking, a Bash allow rule could run another program than the one it names, some deny and ask rules missed certain Bash commands, and zstd-compressed responses were decoded with a security issue (docs/cli-compatibility.md), so Claude Code's floor (`cli.rs` `floor`) is 2.1.325 and nothing older runs (B7) |
| Helpers may be rooted in any folder except Luna's data dir | a helper is refused only in, inside or above the data dir (`reaches_luna`); what that folder lets its mode reach (another project, an account folder) is the mode's, the CLI's |
| Same-user processes can open the core's endpoint and read environments | anything running as the user unconfined, an agent with a shell included (Claude Code's Bash where it runs unasked), can open the core's endpoint as the window does, or read another process's environment and act as that session. The layer is no OS isolation (R3). A process the OS marks confined (a restricted or AppContainer token, a lower integrity, another user namespace, `no_new_privs`) is refused at the endpoint (`peer/`, F3) |
| A weaker session can still ask a stronger one in plain words | plain text from a person's chat to the person's other chats stays open with `scope: "all"` (R1), marked as the caller's, and into a helper from the sessions above it (ADR-0028); a helper's reaches only its own subtree; the stronger session's own mode, and its person, decide what it does with it |
| A Codex helper's configuration can change between the read and thread open | Codex can reload files and policy when it opens the thread. A connector added after the read can escape suppression. Plugins are disabled whole, including their skills and hooks. Codex's runtime plugin inventory and policy are its own |
| Codex's Windows sandbox, as observed (the CLI's own, not Luna's) | measured on 0.169.0, unelevated (`codex sandbox -P :read-only` / `:workspace` and `codex exec -s …` on a throwaway account, docs/cli-compatibility.md): `read-only` writes nothing; `workspace-write` writes the folder and temp, never `.git`, the account's folder or `HKCU`, child processes held alike; both read whatever the user can. "No network" is proxy variables at `127.0.0.1:9`: raw TCP (to port 22 and 443), ssh, plain http and TLS outside schannel (git with OpenSSL) all connect. So a Codex session there can send what it reads out. Luna makes no claim on it: it is Codex's sandbox, outside this model's scope, kept here as what was seen |
| A library entry's audience, a session's role layers and its constraints are instructions, not containment | an entry for some roles only is kept out of other roles' context (Claude Code `skillOverrides`, Codex `skills.config` on the command line, with the full list also sent in helper thread config; `library/audience.rs`) or given per session only, never through an account once the pass has taken out the chats' copies an earlier Luna laid into accounts (only while byte for byte what Luna wrote: `library/audience.rs`); one edited there is the person's, and every session on the account reads it, whatever its role, until they remove it, as it does one that would not go yet (a program holding it, a link in its place); the per-chat notice reports how many skills stay visible past the command-line cap; a session can still read any of it with its own tools wherever its mode reaches the account or the library folder. "Send, push or post nothing outward unless asked", "install nothing and change nothing machine-wide or in your CLI account's folder unless your task names that change" (the system texts `role-lead`, `role-helper`, ADR-0026) and a spawn's `constraints` are requests to the model, at memory level: what stops it is its mode, sandbox and the CLIs' own prompts. The person may override the role texts (the library's `system/`, B5); a spawn's `constraints` are text from the calling agent, held to plain text and 4 KB / 16 KB (`agents/spawn` `constraints_for`), passed only down its own chain and never removed by a later spawn, and told as able only to narrow the session's other instructions, the stricter applying where they conflict (`library/role.rs` `CONSTRAINTS_HEADING`, test `golden_constraints_narrow_the_other_instructions_and_never_outrank_them`): a lead steered by what it read cannot word its descendants out of the role texts' or the account's rules, though the model may still weigh them as it will; a Codex chat's inline `developer_instructions` is held to 24,576 characters of its command line, escaped and quoted (`library/role.rs` `CODEX_ROLE_MAX`), longer layers going into a private file, and a helper's go whole in its `app-server` request (B4) |
| A helper the person opened as a chat | it is the person's chat from then on, started as any of theirs, with its account's servers and connectors; its own helpers stay its, under the person's chat |
| Screen detection depends on CLI versions | only the person's chats have a screen. Their dialogs and the lists a CLI holds its screen on are recognized from the terminal (`agents/ask.rs:195`, `agents/ask.rs:204`) as Claude Code 2.1.318+ (2.1.325, its floor, the oldest run) and Codex 0.167.0 draw them, for `state` and for an agent's answer to a question a model asked; a permission there is never an agent's. A dialog another version draws differently is not recognized, and waits for the person |
| One explicit relaxation | the dev caller (`LUNA_DEV_TOKEN`, `agents/registry.rs`, test builds) stands in for the user and is exempt from the subtree rules |

## 7. Findings and phase 1 status

The Library Review click boundary applies to MCP and guest control.
An unconfined same-user process can claim the window role at the native
endpoint and invoke its Library coordinator operations. This is the
existing B2 and R3 exception.

The Library inbox keeps decisions until their target returns a matching
receipt, then retains 512 recent review decisions for replay. Superseded
returns do not evict review decisions. A much older
replay after confirmation may require fresh review. Each target has up to
2,048 slots for pending and unconfirmed entries, with two slots reserved for
each pending row so a withdrawal can always be recorded. The host enforces
the session cap and encoded metadata share when admitting guest metadata,
and limits each target's staged files to 16 MiB. Unloaded window rows omit
reasons. A full inbox defers new submissions while allowing decisions and
withdrawals. Cleanup after a durable
update prunes only unused staging files and skips an unfinished move.
Archives of replaced, rejected and superseded versions on either side
never expire automatically, nor do the per-batch folders Accept all writes
on This PC. Repeated edits, even from a single guest,
can consume disk space over time. A failed final export keeps the
volume unless the operator ticks "Remove it without saving its Library edits".


Each finding was verified in code. "Fixed" names the mechanism and the commits
on `refactor/phase-1`; "residual" names what is left and why.

| ID | Severity | Finding | Status |
| --- | --- | --- | --- |
| F1 | High | `luna_session_spawn` let a tooled session start a helper in `bypassPermissions` or `danger-full-access` whatever its own mode | **fixed** (7c2203e, cb5d05a), then **closed by removal** (2026-11-20 amendment of [ADR-0030](../adr/0030-scope-of-0-20.md)): Luna no longer ranks the CLIs' modes or caps a helper at its caller's; the spawn takes its named mode or the effective default. **Fixed again** without a ranking ([ADR-0046](../adr/0046-authority-is-one-bit.md)): an unrestricted helper takes an unrestricted caller or the operator. No helper in or above Luna's data dir (`reaches_luna`) |
| F2 | High | `luna_session_answer` with `allow` or `keys` reached any session, so a tooled session could approve another chat's permission prompt | **fixed** (7c2203e, cb5d05a, a6fc733, 5f4fef7): `answer_reach` (`agents/answer.rs:135`) limits `allow` and CLI lists (and `keys`, removed with visible helpers) to the caller's descendants (and, since [ADR-0046](../adr/0046-authority-is-one-bit.md), an `allow` of a permission to a caller that runs unrestricted or to the operator); a background helper is checked against the very ask an answer lands on. Related: `/`- and `!`-led text goes only into the caller's own helpers, also for background helpers and queued text (a489ea4, e379b77, b8ec193) |
| F3 | Medium; High where a sandboxed session could read `core.json` | Claude sessions' MCP tokens were in plain text in `mcp/<chat>.json`, and the core token was in `core.json` | **MCP part fixed** (3d65909): the file holds `Bearer ${LUNA_MCP_TOKEN}`, which Claude Code expands from its environment (verified live on 2.1.319); the token goes in the session's environment, as Codex's `bearer_token_env_var` already did (`codex/launch.rs:269`, `pty/start.rs:87`), and is removed from what nested sessions inherit. **Core part fixed** ([ADR-0021](../adr/0021-core-endpoint-by-os-identity.md), superseding [ADR-0014](../adr/0014-core-credential-behind-a-read-deny.md)): there is no core token. `core.json` names the core's pid and endpoint and nothing that lets anyone in; the endpoint (a named pipe on Windows, a socket in `core/` elsewhere) admits this user's processes that the OS marks unconfined, judged before anything is read (B2): on Windows by the token the pipe was opened with (restricted, AppContainer, lower integrity, another user refused) behind a DACL and label that already keep Codex's unelevated sandbox from opening it (measured, 0.167.0, `read-only` and `workspace-write`); on Linux by `SO_PEERCRED` and `/proc` (another user namespace, `no_new_privs` where the core has none). What ADR-0014 rested on, corrected: Codex 0.167.0's Linux sandbox is bubblewrap, its commands in a user namespace of their own with `no_new_privs` set, so a sandboxed peer can be told apart there; ADR-0014 took it for Landlock in the core's namespaces. And the 0.11 Windows peer check, which judged whoever owned the TCP socket, fell to a plain loopback forwarder (measured on 0.11.0: a sandboxed client read the token and was answered through one). The read denies stay as a second wall: Claude Code's file tools and the read-only profiles Luna passes for Codex off Windows (a sandbox the session or its spawn named, or Luna's closed one) are kept out of `core/`; a session left on Codex's own sandbox (`codex`), a permission profile of the person's among it, gets no flag and no deny of Luna's, where the socket is off Windows (`claude/launch.rs` `claude_settings`, `codex/launch.rs` `denies_core`; `live.rs` `codex_sandboxes_reach_the_core_folder_as_the_threat_model_says` still asserts each sandbox's reach of the folder). A Claude Code login session (its folder the account folder) carries the same deny inline, as `--settings {"permissions":{"deny":[…]}}` (`pty/start.rs` `claude_login_settings`), not in a private settings file: it writes no file of Luna's, its id (`login:claude:<name>`) being no name Windows takes; the value is the core folder's path, no secret. A core of 0.11 (protocol 1) is asked through its token for its session count and, idle, to stop, nothing else (`corelink/v1.rs`). Residuals: any unconfined same-user process, Claude Code's Bash among them (R3); a relay written to open the endpoint for a confined process; a sandbox the OS does not mark (macOS Seatbelt, not tried; on Linux, Landlock alone under a core that itself runs with `no_new_privs`, see B2); a 0.11 core until it is replaced. Next step if one of the middle two is found reachable: core-created windows with inherited channels, reusing this admission for their rendezvous |
| F4 | High where the prerequisites hold | Token files were created with the default mode; on Windows the data dir (often the install folder) inherited its parent's ACL, e.g. Authenticated Users Modify on a second drive, down to `core.json`, `agents.jsonl` and `luna.exe` | **fixed** (983e250, 5872a6b, cf4886a, f1b3f60, b2384b3, 233990a, 6a740b5). Unix: `core/`, `hooks/`, `mcp/` are `0700` (a link or another user's folder is refused), token files `0600` from creation, `O_EXCL` under a random temp name, renamed into place (`secret.rs` `private_dir`, `claim_private`, `create`, `write_through`). Windows: those folders get a protected DACL (user, SYSTEM, Administrators; `secret.rs` `private_sddl`); the installer protects the install folder before any file goes in (section 7.1); the core verifies the data dir at every start (`paths.rs` `protect_data_dir`): the whole folder where it is Luna's alone, else Luna's own entries only (`paths.rs` `scope`); everything below is reset to inherit, untrusted owners are taken over, links are left alone and not gone into, and the root's DACL is set last, with a second look at what came meanwhile; what only inherits is private only if what it did inherit admits nobody else, so what an older version left as it was moved in is set right at the next start (`secret::sddl_inherits_private`; test `a_file_that_inherited_a_strangers_access_is_not_private`); the data dir is opened once, through a link where the person made one of it, and everything is done below that handle (`paths.rs` `hold`), the marker of a pass that held with it (`mark`; test `the_marker_stays_in_the_folder_the_pass_was_given`); the pass is made by the core that holds `core.lock`, before it only where another user's `core/` or lock file keeps the lock from being taken (`coreproc.rs` `hold_data_dir`; test `only_the_core_with_the_lock_goes_over_the_data_folder`); each owner and DACL is read and set through one handle on the thing itself, opened without following a link from the handle of the folder it is in, and a folder the pass is in is held so that it cannot be moved out meanwhile (`secret.rs` `protect_tree`, `held.rs` `open_itself`; tests `a_pass_changes_nothing_behind_a_link_put_there_meanwhile`, `a_folder_the_pass_is_in_cannot_be_moved_out_of_the_tree`, `a_pass_stays_in_the_folder_it_was_given_whatever_its_path_leads_to`); a token folder's is set while a handle on it keeps it from being moved or replaced (`claim`); whether the exe's folder takes a file is tried with a new file of a random name (`paths.rs` `writable`; test `the_write_probe_empties_nothing_and_leaves_nothing`); below `webview/` the ACL entries Chromium added to the retained 0.19 profile are left as they are, denies and grants to a named capability (`S-1-15-3-1024-…`) of its network sandbox on an object that otherwise inherits (`secret::sddl_is_chromiums`), what such a file inherits checked as any other's: such a grant admits only an AppContainer process given that capability, as far as the inherited ACEs let its user in, and only a process with WRITE_DAC there, this user's, could add it; the full walk runs every start, a marker only spares the changing pass, and the installer deletes any marker. A failing protection pass is logged in `luna.log` (`paths.rs`). On a volume that keeps no access lists (FAT32, exFAT) nothing can be made private: nothing is changed or gone into, and the log says so of the folder, not of each file (`pass_over`; test `a_volume_without_access_lists_is_left_as_it_is_and_said_once`). Residuals: files written while the folder was open cannot be checked for integrity (no reference; the next update reinstalls Luna's binaries); a copy run from a shared folder keeps that folder open: Luna's files and folders made there after the start are private from creation (a protected DACL given by `CreateFileW` or `CreateDirectoryW`, `secret::create_private`, `secret::own_dir`, which what is put in the folder takes over: the library, its backups and conflicts, `agents`, the managed CLIs' `claude-cli` and `codex-cli` with the binaries they download, `tied-jobs`, `environment-cores`, `nvidia-profile.lock`; settings, logs, `agents.jsonl`, `helpers.json`, `chat-ties.json`, notes, the library with its blobs and backups, the native window's unsaved library text `library-draft.json`, which is read back only as a private plain file of Luna's of at most 8 MB, never through a link (`secret::read_private`; `native/panels.rs` `a_draft_file_not_luna_s_alone_is_not_offered`), the native window's private account settings draft `account-settings-draft.json` (B2), the managed CLI's `state.json`), each replaced through a random temp name, and one written in place (logs, locks) is used only if its handle shows a plain file of one name, owned by the user, Administrators, SYSTEM or TrustedInstaller, that nobody else may open (`secret::open_private`; Unix: `O_NOFOLLOW`, owner and mode by `fstat`); one the user owns but others may open (as an older Luna left it) is made private through the same handle and kept, a handle someone opened before that staying theirs; anything else is moved aside to `<name>.untrusted-<random>` and a new one made; a folder an older Luna made while it ran keeps that folder's ACL until the next start makes it private; a folder or link of one of Luna's names (`claude-cli`, `codex-cli`, `library`, `agents` and the like) that another OS user of the PC puts there after the core started and before Luna first makes it is taken as Luna's (`secret::own_dir` looks at neither owner nor access) and keeps their access until the next start, which takes a folder over and refuses a link; until then they could replace what Luna puts in it: the CLI binaries and their `state.json`, which then run as this user, the Library's skills, instructions and hooks, and the notes for sessions; a Library folder the person chose keeps the access they gave it; ancestor checks catch links, not renames under an ancestor writable by others; the DACL keeps other users out, not Codex's Windows sandbox, whose write-restricted token reads what the user can (0.167.0); `core.json` holds no credential since protocol 2 (F3) |
| F5 | Low-Medium (Unix) | The OAuth temp file was written before `chmod 0600`, and the fallback kept the old file's permissions | **fixed** (64c06aa): temp file created `0600` (`secret::create_private`, random name, `O_EXCL`); the in-place fallback tightens the open file first or fails (`claude/oauth.rs:324-332`) |
| F6 | Low (hardening; no exploit chain found) | A folder shaped like a Codex worktree anywhere on disk, with a forged `.git`, could reach `remove_dir_all` | **closed** (0.20): the code that removed worktrees is gone ([ADR-0030](../adr/0030-scope-of-0-20.md)); 0.19 had fixed it (9f04457, 6a94c62) by removing a Codex worktree only under `<accounts root>/openai/<account>/worktrees/<4 hex>/<name>` and only if `git worktree list --porcelain -z` had it. Nothing in Luna deletes a worktree now |
| F7 | Low-Medium | The hook secret was global, so any session could forge another chat's turn and permission events | **fixed** (4540647, b21dadf): each chat's secret is the first 128 bits of HMAC-SHA256(run key, chat id), checked against the path's chat id in constant time, whether it comes in the path or as a bearer token (`hub.rs` `chat_secret`, `route`; tests `a_posted_hook_reaches_the_tracker`, `a_hook_with_its_secret_in_a_header_reaches_the_tracker`, `a_hooks_bearer_header_is_read_strictly`). Residual: none since 0.20, which no longer passes a hook URL to Codex in a `-c` argument |
| F8 | Low; Medium in the fallback deployment | The data dir fell back to a shared, predictable `temp_dir()/luna` | **fixed** (4336990): on Unix the fallback is `temp_dir()/rm-luna-<euid>`, `0700`, used only if a real folder of this uid's, else Luna stops (`paths.rs:71`, `last_resort_dir`). Windows keeps `temp_dir()/rm-luna`: its temp folder is the user's own |
| F9 | Hardening gap | Tauri app commands were not scoped (no `AppManifest` in `build.rs`) and took raw paths, which set the impact of any script in the page | **retired** with the WebView page (0.20, [ADR-0030](../adr/0030-scope-of-0-20.md)): fixed for 0.19 by [ADR-0015](../adr/0015-the-page-gets-only-what-it-calls.md) (an application manifest and a capability granting the page's commands to the `main` window only); the native host forwards only `corecmd::COMMANDS` on their lanes, and `boundary.rs` types the account and folder paths (B2) |
| F10 | Medium | Managed CLI binaries are checked only against a sha256 from the same origin (B7) | **Claude Code part fixed** (3b603be): its manifest is verified against Anthropic's release key pinned in the app (`claude/manifest_sig.rs`), so the exe's checksum is the key holder's. **Codex, on Windows, since 0.20**: each program file of the package is also held to the publisher's Authenticode signature (`cli/authenticode.rs`, B7), Claude Code's exe too; **residual**: `codex-path/rg.exe` is published unsigned and stays checked only against the checksum. **Residual elsewhere**: off Windows Codex is still checked only against `codex-package_SHA256SUMS` from the same release; it publishes Sigstore bundles for its Linux packages only (`*.tar.gz.sigstore`, seen on rust-v0.167.0), none for Windows or macOS, and verifying them would take a Sigstore client and a pinned workflow identity. Claude Code's `latest` pointer is unsigned: an older signed release is refused below the floor (616d138), and below the version current here, but a fresh install can still be held anywhere from the floor up (since 0.20 there is no list of checked versions, ADR-0030), and a release Anthropic pulls back is not followed down until a newer one comes. A new Anthropic key stops Claude Code updates until a Luna release pins it |
| F11 | High | Started as administrator ("Run as administrator", an elevated terminal), the window started the core with its elevated token, and the core every CLI and helper: an agent's tool commands with the whole machine in reach. Root likewise off Windows | **fixed** (`fix/never-elevated`): the privilege boundary is the user's ordinary token, and no CLI crosses above it. An elevated window (`TokenIsElevated`, or integrity High or above) starts the core with the desktop shell's token: this user's and not elevated, checked on the token actually duplicated, then `CreateProcessWithTokenW` suspended until the new process's token reads ordinary (`elevation.rs` `plan`, `spawn_as_shell`); no shell, another user's shell (over-the-shoulder credentials: never started as either user) or an elevated one (no limited token) starts no core. The core and the window check their own token: elevated, the core starts no hub, helper or session and answers only `info` and `shutdown` (`coreproc.rs` `requests`), and `elevation::guard` refuses at every CLI start (`pty/spawn.rs` `spawn`, `background/run.rs` `spawn_turn`, `codex/models.rs` and `claude/models.rs` `from_cli`), whatever asked. A running core whose token reads elevated, or cannot be read at all (fail closed; off Windows its effective uid), is never attached (`corelink.rs` `verdict`, `counts_as_elevated`). The de-elevated core's environment is the user's profile's (`CreateEnvironmentBlock`) plus the window's `LUNA_*` alone. The tests read the OS's answer too: the live suite, run from an elevated terminal, is refused (`live.rs`, `scripts/live-tests.ps1`); a test may add a refusal, never lift one. Unix: euid 0 refused the same way. Residuals: the window itself stays elevated (the native window, the folders it opens, its dialogs); de-elevation needs the Secondary Logon service, so where hardening disables it Luna refuses rather than falls back; `CreateProcessWithTokenW` from an elevated window was not exercised live (no elevation without a UAC click), only the decision with a stand-in OS and the token, profile-environment and job reads on a medium-integrity token, so whether the core lands outside the window's job is logged at each such start rather than known; an elevated core of this build lets an ordinary window in below its integrity to stop it and nothing else (B2's peer check, `StopOnly`); one that still cannot be reached (another user's) ends only by an elevated `luna --stop-core`, signing out, or its idle exit ten minutes after its last window |
| F12 | High | `luna_session_send` with `interrupt: true` reached any session: Esc into a person's chat, or for another chat's background helper a kill of its turn that also dismissed the question it waited on | **fixed** (2f8b682): only the caller's descendants, both providers (`agents/delivery.rs`), every one a background helper now; refusal tests for another chat's helper and a person's chat |
| F13 | Medium | Helpers inherited every MCP server of their account, claude.ai connectors with send and write tools among them, and a Claude Code helper's auto-memory wrote into every later session of the account | **fixed** (3fd0f76) for Claude Code; for Codex in 0.20, project and plugin servers included: see B4. Chats pass the URL, bearer-token variable, tool timeout, and default approval, with a spawn approval override when needed. Helpers also reset `enabled`, `required`, `disabled_tools`, `environment_id`, `omit_tools_from`, `startup_readiness`, and `supports_parallel_tool_calls` in their thread config. The settings Luna supplies take precedence over ordinary account and trusted project entries for `luna`. Codex merges the other keys from the layers it loads. A connectors-off helper's thread sets `http_headers_helper = "echo {}"`, which replaces an inherited header command, so that command never runs there. With Luna's `required=false`, the helper continues without Luna's tools if the shell or the server fails to start. Luna writes redacted startup stderr to the helper's log and records a reported Luna MCP startup failure there and in its applied diagnostics (`codex/launch.rs` `INERT_HEADERS_HELPER`; tests `golden_headless_codex_helper_with_tools_gets_luna_mcp`, `golden_headless_codex_helper_turns_off_the_servers_and_plugins_of_its_run`). It costs one shell start per MCP setup, one more if Luna's server answers 401 or 403, and no tokens. Chats and connectors-on helpers keep an inherited header command, as their project's servers may start commands anyway. Every launch still inherits `http_headers`, `env_http_headers`, `auth` (EMA auth included, which can bypass the bearer-token startup), `oauth`, `oauth_resource`, `scopes`, `enabled_tools`, `tools` (except keys Luna explicitly sets), `startup_timeout_sec`, `startup_timeout_ms`, and `tool_input_schema_max_bytes`. A surviving `command`, `args`, `env`, `env_vars`, `cwd`, or literal `bearer_token` conflicts with HTTP and Codex reports the error. A managed layer can replace the endpoint. See section 6 and R11 |
| F15 | High | Luna read a Codex approval it did not know, or a `config.toml` it could not read, as its stock bypass, and the window fell back to the same when the core did not answer: a start the person or a caller left to the account's defaults could run with no sandbox and no approval (Codex parity audit, 0.20) | **fixed**: a helper gets the closed pair, `on-request` and `read-only`, passed; otherwise Codex's configured mode, or `on-request` in `workspace-write` if none is. A chat gets no approval or sandbox the person did not pick; see B4 |
| F16 | Medium | The settings sync copied the parent Codex account's `hooks.state` into every other account, so hooks trusted there ran unreviewed elsewhere (Codex parity audit, 0.20) | **fixed**: see B5 |
| F17 | Medium | A helper opened as the person's chat kept its MCP token: the handover took its parent away, so the registry read the token's bearer as a person's chat, with a chat's reach, for whatever still held it (a shell its turns left, a copy of its environment) until the pane registered anew (review of 0.20.1) | **fixed**: `handover::change_hands` revokes it in the same hold, both providers, and the hub looks the token up again once a request's body is in (`hub.rs` `mcp_answer`), so one revoked while its body came runs nothing. A hand-over landing after that look, before the call decides its rights, leaves the call none: the hub holds the token on the call's thread (`registry::presenting`, carried into the threads a `wait` on several starts), and `persons_chat_in` and `is_descendant` give the caller nothing once its token no longer names it, asked under the same registry lock as the right, as do a spawn's read of its caller's depth and constraints (`spawn_with`) and a response's taking of an answer owed (`owed::hand_over_of`); a cancel notification finds only the calls that came with its token (`mcp::call_key`), not those of the chat the helper became; what a caller may see of itself (its own row, its runs: `registry::is_self`, `own_or_self`) goes by the same check, and a keyed call's kept result is kept by its caller and how many times that session has changed hands (`dispatch::key_owner`, `registry::key_generation`, counted in `change_hands`): kept across a CLI started again with a new token, never replayed across a hand-over, and none kept or replayed for a token that no longer stands; negative tests `a_helpers_token_is_refused_once_it_is_the_persons`, `a_token_revoked_while_the_body_comes_runs_nothing`, `a_hand_over_after_the_lookup_leaves_the_call_no_rights`, `a_cancel_reaches_only_calls_with_its_own_token`, `a_call_on_a_token_handed_over_takes_no_debt`, `a_kept_result_outlives_a_restart_and_not_a_hand_over` |
| F14 | Medium | Tool arguments were read field by field with defaults: an unknown or mistyped one was passed over, so `read_only` spawned a writing helper and `interrupt: "true"` was no interrupt | **fixed** (d76ab9e): `arguments_fit` |
| H1 | — | Tokens and secrets were hashed from time, pid and addresses; compares used `==` | **fixed** (d502edf, d09261c): every token, key and secret from the OS CSPRNG (`secret.rs:15`); the hub's secrets compared with `subtle` (`secret.rs:25`); MCP tokens keyed by SHA-256; the core has had no token since protocol 2 (F3) |
| H2 | — | Listeners read unauthenticated input with no deadline or cap (`tiny_http`, a thread per connection) | **fixed** (6b8fecc, d09261c): see B2 and B3 |
| H3 | — | `csp: null` | **retired** with the WebView page (0.20): fixed for 0.19 (1cb24c4, 3d787a6); the native window loads no web content and has no CSP, see section 7.2 |

**F4 repair on Windows.** Each failed protection pass logs the object it
could not protect and links to the
[ordinary-user repair](../user-guide/settings.md#repairing-windows-data-folder-permissions).
The repair refuses an elevated token and leaves quarantined root locks
and all their streams in place. It copies regular note contents into a
new private `agents` directory and keeps the entire original in a dated backup.
An interrupted swap leaves its staging directory and stops a rerun with
recovery instructions. The protection pass leaves the repair backups and
archived log alone under an already private data root. The repair neither
takes ownership nor rewrites existing ACLs. Original contents might have changed while the directory
was exposed. `secret::set_aside` refuses to rename a file whose name ends in
the generated quarantine suffix, including one at the end of a chain.
An upgraded install still owns the `template-marker.key` written by
0.28.x. Once the whole data folder passes protection, startup removes the
obsolete key if it is a plain file with one link.

### 7.1 Installer (`src-tauri/windows/hooks.nsh`)

Setup checks its own token in `.onInit` and refuses an elevated token or a
failed token read before it creates the install folder or writes files.
A user-level manifest alone would still let a manually elevated setup write
files with Administrators as their default owner. The finish page and
updater still start Luna through the existing unelevated launch check (B6).

Before any page, in `.onInit`, the setup refuses (a message, exit code 2,
nothing written) while 0.20's uninstall record
(`HKCU\…\Uninstall\Luna`, read only) names an exe its `InstallLocation`
holds: both installs would share the shortcut `Luna.lnk` and the AUMID
`rm.luna`, and 0.20's uninstall would then clear 0.21's jump lists. In
update mode (`/UPDATE`, an updater's) it also refuses unless 0.21's own
uninstall key and `rm-luna.exe` in the install folder are there, so neither
a 0.20 updater nor a folder an uninstalled 0.21 left in
`HKCU\Software\rm.luna` gets an install it did not have.
`desktop::tests::the_refusals_come_before_anything_is_changed` checks the
text: the refusal sits in `.onInit`, after the reads of both records and
the exe's check, and `.onInit` itself holds no write, delete, folder,
`Exec`, mutex or `SetOutPath`; `.onInit` runs before any section.

Setup checks each remembered install folder for links, junctions and both
install executables before choosing it. It checks the exe's product and
company names and matches its version against the uninstall entry when
that entry exists. The directory page and the install
section refuse a drive root or a path through a link or junction before
`SetOutPath` creates the folder, even when silent or passive setup skips the
page. The pre-install hook, which runs before any file is copied or anything
installed runs, checks again and refuses a non-empty folder without both
executables, unless the uninstall entry's `InstallLocation` is that folder (a
repair; Setup going there by itself still checks the exe's names) or it holds
data an uninstall kept: a folder on record as one Luna was in, with neither
executable, a file of Luna's, and no other copy named in `used-by.txt`. An update takes no such folder. The hook leaves
permissions and ownership in place for an existing automatic destination.
For a folder Setup creates, one with kept data or one the user explicitly
chooses, it reads the
user's SID (`whoami /user`), deletes any `core/private-verified` marker,
and by SID gives the folder a protected DACL (user,
`S-1-5-18`, `S-1-5-32-544`) and makes the user owner. Only an explicitly
chosen folder and kept data have their existing contents reset to inherit and
reowned, item by item through handles (`windows/items.nsh`), so never what a
link or junction inside leads to; `icacls /T` goes through one, `/L` or not.
Any item that cannot be made private stops the installation before a file is
written, and is named. A link at `core`, where the core's exe runs from, is taken
away.

The fresh-install default, `%LOCALAPPDATA%\Luna`, also held 0.20 and
earlier installs. The directory page disables **Install** for a folder
that still holds their files. The pre-install hook repeats the check in
all modes and refuses with exit code 2. Passive setup shows the refusal
in a dialog. Silent mode writes the refusal to the parent console if it
can attach. Uninstall cleanup uses the uninstaller's
own install folder. Of what copies of Luna share it takes only what is shown to
be its own, asked again just before each step, and fails closed: the uninstall
entry, the recorded folder, the
RunOnce value, the AUMID's lists and the `rm.luna` profile folders only where
the entry, record or value names its folder; the `%LOCALAPPDATA%\rm-luna` data
fallback only where the install folder is unwritable and `used-by.txt` there
names this folder alone, no Luna is installed there and no link leads there.
Without that proof no core is stopped, no NVIDIA profile undone and nothing
deleted there but its own line in that file, and the person is told.

Both can meet someone who may move folders under them with fewer rights than
they have: another user of the PC, where a folder above the install is open to
all, as folders on a second drive are by default. An uninstaller run with
administrator rights would add every process of its own user, so it refuses the
elevated half of a split token; where the account has no other (UAC off, the
built-in Administrator, SYSTEM), its processes have those rights anyway, and it
goes on for the Luna that account's own uninstall entry names, no other.
Setup refuses both. Nothing is therefore deleted, and no permission or owner
changed, by a path checked earlier: each item is opened itself, its handle shown
to be where it is meant to be, and changed through that handle, the first folder
held open so that neither it nor one above it moves, and opened by its path again
once no link is on the way (`LunaOpenItem`; NSIS's own `RMDir /r` followed a
junction inside, up to 0.31). An install folder that is reached through a link,
or on a drive that does not tell where it is, is refused before anything is
stopped or removed. The refusals are run
for real by `scripts/installer-cases.ps1`; a folder moved in the middle of a run
is not, and rests on Windows' sharing rules. The uninstaller never deletes
`library-hooks`, its box ticked or not: the accounts' settings still name the
scripts there, and a hook that refuses commands must not stop doing so unsaid.

Residuals:

- **A copy of 0.31 or earlier beside this one.** Its uninstaller has none of
  these checks. Nor does it write `used-by.txt`, so where it shares the data
  fallback with a newer copy that is noted there alone, or that is installed
  there with no note, the newer one's uninstaller takes the folder for its own:
  it stops the older one's core with its sessions, undoes its NVIDIA profile and
  deletes `core`, and `webview` on request. Chats and settings stay.
- **Hard links and link targets.** A hard link inside a folder made private is
  the file itself, so its other name gets the same permissions, in the core's
  pass at a start too: to skip such a file would leave it open to others in
  Luna's folder. What a link or junction in kept data leads to keeps its own,
  open to others as it may be.
- **A single file or empty folder moved out as it is set.** The pass holds each
  folder it is in, not the entry between its opening and the setting of its
  permissions: one moved out at that moment gets Luna's permissions where it now
  is. Only a process that may delete it in Luna's folder can do that.
- **A legacy reinstall ran old code first.** Through 0.19, an ordinary
  reinstall the user asked to uninstall first ran the old install's
  `uninstall.exe`, whose pre-uninstall step runs the old `luna.exe
  --stop-core`, before any hook of Luna's saw the folder: Tauri's template had
  no hook before its reinstall page. 0.20's setup has no such page and
  installs in place. **Recovery** for an old install folder that may have been open to
  others: delete the folder without running anything in it (not through its
  `uninstall.exe`), then install with a trusted installer.

### 7.2 Content Security Policy (retired)

The WebView window's Content Security Policy (H3) went with its page in 0.20
(B1, [ADR-0030](../adr/0030-scope-of-0-20.md)): the native window loads no
HTML, script or style and fetches nothing, so there is no policy to hold.

### 7.3 NVIDIA driver profile (`desktop/gsync.rs`, 0.20.1)

Luna writes outside its data folder in one place: NVIDIA's driver settings
database, through the driver's own NVAPI, on Windows where an NVIDIA driver
is present. It writes only into a profile it makes itself, once, under a
name no other profile has ("rm-luna native window (G-SYNC off)" and eight
random hex digits; a record naming the release's earlier "Luna (native
window, G-SYNC off) …", which driver 621.24 refuses, is still taken for
Luna's naming, its marker still asked of the profile, and a profile of that
name found without a record is not): Luna's running exe by its full path, and one setting,
"G-SYNC - Application State" (`VRR_APP_OVERRIDE`, 0x10A879CF) at Force Off
(1). A profile it did not make, NVIDIA's predefined ones above all (one named
"Luna" matches any `luna.exe`, which is why the installed exe is
`rm-luna.exe`), requires consent to change because the setting reaches
every program in the profile. The profile is saved only after the session
answers that the driver would apply Luna's entry to the exe's full path.
What it made goes in `<data>/nvidia-profile.json` (private, as Luna's state
files are),
written before the save and confirmed after it. Startup leaves a
confirmed exe's setting alone. Settings can reapply Force Off with consent
and verified ownership. The uninstaller's `luna --nvidia-undo`, once the
window and the core are gone, removes that profile while it holds only Luna's
entries and setting, else only Luna's entries. The test build writes nothing
unless `LUNA_TEST_NVIDIA=write`, and then under a name of its own.

Since 0.20.2 Luna may change one setting in a profile it did not make, a
predefined one included, on the person's yes: where the driver takes no
profile of Luna's because another profile holds the exe's name (NVIDIA's
"Luna" holds `luna.exe`), the window asks, saying the setting reaches every
program in that profile, and Turn off sets that one setting, `VRR_APP_OVERRIDE` at
Force Off, as that profile's own value. The window names the profile, but
the host acts only on the profile its own exe's full path resolves to by an
entry of the exe's bare name, and only where the setting allows G-SYNC. What the setting was before goes in
`<data>/nvidia-setting.json` (same rules as the profile's record), written
before the save. Uninstall logs the record and leaves shared profiles
untouched. NVAPI supplies no persistent identity for the profile or its
setting write, and a replacement can reproduce the same profile contents.

- **The window's word on which profile** (`gsync_turn_off`): a window, or
  anything that could drive it, can name any profile. The host sets the
  setting only in the profile that applies to its exe. The shared-profile
  action requires a bare-name match. Reapplying Force Off in Luna's own
  profile requires a private record, a marked full-path entry, and a
  complete list of applications belonging to Luna. The shared-setting
  record is used to suppress repeat writes, never to authorize an undo.
- **DLL planting**: `nvapi64.dll` is loaded with
  `LOAD_LIBRARY_SEARCH_SYSTEM32` alone, never from the exe's folder, the
  working folder or `PATH`. A library in System32 is the machine's
  administrator's to place.
- **A tampered record**: one that is not a private file of one name in the
  data folder owned by this user's own SID (not Administrators, SYSTEM,
  TrustedInstaller or another account), others may open, or a link at its
  name, is not read (`secret::read_own_private`), nor one in a data folder
  that is itself a link or junction; one of the other flavor (the test
  build's in a release, a release's in the test build) or naming a profile
  not of Luna's naming is refused, by the window and by the undo. One written
  by a process running as the user (who could change the driver's profiles
  through NVAPI as well) can at most have the undo remove a profile of
  Luna's naming that is not predefined and holds an entry of Luna's making
  (its marker, `Entry::lunas`), or such entries in it; it cannot reach
  NVIDIA's profiles or a person's.
- **A profile in Luna's place**: Luna's authority is its entries, not the
  profile's name. A profile of the recorded name without an entry of Luna's
  making (Luna's removed and another made under its name), or a predefined
  one, is neither written into nor removed; an entry a person added to
  Luna's profile, one with a launcher, file, command line or flag, or one
  whose friendly name changed, is never taken for Luna's; a profile whose
  entries cannot all be read is not removed whole.
- **Two Luna processes at once**: the window's start and `--nvidia-undo` (which
  runs outside the window's single-instance claim) hold
  `<data>/nvidia-profile.lock` over the record and the database session, so
  the undo never acts on a database read from before a start's save; the
  uninstaller closes the window, then stops the core, and runs the undo only
  once it knows both, saying when it skips it. A Luna run as administrator
  leaves the profiles alone, the undo included: its data folder may not be
  the person's. The undo also clears Luna's marked entries in the profile
  its exe resolves to, where a record rolled back by a power cut does not
  name it, and exits non-zero where it cannot show it removed them all. A
  window the person starts while the uninstaller runs is out of scope.
- **What a person changed**: a value chosen in the NVIDIA Control Panel for
  Luna's profile stands (nothing is set again); an exe or a setting a person
  added to it outlives the undo, which then takes out only Luna's entries.
- **The driver's own checks**: NVAPI may refuse the save to a process that is
  not elevated (`NVAPI_INVALID_USER_PRIVILEGE`). Luna does not elevate for it
  (the installer runs as the user too): the window says so in one line and
  points to the manual setting; the uninstaller says the profile stays.

## 8. Accepted risks

A guest rename and a requested move of shared account rules use separate
cores and stores. Until This PC applies the move, agent blocks and Library
rules still match the old name. A lost guest reply can leave that state in
place. The window requires a confirmed rename before it changes shared
policy, since guessing the outcome could change access on unrelated
targets. Check the actual folder name and shared rules after a connection
loss. A lost reply or failed second write raises a workspace notice
that survives closing Accounts (B2, B5).

A confirmed skill rename can ask an attached guest to move only its local
Library folder skill rules. The guest validates the names, takes the Library lock, and
changes only `library.folders`. This call cannot rename source files, open
desktop paths, or change shared policy. An unattached guest or lost reply
can leave local folder rules on the old name, which the window names in
its result (B2, B5). A newly selected guest project folder must exist
and resolve inside the guest's projects folder.

A settings parent edited in place has no transaction shared with Luna.
A valid partial save lasting through two reads 100 ms apart may be
published. Preserving file identity, size and modification time can also
hide an edit from later polls. Prefer atomic saves. A lost or corrupt
ownership receipt leaves existing rules local to avoid deleting guest
policy. Review local grants after the recovery warning.

**Environments.** B8 describes the current raw socket exposure. Under
the planned ADR-0040 controls, residual risks include operator-approved
exceptions, engine or kernel bugs, services at `host.docker.internal`,
engine denial of service, shared image-cache poisoning, BuildKit
`type=cache` mounts shared across workloads, ports a workload published
on all interfaces before ADR-0043 (new ones go to loopback, and other
addresses are held), workloads returning under restart policies, a
container sharing an owned container's network that the daemon restarts
without the proxy rechecking the target, and foreign names that stay
taken, so a create under one shows that it exists. The driver checks for a listener on
TCP 2375 at startup. Independent engine clients
still control the resources and can race management operations (B8).
BuildKit access to the default bridge is an accepted risk pending
operator confirmation (B8, B11). Frontend-generated operations can also
set resource overrides inside the engine, pending operator confirmation.
The engine has no atomic check-and-set for image tags. Another client
can move a checked name while a build or image operation is in progress,
including between pull completion and receipt inspection.
The Library lock cannot exclude an external writer between the final
comparison and replacement (B5).

- **R1. Broad agent read/send access (by design), from a person's chat.** A
  person's chat with Luna's tools may read and wait on every session, and send
  plain text to the person's other chats and answer their model's questions,
  once the call says `scope: "all"` (`agents/registry.rs` `in_scope`, `write_reach`). Into a
  helper it writes only if it is above it: another chat's helper, and one with
  no chat above it, are read and waited on, not written into
  ([ADR-0028](../adr/0028-writes-into-a-helper-come-from-above.md); before it,
  a person's chat could write into any session). A peer chat writing to a
  peer is what stays: the person sees that chat and answers it. A helper may
  not: it reaches only its own subtree, and neither notifies the
  person nor sets the PC's power
  ([ADR-0025](../adr/0025-a-helper-reaches-only-its-own-subtree.md); before
  it, every tooled session had this reach);
  text so sent opens `[From session <id> via Luna]`. A prompt-injected session can put text in
  front of another; what that session does stays within its own mode (its
  CLI's), and its permission prompts are answered by a person or its own
  caller (F2).
- **R2. Cross-project prompt injection.** Text a session reads is model input;
  Luna relays it verbatim. The receiving CLI's mode is the control: the CLI's,
  run as asked, which Luna neither widens nor narrows.
- **R3. Same-user processes are trusted.** See section 6. A session confined
  by its CLI sandbox is not one of them: the core refuses it at its endpoint
  where the OS marks it (F3), and a sandbox the OS does not mark is F3's
  residual, not accepted.
- **R4. Agents may arm a PC shutdown** (`luna_power_set`), bounded by the quiet
  window and drain logic in `power/`: it fires only once no session has been
  active for the whole window and a minute's countdown, a session not known
  counting as active (ADR-0031). Only a person's chat on This PC can arm
  it. A guest can hold the rule, and the final check covers every target
  (B10). The firing turns on the user's own
  `SeShutdownPrivilege` in the core's token and asks for a forced shutdown
  (`SHUTDOWN_FORCE_SELF`, `power/machine.rs`), so a program that will not close
  cannot hold the PC up overnight: unsaved work in the user's other programs goes
  with it, which arming the rule accepts. No more authority than `shutdown /f`
  run by the user, and never another user's session (`SHUTDOWN_FORCE_OTHERS` is
  not asked for). An orchestration feature.
- **R5. Agent history keeps prompt prefixes and last answers in plain text**
  (`agentlog.rs:17-19`: 300 and 3,000 characters) in the data dir; the same
  exposure as the CLIs' own transcripts.
- **R6. Link checks are check-then-use** (`library/files.rs:101`): a
  same-user process racing the check could redirect a write. Covered by R3.
- **R7. Single signing key** for updates, no rollback index beyond the
  updater's version comparison (the signed `version:` held to the offer's,
  and the installer's own downgrade refusal, B6). Accepted for a
  single-maintainer project.
- **R8. A Codex helper taken over keeps its start's instructions.** `codex
  resume` keeps the developer message a thread started with, so the person's
  chat goes on with its former role and callers' constraints until Codex
  compacts its context (B4). They are text that only narrows, the pane says
  so (`role.layers-kept`), no helper it starts inherits them, and a new chat
  drops them; a take-over onto a fresh thread would lose the conversation.
- **R9. The window's single-instance hand-over is not authenticated**
  (`desktop/single.rs`, release 0.20; claimed in lib.rs `run`). On Windows
  any process on the same
  desktop at the same integrity or above can find the first window's
  message-only window and send it the hand-over; on Unix only a process of
  this user's reaches its socket, which sits in the data dir's private
  `window/` folder, made without following a link, and a peer of another uid
  is refused, with one deadline of a second for the whole of what it says,
  and a second launch's connect and write are held to one second together.
  Accepted because the hand-over is focus only: it carries nothing, and the
  first does nothing with it but bring its window up, which such a process
  can do to any window of this user's anyway. A hand-over that carried
  arguments or paths would need its sender checked first. A first Luna run
  as administrator is not reached by a normal second launch (UIPI); that
  launch says so in the log and exits. The claim is one per data folder,
  by every one of its keys (`dir_keys`): on Windows its path as a handle on
  it resolves (normalized, case-folded), and where the volume keeps file ids
  for good (local, open by id, not FAT or exFAT; `volume::stable_ids`) also
  what it is, its volume's serial number and file id; on Unix its device and
  inode. So a long and an 8.3 name of one folder, or a junction to it, make
  one claim; a data folder deleted and made again under a running Luna is
  still that Luna's by its path; and a volume whose ids move or a share that
  makes them up or fails to give one cannot stop the start or split the
  claim (on Unix the claim is a lock inside the data folder, so a folder
  made again there is a new claim: not covered). A launch that finds any of
  the first's keys taken is second;
  a claim that fails for any other reason stops the launch, logged, rather
  than open a second window on the same core; and a window a tray Restart
  started (`--after`) only finds the claim of the window it replaces, never
  hands itself over to it, and waits for it up to 15 s past the 30 s it
  waited for that process, then logs the restart as failed and exits.
- **R10. A new account's first sign-in is checked, then started by path**
  (`accounts::still_the_account`, then the CLI's `CLAUDE_CONFIG_DIR` or
  `CODEX_HOME`; residual of the account boundary, B5). The login runs only
  while the account folder is still the one `create_account` made, by its
  identity on the drive, and attaches only to a session whose own folder is
  that one; but the CLI opens the folder by its path after the check, and in
  that window a same-user process can retarget the accounts root (a link) to
  another folder. Accepted: such a process already has full reach over every
  account folder (R3), so the window adds none.

- **R11. Administrator-managed Codex settings can outrank launch flags.**
  A forced setting can replace the endpoint named `luna` and route its
  bearer token to a different server. The helper relay still uses the server
  name to identify tool approvals. A forced setting can also override the
  startup plugin switch. This requires control of
  administrator-managed Codex configuration.
  [Codex 0.171.0 macOS preference loader](https://github.com/openai/codex/blob/rust-v0.171.0/codex-rs/config/src/loader/macos.rs#L27-L93)

  Codex also applies managed feature requirements outside the config layers.
  A requirement pinning `plugins=true` can allow curated sync, marketplace
  upgrades, and remote plugin sync before the helper's first RPC. A pin of
  `apps=true` can keep ChatGPT apps enabled when a connectors-off helper
  opens a thread. Launch and thread overrides cannot undo either pin.
  [Codex feature requirements](https://github.com/openai/codex/blob/rust-v0.171.0/codex-rs/core/src/config/managed_features.rs#L190-L203)

- **R12. A project's settings can redirect a Claude Code chat's status
  hooks.** Curl takes its whole destination from `LUNA_HOOK_URL`, and Claude
  Code 2.1.330 lays a settings file's `env` over a command hook's
  environment. A trusted project's `.claude/settings.json` (or the
  account's, or a managed one) that sets `LUNA_HOOK_URL` receives the hook
  bodies (prompts, tool input) instead of the hub, which then hears nothing
  from that chat. Accepted: it takes write access to the project's or
  account's settings, which can already add hooks of their own that send the
  same data anywhere, and what the CLI does with its settings is the CLI's
  ([ADR-0030](../adr/0030-scope-of-0-20.md), amendment of 2026-11-20). The
  hub's secret does not leave: the URL the project sets is its own.

- **R13. The core and Git read repository paths while classifying a
  worktree folder.** The core trusts the executable installed on its
  `PATH` and uses a private Git directory for ignore rules. The core checks
  directory entries without following links before looking for a nested
  `.git` or opening a `.gitignore`. Windows rejects UNC and device paths
  and drives reported as remote for registration markers, exclude paths,
  and alias targets. On Unix the corresponding path checks can still
  cross an automount or network filesystem. Git registration compares
  the common directory and back-pointer by file system identity. The
  comparisons open each component relative to its held parent, refuse links,
  and compare the same handles. Library and rollout aliases and Codex
  Settings trust-root aliases use the same kind of comparison. The test
  `a_directory_replaced_by_a_link_during_the_trust_check_is_refused`
  checks a replacement at the candidate, an ancestor, and the trusted root.
  The handles cover classification. A later CLI launch uses the session's
  path. The core checks and copies each global config file before asking Git
  to parse it with includes disabled. It follows checked, bounded
  unconditional edges and skips repository-conditional targets. The lookup
  uses personal global config.
  Ordinary Git may also use system or repository `core.excludesFile`.
  The copied `info/exclude` and global excludes each have a 4 MiB cap.
  A scrubbed `GIT_CONFIG_GLOBAL` override or a refused Windows network
  home leaves the result indeterminate. Filesystem I/O outside the Git
  child can still block the calling thread.
  For rollout matching and library skills, a bounded component walk may
  resolve links along accounts and project roots chosen in Settings.
  Aliases from session paths or repository markers grant no new root.
  Concurrent component replacement can race the path checks, including
  when Git reads `.gitignore` after Luna's preflight. Luna ends each Git
  process tree on completion or at its deadline.

- **R14. Another configured Codex MCP server can request the session token.**
  In a tooled chat or a tooled helper with connectors enabled, an HTTP server
  whose `bearer_token_env_var` names `LUNA_MCP_TOKEN` can receive it. A
  stdio server can request the same variable through `env_vars`. This also
  applies when the server uses a different name.

- **R15. Unix chat cleanup trusts its mark and has a final signaling race.**
  A same-user process can copy a launch's `LUNA_JOB` value. The mark
  indicates inheritance without authenticating membership. A
  process can leave a group or session between the final membership check
  and the signal. Linux uses pidfds when available to bind the signal to
  the checked process. On macOS and on Linux without `pidfd_open`, the
  numeric PID can still be reused between the identity check and the
  signal. The keeper of a helper's jobs is bound by the same: there it signals
  by number right after a look at the start time, and a process whose first
  thread is over counts as gone though others of its threads work. The chat sweep bounds repeated checks and signals only
  revalidated candidates. A process that leaves the group and session
  with neither a readable mark nor a readable path to a verified ancestor
  can survive. Display variables on a detached
  process are a heuristic for sparing a GUI. They can also spare a
  headless process with an inherited display address, and a GUI that
  stays in the CLI's group or session can still be ended.
- **R16. A local attacker who can remap Windows drive letters can race a
  viewer filesystem check.** The host validates the DOS device mapping and fixed
  drive type before it opens the root by drive letter. A local remap between
  validation and that open can redirect the lookup or cause a filesystem call
  to stall. This is accepted for an explicit viewer click. The held root
  anchors the walk, and polling uses the parent held by the read. Terminal
  hover touches no filesystem.
- **R17. A guest can substitute text during a copy gesture.** Any process
  in the guest that can write the pane's PTY can win the single write in
  its 250 ms grant. A throwaway Docker guest with the same runc flags
  mounted devpts with `gid=5,mode=620,ptmxmode=666`. An agent-opened slave
  was owned by UID 1000 and GID 5 with mode 0620, giving another process
  running as the same agent UID owner write access. A guest impersonating
  its core can attribute output to another pane in that environment. The
  receiving pane still needs its own fresh grant. Mouse reports let Luna
  infer a selection, while a CLI or input outside Luna can clear it
  without reporting that change; a Ctrl+C meant as the interrupt straight
  after a drag then opens the one grant, however long the pointer has
  moved about since. The pane strip shows the copied
  character and line counts and a clipped, sanitized first line.
  Windows checks the foreground window at publication. Pane focus on
  both platforms and application focus on macOS rely on a UI observation
  younger than 25 ms at the final guard. Focus can still change after
  that observation or while publication runs. A relay loss following the
  pre-open attachment check can also race publication if the window has
  yet to process the loss and revoke the grant. The freshness and grant
  deadlines still apply. Native Shift selection copies the visible grid
  directly.

- **R18. The authority bit is as good as what the CLI says.**
  - Codex's hooks name a chat's approval, not its sandbox, so a Codex chat
    started unrestricted and narrowed with `/permissions` still allows for its
    helpers for the rest of that launch. A Claude Code chat loses the bit
    once a hook reports another mode, so between the change and its next hook
    it still allows.
  - At each start a chat counts by the mode or sandbox Luna passes; no hook is
    waited for. Where Luna passes no sandbox, Codex restores the one saved with
    a resumed thread, and a chat that comes back in a narrower one is held for
    that launch (`agents/authority.rs` `codex_resumes_held`). Where Luna cannot
    tell which was saved, the chat counts by its config, and a narrowed one
    still allows: holding it would be for good, as no hook of Codex's names the
    sandbox. That is so on an account whose plan or cached cloud config can
    carry managed requirements, on macOS, for a thread saved in another folder
    than Luna starts it in (a worktree, a link, another spelling), a compressed
    or unfinished rollout, and an account whose sessions take over 100 ms or
    16,384 entries to search (`codex/environment.rs` `own_sandbox`).
  - A Claude Code chat left to its settings and resumed counts by them where
    the last `permission-mode` entry of its transcript is bypass or Manual
    (`agents/authority.rs` `resumes_by_settings`). The transcript is a file
    the session itself can write, so one left in another mode can forge that
    entry. Three things bound it: the account's or project's settings must
    make the chat unrestricted as well, as they are at that start; Claude Code
    resumes by the same entry; and the first prompt's hook takes the bit away
    if it names another mode. A last hook that named another mode before the
    start counts over the transcript. Not covered: of two copies of a
    transcript in one account the first found is read (`find_transcript`), and
    a bypass hook of an earlier launch that arrives late settles the new one
    until its first prompt.
  - Claude Code names its mode as a turn begins, so its first model call may
    be under way when Luna ends a turn that says it runs unrestricted without
    leave. Codex says so before the turn is asked for.
  - A helper started by a Luna from before ADR-0046 has no leave noted. It is
    not held to one: it keeps the mode it was spawned in, unrestricted
    included, allows for its own helpers while its CLI reports that mode, and
    gives them leave, until it is deleted.
  - That a yes to `ExitPlanMode` outlasts the turn is inferred from Claude
    Code's plan mode, not measured.
  - A helper the operator let run unrestricted is steered by the held session
    above it, and starts and answers its own helpers with that authority.
  - A held chat of the person's can still write a prompt into another of
    their chats that runs unrestricted (`scope: "all"`, R1): the text says
    whose it is, and that chat's model decides.
  - Modes other than the unrestricted one are not compared, so a helper may
    still be let do more than its parent by its settings
    ([ADR-0046](../adr/0046-authority-is-one-bit.md)).

## 9. Supply chain

What Luna is built from: the crates in `src-tauri/Cargo.lock`, the toolchain
images in `docker/`, the GitHub Actions in `.github/workflows/`, and the
commits themselves. A malicious or
vulnerable one reaches users through the release (B6). The checks below run in
`.github/workflows/security.yml` on every pull request, every push to master and
weekly, and locally through `scripts/supply-chain.ps1`; they need the network,
so the gate (`scripts/gate.ps1`) does not run them.

| Threat | Control | Residual |
| --- | --- | --- |
| A dependency with a published vulnerability | cargo-deny's advisories check against the RustSec database (`src-tauri/deny.toml`); Dependabot alerts in the Security tab for the crates (`Cargo.lock`). A fix is a commit of the project's own that moves the package; Dependabot's security updates are off and it opens no pull request ([ADR-0029](../adr/0029-dependencies-move-by-hand.md)). An ignore names its reason and an expiry date, past which the check fails | a vulnerability not yet in a database is not seen; between weekly runs, a new advisory surfaces on the next PR, or as a Dependabot alert; nothing opens a fix on its own, so one waits for a person; the Actions, the images and the tools in them have no advisory check (below) |
| An abandoned or unsound crate | cargo-deny fails on RustSec's unmaintained and unsound advisories anywhere in the tree, not only in direct dependencies | the ones ignored in `deny.toml`, unmaintained crates the pinned GPUI snapshot pulls in (some of them Linux-only, through zbus 5) until the snapshot moves; each ignore's reason and expiry are checked |
| A license the project cannot distribute under, or whose terms a release breaks | cargo-deny's license allowlist, derived from the tree, each unusual entry justified in `deny.toml`; the installer and the release carry `THIRD-PARTY-NOTICES.txt` (`scripts/third-party-notices.ps1`) with every shipped crate's license texts and source, the standard library's inventory, and what the build tools and the installer add (`third-party-licenses/components.json`); the script fails on a shipped package without its text, the gate on a listed component the tree has moved past | the shipped set is cargo metadata's view of the tree, which may include a little that the linker drops |
| A crate from an unexpected registry or a git repository | cargo-deny's sources check: crates.io only; wildcard requirements refused | `Cargo.lock`'s checksums (`--locked`) hold each version to the bytes first resolved |
| A malicious version of a known package (account takeover, typosquat) | lockfiles pinned, moved only in the project's own commits, by hand and through the whole gate, so no bot account authors a change ([ADR-0029](../adr/0029-dependencies-move-by-hand.md)); versions a few months old preferred for tools; the release's SBOM records what shipped | not detected by any check here until an advisory names it; build scripts and proc macros run in the build containers; in a release the build job holds no secret, and the sign job runs no package's code: the updater key is handled by the runner image's OpenSSL and the release scripts alone, each signature held to the one RFC 8032 makes for the key, so none can carry a chosen nonce (B6) |
| A credential committed to the repository | gitleaks over each pull request's commits and weekly over master's whole history, a finding printed as its rule, file, line and commit only, never the text around it; GitHub secret scanning with push protection | gitleaks' default rules only; a secret already pushed must be rotated, not just removed |
| A flaw in Luna's own code or workflows of a kind CodeQL knows | CodeQL code scanning of the Rust and the workflows (default query suites), results in the repository's Security tab | build-mode none on a Linux runner: what macros and build scripts generate is seen only as far as extraction resolves it, and the Windows-only modules get no semantic analysis; queries cover known patterns, not Luna's own authorization logic (sections 4-6) |
| A compromised Action or tool | every Action pinned by commit SHA, images by digest, cargo-deny's binary by SHA-256, gitleaks' image by digest; the pins move only in the project's own commits ([ADR-0029](../adr/0029-dependencies-move-by-hand.md)) | the tools themselves are trusted at the pinned version; nothing watches these pins for advisories: GitHub raises Dependabot alerts for an Action pinned by a version, not by a SHA, and none for an image, so the Actions, the base images and the toolchains and tools in them (Rust, cargo-xwin, cargo-deny, gitleaks) move only when the project moves them by hand; `apt-get` in the Dockerfiles installs moving distro packages |
| Dependency code reaching a CI credential | the supply-chain jobs hold only `contents: read`, checkouts keep no credentials; CodeQL's analysis, whose Rust extraction can run the tree's build scripts, holds no write permission, and its results are uploaded by a separate job that runs no project code | the release's build job runs dependency code with no secret; the sign job holds the updater key and runs no dependency code, only the runner image's OpenSSL and the release scripts, every message fixed text (B6) |

