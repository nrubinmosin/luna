# Architecture overview

Luna is a Rust desktop app with a native GPUI window for the Claude Code and
Codex CLIs. It runs many CLI sessions side by side, each on an account folder of its
own, and lets sessions orchestrate other sessions through an MCP server.

Two principles shape everything else:

- **Session state lives in the CLI.** Luna multiplexes terminals, folders and
  accounts; transcripts, titles, status and worktrees are the CLIs' own (Luna makes,
  inspects and removes no worktree) and are read from their files ([ADR-0001](../adr/0001-session-state-lives-in-the-cli.md)).
- **Two providers, two layers.** `claude/` and `codex/` each describe their CLI
  in its own words; only mechanics are shared
  ([ADR-0005](../adr/0005-two-providers-as-independent-layers.md),
  [providers](providers.md)).

## Stack

| Layer | Choice |
| --- | --- |
| UI | GPUI (`gpui-pre`) with gpui-component, in the `luna-window` crate ([native window](native-window.md)) |
| Async runtime | tokio, owned by Luna (`runtime.rs`) |
| Terminals | Luna's terminal panes over `alacritty_terminal` |
| Editor | gpui-component's editor for the library's files |
| pty | `portable-pty`: ConPTY on Windows, openpty on Unix |
| Look | `theme.rs` and the bundled Cascadia Mono font |

## Process model

| Process | What it is | Lives in |
| --- | --- | --- |
| **Window** | `rm-luna.exe` (cargo's `luna`): the native GPUI window, its tray, desktop services and updater | `native.rs` and `crates/window/`; `lib.rs`, `corelink.rs`, `desktop/`, `sysmenu.rs`, `lifecycle.rs` |
| **Core** | the same exe with `--core`, no window; on Windows started from a copy under `<data>/core/<copy key>/` | `coreproc.rs`, `corecmd.rs`, everything that runs sessions |
| **CLI children** | `claude` / `codex` in a pty, or `claude -p` / `codex app-server` per turn for background helpers | `pty/`, `background/` |
| **Exit watcher** | `--watch-exit <pid>`: logs how the previous process ended | `lifecycle.rs` |
| **Keeper** (off Windows) | `--keep-ties`: ends a dead core's helper jobs | `keeper/` |

The core owns the pty manager, the **hub** (loopback HTTP for hooks
and MCP), the agents registry and notifier, session lifecycle records, power, and
background helpers. One core per data dir (`core.lock`); it listens on an
endpoint of its own, a named pipe on Windows and a socket in `<data>/core/`
elsewhere (`endpoint/`), named in `<data>/core/core.json`, and lets in only this
user's processes the OS marks unconfined, with no token
([ADR-0021](../adr/0021-core-endpoint-by-os-identity.md), `peer/`). It leaves by
itself after 10 minutes with no window and no session
([ADR-0002](../adr/0002-core-process-outlives-the-window.md)).

```mermaid
flowchart LR
  subgraph W["Window process (rm-luna.exe)"]
    P["GPUI window<br/>crates/window"]
    T["Window host<br/>native.rs"]
    L["corelink.rs"]
  end
  subgraph C["Core process (rm-luna-core.exe --core)"]
    CC["corecmd.rs<br/>command dispatch"]
    PTY["pty/<br/>sessions + scrollback"]
    BG["background/<br/>headless helpers"]
    HUB["hub.rs<br/>/hook /mcp"]
    AG["agents/ + mcp/<br/>registry, notifier"]
    ACT["activity/ + procs/<br/>turn and background work"]
    PW["power/"]
  end
  CLI["claude / codex<br/>in a pty"]
  HL["claude -p / codex app-server<br/>one process per turn"]
  FS[("CLI files<br/>registry, transcripts,<br/>rollouts, config")]
  DATA[("Luna data dir<br/>paths::data_dir")]

  P -- "Host calls" --> T
  T --> L
  L -- "named pipe / Unix socket, no token<br/>length-prefixed JSON frames" --> CC
  CC --> PTY
  CC --> AG
  PTY -- "spawn, write, resize" --> CLI
  BG -- "prompt on stdin,<br/>JSON events on stdout" --> HL
  CLI -- "hook POST, MCP POST" --> HUB
  HL -- "MCP POST" --> HUB
  HUB --> AG
  HUB --> ACT
  ACT --> PW
  ACT -- reads --> FS
  AG -- reads --> FS
  CLI -- writes --> FS
  HL -- writes --> FS
  C -- "events (emit.rs),<br/>per-window queue" --> L
  L --> T
  T -- "Host events" --> P
  C -- "settings, logs,<br/>helpers.json, chat-ties.json" --> DATA
```

## Data flow

- **Commands.** The window asks its host (`native.rs`) by name. Commands that
  belong to the core are forwarded (`corelink::request`, `core_send` for
  terminal input) and mapped by name onto the functions in `corecmd.rs`, only
  those in `corecmd::COMMANDS` and each on its lane; the window's own are
  answered in its process, each path argument typed as it is read
  (boundary.rs).
- **Events.** Events go through `emit.rs`. In the core each window has its own queue, of 8,192
  frames and 64 MB at most; a window that
  falls behind is disconnected rather than allowed to stall a pty, and goes
  straight back (`corelink.rs` `rejoin`), its panes redrawn from the scrollback.
  Main event families: `pty://output`, `pty://exit`, `power://state`,
  `agent://background`.
- **Status.** `activity/` keeps one lifecycle record per session from CLI
  signals for its turn and background work. Hooks, session files and rollouts
  supply those signals; no process is measured. `power/` uses the records
  to decide which sessions keep the PC awake ([power and lifecycle](power-and-lifecycle.md)).
- **Agents.** A session with Luna's tools calls `POST /mcp` on the hub with its
  bearer token. Every helper it spawns runs in the core, in the background, with
  no part for the window, which only lists them, shows one read-only, and opens
  one as the person's own chat when asked ([agents](agents-and-tools.md)).

### An agent spawns a helper

```mermaid
sequenceDiagram
  autonumber
  participant A as Agent CLI (caller)
  participant H as hub.rs + mcp/
  participant R as agents/ (registry)
  participant B as background/ (core)
  participant S as Helper CLI (headless)

  A->>H: POST /mcp tools/call luna_session_spawn (Bearer token)
  H->>R: arguments_fit, authorize caller, settle role, account, folder
  R->>R: record SpawnTaken in chat-ties.json
  R->>R: register (lineage, token) + spawn_is (task, save the ties)
  R->>B: start: spec, first turn's prompt
  B->>S: one headless run (claude -p / codex app-server), prompt on stdin
  R->>R: owe_from: record the caller's debt for the answer
  R-->>H: result: id, sameFolder count
  H-->>A: tool result
  Note over A: caller may end its turn
  S-->>B: turn ends (its event stream)
  R->>A: notifier types "[Luna notice, not typed by the user] ..."
```

Registration and `spawn_is` happen before the process is created, so a helper
can never run unknown to the registry, and a core that dies mid-start leaves a
record to settle ([background helpers](background-helpers.md#a-spawn-under-way)).

### The person opens a helper as a chat

```mermaid
sequenceDiagram
  autonumber
  participant P as Native window (dialogs/helpers.rs)
  participant B as background/rows.rs
  participant R as agents/ (handover.rs)
  participant A as Its former parent

  P->>B: background_promote (between turns)
  B->>B: promoting: no turn starts, sends queue, parent's kill/delete refused
  B-->>P: the row's data (same id, session id, no parent)
  P->>P: Create and save a top-level chat row with the session id
  P->>B: background_promoted (ok)
  B->>R: take_over
  R->>R: one hold: parent gone, debts gone, taken_over recorded
  R->>B: take the record and what was queued for it
  R->>R: one line per session affected, saved in chat-ties.json
  R->>A: notice once A is idle: "The person took over your helper ..."
  B-->>P: handed over
  P->>P: Seat the chat
```

A row the window could not make answers `background_promoted` with the error,
and the helper goes on as its parent's.


## Where state lives

| State | Owner | File |
| --- | --- | --- |
| Conversations, titles, models, context | the CLI | transcripts, rollouts, registries |
| Chat list, boards, folders, chat defaults | window | `<data>/window/chats.json` |
| Window size and position | window | `<data>/window-state.json` |
| Luna settings (accounts root, defaults, library reaches) | core and window | `<data>/settings.json`, written under `settings.json.lock` |
| Helpers, their queues and ties | core | `<data>/helpers.json` |
| What agents are owed by the person's chats, held sends, spawns under way, untold lines | core | `<data>/chat-ties.json` |
| Spawn history | core | `<data>/agents.jsonl` |
| Library ledger | core and window | `<data>/library-state.json`, and its copy from the last save in `library-state.json.kept` |
| Log | both | `<data>/luna.log` |

The settings, the helpers, the chats' ties, the window's preferences and the
library ledger are written through `secret::write_private_synced`: on disk
before they are in place, so a power cut leaves the old file or the new one.

The window and core add [incident diagnostics](diagnostics.md) to the log.

A settings file that will not read or parse is an error, never the defaults:
the cache keeps what it read last, a checked read reports it, and a write
refuses (`settings.rs`). A process that has never read it knows no limit the
person set, and `get` can only answer with the defaults, so
[nothing that goes by them runs](#settings-never-read).

### Settings never read

`settings/unread.rs` answers from the one state: whether this process has once
read `settings.json`. Until it has, `unread()` reads the file each time it is
asked, so a repaired file counts at the next question and nobody clears
anything. What a look finds (`settings.rs` `look`):

| The file | Never read so far | Read before |
| --- | --- | --- |
| reads | known from here on, for the life of the process | its values |
| does not read | unread | what it said last stands |
| not there | at the first look, a first run: the defaults. Once seen broken, by this process or one before it, unread still | what it said last stands, and a change writes the file again from it |
| a link to no file | unread | what it said last stands |

A file that did not read and is gone may have been moved away to be repaired, so
it is no first run. Only **Start with the defaults** in the window makes it one
(`settings_defaults`), and only while there is no file. The next core keeps to
that: a file that does not read leaves the marker `<data>/settings.unread`
beside it, and with the marker and no file there is no first run. A good read,
a write or the click takes it away. One that cannot be written or removed is
said in the log and changes nothing else: the core that saw the file goes by
what it saw, and a marker left over counts only where there is no file. A mark
before the text
(a BOM) is read past.

A core waits up to 1.5 s for its first read, as another program may be writing
the file. Then it looks every second (`watch`), tells the window
(`settings://unread`), and on the first good read does what it left undone, once
(`coreproc.rs` `settings_read_late`): the helpers' cut-off and queued turns, old
skill notes, the settings sync of a start. Nothing that reads the settings runs
before that first read, or it would take a file being replaced for none.

What the last core left waits meanwhile, neither settled nor given up: the
notifier and the held sender do nothing (`agents/notifier/mod.rs`,
`agents/held.rs`), so spawns to start afresh, sends held for a chat and answers
owed stay as they were saved. The time a session has to come back counts from
the read (`agents/persist.rs` `core_up_ms`). A helper whose turn is to go on is
marked so from the start (`background` `hold_resumes`), so nobody hears that it
was cut short, and one let go of meanwhile (an opening as a chat that failed) is
not tried (`background/persist.rs` `resume`).

Three gates stand on it, rather than each reader:

- the start gate (`starts.rs`): a pane's launch, a helper's turn, Luna's writes
  into a pane. A spawn and a send to a helper ask first (`settings_known`), so
  their caller hears of it;
- `accounts_root()` and `list_accounts()`, and through them every account path a
  command names;
- the library's lock (`library/mod.rs` `lock_or`), which every write takes.

What each limit comes to while the settings were never read:

| Read from the settings | What the default would mean | While unread |
| --- | --- | --- |
| `agentBlockedAccounts` | no account closed to agents | no spawn, no account listed |
| `maxHelpers` | 32 | nothing starts, and 32 is not kept as the person's number |
| `accountsRoot` | the default folder's accounts listed, used and changed | an error |
| `providerAccountHealth` | a provider's block forgotten | no start asks |
| `library`: audience, folders, places, where it is | every skill given to every role, the default folder written | nothing starts, no write, no `luna_library_list` |
| `codexTrustedRoots`, `trustCodexHooks`, `copyOnSelect` | no folder trusted; the hooks and the copy choice read checked, so left alone | the same, and nothing starts |
| `delegateAutoCompactTokens` | the CLI's own limit | nothing starts |
| account settings sync | off at start, no parent for one asked for | an error; the one at start runs after the first good read |
| arming a power action | none: arming writes the settings, which is refused | the same |
| permission modes | not Luna's: a chat's launch and the CLI's own settings | the same |
| an environment's core | does not start with either file unread | the same |
| what a running environment is sent | the defaults over what it has | nothing: the delivery fails as unreadable (`settings.rs` `snapshot`) |

Sessions that run are left alone. A core that has just started has none, so the
window's attach (`ensure_*`), refused as its account path needs the accounts
root, misses none.

## Module map

| Area | Doc | Main paths |
| --- | --- | --- |
| Agents and MCP tools | [agents-and-tools.md](agents-and-tools.md) | `agents/`, `mcp/`, `hub.rs`, `agentlog.rs` |
| Background helpers | [background-helpers.md](background-helpers.md) | `background/`, `agents/persist.rs`, `agents/spawn/settle.rs` |
| pty and launch | [pty-and-launch.md](pty-and-launch.md) | `pty/`, `claude/launch.rs`, `codex/launch.rs`, `golden.rs` |
| Providers | [providers.md](providers.md) | `claude/`, `codex/`, `cli.rs`, `provider.rs` |
| Accounts and account files | [accounts.md](accounts.md) | `accounts.rs`, `account_settings/`, `account_use.rs`, `claude/trust.rs`, `codex/trust.rs` |
| Library | [library.md](library.md) | `library/` |
| Power and lifecycle | [power-and-lifecycle.md](power-and-lifecycle.md) | `activity/`, `procs/`, `keeper/`, `power/`, `coreproc.rs`, `lifecycle.rs` |
| Desktop services | [desktop-services.md](desktop-services.md) | `desktop/`, `windows/installer.nsi`, `scripts/macos-app.sh` |
| Native window | [native-window.md](native-window.md) | `src-tauri/crates/window/`, `native.rs`, `native/` |

Smaller modules:

| Path | What it does |
| --- | --- |
| `paths.rs` | `data_dir()`: next to the exe when writable (always for the test build; never for a macOS release, where an update replaces the app bundle whole), else the OS's local data folder (`%LOCALAPPDATA%\rm-luna` on Windows), with the system's temp as a last resort (a private per-user folder there on Unix); settings, log, CLIs and (Windows) 0.19's WebView profile, read once for the chat list's import; `protect_data_dir` ([ADR-0011](../adr/0011-private-data-dir-beside-the-exe.md)) |
| `settings.rs` | `<data>/settings.json`, written under its lock re-reading the file; the cache checked against mtime, as more than one process writes it. `settings/unread.rs`: [settings never read](#settings-never-read) |
| `emit.rs` | the one door for events; `pty::manager()` is likewise the process's only `PtyManager` |
| `secret.rs`, `admit.rs` | minted secrets and constant-time checks; files and folders private from their creation (`create_private`, `own_dir`: every folder Luna makes for itself in the data folder goes through it, or `private_dir` where it holds secrets); what the loopback listeners let in before authentication |
| `throttle.rs` | the cool-off after a 429 from the usage endpoints, shared by both providers |
| `starts.rs` | the start gate: whether a helper's turn, Luna's write into a pane or a pane's launch may start now, closed while a power-off is decided or fired, while the sessions are stopped for an update ([power and lifecycle](power-and-lifecycle.md#updates)), and while the [settings were never read](#settings-never-read) |
| `http.rs` | Luna's own requests (CLI downloads, usage and model lookups, the OAuth refresh): a blocking face over reqwest, rustls on ring against the OS's trust store, no proxy, each call's timeouts its own. Its clients live until exit; on Linux they read the trust roots when made, so a CA added to or removed from the system's store takes effect at Luna's next start (Windows and macOS ask the OS on each handshake) |
| `runtime.rs` | Luna's own tokio runtime, started on first use and kept until exit, two workers for reqwest's connections and the timers: `spawn_blocking` for the sync work an async command hands off, `block_on` for the futures sync code waits on (reqwest's, http.rs), from a thread of its own or a `spawn_blocking` one; inside a runtime it panics |
| `log.rs`, `agentlog.rs` | `luna.log`, written through a [bounded queue](power-and-lifecycle.md#logging); `agents.jsonl` |
| `sysmenu.rs` | Windows session end (WM_ENDSESSION). The app drains its writers and passes the message to GPUI. The detached core records the reason through its own hidden message window. |
| `identity.rs` | the names each flavor goes by (identifier, product, publisher), shared with build.rs |

Rust paths are relative to `src-tauri/src/`. Security boundaries are in the
[threat model](../security/threat-model.md).
