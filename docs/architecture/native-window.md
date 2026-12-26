# The native window

Luna's [GPUI window](../adr/0030-scope-of-0-20.md) contains the board,
sidebar, core banner and status bar. It uses the desktop services for the
tray, notifications, single instance, window placement and updates. It also
hosts the library, settings and accounts [panels](#panels) and the
[dialogs](#dialogs) for chats and helpers.

## Which window starts

Luna's exe (cargo's `luna`, installed as `rm-luna.exe`) opens the GPUI
window by default. The core, exit watcher and
keeper are other modes of the same executable, selected by their own flags.

Before the window, lib.rs `run` claims the single instance
(desktop/single.rs): one claim per identifier and data dir. A second launch
hands over to the first, which comes up (`desktop::bring_up`, set by the
window's desktop services), and exits before it has started anything. No claim under `LUNA_DEV_TOKEN` in the test
build (`lifecycle::dev_beside`; any other build ignores it, so two windows
never write one chat list); in the
background a second launch is logged and leaves the window where it is.

The window starts what runs beside it (native.rs `run` and `start`): the
log's start line with the build stamp (and "(native
window)") and the panic hook first; then, once the window is open
(`Options::on_open`), the event sink, the desktop services
(native/desktop.rs `start`: what a second launch and a notification's click
do, the tray, the session-end hook), the run record and its heartbeat
(lifecycle.rs, which pings whichever event loop it is handed), the core link
(`corelink::start`). The core starts CLI refresh and account settings sync
once, after it claims its singleton lock.

Closing the window hides it to the tray (below); the tray's Quit ends the
window, then the sessions and the core, its Restart window starts a new
native window (`--after <pid>`) and leaves the core alone, each only once
the window has written its chat list (native/desktop.rs `leave_by`;
Persistence, below).

The models ask the host nothing until the window has opened (lib.rs
`prepare`, then `begin`): the chat list's read and 0.19's import, the
accounts, the CLIs and the update check all wait for it.
A window that cannot open at all (no usable Direct3D device, shaders that do
not compile at startup) has started nothing: `luna_window::run` returns why,
and lib.rs `run` logs it, says so in a message box on Windows and ends the
launch; a core already running runs on with its sessions. A panic on the
window's thread before the window is open ends the same way, from the panic
hook (`end_on_a_panic_before_the_window`): gpui builds the root view and
draws the first frame inside a window procedure, where a panic aborts the
process before `run` could catch it. On macOS gpui ends the process as it
quits.

### Linux guest relay

The window runs `docker exec -i -u agent <container> <absolute exe> relay-ui`
to reach a running Linux core. The executable's directory holds the guest
data, including `luna.log` and private `core/core.json`. The relay validates
the endpoint name, matches the live process's boot ID and start ticks,
and checks the socket's OS-reported server PID before forwarding any bytes.
Neither the UI relay nor the native core's separate `relay-control` can
start a missing core. An invalid or unreachable live endpoint fails closed.

The coordinator uses [a seeded launch](docker-environments.md#discovery-and-seeded-starts)
for a missing or demonstrably stale core. Concurrent starters share the
singleton lock. The new core inherits the guest identity and confinement.
Its process group is separate. Its stdin is a private socket for the seed
and acknowledgment, and stdout and stderr go to the null device. The
core holds no Docker exec pipes. Relay stdout carries only framed messages,
and errors go to stderr. The core applies its normal OS peer admission to
the relay before reading the host's hello.
Startup and the first response have finite deadlines, and the relay
validates the first response header before writing it to stdout. The relay
uses bounded buffers in both directions. On EOF it drains readable bytes
from both sides, including queued output from a core that is still open.
It waits for an already-started frame only within the drain deadline.
Bytes that cannot drain or a frame that ends partway are reported as
truncation on stderr and the relay exits unsuccessfully.
If a destination closes before taking its pending bytes, the relay records
that failure but still drains the other direction within the same deadline.
Closing the relay does not ask the core to stop. Active sessions remain on
the guest core and can be reattached using the usual session backlog.

### Simultaneous UI links

The native reader stays live. On connection and after environment changes,
a worker reads the coordinator's registry and checks container status. It
also repeats the check every ten seconds. An empty registry skips Docker.
Only running registrations get a guest reader. Each uses the attach-only
`relay-ui` command. Explicit Attach can ask the native coordinator to
prepare a missing guest core. No automatic UI retry can start one.

The inbox routes each frame by the receiving link's target. `Targets`
keeps one `Models` per target with its own workspace, link, status,
account and session polls, helper and worktree snapshots, pane routes
and writer acknowledgments. They share the shell, inbox and board. The
window keeps one terminal cache keyed by target and chat ID. Each pane
uses its own model for session control, PTY output and chat actions.
A disconnected pane waits for a live reader before restoring its backlog.
Settings and Library use This PC. Accounts and quick chat start on the
focused pane, defaulting to This PC when there is no target in focus.
New chat preselects the focused target, then the last creation target,
then This PC. A saved guest place awaiting its models blocks these
commands. A quick chat
that needs the dialog keeps the folder and models that checked trust,
even after a focus change. A target header focuses a pane
on that target or opens a temporary empty one for the first chat.
The window keeps its dialog layer across boards, including open dialogs
and up to 16 queued requests of helpers per target. A helper's request
retains the incoming link and displays the registered name for that link.
With several targets, notices carry the target name,
and each Retry belongs to the workspace that failed. Scale and New Chat defaults follow This PC's workspace.
This PC keeps the native files and legacy import. Each guest reads its
existing `window/environment-<id>` list. No saved selection is required
or used. Removing a registration retires that workspace.

For a guest the driver checks the local Docker engine and the owned
container, then supplies a piped Docker exec child without a terminal.
The host drains bounded stderr concurrently and closes and reaps this
child on a failed hello, lost link, or maintenance. Guest PIDs do not take part
in the host's discovery, elevation or replacement decisions. The guest
hello checks its revision, exact app version, core fingerprint, flavor,
platform and environment ID before either side sends session work.
Reconnection repeats the same checks, then uses the existing pane
attachment and backlog. It does not install or replace the guest core.
The shared `identity::Target` is `ThisPc` or `Docker(EnvironmentId)`.
The registry generates that ID independently of the environment name.
An attachment binds its target, workspace lifetime, core process
incarnation and connection revision. This PC uses the connection serial
as its revision. A guest also carries the coordinator's incarnation and
target generation. A fresh coordinator can rebind a healthy reader for the
same container. Live panes keep their connection revision and parser, and
new input uses the new binding. Usage polls restart and the window asks
for Claude Code and Codex installation status again. Incomplete starts
reattach unless the pane is closing. At delivery, every queued event
takes the current stamp of its original reader. Events from a replaced
reader are discarded. Actions already pending keep their old binding.
Output routes, helper openings and account
usage generations qualify their local keys by target. Each connection
owns its pending requests. Ordinary This PC reads issued during startup
wait for a connection. The worker returns the binding of the connection
that took the request with its reply. The UI rejects the reply if the
connection changed before delivery, even on a same-process rejoin.
The window applies the same build and elevation checks to a core
discovered after launch as to one already running.

The reader stamps events from the receiving link. The window checks that
binding before delivery and checks calls at dispatch and completion.
Picker results, New chat trust and helpers' requests retain their
original attachment through delays, including time queued behind a dialog.
An answer goes back only on the relay that delivered the request.
Layout 2 routes [held Docker requests](docker-proxy.md#approval-protocol)
over the This PC link. The window shows the age and whether a late answer
will apply to a retry. The native core keeps the binding to the original
environment and sidecar control connection.
Registry operations and workspace persistence bind to the target even
when its link is down. The installer keeps its own confirmed core hold.

## The crate and its host

The window is a crate of its own, `luna-window` (`src-tauri/crates/window/`),
in the workspace `src-tauri/Cargo.toml` makes, on its one lockfile. It does
not depend on `luna_lib`: everything it knows of the app goes through its
host (`host.rs`):

- `Host::call(cmd, args)`: a command answered off the window's thread; the
  window waits for the answer on a task.
- `Host::send(cmd, args)`: keystrokes, resizes, the window's light or dark and
  its own settings, handed over on the window's thread in order, never answered.
- The inbox (`mailbox()`): the host's `Mailbox` sends events, `(name,
  payload)`, and work to run on the window's thread; one task on that thread
  drains the `Inbox`.
- `Host::route_output(session, sink)`: where a session's output goes (below).

`host.rs` lists the commands and events the window uses in `cmd::ALL`,
`cmd::SENT` and `event::ALL`. JSON command arguments use camelCase.

The inbox takes only the events in `event::ALL` and the desktop's, panels'
and status bar's lists (`host.rs` `wants`): `Mailbox::event` drops any
other, and the host's side of `emit` drops them before they are serialized
(`emit::install_for`), so unrelated events and session output stay out of the window inbox. An event in `event::LATEST` (`core://state`)
waits in the inbox once at most: a newer payload replaces the one waiting,
but never one with a newer `revision`. The pump (lib.rs `pump`) takes what is
there in batches of 64 at most, each in one update, and after a full batch
lets the thread's other work (input, frames) run before the next: a burst
cannot hold up the window or the heartbeat's ping.

This PC has its own 256 events and 4 MiB of wire data. Guests share
1,024 events and 16 MiB, with up to 256 events and 4 MiB per guest,
including any batch already taken for delivery. Each target has at most
one turn pending, even across repeated reconnects. A retired reader's
turn counts against the batch limit and sends any replacement to the
back of the inbox behind its attachment and state messages. Every reader
exit, including EOF and event overflow, releases that binding's queued
events before retry. Other readers keep their events. A replacement can
enqueue events while the window is stalled.
The workspace refreshes helpers and worktree removals on every new
connection, even if the core process stayed up. Host-generated link
state can still announce the loss. Closing the inbox clears its queues.

A session's output does not come through the inbox at all. The terminal
routes each session to an `OutputSink` (`Host::route_output`): the host hands
every `pty://output` chunk to it on the thread that read it from the core
(native.rs `Outputs`). Each target has a separate allowance of 256 MiB
and 65,536 live pieces across its panes, the capacity of sixteen full
parsers. Guests together have a limit of 1 GiB and 262,144 pieces.
This PC's allowance is independent. A piece keeps its reservation through backlog alignment and
parsing or until discarded, including across reconnects. On This PC
and in guests, a full output budget drops the chunk and records it in
the pane's usual drop notice. The reader and other panes stay connected.
The sink feeds the pane's parser on its own thread and the pane requests
a redraw after parsing. While no sink is routed, `pty://output` is not
even serialized.

luna_lib is the host (`src/native.rs`):

| Operation | Owner and lane | Guest behavior |
| --- | --- | --- |
| PTYs, login, helper operations, saved titles and folder checks | Core Call, with PTY input and resize on Send | Uses the originating core, including Linux path rules |
| Account listing, mutations, defaults, models, limits, trust, helper settings, CLI install, refresh and rollback | Core Call | Reads and writes only on the receiving core |
| Account settings editor and sync, Library data and layout | Core Call | Core-local files. Settings editor text has a bounded wire encoding |
| `folder_children` | Core Call | Starts in guest `~/projects` if no path is given. Returns a bounded page, its directory identity, parent and continuation cursor. Typed absolute paths go through normal core validation |
| `project_folder_create` | Guest UI Core Call | Creates one named folder beneath a browsed parent in `~/projects` after checking the parent identity. The matching guest UI attachment can select it on success |
| `read_guest_text_file`, `guest_text_file_modified` | Guest UI Core Call | The file viewer's text and its change check for a file in the environment, read by the environment's core. Refused by the core of This PC |
| Account and Library drafts | Window Call and Send | Keyed by stable target identity. Window clears matching account drafts only after a successful core mutation |
| Theme, preferences, tray, chrome and window recovery | Window Call and Send, or desktop service | Regular chrome stays local. Guest power and updater events cannot invoke it |
| The file viewer's reader of This PC, editor, Open folder, Library Open folder, and system file and folder pickers | Window Call or desktop service | Unavailable. No guest path reaches a native opener |
| Clipboard and drops | Desktop service, with `guest_attachment` on the guest Call lane | Explicit paste or drop sends selected file or PNG bytes to the captured guest chat |
| App update and machine power | Window and This PC core, no guest lane | Only available through This PC |
| Turn off NVIDIA sync from a recovery offer | Window Call, This PC only | A guest cannot invoke this action |
| Session output and UI events | `Outputs` and the window inbox | Attachment-specific output sinks. The transport must screen guest events |

The Docker driver supplies `LUNA_ENVIRONMENT_VOLUME=/home/agent` to the
guest relay when it starts the core. The core checks its data at
`/home/agent/.luna` and the separate mount at `/home/agent/projects`.
The core strips the marker from CLI launches. The transport binds the window's
guest request and send functions and output sinks to one attachment.
Workspace writers survive a reader reconnect.

The terminal's attachment task reads local files and encodes chunks on a
background executor. Only one chunk waits for a reply at a time. While the
clipboard format is being read, the pane's ordinary paste queue still
preserves input order. During the file transfer, keystrokes travel on Send
and output follows the normal PTY path. While publication is pending,
later input waits behind the attachment paste in the pane's queue.
The pane compares each returned path with the expected guest folder and
sanitized name. New cores publish batches under `/home/agent/pasted` with a
short folder name derived from the transfer ticket. Attachment requests use
the matching core version and fingerprint required by the guest handshake.
The pane sends the paste on the same connection as typing
and stamps it with the original PTY generation.
An active transfer survives focus changes while its chat stays on the board.
Cancel drops its window state immediately and sends cleanup on the original
connection in the background. The task ignores late replies. Guest events
cannot start a file read.

The window admits one full clipboard attachment read at a time through
decoding and PNG encoding, even after the pane stops waiting for its answer.
Other pastes can read text and check which attachment formats are offered.
The largest Windows bitmap copy is 257 MiB. The decoded source and RGBA
conversion are each limited to 256 MiB. Decoding consumes the bitmap before
encoding, so the main buffers peak at about 513 MiB during decoding or
512 MiB during conversion, plus codec scratch and OS clipboard memory.
Encoded PNGs are limited to 32 MiB each, including those held by uploads.
See [ADR-0042](../adr/0042-window-link-carries-environment-attachments.md).

Each call runs on a thread of its own. Tests in native.rs hold the dispatch to
`cmd::ALL` and `cmd::SENT` and to no name of the core's, the events to what
Luna sends, the core's
state as corelink serializes it to the window's DTO (`dto.rs`), the output
routing and the theme's writer.

What the native window keeps between runs is in `<data>/window.json`
(the theme, editor command, notification sound, G-SYNC notice preference,
and new chat's boxes), written by the host. The core has its own
`settings.json`. It is the one place
these are kept: Settings shows and writes them, and the notifications and
the new-chat dialog read them (`Workspace::prefs`). One thread writes the
theme and one the preferences (native.rs `Writer`): each choice replaces one
not written yet, an earlier one is never written after a later one, the two
read, change and write the file one at a time (`update_settings`), each
writing its own keys alone and `version` 2, so a key not written yet stays
absent and reads as its default. A key that does not read is dropped by
itself, a box of `newChat` by itself (`read_kept`). The 0.20.0 window wrote
every key at each write, those never chosen at their defaults: in a file
without `version` a key at its default is taken for none (`kept_of`), so
0.19's value takes its place. A file that is there and cannot be read
(another program holds it, say) is not written over: the write fails and
its writer tries again; bytes that are no JSON object are replaced, as no
Luna can read them. The import's `import_window_prefs` writes only keys
still absent (**Import** under
[the window's state](#chats-boards-and-the-windows-state)). Settings shows
and changes the workspace's preferences only once they have settled
(`settled_prefs`: the host's read, the list come, and 0.19's choices
taken), so no change of its is made over a copy older than the import.
Quitting waits for the
chat list's writer first (2 s at most), then for the theme's, the place's,
the preferences' and the draft's together (2 s at most for all four).

## Desktop services

The window reaches the desktop through its host too: `Host` has `Desktop`
(crates/window/src/desktop.rs) for a supertrait, which native/desktop.rs
implements over luna_lib's `desktop/` ([desktop-services.md](desktop-services.md))
and the fake host over `FakeDesktop`:

| `Desktop` | Shape |
| --- | --- |
| `has_tray()` | whether closing hides the window |
| `notify(Notice { origin, title, body, chat_id, sound })` | a toast; on Windows shown by one worker thread, in order (it waits on COM, which dispatches the window's messages while it waits, into an App update that holds the App); a click sends `Request::Show` and, for a current chat notice, `Message::Toast` with its target and chat ID |
| `read_clipboard()` | `Pending<Clip>`: `Empty`, `Text`, `Files(paths)`, `Image` (an image is only noticed; the CLI reads it at its own paste key) |
| `read_attachment_clipboard()` | `Pending<Clip>`: text, file paths or PNG bytes for an environment terminal's paste |
| `write_clipboard_text(text)` | `Pending<()>` |
| `write_clipboard_text_if(text, allowed)` | `Pending<bool>`: publish only while the request is current |
| `pick(Pick { kind: Folder or File, title, start, filters }, parent)` | `LocalPending<Option<PathBuf>>`, modal to `parent` (a gpui `Window`) |
| `placement(displays, min)` / `keep_placement(p)` | where the window opens / keeps it (`Placement { bounds, maximized }`, logical pixels) |

`Pending` futures are made off the window's thread; a picker's is awaited on
it (macOS runs dialogs there). Commands beside `cmd::ALL`/`SENT`, in
`desktop::cmd`: `tray_awake` `{ status }` (sent; the page's own), and
`update_check` (`UpdateCheck { current, offer: { version, notes, pubDate,
coreFingerprint, generation } }`), `update_download` `{ generation }`
(`{ version, coreFingerprint }`, the fingerprint null where the signature
names none, with `update://progress` `{ got, total }` at most every 100 ms and
as soon as a known total is reached) and `update_install` `{ generation,
reason, anyway, core, keep }` (called), which
take only what the last check offered and the last download staged, never a
URL or a file from the window. Each offer has a number (native/desktop.rs
`Updates`), its `generation`, which the window's download and install name:
both are refused once a check has put another offer up, so the release
installed is the one the confirmation showed; a download is kept only while
the offer it was made for is still on offer, and an install takes only the
current offer's; one download runs at a time, let go however it
ends. An install first holds the offer as it is (`Updates::begin_install`)
and claims the one way out (`lifecycle::leave`), which the tray's Quit and
Restart window claim too: while one holds it the others do nothing (a claim
refused leaves the holder's as it was), and until its setup has started a
check, a download or a second install is refused, so a check meanwhile
cannot leave a superseded setup to start. An install that fails gives both
back and takes back the exit reason only with its own token
(`lifecycle::Noted`), so it never clears another way out's.
Events beside `event::ALL`, in `desktop::event`: `ui://open-chat` and
`update://progress`, held in the globals `OpenChat` and `UpdateProgress`
until the board and the status bar show them.

What the host asks of the window itself goes through its mailbox,
`Mailbox::request(Request)`: `Show` (the tray's Open and click, a toast's
click, a second launch), `Hide` (the tray's Quit, at once) and `Quit` (the
end of the tray's Quit or Restart, an update). On Windows the window is
hidden and shown by its own handle (`ShowWindow`), restored if minimized and
brought to the front with `SetForegroundWindow`, using the foreground right
the tray's click, a toast's or a second launch's `AllowSetForegroundWindow`
gave the process (gpui's `activate` would press Alt for it), on a task after
the update the request runs in: `ShowWindow` sends the window its size and
move at once, which gpui cannot take while the app is borrowed. macOS hides
and shows the app. In the background `Show` only shows the window where it is,
off screen and not activated.

`on_window_should_close` hides the window while there is a tray, its place
kept first; without one (it could not be made, or Linux) the app quits,
once the chat list is written (Persistence, below). Its place goes to the host half a second after the last
move or resize (`Keeper`), at once as it hides and as the app quits
(`flush_all`, before the host's own quit waits for its writer); the
host writes it to `<data>/window-state.json` through one writer, as the
theme (`Writer`), and quitting waits for it. It opens where the host says,
held to the displays there are now (`window_state::fit`), on the display it
was kept on where that is still there (`Placement::on`, the display by gpui's
UUID for it, with the window's place relative to its usable area), else the
one whose usable area holds its center, named to gpui with the bounds
(`WindowOptions::display_id`): gpui takes a window's bounds in the logical
pixels of the display it opens on, and without one takes the primary's and
puts bounds on another display back on the primary. A minimized window is
kept as what it comes back as (`WPF_RESTORETOMAXIMIZED`). Neither in the
background. Unverified on displays of mixed DPI: gpui gives each display's
bounds in its own scale, so the displays' rectangles `fit` compares may
overlap or leave gaps between them there; a window kept on a display still
there is placed by that display alone, which this does not touch.

The tray lives on the window's thread (a `thread_local` in
native/desktop.rs), made once the window is open and dropped as the app
quits; `tray_awake` reaches it there. The status bar's model sends it, working out
the awake dot and the hold's word from `power://state` as the power chip does
(below). The session's end goes through
`sysmenu::exit_with_session`, hooked on every top-level window of
that thread (the window, gpui's hidden platform window, the tray's),
whichever Windows tells first. The hook first drains the host's writers
itself (native.rs `drain_at_session_end`: the chat list, up to 2 s, then the
theme, the place, the preferences and the draft together, up to 2 s more),
on that thread and needing nothing of gpui, whose own handler cannot run the
app's quit while its app is borrowed (it then only posts WM_QUIT, which
Windows may not wait for). Only then is the run marked as ended on purpose,
with how the drain went; a process killed before that is reported at the
next start as a run that did not close itself. The hook then passes the
message on, and gpui's hidden platform window runs the app's quit, as the
tray's Quit does (`on_quit`: the tray removed, the chat list tried once
more, a model ask waited for unless the whole session is ending, events
stopped, the power request let go), and exits. What the window's state
still held back for the gap between writes (`GAP`, half a second; a change
of the chats themselves is never held) is written only if that quit runs.
Once that quit has begun, the log drops gpui's two errors, "handling resize
(move) for window ...: app was released" (`is_teardown_noise`, native.rs):
the platform window is destroyed after the app is gone, and its own resize
and move messages find no app. They said nothing went wrong, and gpui's
callbacks are not ours to unhook.

The test build alone (`luna_test`, build.rs: compiled out of every other
build) subclasses the same windows for `WM_APP + 0x4C` (wParam 0 Open,
1 Restart window, 2 Quit, 3 asks whether the tray is up), which runs the
tray's own handler, so a script tries the close-to-tray, Restart and Quit
paths on a background window without a click. It takes only a message whose
lParam is this run's secret: a random number it writes at start to
`test-hook.secret` in the test build's data dir (`test-build/`), a private
file the script reads; a message without it is answered -1 and logged. On a
volume that keeps no ACLs (FAT, exFAT: no `FILE_PERSISTENT_ACLS`), where that
file could not be private, no secret is written and there is no hook, which
the log says.

## Models and views

The state the host reports lives in GPUI entities (`models.rs`): `CoreLink`
(the line to the core, from `core_state` at start and every `core://state`),
`Shell` (the theme: the choice and the window's appearance), `Workspace`
(the chats and the boards, below) and `Vitals` (the status bar's, below). The inbox's
task updates them on the window's thread; a model notifies only when what it
holds changed.

Every state of the core link carries a `revision` (corelink.rs `set`: one
more each time, taken under the link's lock and emitted after it), which the
page ignores. `CoreLink::take` drops a state older than the one it holds:
an event that lost a race to a newer one, or the answer to a `core_state`
asked before an event that came first. Restart sends the revision of the
state the banner shows, and corelink restarts nothing once the link has moved
on from it. Views observe the models they show:

| View | Shows | Observes |
| --- | --- | --- |
| `root.rs` `LunaWindow` | the frame, the font, the import's notice; the window's keys | `Shell`, `Workspace`, the window's appearance |
| `title_bar.rs` | Luna's name, boards I-V, layouts 1-4, Clear board, Auto-tile, the Menu (Library, Accounts: panels below), the theme button, minimize, maximize, close | `Shell`; `Workspace`'s board, layout and auto-tile only |
| `banner.rs` | the core banner, unread settings among what it says | `CoreLink`, `Shell` |
| `sidebar.rs`, `sidebar/groups.rs` | the board's chats by target and folder, link state, Start, the pin, status strip and hover overlay | `Targets`, each `Workspace`, `Vitals` and core, shared `Shell` |
| `board.rs`, `board/header.rs` | the panes in their layout, their title bars and menus, the peek | `Workspace`, `Shell` |
| `status/bar.rs` `StatusBar` | chat and helper counts, account pills, the update, CLI and power chips, and their popovers | `Vitals`, `Shell` |
| `status/orphan.rs` `OrphanLine` | the orphan line and its rows | `Vitals` (its count and asking, the rows while listed), `Shell` |
| `term/` `TermPane` | one session's terminal (below) | `CoreLink`, `Shell`; its parser |
| `panels/` `PanelLayer` | the library, settings or accounts window up, over a scrim | `Shell`; each panel what it shows |

Ctrl+Tab checks `WindowState::folders_of_board` in every catalog to find
the next board with chats. `Workspace` selects that board
through the same method as the title bar buttons. With no other board to
select, the current peek and focus stay in place.

The title bar, the sidebar, the board and the status bar are cached views
(`Entity::cached`). A frame drawn for the banner can reuse those views. The
board's cache contains all its panes, so output in one terminal invalidates
the board. Frames come on demand (vendor/PATCHES.md, patch 3), so the window
draws only when something changes.

On Windows a present never waits for the GPU on the window's thread
(vendor/PATCHES.md, patch 7). When the GPU is behind, the finished frame is put
off and tried again once per vsync, and nothing new is drawn until it has gone
through. Then the newest state is drawn, whether or not anything asks for it.
Refused for 500 ms, it is tried less and less often, down to every 250 ms, until
a frame is shown or the person uses the window. A window that is minimized,
hidden or on another virtual desktop does not try, and shows the frame once it
is back.
Input is handled meanwhile. What is on the screen is stale until then, and
[diagnostics.md](diagnostics.md) says how that is recorded.

On a variable-refresh monitor (G-SYNC, FreeSync) whose refresh follows the
window's presents, frames on demand alone let the refresh fall to the panel's
floor between them, and the whole monitor stutters while Luna is used. So
for a second after the person's own input (keys, buttons, wheels, drags; not
a bare mouse move) the window presents on every vsync, changed or not
(vendor/PATCHES.md, patch 4); idle, nothing. For NVIDIA's G-SYNC Luna also
turns G-SYNC off for its own exe in the driver's profiles
([desktop-services.md](desktop-services.md), "G-SYNC").

Tooltips (a chat's row or status dot: its full name, account, and draft; a folder's
header: its path; the sidebar's and the title bar's buttons whose face is a
glyph) are gpui's own `.tooltip`, holding gpui-component's `Tooltip` view
made flat and in the palette (`kit::tip`). A pointer moving over such an
element arms one timer, 500 ms; gpui then draws the tooltip and notifies that
view once, and once more as the pointer leaves. While it is up nothing is
drawn again. gpui-component's managed tooltips (`Tooltip::apply`, its
`TooltipOverlay`) are not used: they slide in and out, and the look is
static. gpui lays a tooltip out with no width to fit in, so its text would
not wrap: `tip` measures its lines and gives the text the widest one's
width, at most `TIP_MAX` (480 at 100%) and the window's width less the
tooltip's frame, and longer lines wrap there. On Windows the pointer leaving
the window (`WM_MOUSELEAVE`) brings no last move, and gpui takes a tooltip
down only on a move off its element, so one left through the window's edge
would stay; gpui does draw every view again as the window's hover changes,
and while the pointer is outside the views offer no tooltip
(`kit::tips_on`), which takes it down.

The sidebar region is 232 px at 100% when pinned and 26 px when unpinned,
with a 6 px inset to its left and a 6 px gap to the board.
The panes' soft shadow on the orphan line or the status bar below them is
drawn on that bar (`kit::board_shade`), which would cover what they cast.
The root lays out the sidebar to the left of the board and paints it after
the board, so the unpinned list can open across the board without changing
the pane widths. The top-left pin stays in place. The frame expands or
shrinks with its drop shadow in 150 ms, and the strip and list swap as soon
as the frame can show the full controls. With reduced motion the frame is
set straight to its destination. Working dots are steady. On
Windows the hover check also reads the window's pointer state, so leaving
across the window edge collapses the list without a final mouse move.
Older saves still supply the pin. The sidebar width follows the current
layout.

The sidebar walks `Targets` in registration order, with This PC first.
Each workspace saves its own group fold and folder folds. Pinning still
belongs to the window. A lone This PC has no group header. With a single
pane, Ctrl+digit skips folded groups and folders. Offline targets contribute
no helpers to the total. Reconnected targets contribute only after a
fresh helper list arrives. An unreadable guest list offers Retry in its
group. Adoption reports the catalog or shared board's refusal in the
orphan notice.
Rows, menus, focus handles and editors keep the
target alongside the chat ID. A folder's **+** carries both its path
and its models through New chat. Creation waits for both the catalog
and the native board to load, with a second check before insertion.
Loss of a reader disables operations
that require that link and leaves its saved list available. A click on
Start flushes the stopped guest's workspace, checks current status and
fingerprint through This PC and submits the same revision-checked Start
as Settings. Opening or focusing the group never starts it.

The full list reserves the Aqua scrollbar gutter when it overflows. The
title gives space to the account, and the tooltip shows both in full.
Selected, hovered, and keyboard-focused rows show the Rename and Delete
buttons. F6 moves focus between the sidebar and the board. Within the sidebar, Tab moves through rows and
buttons. Enter opens the focused row, F2 renames it, and Delete asks for
confirmation. Right-click opens the Aqua menu at the pointer. Shift+F10
and the Menu key open it at the focused row. The menu paints above the
status bar. Copy Luna ID and Copy session ID copy the full IDs and show
short hints where space permits. Copy session ID is disabled until the CLI
ID is known. The menu's row of panes (`Line::Picks`) is one stop for Up, Down
and Tab, with Left and Right along it.
Rename and Delete act on the target row without showing it on the board.

The live list keeps folder-specific **+** controls and the draft and pane
number badges. The strip stays legible while the full controls are still
wider than the frame during its slide.

The title bar is the window's own (`appears_transparent`). On Windows its
parts are hit-test areas, so the system moves the window from it, maximizes on
a double-click, minimizes and closes. gpui keeps a window's control areas
only from a frame that painted them, not from a cached view it reuses, so
the bar records where its drag area and buttons were laid out
(`title_bar::Controls`) and root.rs draws `ControlAreas` after it, uncached,
to make them control areas in every frame; before, a frame drawn for a
terminal alone left none, and a click on close only took the keyboard off
the terminal. Maximized, close is larger by the bar's padding and the window's
frame, up to the top right corner (`kit::Corner`), and its face, which stays
where it was, lights over all of it. Not maximized the corner resizes: gpui's
Windows hit test puts the frame before every control. Elsewhere the drag area starts the move and a
double-click zooms. `kit::native_controls()` selects macOS's AppKit traffic
lights on the left. Windows and Linux draw minimize, maximize (restore
while maximized) and close on the right. The Linux close button and the
system close both go through Luna's desktop close handler. Below 980 px
(`title_bar::COMPACT_BELOW`) the bar is compact: the
captions "Board" and "Panes" go, Auto-tile shows its state by its face
alone and the theme button names the choice alone ("System", "Light",
"Dark"), so the whole bar (about 930 px full, 810 compact) keeps every button
in reach at the 900 px minimum width. The status bar does the same for its
CLI chips ("CC 31%", "CX failed") where every chip in words would leave the
accounts less than 160 px (`ACCOUNTS_MIN`).

Below 800 px (`title_bar::NARROW_BELOW`) the window is narrow, which the
minimum is not but the small screens it is run on are (down to 683x400, a
1366x800 screen at 200%), and what does not fit gathers under a "..." or the
Menu instead of leaving the window: the title bar's Clear board and
Auto-tile become rows of its Menu's list (same selectors, drawn once it is
open). The status bar shortens the working, waiting, and background chat
labels, hides zero idle and background counts, and puts the update and CLI
chips in a list over a "..." button.
Account pills that no longer fit go into "+N".

The pane header uses the board's measured content width and current split
share (`board/header.rs`). Helper labels shorten at 760 logical pixels.
Effort and context move into **…** at 700, Minimize at 520, and model at
420. Below the mockup's 380 px example, the status becomes a dot under 340,
the draft indicator moves at 300, and folder and account move at 260 to
keep the remaining controls reachable. Each of model, effort, account and
context has a share of the bar it is given first (`Detail::cap`, its flex
basis) and grows to its measured text where the bar has room left, so a
label is cut only where it has not. The title and pills sit together
in a gradient capsule above the inset terminal well. The inline rename
editor borrows the space the metadata uses. The header keeps **Close**.
**Copy Luna ID**, **Copy session ID**, **Rename**, and **Delete** live in
the menu at every width.
The board deliberately keeps its existing Move and Swap actions after a
separator below the mockup's menu items. Close and Delete both open the
confirmation through `seams.delete_chat`, the path used by the sidebar's
Delete. On cancel, the dialog returns focus to the opener's pane or peek.
The working and waiting pills open the corresponding tabs in the helpers
popover. What had the keyboard may go with what closed it (a panel, the
sign-in terminal in one): gpui then sends keys from the window's root, above
its key context, where none of its keys work. The root view hears of it
(`LunaWindow::keyboard_lost`) and gives the keyboard to the dialog or the
panel still up, else to the active pane's terminal, so no closer has to. A
dialog closed over a panel gives it back to that panel (`panels::keyboard`).
**Shift+F6** takes focus to the pane controls, **Tab** cycles through
them, and **Enter** or **Space** activates a focused button or menu action.

Folder labels use a window-owned `pane_repository` lookup cached for
visible chats, with at most two lookups in flight across board switches.
The host resolves the chat ID against its saved launch record. It uses
a reported worktree registered to the saved folder's own repository,
otherwise the saved folder itself. The tooltip shows the resolved label
and launch path after resolution, with a pending label while the lookup runs.
The chip and its overflow action call
`open_pane_folder` with the chat ID, so the launch path can open even
when the chip names the main repository. The open result refreshes the
tooltip and announces a changed target. The menu opens under its bar,
or over it where it does not fit below and there
is more room above (`menu_side`, from where the bar was last laid out), no
taller than that room, its rows scrolling. The peek's strip cuts its first
words short with an ellipsis and has no hint under 900 px, so To board and
Close stay in the window. The status bar's panels are no taller than the
window above the bar, their body scrolling under the title, and the
library's page scrolls to its editor and Save.

The core banner (`banner.rs`) explains the core state for
`down`, `mismatch` and `elevated`, with Restart the core where a restart
helps (`core_restart`). At a mismatch it counts the sessions of This PC, and
where the core reports environment work, which need not be a chat, it adds that
the restart ends no chat in an environment. A core that refused the restart, as
while an operation on an environment runs, is back in the banner with its
reason, one started as administrator too: with a core, the link's `error` is
always why that core did not restart. One of this build is `up` again, which
has no banner: its row in Settings says the reason (`core_words`), as it does
in the other states. A restart ends the power rule armed in the core, so what
offers one says so first (`Vitals::rule_canceled`): the question Settings asks
before **Restart…**, and before **Start…** with the link down, and one of the
banner's own (`dialogs/restart.rs`). A core that is not `up` has told this
window nothing of a rule, so there they say that one may be armed; where none
is, nothing is said. Nor is it once the process of the last core this window
met has exited for certain (`gone` of a link that is `down`: `Known::gone`, on
the system's word about the pid and its creation time): both buttons then act
at once. The restart stops only the core it was asked about, by the pid, start
and build that core gives in its hello (`stop_found`). Another there by then is
attached to if it is of this build, else shown as it is, never stopped, and a
refusal is said of the core that refused alone. Environments, with no list to show then, points to the
banner's button. While the core is being found, started or replaced (`starting`)
the banner says the window is waiting for it, in a color of its own: that
is never told as a failure. `up` has no banner, unless the core has never been
able to read Luna's settings and so starts nothing
([overview](overview.md#settings-never-read)): the banner names the file and the
reason, with **Open the file** (`open_text_file_editor`, on the path the core
gave) and **Try again** (`settings_unread`). With that file gone since, there is
nothing to open, and **Start with the defaults** (`settings_defaults`) comes
under the text, not where **Open the file** stood: a click on its way there must
not lift every limit. The window asks as each epoch begins
and hears of changes (`settings://unread`). An answer older than an event is
dropped. The event's null, sent once by a core whose settings read at last,
begins a new epoch, so the panes it refused start and the panels ask again.

## Chats, boards and the window's state

`Workspace` (`workspace.rs`) holds the window's state (`state.rs`
`WindowState`) and what is only this run's beside it. The state is plain
data with the rules that change it. This PC's workspace owns the five
boards, the selected board, the sidebar pin and the active pane. The
other workspaces supply their own chat lists, including stopped targets
whose lists are available locally without opening a guest reader.

- **Chats and folders.** A folder is a path chats were started from, kept
  when it empties (the new-chat dialog offers its `picked` ones). A chat has
  its CLI, account, board (0-4), session id, worktree flag and path, tools,
  model, effort and permission or approval and sandbox, its name and
  where the name came from (`NameSource`: user, a CLI rename, the CLI's title,
  the opening prompt; `may_rename` keeps a name once settled), and its last
  status (kept, so a window started again does not notify of a chat already
  waiting). Context, drafts and held messages are this run's (`Live`).
- **Boards.** Five, fixed. Each has its layout (1-4) and the panes of each of
  its four layouts, each remembered apart, so 4 -> 1 -> 4 brings back what was
  there. Layout 3 is pane 1 left, 2 and 3 stacked right; layout 4 is two
  columns, 1 over 3 and 2 over 4. Auto-tile fills and empties in `tile_order`
  (1 -> 2 opens the right half, 2 -> 3 splits the right column, 3 -> 4 the
  left one), so a growing board moves no chat but the one it must.
- **Dividers** (`Splits`, kept per layout of each board, as 0.19's
  `splitsByLayout`): the share of the row the left column takes (`col`) and
  of each column its top pane (`rowL`, `rowR`), held to 15-85% and even in a
  file from before them. A layout change keeps each layout's own; Clear board
  evens them out. Each is drawn short of 160 px across and 120 px down for
  either pane where the row or column has room for both, measured as the
  board is laid out (`follow` notes the panes' area; a size that changes
  draws the board again), so a smaller window narrows the wider pane first
  and the kept share stays as it was. board.rs drags them with no gpui drag,
  which starts only in the bubble phase of the move past its threshold: the
  divider's press records the board, layout, divider, pointer and share
  (`Held`), and the window's own capture-phase listeners, painted every
  frame by `follow`, take each move and the release wherever the pointer is.
  The share follows the pointer in the view and the state is written once, on
  the release, if it moved (`set_split`). Another board or layout under the
  drag ends it with nothing kept; a move with the button up (a release the
  window missed, its mouse capture taken) lets it go where it was. Windows'
  `WM_CAPTURECHANGED` is not read: the next move's button state says the
  same, and nothing moves a divider between. A pane's title bar goes by its
  own width (`pane_width`).
- **Peek** (`Peek`, not kept): a pane of the board held up, or a chat with no
  pane. `show_chat` is a row's click (one pane: the pane shows it; more: a
  chat on the board is held up from its pane, one off it comes up over it,
  the same row again puts it back), `open_chat` a notification's (never puts
  back), `to_board` seats the peeked chat (`auto_place`, or else the pane last
  worked in). Switching board or layout drops the peek and the active pane.
- `send` is a chat sent to a pane by its row's menu or by the mouse: `swap`
  where it stands in another pane, `put` where it stands in none, nothing in
  its own. `add_pane` is the menu's "+": the layout one larger from what is on
  screen in `tile_order`, not from what the larger layout last held, an empty
  pane kept empty.
- **Carrying a chat** (`carry.rs`): a row or a pane's title bar pressed and
  moved 4 px. No gpui drag, for the dividers' reason and because gpui leaves
  each move to the terminal under the pointer too, which reports motion to a
  CLI that asks. root.rs draws `follow` last in every frame, so its
  capture-phase listeners are the last asked: what was pressed has let go of
  its press by then, and stopping the event there leaves out its click. The
  pane under the pointer goes by hitbox (`is_hovered_at`), so a sidebar open
  over the board, the peek, a panel or a dialog stands before it. Buttons in
  the way are marked `apart` and start nothing. Esc is taken by a keystroke
  interceptor held only while a chat moves. That, another board or layout or
  the chat gone calls it off: the keyboard goes back where it was, and moves
  and the release are kept from everything until the button is up. The window
  deactivated, or a panel or dialog up, does so for a press not yet moved too;
  whether one is up is asked at each move and at the release, since a key can
  open one before the next frame, and the keyboard is then left to it. Files from outside the window come as gpui's own drag and
  go to the terminal as before.
- `put`, `swap` and `unseat` are the pane menu's moves; `evict` takes a
  deleted chat off every layout of every board, auto-tile closing each gap.

**Mixed layouts and migration.** `state/places.rs` represents each
place as the chat ID string for This PC or an object with `environment`
(the stable ID) and `chat` for Docker. The saved `activePane` indexes
the active layout. Older lists use the saved active chat when seated.
The v0.27.1 host accepts the same list envelope and its `read_board`
reads only strings, so it leaves guest slots empty even on an ID
collision. A downgrade that writes the list can lose the mixed layout.

As both lists become readable, the window imports each environment's
original layouts once. It qualifies only local chat IDs from that list.
For each board and layout it first fills exact positions, then free
positions. It takes the source splits for unused layouts and can grow
the live layout to fit both sets without displacing remembered places.
An empty window can take the guest's board, focus and auto-tile setting.
Conflicting layouts and their sizes stay in the original guest files.
Every chat stays listed. The native list records the imported environment
IDs in `merged` alongside the places, so a later clear stays cleared.
Every successful catalog load also checks the shared board for missing
chats on that target, including layouts already imported. The board
owner queues guest deletions until its own state has loaded. A read
failure leaves that catalog pending until a successful retry. A guest
list with lost chat, folder or board records also stays pending. The
window neither writes over it nor uses it to prune or mark a migration
complete.

When a late import changes the layout, the window tracks both the active
pane and the peek by place. The keyboard can stay in the same terminal
when it moves. Focusing a place with no terminal returns the keyboard to
the window. A board terminal checks the active place again before taking
keys, text or a paste, including after a dialog restores an old focus.
Focusing a terminal synchronously activates its place so that a file
dropped onto another native pane goes to that pane on the same event.

Removal clears only the matching places and marker. A complete registry
snapshot also covers removals that happened while the window was closed.

**Persistence.** The chat list is the only copy of the person's chats, so
every way it could be lost is answered (native/state_file.rs). The window
writes no file: it sends its whole state as text with a number
(`save_window_state` `{ text, seq }`, sent, so the host has the states in
order), and the host's one writer (native.rs `Writer`) writes the latest to
`<data>/window/chats.json` and lets an older one go. The file is the chat
list's alone, and nothing else writes it: the window's place is
`<data>/window-state.json` (desktop services, above), and neither file is
ever read as the other. No released Luna kept the list anywhere else. The
write is synced (`secret::write_private_synced`: the new file flushed
before the rename, the folder after it where the OS can), and the `window`
folder's parent, the data dir, is synced once per run before the first write
is acknowledged, whoever made the folder (Unix: the single instance's lock
makes it at start, and a folder found there was never synced by the writer;
Windows has no such call, and NTFS journals the folder's creation), so a power
cut leaves the old list or the new one whole. A list over the 64 MiB a start
reads is refused before the file is touched, for this PC and a guest alike, so
the last list that loads stays. Each attempt is told back to the window
(`window://state-saved` `{ seq, error }`); one that fails is logged and
tried again (500 ms, doubling to 10 s) until it is written, counts as done
only once written, and the window shows a line while the newest failure is
not yet followed by a success. The wait is the writer's, not the state's:
a newer state sent meanwhile waits it out too and is the one tried next, so
a burst of changes on a failing disk is no burst of writes, and only a
write that succeeds starts the wait over. A send the host would not take is
sent again after `SEND_RETRY` (1 s).

**Quitting** waits for the list. An update's install writes it through
`Workspace::save_for_install`, with the update panel's Retry, Install anyway
and Cancel. Every other way out but the Windows session's end (the tray's
Quit, Restart, the window closed where there is no tray) asks the workspace
(`workspace::quit`): it sends what
waits for the gap, then calls `flush_window_state`, which wakes the writer
out of its wait, tries the latest state at once and answers `{ seq }`, the
newest state written (5 s at most), or why not. The app quits only if that
`seq` is the newest the window has sent when it handles the answer: a change
made after the host finished (the exit hook's own write could fail, with no
one left to retry) is sent and flushed again, five times at most, then said
like a failed write. Where it
was not written (or the host would not even take the last change), the
window comes up (from the tray if need be) with a line saying so, **Retry**
(asks again) and **Quit anyway**, which quits and lets go of what was not
saved, logged as the person's choice. A quit under way is not asked twice.
The tray's Quit and Restart window claim the way out
(`lifecycle::leave`) and ask the window to quit (native/desktop.rs
`leave_by`), and nothing else of them happens before the window's app quits
on a written list (`on_quit`, native.rs): only then is the run marked as
ended, the core shut down (Quit) or the new window started (Restart window,
`lifecycle::start_window_after`). A quit the window turns down is told to
the host (`quit_refused`): the claim is let go of (the core still up, another
way out not refused) and the way out set aside, so that the notice's Retry
or Quit anyway still goes the way it was asked for. The session's end
(sign-out, shutdown) does not ask, as Windows will not wait: the host's hook
drains its writers itself (desktop services, above), and the app's quit
tries the list once more (2 s) and logs an error if it was not written.
`Saver` writes as the page's throttled storage did: a change after a quiet
spell at once, then at most one write per 500 ms (`GAP`), the same text
never twice; a change of the chats themselves (one added or deleted, its
session id, account, board, folder or worktree path: `critical_key`) at
once; what waits is written as the app quits (`workspace::flush`, before
the host's writers drain). Nor is anything made that the list read after
would replace: no chat is created, no account renamed or deleted, until the
host's state has come (`Workspace::list_wait`, asked as a chat's making
starts and again as it is listed; the new-chat dialog says "Loading
chats..." meanwhile). Nothing is written before the host's state has
come.

Reading it back (`window_state`, `{ saved, kept, aside, readError, old,
oldError }`):

- A file that is there and cannot be read (shared, denied, a folder in its
  place) is `readError`: the window imports nothing, writes nothing, and
  shows a line with **Retry**, which asks again; so does the next start.
- One read at a time: the window asks one (`read_state`) and asks no other
  until it is answered, and takes the answer only where the list was not
  changed since it was asked; one that comes after a change is let go of,
  logged, and Retry is there to ask again. The host serializes reads too
  (`window_state`), so an import's copy never runs beside another.
- For invalid JSON or a file with no list, This PC renames its file
  `chats.unreadable-<secs>-<hex>.json` beside it (`aside`), starts an empty
  list and names the file. For a guest, `state_file::load_guest` returns
  `readError` and leaves the file in place. Treating a failed read as an
  empty catalog could erase guest places or mark migration complete.
- A list is read piece by piece (`WindowState::read`): a chat or a folder
  that does not read (a CLI this build does not know, no path) is left out
  and counted, a status or a name's source it does not know reads as none,
  the boards are padded or cut to five, a setting that does not read takes
  its default; a file of another version is read the same way. A status or
  a name's source let go of counts as lost (`Lost::unknown`), as does a chat
  listed twice, kept once (`Lost::twice`): what the file said goes once the
  list is written. Where anything was left out (`Lost`), the host first
  copies the file as it was
  to `chats.kept-<secs>-<hex>.json` (synced; one with the same bytes kept
  before is reused), or, failing that, answers `readError`; the window uses
  what it read and names the copy in a line until OK.

**Codex's full bypass of 0.20.0.** 0.20.0's dialog had no word for Codex's
own approval and sandbox and saved every new Codex chat as `never` +
`danger-full-access`. Once, as the list is loaded, the Codex chats saved
with that pair move to neither set (`WindowState::move_codex_bypass`),
each logged by id and name, and the list is written with
`codexBypassMoved: true`, so a pair chosen again later stays. 0.20.0
rewrites the list with the fields it knows and drops that one, so the host
also keeps the mark in a file of its own, `window/codex-bypass-moved`,
written once a list saying it is saved, and adds `codexBypassMoved` to the
`window_state` answer while it is there (native/state_file.rs). A chat row
keeps no date or version that tells 0.20.0's from a 0.19 import's or a
choice made on purpose, so every such chat moves; a list a build of this
one begins or imports from 0.19 starts marked and has none moved.

**Settings in the CLIs' words.** A chat's `model`, `effort`, `perm`,
`approval`, `reviewer`, `sandbox` and `network` are what was picked for it, in
the words its CLI takes, and absent where nothing was. A list without
`cliSettings: true` was written while Luna had labels and values of its own:
each chat is carried over as it is read (`carry_settings`), so that it starts
as it did and never with more. `Plan only` is `plan`, `Opus` is `opus`,
`auto-review` is the three Codex settings it stood for, `read-only-net` is
`read-only` with the network, and a mode left to the CLI is none picked. What
says nothing becomes `default`, or `on-request` with `read-only`. The 0.19
import goes through the same function. An older Luna that opens a carried list
does not know the CLI's words and starts those chats in `default`, or in
`on-request` with `read-only`.

**Import.** With no list, or one whose import failed and was left empty
(`import_retryable`: `imported.ok` false and no chats), `window_state`
answers with what 0.19's WebView window kept as well. That store is
`<profile>/EBWebView/Default/Local Storage/leveldb` (Windows only), and the
host reads it from these profiles alone (`import::sources`, `read_old`):

- The data dir's `webview` (paths.rs `webview_dir`), where every 0.6.32 to
  0.19 kept it, whatever the data dir was (an install folder Luna could not
  write to has `LOCALAPPDATA\rm-luna` for one, and that is where its store is).
  Where this store is there at all, it is the one: with a list, with none,
  or with one that does not read. A portable exe in a folder it cannot
  write to has `LOCALAPPDATA\rm-luna` for its data dir (paths.rs `data_dir`)
  and shares that data dir with any release install that also uses it.
- Only where it is surely not there (the profile, or a folder on the way
  down, not found), `LOCALAPPDATA\rm.luna` (Tauri's `app_local_data_dir`,
  0.6.31). It holds a list only for a Luna last started on 0.6.31: the
  WebView window of 0.6.32 to 0.19 moved that store into the data dir of
  whichever copy started first, installed or portable, and removed the
  folder; nothing moves it now, so the import reads it where it is, for any
  copy, as 0.19 did. The test build reads only its own (`rm.luna.test`), so
  in practice none.

A list is imported from 0.6.31 or later only: nothing reads where an older
Luna kept one. Someone on an older version installs Luna 0.31.0 over it
with its installer and starts it once, which imports the list, then
updates; a release from 0.6.32 to 0.19 on the way would leave an empty
store in the data dir, which then wins.

A folder from the profile down to `leveldb` that cannot be looked at (any
error but not found), is not a folder, or is a link or junction (any reparse
point, looked at without following it, which could lead to another profile,
another user's) is an error the import says, never taken for absent, so no
older store is read in its place. Which store it read and took is logged, by
path alone. None is moved, changed or removed: the host copies the files of
the store (all but `LOCK`; plain files only, no link) into a private folder
of its own, `<data>/window/import-<pid>-<hex>`, made with
`secret::private_dir`, and removes it after; one a run before left behind
(and the `<data>/import-0.19` of earlier builds) goes at the run's first
read, before anything is copied, and never while an import reads
(`import::clean_up`). The store itself is never opened: opening a LevelDB
recovers and writes, and a 0.19 window may still have it open and writing.
A copy is taken only if the store's files (name, size, time) were the same
before and after it, and one that changed, whose listing or copy failed (a
file the old window holds a moment), or that does not open or read, is
taken again, three times in all; the last failure is the one said. Only the
app's own origins are read (`http://tauri.localhost`,
`https://tauri.localhost`, `tauri://localhost`), never a dev server's, and
of those the first in that order that holds a `luna.chats`: Tauri 2 serves
the app on Windows from `http://tauri.localhost`, which every Luna on
Windows wrote to (none set `useHttpsScheme`). A fuller list of another
origin is an older one, not taken over it; where the lists' sizes
(`luna_window::chat_list_size`) differ, each is logged. Where the first's
list does not read, the import says why rather than take another's: the
origin is chosen from the keys alone (the first that holds a `luna.chats`
key at all), and only then is its value decoded, so a value that does not
decode (an encoding byte that is neither of the two below) is an error
for the import to say, never a reason to take another origin's list. With
no list, the first with any `luna.*` key. Chromium's layout is a key `_<origin>\0<key>` whose
key and value each start with an encoding byte (0 UTF-16LE, decoded lossily
so a cut surrogate costs one character, not the key; 1 Latin-1).
`import.rs` makes the state of `luna.chats` (zustand's `{ state, version }`,
version 2), `luna.panes`, `luna.sidebar`, `luna.newchat` (the last folder and
account) and `luna.delete`. What Settings keeps, `luna.notify`'s sound and
`luna.newchat`'s `worktree` and `tools` (how the dialog's boxes start), and
`luna.theme` (`system`, `light` or `dark`, the window's three), are not the
window's to keep: the import holds them with the list only until the host
has them (`WindowState::prefs_to_import`, written with it at once), and the window
hands them to the host (`import_window_prefs`, `import::OldPrefs`), a store
with no chat list (only its theme, say) included. The host writes into
`window.json` only the keys it does not hold yet and answers the
preferences as they then are, which the window takes unless Settings
changed them meanwhile, and the theme where it took it; only then do they
leave the list, which is written again. A host that could not write them,
or a quit before its answer, leaves them in the list for the next start to
hand over again. A choice made in 0.20 (any write of Settings' preferences
writes them all) is never written over, and an import tried again changes
nothing. The window's place is not imported (desktop/window_state.rs).

From 0.20.0, whose import ran already: its list kept the sound and the
boxes in the window's own file (`notify`, `newChat`), where Settings did
not look and the dialog did not read, and no theme. From a list whose
`imported.ok` is true they are read as `prefs_to_import`
(`import::prefs_kept_by_0_20_0`); its `notify`, which this build never
writes, has the host read 0.19's store again with it
(`luna_window::reads_old_prefs_again`, answered as `oldPrefs`, never as a
list to import), and what the store says, its theme among it, comes first.
Once the host has them the list is written without them, and the store is
not read again. Where the store is gone, the sound and the boxes still come
from the list; the theme does not.
Groups past V go to board V (their panes are not kept), and
cut fields (colors, handoff marks, account moves, Codex's hooks without
asking, splits) are let go. A row that is no chat or has no CLI or account,
a folder with no path (its chats with it) and a chat listed twice are left
out and counted (`Found::lost`, the tolerant reader's `Lost`): before the
window gets the list, the host copies `luna.chats` as it was to
`chats.kept-<secs>-<hex>.json` (`luna_window::import_lost`, `oldKept`), or,
failing that, answers `oldError` instead; the window imports what read and
names the copy in the same line as for its own file. A list whose state
holds no `folders` array is a failure, not an empty list. A list of a
version before 2 (`import::OLDEST`, written from 0.3.0 on; a page of 0.3.0
or later migrated an older list to an empty one, so only an install last run
before 0.3.0 has one, and v0.1.0's says none, 0) is not imported
as an empty one either: the window logs its version and says in a line, OK
only, that the chat list from an older Luna could not be imported. Nothing
is written for it until OK, which records that the line was seen
(`imported.seen`, with `imported.older`) and writes nothing else of it: no
list is imported. Once the list is written (OK, or a change), `imported.older`
keeps the import from being tried again (`import_retryable`). An import
that reads is written at once, so the next start imports nothing. An import that fails (a store that cannot be looked at, does not
open, read or hold still, or is reached through a link; a list that does not
read) starts empty, logs why and shows a line
with **Retry** and OK, and is not written, so Retry and every later start try
again while the list stays empty; a change the person makes is written, and
still leaves it retryable while it has no chats. No store in the places
above (0.19 never ran there), or only ones with no `luna.chats` (a profile
that kept only its theme), is no list to import and says nothing; the
theme is still handed over.

**Sessions.** No timer runs while no chat can be looked at (the list not
come, the core not up, no chat on an account Luna lists): what makes one
lookable looks at once, and each round arms the next. Hidden to the tray
(`desktop::Shown`) the looks come as before for `HIDDEN_AFTER` (5 minutes),
then every `HIDDEN_EVERY` (one minute). A poll runs as soon as the window
is shown again. Every `EVERY` (4 s), and once the core is up, the chats with a
known account go to `sessions_meta` in one call, a round at a time: status
(`Status::of`), the CLI's title or else the opening
prompt, context, draft and held, session id, a worktree path the CLI made,
Codex's model. A chat with no live session rests; one with a session id and
a name it may still lose has its saved title looked up once (`saved_title`),
as has a live one its CLI has left nothing on disk for yet, which the core
answers with its lifecycle record's status alone.
A chat turning to waiting triggers a desktop notification (`Host::notify`), once per wait (`announced`: a chat leaves
it when a look says it is not waiting or its session exits; one kept as
waiting is announced already at start). Only This PC can send
`ui://notify`. For a guest wait the window builds the notice from its own
chat and a checked session poll. It takes the target name from `Targets`
and sends the notice through This PC's desktop host. The Windows worker
checks the desktop and source bindings before display. Each guest catalog
can issue one waiting toast per 30 seconds. Its chat name is limited to
80 characters with controls removed. A click rechecks registration on
activation and inbox delivery. Navigation uses the target and chat ID,
so a reconnect leaves the click usable. If the catalog or shared board
is loading, the shared board remembers one pending place across all
targets. Only the latest click replays after both reads succeed.
An answer is fenced (`Fence`): it is dropped whole if the core's
epoch changed since it was asked (the core replaced), and for a chat whose
session exited since; a call that fails, or does not answer in 20 s
(`POLL_TIMEOUT`), changes nothing and the next tick asks again. The host
gives the request up at the same time (`corelink::request_within`, its
pending entry removed), so a connection that stopped answering piles up no
threads behind the window's looks. A failed `list_accounts` is asked again
after 1 s, doubling to 30 s, until a list comes (one ask at a time), and
again when the core comes up with none: the looks need the accounts. An
accounts folder that is not there is no accounts; one that is there and
cannot be read is a failure, not an empty list (`accounts::list_in`). `pty://exit`
is taken by the pane whose spawn it is (`generation`), which rests the chat
and marks it ended; one of an older spawn is dropped; with no pane, the chat
rests. While the core is not up, every row and pane title shows `no core`
(`Status::NoCore`, shown, never kept) instead of the last status, and
Ctrl+Shift+W finds nothing. Nothing redraws when a round brings nothing new.

**Names for the core.** The core knows sessions by id only; the workspace
tells it every chat's name and board (`chat_names` `{ names, groups, given }`,
boards from 0, as the page's bridge sent them) for names and group filters
in `luna_session_list`, and which names a person chose (`given`,
`Chat::given_name`), the only ones that go into the log (`agents::label`): once the list is read, at every
change that alters a name or a board (a change that alters neither sends
nothing), and again to each new core. One the core did not take is sent at
the next change, or to the next core.

**Terminals.** The board makes a chat's `TermPane` the first time the chat
is shown, from `Workspace::spec_of` (the page's `startSession`: account path
from `list_accounts`, Claude Code's worktree by name), and keeps it while it
is shown and for the three chats shown last (`WARM`). A chat shown again
after its session ended gets a new one, which starts the session anew and
takes the keyboard (the board reconciles its terminals before it moves the
keyboard). The keyboard in a terminal the board no longer shows goes back to
the window (`Board::keep_keyboard`), a terminal just let go of included: a
board of four shows more than the warm three, and a key sent from a terminal
that is gone would start at the window's root, above the window's key
context, so none of the window's keys (Ctrl+Tab among them) would work until
something else took the keyboard. A peek left with no chat to hold up (its
pane emptied) gives it back the same way, and so does a name's input as
Enter or Esc lets it go (`Renaming::give_back`). Every start and restart of
a terminal asks `spec_of` again, so a session id, account, folder or flag
that came or changed since the terminal was made is the one resumed: a
terminal made before the first look would otherwise start a new conversation
in a new core. In a new core (`NewEpoch`) only the shown terminals start
again: the warm ones are let go (`Board::drop_hidden`; `TermPane::shown`),
as the page's were. A chat whose account is not listed, or before the
accounts have come, says why instead of a terminal; a core being found or
replaced is the terminal's own wait.

**Peek and Esc** (`LunaWindow::escape`,
`Board::peek`). A peek that opens takes the keyboard to its frame
(`Board::peek_focus`), not its terminal, and Esc then closes it at once, for
a chat or a pane held up. A click in its terminal, or a key typed on the
frame (`TermPane::forward_key`: the terminal takes the keyboard and the key,
text included), gives the terminal the keyboard, and from then on Esc goes
to the CLI (to interrupt it, or to turn a prompt down): the window's Esc
propagates whenever a terminal has the keyboard. Shift+Esc closes the peek
whatever has it. The peek's strip says which holds now.

**Keys** (`keys.rs`) are bound in the root's key context, an ancestor of
every terminal's, so they work wherever the keyboard is; the terminal's own
(Ctrl+C, Ctrl+V) are deeper. A key that means nothing at the moment calls
`propagate` and goes on to the terminal: Ctrl+digit past the layout or the
list, Alt+digit with one pane or none seated there, Esc with no menu (the
title bar's, the status bar's, a pane's), rename or peek to close. The
title bar's Menu takes Esc first wherever the keyboard is: the root closes it
as Esc's action (its own, a panel's or a dialog's Close) passes down to what
has the keyboard (`LunaWindow::menu_first`), and nothing else closes on that
press. A click on the title bar takes the keyboard to the window; with a
panel up, the window's Esc then asks the panel to close, as its own does. Alt+1-4 toggles the peek of the chat seated in
that pane (`WindowState::toggle_peek`). Ctrl+= and Ctrl++, Ctrl+- and
Ctrl+0 step the window's scale or put it back (`scale.rs`); the terminal's
encoder sends nothing for them (a test in `term/keys.rs` holds it), so they
take nothing from a CLI. Claude Code 2.1.325 binds `ctrl+-` to undo
besides `ctrl+_`, which a terminal can only deliver as 0x1f: this one sends
0x1f for Ctrl+_ (Ctrl+Shift+-) only, so undo stays there. Neither Claude
Code 2.1.325's keybindings nor Codex's TUI keymap (`codex-rs/tui`) bind
Alt+digit, Ctrl+= or Ctrl+0; Codex's 0x1f is its Ctrl+/.

Ctrl+1-4, Ctrl+Shift+1-4 and Alt+1-4 go by the physical key, as the page's `e.code`
did. gpui on Windows names a key by the character the layout gives it
(vendor/gpui_platform_windows events.rs `parse_normal_key`, `MapVirtualKeyW`),
and with Shift by its shifted character, the Shift dropped: the digit row's
first key is `ctrl-1` on US QWERTY and `ctrl-&` on French AZERTY, Ctrl+Shift
on it `ctrl-!` (which the binding `ctrl-shift-1` never matched) and
`ctrl-1` respectively, and the keypad's 1 is `ctrl-1`. So on Windows the
window intercepts keystrokes before the bindings (`watch_digit_row`,
`cx.intercept_keystrokes`, for focus inside the main window only): a Ctrl
keystroke is that digit, with Shift a layout, where VK_1-VK_4 or
VK_NUMPAD1-4 is down (`GetKeyState`, in step with the window's messages)
and the keystroke is named as the layout names that key in the state Shift
is in (`key_names`: `MapVirtualKeyExW` and `ToUnicodeEx` on the window
thread's layout, the keyboard's state left alone, with Caps Lock on and off;
a keypad digit is its digit). gpui's keystroke carries no key code (the
modifiers, the name and the typed character, which Ctrl drops), and a digit
merely held is not the key pressed: Ctrl+/ typed while 1 is down is the
terminal's. Shift decides which name counts: on Canadian French the row's 3
is `/` with Shift and the keypad's Divide is `/` without, so Ctrl+Divide
with 3 held is the terminal's (0x1f) and Shift+3 is the layout's. What no
event can settle is Ctrl+Shift+Divide with 3 and Shift both down: it reads
as Ctrl+Shift+3. One
that means nothing goes on to the bindings and the terminal. No gpui patch. The bindings stay for macOS, Linux
and the tests. Seen in the code of gpui_platform_windows 0.3.0 and Win32's
documentation, not yet on a machine with an AZERTY layout.

**Seams** (`workspace::Seams`) are where the next slices plug in: `new_chat`
(the New chat button, Ctrl+N), `quick_chat` (Ctrl+Shift+N) and
`delete_chat` (a row's Delete, with the delete dialog's "stop or keep its
helpers"), which then call `Workspace::add_chat` and `remove_chat`. Unset,
they log and do nothing. The tray's awake dot (`tray_awake`) needs the
power state, not the chats: it is the status bar's.

## The status bar and the orphan line

`status/` contains a model, `Vitals` (`vitals.rs`, in `Models`), and
two views over it, `StatusBar` (`bar.rs`, cached at 24 px, the last row of the
window) and `OrphanLine` (`orphan.rs`, a row above it that is nothing at all
while there is no orphan). Their fills are the palette's status fills with
black text; a count with nothing in it is a plain sunken reading.

| Surface | From the host | Does |
| --- | --- | --- |
| Target and limits | Focused models and each target's `Vitals` | The bar names the focused target when several are present. Account tooltips include the target. |
| Chat counts | `Workspace::shown_status`, using the core's session lifecycle where available | Dots count working, waiting, idle, and background chats, each drawn by `kit::count_dot` in the color `kit::status_fill` gives that status everywhere. Waiting and Ctrl+Shift+W use the same list of waiting chats across connected targets in sidebar order, including when the focused target is offline. A chat at rest whose report asks something (`Live::question`) is shown waiting; one that works on keeps its state, and the **questions** pill (`Workspace::questions`) counts what such chats ask, which Ctrl+Shift+W goes to as well. |
| Helper pills | `Workspace::helper_counts` over the core's helper list | The working pill opens the helpers popover for every chat. The waiting pill appears for pending questions and permissions and opens the Waiting tab. `kit::helper_pills` draws the two faces for the status bar and pane headers. |
| Accounts | `list_accounts`, `account_limits` and `codex_limits`, and the Accounts window's refreshes (`Vitals::took_limits`). `agent_blocked_accounts` is read each round. The Accounts switch supplies its answer immediately and supersedes a pending poll. | Each provider gel holds the name, status dot and fullest reported limit. The bounded name uses an ellipsis. GPUI tooltips show every reported window as text lines. A width budget keeps whole pills in the bar and puts the remainder in a scrollable **+N** popover. |
| Luna update | `update_check` once at start, `update://progress`, `update_download`, `update_install { generation, reason, anyway, core }`, `stop_all_sessions { core, confirmed }`, `update_called_off` | the chip and its confirmation, the bar's own panel, which the Settings' Update... opens too |
| CLIs | `cli_status` at start and `cli://status` | a chip per provider while its update pass downloads (loud while it is the first) or has failed (a click runs `cli_update_now`) |
| Power | `power_state` each time the core comes up, `power://state`, `set_keep_awake`, `arm_power_off`, `disarm_power_off`; `tray_awake` goes out | the chip, its panel, the countdown's Cancel (Retry after one that failed); "power: no core" while the core is out of reach |
| Orphans | `orphan_sessions { known }` every 30 s while the core is up (the timer runs only then) and the chat list has been read, on a change of the chat list and when the core comes up, one look at a time and given up after 20 s; none while the window is hidden to the tray, one as it is shown again; `kill_orphan { id, start }`, `orphan_live { id, start }`, and `attach` on an adopted pane's first ensure | "N orphan sessions" with Show and Kill all; Show lists each (title, folder, CLI, status, pid) with Adopt and Kill; a kill asks once before it kills, and kills only the sessions it asked about |

The commands are in `status::cmd` and the events in `status::event`
(`power://state`, taken as a `LATEST` event, and `cli://status`), beside the
desktop's: `Mailbox` takes them (`event::wants`), and luna_lib's dispatch test
holds `status::cmd::CALLED` to what native.rs answers. `account_limits`,
`codex_limits`, `cli_status` and `cli_update_now` go to the board's core.
The limits calls check the receiving core's account path and run the
provider's `fetch_limits` off the connection thread.

The status bar puts whole accounts under **+N** as space runs out. The
helper pills keep their full labels. A long power label can shrink with an
ellipsis and its full text on hover. The mockup's error count has no
workspace-wide chat status to read. A pane shows its own launch or exit
error. The mockup's Background pill is labeled **N helpers** in the window
and counts helpers with a running turn. The bar adds a fourth chat count
for background jobs that keep running after a chat's turn ends. With zero
accounts the bar shows no account control. Both themes use the dark inset
meter track from the mockup.
Pane headers label their helper pill **N working** because they have no chat
counts beside it.
The GPUI tooltip lists all reported windows with a two-unit countdown and
local weekday and time. The pill uses one unit.

**Nothing ticks.** The bar redraws when what it shows changed (the model
notifies only then), and the one clock is the power countdown's: while
`countdownEndsAtMs` is set, a task wakes once a second and redraws; it is
dropped as the countdown ends or is canceled. Everything else is an event or
a slow poll that draws only if its answer differs: the accounts on the
page's own cadence (`usage::Cadence`: a minute between rounds, a rung of
30, 60, 120, 300, 600, 900 seconds after a round where an account has no
numbers, three minutes after a 429, never less than the endpoint's word; one
account at a time, 3 s apart; the first round when the accounts are listed),
the orphans every 30 s, the update once at start (a failed startup check is
quiet; a check the person asks for, by the chip of a failure, is not). The
"resets in" words are as old as the last answer: they are brought up to date
with each round, and redrawn only when a label changed; a round whose only
news is the time the numbers were taken redraws nothing (that time still goes
to the core). A test holds the bar to no redraw through an hour of this.

**The power rule is the core's, and only the newest word counts.** The core
numbers each state it sends (`PowerState::revision`, from 1 in each core
run); the model keeps the number of the state it shows and takes a state, an
event or an answer, only from the core up now and only if its number is not
lower: a reply that comes late cannot put back a countdown a newer state
canceled. An answer is taken only if it was asked in the same core epoch,
and so is the failure of a Cancel. An event carries no epoch of its own, and
its numbers begin again with a new core, so the reader of the core's line
(`corelink::hold`) stamps each `power://state` with the link revision of
the `up` that began its connection (`status::event::stamp`, key `core`): the
model drops an event stamped with another core's, and the inbox's one
waiting copy (`event::LATEST`) is replaced by the later by (core, revision),
so an old core's state 50 neither outlives nor outranks the new core's 1. While
the core is not up the rule is not known: the chip says `power: no core`,
no countdown is shown or ticks, and the panel does not open; the core is
asked again (`power_state`) as it comes back. A Cancel (`disarm_power_off`)
that fails is kept (`Vitals::cancel_failed`): the chip says `cancel failed`
and its button is Retry, until a state without a rule comes.

**What Kill all kills.** Its first click keeps the sessions shown (each id
with its start, `{ generation, core }`: the session's generation and the
random mark of the core that gave it, `pty::core_nonce`, new in every core run;
generations count from the core's start time, so the mark keeps a core after
a clock set back from naming another session the same) under a number of its
own; a look that finds another set, Keep, or a new core closes the question.
The second click looks again (`orphan_sessions` with the chats known now, one
look at a time: a look under way is let go of, its answer not taken, and none
starts beside the recheck, the schedule's waiting until it is done) and kills
only if the question it was asked for, by its number, still stands and the
same sessions are there, each by `kill_orphan { id, start }`, leaving out one
whose id a chat took meanwhile and one the core gave no start for; otherwise
it shows what it found and asks again, and a look that fails kills nothing.
The host's request is given up after the same 20 seconds as the window's wait
(`corelink::request_within`), so a core that stopped answering leaves no
thread waiting. The core cannot tell a chat's session from an orphan, so the
window makes that check; `kill_orphan` ends the session under the id only
while it is that start in this core, checked under the session's spawn gate,
so another start of the id, or any start another core gave, is left running
(pty/control.rs). No pid is compared: pids are reused. Nor is one signaled
once its process may be reaped: off Windows `shut_down` checks the CLI and
signals it (the tree walk, then the killer's signal by pid) as one step under
the child's lock, through which every reap of it goes, so a CLI found
unreaped keeps its pid until both are sent, and one reaped already is left to
the session's job (`end_leftovers`); on Windows the session holds the process
handle, so its pid is not reused while it is killed. The tree kill and the
killer signaled a pid that may have been reaped from before 0.20.1.

**A row's Kill and Adopt.** A row's Kill asks in the row, one question at a
time (it ends Kill all's, and Kill all's ends it); a look that finds that
session gone or under another start closes it. The yes kills that session
alone, `kill_orphan { id, start }`, unless a chat has its id by then; a row
with no start is not killed. Adopt is offered only for a row with a start
that runs on an account Luna lists, matched by path
(`Workspace::orphan_account`; `same_path` folds case and slashes on Windows
alone, so off Windows `Work` and `work` stay two accounts). Its click asks the
core first whether that start still runs (`orphan_live`); only on yes, from
the same core, is a chat listed (`Workspace::adopt_orphan`,
dialogs/create.rs), under the session's own id, in the folder a Claude Code
worktree was made in (the session's folder is its CLI's own word where it
has one, a worktree either CLI made for it included: Claude Code's registry,
the last `turn_context` of a Codex rollout, which a thread resumed in another
checkout has moved from its first line's; a Codex worktree's
folder, in the account's, is not offered to the new-chat dialog), on that
account, on the board on screen, seated, with the CLI's session id from the
look for a later resume. Its settings are what the core's agent registry says
the session was started with, its Luna tools included (`OrphanModes`; a
start records the tools only once what gives them is there, Claude Code's
MCP config written or the hub's address known, pty/start.rs `delivered`);
with no word from it, the stock model, no effort and the most guarded modes
(Ask; on-request, read-only). They matter only if its CLI starts again. A
session gone, a core replaced or an answer that fails lists nothing, and a
notice says why. The chat is saved with that start (`Chat::adopt`), so a
window started again before its pane's first start has answered still holds
it, and that first start carries it (`attach` in the ensure's arguments): the
core's `spawn` attaches, under the chat's gate, to that start alone, backlog
and modes included, launching nothing and minting no token, and where it is
gone since the yes, or another start of the id runs, starts nothing and
refuses with `ADOPTED_GONE`. A refused attach ends the attempt: the pane says
why, takes no look for its CLI and starts nothing again by itself, not for a
core come up or replaced either (`TermPane::adopt_gone`); the chat rests and
is marked ended (`Workspace::adopt_refused`), so the pane that shows it next
is a new one, and that start, the person's, is any chat's. An answered start
clears `Chat::adopt` (`start_answered`). The lifecycle record (ADR-0031) is keyed by the id, so the chat
has it at once. A row being killed or adopted is off the line from the click
until that answers, and after it until a look asked after the answer has
spoken (`held`, each with the number of the last look asked by then), whatever
look finds it meanwhile (the schedule's, the one a new chat sets off, a Kill
all's recheck): looks answer in the order asked, so one asked before a kill
was done, which may still find its session, puts no row back. A sign-in
session, run in the account folder itself, is not an orphan
(`orphan_sessions`).

**The accounts' room.** The window's width less the other fields' (worked
out from their text at Cascadia Mono's cell) is what the accounts get; they
give detail up a step at a time, together (`usage::Fit`): first the
countdowns, then the meters, then all but each account's fullest window; what
still does not fit is cut off at the field's edge.

**The usage goes to the core too.** `luna_account_list` gives agents each
account's usage as the person sees it: the model sends it (`account_usage`,
the page's bridge) when it changes and again for a new core, since the core
asks no usage endpoint of its own. The Accounts window's own readings (as it
opens, its Refresh, a sign-in's end) are handed to the model
(`Vitals::took_limits`) and taken as a round's answer, so the bar and the
core have them at once, not at the next round. A round whose numbers were
taken before the ones held (a slow Refresh that fell back on its cache) moves
only the identity (`Usage::apply`), and each send carries the window run's
name and number (`sender`, `seq`), the core keeping the newest. It takes them
one at a time on a thread beside the keystrokes (coreproc.rs `InTurn`), since
listing the accounts may wait for their folders and the settings. Of those sent
meanwhile only the newest waits; the others are answered and dropped, as each
send holds every account. A send whose connection has ended by
then changes nothing, nor does what it says of an account deleted since. An account
just made has nothing kept of one that had its path (`Vitals::forget_usage`),
and each path has a generation, moved on when an account goes from it or is
made at it (`usage_gen`): an answer asked under an older one, the poll's or
the Accounts window's, is dropped (`take_usage`), and the Accounts window
neither shows it nor ends a Refresh asked since with it. An account that
comes into the list while the window runs, or is made again, is sent as
`made`, so the core keeps nothing of a reading held under its name.

**The update.** One state (`updates.rs` `Update`): idle, available,
downloading (`got`, `total`), stopping, installing, unsaved, failed. The yes
of the confirmation (`Vitals::install`, not taken while a check is under
way, whose answer could put another offer up) downloads the installer; where
the `coreFingerprint` in the downloaded installer's verified signature is not
the running core's the sessions are stopped (one the confirmation did not
name has the panel ask again first) (`stop_all_sessions`, shown as "stopping sessions"; the chip opens
the panel, whose Call off drops the wait, `Vitals::call_off_stop`, and a
stop not answered in `STOP_LIMIT`, 60 s, calls the update off by itself,
the chip saying why). From before the stop the workspace is frozen
(`Workspace::freeze`): the person's changes are refused (a click on a pane,
which would change the chat written as the active one, included) and a
notice says why, and so is a notice's Retry, which would read the list
again over it. So are the dialogs' (`Workspace::unfrozen`, asked before
anything goes to the host): a new or quick chat, a chat's delete, a helper
opened as a chat and an account's rename (`rename_account_on_host`) are
refused with the reason, and the workspace's own `add_chat`, `list_chat`,
`place_chat` and the remembered folders do nothing while
frozen. A rename, a chat's delete, or a helper's opening let through before
the freeze (`Workspace::admit`) can still finish. The chats follow a renamed
account, and a helper's row is taken off again where the core gave the
opening up (`unlist_promoted`). The list's last write waits for the first
7.5 s of an opening's tries only (`SETTLE_HELD`), the row listed and
unseated meanwhile.
Once the sessions are stopped, or kept for the
same core, the list's last write is made (`Workspace::save_for_install`):
it waits for that work, for a round of looks under way and its saved
titles, no new round starting meanwhile (`settle`, at most `SETTLE_LIMIT`,
25 s, past which the install is refused as unsaved); the window's place
still waiting out its half second is handed to the host and later moves
are held back (`desktop::seal_places`); the preferences, the theme and the
library's draft go as they change. The list
is then written by the quit's rule (`flush_window_state`: the `seq` the
host says it wrote must be the latest sent, or it is flushed again), and
from the host's yes nothing more is sent (`sealed`): what the core's looks
change after it (a status, a session id, a worktree, a title) shows at
once but is kept in memory only, so no write comes after the host's
drain. From the stop (or the choice to keep the sessions) until the
installer starts, the update holds the core (`Vitals::core_held`): the
banner's Restart is not shown, the Settings' is disabled and
`Models::restart_core` asks nothing; a call off or a failure lets it go.
Everything the update does is held to the confirmation as it was drawn
(`Confirmation`, kept from the click: the core, `desktop::CoreId`, and the
sessions on its board by id, None while the board is not known, when the
panel promises nothing and offers no install). The panel names the
sessions it would stop (`power::stopping`, the active ones first, as the
page's LiveSessions did), none where they keep running. The stop names both
(`stop_all_sessions { core, confirmed }`, `confirmed` the sessions the
person agreed to stop: none where the panel said they keep running or none
runs, else the ones it counted); the window asks it only where it sees no
other core up and no session on the board the panel did not count, else
the update fails with the offer kept and the panel is drawn again. The
host sends the stop to the core named alone, and the core refuses one
that would end a session or a helper's turn not confirmed, once its start
gate is closed and the launches under way sealed off, before it stops any
(pty/control.rs `stopped_for_update`, `UNCONFIRMED`), calling the update
off. The installer starts only under that core: the one the stop's answer
names (`{ stopped, core }`), or the confirmed one when the sessions are
kept. The core is told by its process, not by the window's epoch, so the
same core found again after it let the window go (corelink.rs `rejoin`)
is still it; another one, a restart or a crash and a new start meanwhile,
calls the update off with "Luna's core changed while the update was
getting ready; check again" (`desktop::CORE_CHANGED`), and the next click
checks again.
The window names that core in `update_install { generation, reason,
anyway, core }` once the list is written, whatever its own view of the
link says by then (which lags: `starting` still, say, for the core the
stop waited for), and leaves the check to the host; with no core to name
it refuses itself.
Its host holds the core from there (corelink.rs `hold_for_install`): no
`core_restart` is admitted, and no way back
(`rejoin`) to another core is taken, until the setup has started or the
install is off; a way back refused so waits for the install to be off,
the link `starting` meanwhile. It drains every writer in one pass (the
chat list, the theme, the place, the preferences, the draft: native.rs
`flush_for_install`), or refuses with `unsaved: `; then the setup is
checked again (`updater::install`), and last, right before
`ShellExecuteExW`, the core it is connected to must be `core` and no
restart admitted before the hold may be under way (`CoreHold::check`),
else it refuses with `CORE_CHANGED` too: the window's view of the link
lags, and a restart it asked during the download can still be running on
the host. That check keeps the hold's lock until the setup has started
(`corelink::Checked`): no connection is made current and no restart is
admitted in between.
The host's side of the stop (corelink.rs `stop_all_sessions`) sends it
only down a connection to the core it names, waiting for a core still
starting, and refuses any other with `CORE_CHANGED` before asking; it
hands the core `confirmed` alone, and answers with the core of the
connection the stop went down; where that connection ends
before the answer, so that whether the sessions were stopped is unknown,
it asks again once the window is back with the same core, within
`STOP_LIMIT`. Neither that ask nor the first goes out once the update was
called off since the stop began (`update_called_off`): the call off and
each ask's admission take one lock, so a stop is queued before the call
off or not at all. Luna ends as the install starts.
A list the window could not get written, or an answer beginning `unsaved: `
(what the host holds could not be written first, desktop-services.md), opens
the bar's panel with the reason and three buttons, the list still frozen:
Retry and Install anyway (`anyway: true`) go through it all again, the core
up now looked at anew for whether the sessions must stop; Cancel, when the
sessions were stopped for it, calls the update off (`update_called_off`) so
that the core thaws the chats, starts again each pane the stop asked to end
(`TermPane::start_over`, resumed or reattached as after a core restart),
whether its exit has come or not, since the stop can return before the exits
do, and the exit of the old session that comes late is told from the new
one's by its generation (`TermPane::on_exit`), thaws the list and puts the release back on offer. Any other
failure does the same and leaves an "update failed" chip whose click offers
the install again, except a refusal because another offer is up now
(`desktop::OFFER_CHANGED`), after which the click checks again. Thawed, the
list is written as memory has it, and a place held back is kept. The tests
hold each of these paths, the download and the stop included.

The working helper pill uses `Workspace::seams.helpers` to open the helpers
popover for every chat through `DialogLayer`. Every install goes
through the bar's update panel and `Vitals::install`, so each one freezes
the list, stops the sessions for another core and has the write confirmed
before the installer starts. The Settings Updates section shows the bar's
`Update` as it stands, its Check is `Vitals::check`, and its Update... (or
Choose... for an install refused as unsaved) closes the settings panel and
opens the bar's panel (`Vitals::open_update`): one confirmation.

**The power panel** (`bar.rs`): the keep-awake switch, with what it holds
for (`power::KEEP_AWAKE_NOTE`: a session active as the core counts it,
`SessionLife::busy`, waiting for an answer included), the actions offered
(restart on Windows only), how long quiet (1, 2, 5, 10, 30 minutes), whether
agents start nothing new meanwhile (drain), Arm and Disarm, who holds the PC
and who the armed rule waits on, each with what it is doing
(`SessionActivity::doing`: asking is active, ADR-0031, and reads "waiting for
you"); sessions stopped on a usage limit or another error are listed apart, as
counted as done. The chip reads "awake · N" while held,
"<action> when done" while armed (with "· draining" and "· N waiting for
you"), and "<action> in Ns" with a Cancel while counting down. The tray's
awake dot (`tray_awake { status }`) is told when the hold's word changes
(`awake · 2`, `power::awake`; who holds the PC is the chip's panel's to
say), and the plain icon once at start.

## The terminal pane

`term/` is one CLI session's terminal: `TermPane`, a view over a grid and a
parser of alacritty_terminal 0.26 (Apache-2.0; its own PTY and event loop are
not used, the session's PTY is the core's). It was measured in the GPUI spike
before it came here; no Zed crate but gpui is used, read or copied.

**Threads and locks.** The `Term` sits behind alacritty's `FairMutex`, shared
by two threads:

- The pane's parser thread (`parser.rs`) parses the session's output into it,
  at most `PARSE_CHUNK` (4 KiB) per hold of the lock, letting go between
  chunks. Once it has parsed it wakes the pane, once until the pane has taken
  the wake (an atomic flag), through a channel to a task of the pane's on the
  window's thread, never through the inbox.
- The window's thread takes the lock once a frame, in the element's prepaint
  (`element.rs`): to resize the grid to the cells that fit and to copy the
  viewport out with its colors resolved; everything after works on the copy.
  It takes it for a wake too, to compare the viewport with the last frame's
  copy, but only while no frame is owed: a flood that changes the screen is
  compared once a frame. One that changes nothing owes none, and is compared
  for each wake.
  Input takes it briefly too (the mode, the selection, the scroll position).

So a burst costs a frame a wait of one chunk's parse at most, never the
parsing, and an idle session wakes nothing: the cursor is steady and nothing
else moves, so no timer runs and an idle pane draws no frame. Output of a chat
off the board (one kept warm, board.rs `WARM`) is parsed and asks for no frame
(`on_msgs`).

**What a frame costs.** One pane's output draws the whole board: gpui reuses no
cached view inside one that draws again, so a cache for each terminal would
never be used. Output that leaves the screen as it was (a window title a CLI
animates, the cursor hidden and shown again) asks for no frame: the pane
compares its grid with what it last drew (`Drawn::shows`). A link's target is
not in the grid's copy, so while Ctrl is held over the pane its output always
draws. In a frame, two
things keep the other panes cheap. Each row keeps the glyphs
and shapes it was drawn with (`element.rs` `Drawn`), so only rows whose cells
changed are shaped again. And the grid's fills are painted as one layer and its
glyphs as another: outside a layer, gpui places every glyph by what it
overlaps, which was half of a frame's time. Curves and diagonals stay outside:
gpui takes the paths of a layer for apart and blends the edges of two that
touch twice.

**File links.** While Ctrl (Cmd on macOS) is held, prepaint looks for a file
reference under the pointer in the same grid snapshot it draws. It accepts
local `file:///` targets, including OSC 8 links, and displays the resolved
path separately from the label. The strip spells non-ASCII and control characters with
escapes. It wraps to the pane width and a modified wheel scroll reveals
any additional lines. Plain references can span fully visible wrapped rows
and include a line and column. Once the grid reaches its history limit,
the oldest retained row is treated as potentially clipped even after a
resize. The pane captures the launch folder or the worktree
already known when it asks for the session. That folder anchors relative
paths regardless of a later `cd`. Parent traversal is refused. Paths follow
the rules of the machine that holds the file: `links.rs` takes them apart
itself, since `std::path` knows only the rules of the machine that runs the
window. In an environment's pane `C:\a.txt` is a file name and `/a.txt` a
path, on Windows too.

Hover reads only the terminal grid. A modified click has to reach the same
target on press and release. The terminal opens the window's single
`viewer::Viewer` over the board, keeping its keyboard focus until the
viewer is clicked. The sidebar, title bar and status bar remain outside
the overlay. Escape and the close button dismiss it. Closing it restores
the focus the viewer took, or the window's focus if the previous control
has since left the board.

For a file on This PC the viewer's `read_text_file` call is local to the
window process. It reads from the checked file handle, up to 2 MiB, and
returns text, line count, byte size, UTC modification time and encoding. It strips a
UTF-8 BOM, decodes UTF-16 LE or BE when marked with a BOM, and uses
Windows-1252 for other bytes that fail UTF-8. Each new click replaces the
outstanding request. A refusal goes into the panel's body. The
[threat model](../security/threat-model.md#b2-window-process-to-core-process-the-cores-endpoint-endpoint-ipcrs-and-the-windows-own-commands-nativers)
describes the path restrictions.

Source uses GPUI's read-only editor with line numbers, soft wrap, selection,
and Find with previous and next matches. Find switches rendered Markdown
to Source. A line reference opens Source and marks the requested line, or
the last line if the reference is past it. Markdown uses GPUI Base's text
renderer with raw HTML and image loading disabled. A left click resolves
a local link relative to the file's directory, normalizes parent segments
within the filesystem root, and ignores a URL fragment. Other destinations
receive an in-panel message. Hover shows the resolved path or refusal.

While it shows a successful read, the viewer checks the admitted file name
in the parent handle retained by that read every two seconds. A changed or
unavailable file gets a Reload prompt while the viewer keeps its snapshot.
Reload repeats the path admission on the explicit click. The snapshot stays
until there is text to show in its place: a Reload that fails says why under
it and is offered again.

The check belongs to the link the file was read on. Once that is gone (the
core restarted, an environment's link dropped or its environment stopped),
the check ends and the same prompt says that later changes do not show.
Reload, links in the text, Copy path and the open actions take the link the
same target has at the click (`host.rs` `Attachment::present`), never
another target's.

For a file of an environment, `NativeHost::read_text_file` asks that
environment's core instead (`read_guest_text_file`,
`corecmd/guest_file.rs`), on the link it has at the click. The core uses
the same reader with the same limits and holds nothing open between
questions: the check every two seconds is `guest_text_file_modified`, which
walks to the file again and answers its modification time, or null once the
viewer could not read it. A check that fails for another reason (a slow or
busy core) says nothing about the file and is asked again, after twice as
long each time up to about a minute. The core answers four of these calls at
once, one for a file's text and one for its time among them, and refuses
more: a file on a filesystem that stopped answering keeps its thread, and
asking again must not add to it. The window waits 15 seconds
for a file and 5 for a check, and checks the answer's fields and sizes
(`viewer.rs` `valid_guest_file`) before it shows any of it. A link in
rendered Markdown opens in the same environment. Open folder and Open in
editor are left out, and the host refuses both.

The Open folder button checks the named file's parent with the held directory walk
before passing that parent pathname to the desktop file manager.
The header shows Open in editor even when the file cannot be previewed.
On Windows a blank General editor command uses System32's Notepad for
files on This PC. On macOS and Linux the action requires a saved command. The binary-file body
offers the same action next to Open folder, with Copy path as an extra
action beyond the mockup. A click sends only the path to the host. The host
reads the saved command and repeats the held walk through the regular file
before handing its pathname to the editor as the final argument (the
command is read by `editor.rs`, as for a chat's Ctrl+G). Startup
errors appear inline. See B2 in the [threat model](../security/threat-model.md).

The viewer uses the kit scrim without backdrop blur and a leading ellipsis
on the full path to keep its filename end visible. Source is plain
monospace. GPUI supports styling its native Markdown grid, with no row
striping hook. The full file is refused above the read cap.

**Background blocks.** The background pass joins same-color runs in
adjacent rows. Identical spans make one quad. Adjacent colors share a
square seam, and rounding is confined to the outer outline where it meets
the default background. The pass walks two rows of runs at a time and
checks the grid rows just beyond the viewport for continuation. It keeps
an edge square where no neighboring grid row is available. Selection,
block cursor overlays, and the alternate screen use square fills.

**Bounds.** Nothing the program writes makes the pane grow without limit
(`parser.rs` `Budget`): output held or queued for the parser past 16 MiB, and
replies to its queries waiting for the window's thread past 1 MiB, are
dropped, and once the parser has caught up the pane says so in a line of its
own (`[dropped N KB of output: the pane fell behind]`). An OSC payload is cut
at 64 KiB before the parser sees it (`OscCap`; the terminator still goes
through). A synchronized update (mode 2026) is drawn when it ends, at its
deadline (150 ms, alacritty's, kept as alacritty's own event loop keeps it:
the parser waits for the next chunk no longer than that), or once it has
buffered 256 KiB, so one left open never holds later output or the exit
notice, and its end is never megabytes parsed under one hold of the lock;
the pane's own notices and a backlog draw what live output left buffered
first, and leave nothing open for the live bytes after them. The parser's
messages reach the window's thread 64 at a time, the rest of its work going
between.

**The seam.** The pane hands the host an `OutputSink` (`Host::route_output`)
when it starts its session; luna_lib feeds it each `pty://output` chunk on the
thread that reads the core's line (native.rs `Outputs`), with the chunk's
`offset` where the core sends one (its text's place in all the session has
sent, [pty and launch](pty-and-launch.md#scrollback-and-terminal-state)),
and the sink queues it for the parser. A pane that goes takes its route back
(`Host::unroute_output`) by the sink's identity, so a later pane of the
session keeps its own; a chunk already on its way finds the sink refusing
it.

**The session.** `SessionSpec` names the session, its CLI and how it starts:
`ensure_claude_session` or `ensure_codex_session`. Starting a session that
already runs reattaches to it. The pane goes through
`Phase`s:

- `Waiting` while the core is not up: a strip over the grid says the pane
  waits for the core (being found, being replaced, or to run again), in the
  banner's waiting color, never as a failure.
- `Starting` once it is up: the sink holds the output that comes from here,
  and the start is asked. An answer to a start asked before the last is
  dropped; a failure while the core went away goes back to waiting; any other
  failure appears in the pane.
- `Live(generation)`: a fresh session (no backlog, ending at offset 0) gets
  the held output and its first size. On reattach, the parser replays the
  backlog quietly into a fresh terminal. Each stretch of output (`parts`)
  ends at a reattach and is parsed at the PTY size recorded there. At
  every cut the parser clears the viewport in place, breaks any wrap into
  the discarded rows and transfers the primary grid to a clean terminal.
  It reflows only history to the next size, returning any rows a taller
  grid pulled into view to scrollback. The last transfer uses the pane's
  current dimensions under the terminal lock. This replaces the pane's
  history with up to 5,000 styled lines, subject to the CLI's own erases
  (including ED 3). The core's `alternate` pair seeds the starting screen
  and selects the final screen, with primary history underneath. Without
  that pair, only switches still in the backlog are known. With no switch
  either, a fullscreen Claude chat drops ambiguous frame history. Without
  `parts`, replay uses the current pane size and cannot reproduce earlier
  local clears. The parser restores the session's modes, and the pane
  asks for a repaint (**The repaint nudge**, below), whose first accepted
  size carries the reattach acknowledgment. Ending the session or binding
  a new relay drops that acknowledgment.
  A program that repaints the primary screen with ED 2 on both resizes
  can leave the first, shorter frame in history. Claude Code draws on
  the alternate screen. Codex's inline resize reflow purges history
  with ED 3 and redraws the transcript.
  From a core that numbers its output (`replay_at`), the answer carries
  the offset the backlog ends at (`backlogEnd`) and the modes as of there
  (`modes`). The output from that offset on goes after the modes exactly
  (`Parser::attach_at`): a chunk held before the answer or come after it is
  dropped where the backlog has it, cut where it crosses the backlog's end,
  and parsed live after that, so nothing shows twice, nothing is missed and
  a query in it is answered once. An escape sequence the backlog ends inside
  of (`unfinished_escape`) goes after the modes too, so its rest finds it
  whole. A chunk that starts past where the backlog ended means output was
  missed (the pane's bound, a chunk of an older start): the sink holds
  everything from there (`UiMsg::Gap`) and the pane starts over. From an
  older core (`replay`) the modes are asked for apart (`session_modes`) and
  the held output is dropped, since some of it is in the backlog already and
  the modes may be newer than the rest; the repaint draws the screen whole.
  **The repaint nudge** (`nudge_repaint`). The viewport is blank by now,
  and a CLI paints its whole screen only for a size that differs from the
  one it last saw. So the pane makes the PTY one row shorter and later
  gives it the size the pane is at then. Two sizes the CLI finds at once
  are no change to it, and the pane stays blank. Three things keep them
  apart:
  - While the nudge runs, its row less is the only size `Io` sends: a
    frame, a retry of a refused size and a dragged divider all wait. The
    nudge is a guard (`io::Nudge`) whose drop sends the pane's size. It
    is dropped at its end, with the pane, or for a newer nudge, which then
    holds instead. A session that stops ends it too, and one started again
    is told the size afresh.
  - The row less stands until the CLI erases its whole screen, at once or
    from the first row down (`EraseScan`), and 60 ms at least. On a Unix PTY
    every repaint for a new size seen of either CLI opened with such an
    erase, idle, at work, in a menu and in a dialog
    ([CLI compatibility](../cli-compatibility.md)), so by then the CLI has
    seen the row less and the full size is a change to it. Other output
    does not count: a chat at work writes small updates over a blank screen.
  - A CLI not seen to erase it for 5 s after that gets its row back all the
    same, once, and `luna.log` has a warning with the session's id: that
    pane may be blank until the CLI paints next.
  The row goes back after the 60 ms alone, with no warning, where an erase
  proves nothing: in a Windows console, which paints the whole screen itself
  at every size, in a sign-in pane, and while the CLI has let go of the
  terminal (bracketed paste off), as for Ctrl+G's editor, whose screen may
  rightly be empty. An editor that turns bracketed paste on itself, as Vim
  can, is waited for as a CLI is, for the 5 s at most.
  The nudge differs from the size the PTY is at, wherever it starts:
  - A pane attached before it was ever laid out, as the board builds the one
    it gives the keyboard, has no size to take a row from. The nudge waits,
    and the pane's first size goes a row less.
  - A PTY found a row short already (`Attached.parts`' last size; a window
    may have gone in the middle of a nudge) is made two rows shorter: the
    full size and then its old one, seen together, are no change either.
  - Another coordinator's line to the same session (`reconcile`) may have
    lost the row less, so a nudge it cuts starts again there, two rows
    shorter for the same reason.
  While it reattaches the pane says so (`Reattaching to the session...`) and
  takes no input, not even to encode a key, until the modes are parsed
  (bracketed paste above all); replies to the program's queries go
  meanwhile. Each completion (the modes, the parse, the bound) acts only for
  the start, the core's epoch and the phase it was made in, so a late one
  unlocks nothing; one that does not come within `REATTACH_WAIT` (15 s), the
  modes' error, or a gap starts the session over rather than take input
  with modes the pane does not know. Queries in a backlog are not answered
  again (the parser's quiet jobs); live ones are, by the pane: device
  attributes and modes (alacritty's replies), the colors from the pane's
  palette (OSC 4/10/11), the text area size, each sent with `reply: true` so
  the core does not count it as a person typing (pty/control.rs
  `write_session`, which takes it so only for one terminal answer whole).
  The cursor position query never reaches the pane: the core answers it.
  Light or dark is told by the convention of
  [mode 2031](https://contour-terminal.org/vt-extensions/color-palette-update-notifications/),
  which alacritty does not know, so the parser finds it in the output itself
  (`ThemeScan`). `CSI ? 996 n` is answered with `CSI ? 997 ; 1 n` (dark) or
  `; 2 n` (light), in its place among the other answers; inside a
  synchronized update (2026) at once, ahead of the others, which wait there
  until it is drawn. A program that
  turned mode 2031 on is sent the same, unasked, when the window's theme
  turns from one to the other, by the system or the theme button
  (`TermPane::follow_theme`). A change made while no pane was attached is
  not known to anyone, so a pane that attaches sends one report once the
  modes are in. The core keeps the mode for that (`pty/screen.rs`
  `KEPT_MODES`); with an older core the backlog's own word on it counts, if
  it still holds one. With the mode off nothing is sent: it would be typed
  into whatever reads the keys, such as an editor the CLI has opened. A
  change made then is not reported later. Claude Code on This PC under Windows
  gains nothing from a report, so the core is told light or dark as well
  (`Models::tell_theme`, [accounts](accounts.md)). A new start, and output the pane
  had to drop (it may have turned the mode off), count as off until the
  program asks again, whatever is still queued from before (`ThemeMode`).
- `Ended`: `pty://exit` with its own spawn's number (one heard before the
  start answered is kept for it), said in the pane as `[session exited]`.
  `pty://input-refused` is said in the pane as the page says it. The models
  hand both events to the panes of their session (`Models::panes`).

When the core goes away the pane waits, and when one is up again it starts
the session there afresh, on a clean grid (the page makes a new terminal).
The `core://state` events in between can be folded into the last one in the
inbox, so `CoreLink` keeps an epoch, as the page's core store does: each `up`
that is not the one taken last (another pid, a newer revision, or a state
other than `up` taken since) begins a new one, and a pane whose start was in
an older epoch starts over, whatever its phase. `pty://start-over` (the core
closed every session for a shutdown of the PC that was then taken back)
starts every pane over too, an ended one included, or once the core is up.

**Input.** Writes and resizes go only while the session runs (io.rs, as the
page's `ptySender`): `write_session` with the text, `resize_session` with the
cells and the grid's size in device pixels (`pixelWidth`, `pixelHeight`: the
cell's exact scaled size rounded, times the cells), sent again whenever either
changes, a scale change included. While a divider of the board is dragged
(`Io::hold`) a size goes at most every 80 ms (`HELD_GAP`, on the executor's
clock), and the one the pane settled at as the divider is let go: each size
makes the CLI paint its whole screen again. The core passes the pixels on to the PTY
(TIOCSWINSZ on Unix; ConPTY takes the cells). A size the host refused to hand
over (the core's line full for a moment) is not taken for sent, and goes
again 250 ms later. Input (keys, pastes, the IME, the mouse, focus) has a
gate of its own besides (`Io::set_typing`): shut while a reattach waits for
the modes, when replies already go. What is typed while a paste reads the
clipboard waits behind the paste, keys as keys, encoded by the modes the
program has as they go; pastes keep their order. At most 256 entries wait
(`QUEUE_MAX`): past that, input is dropped and said once
(`[input dropped: too much typed while a paste waits]`). A clipboard that
does not answer within 5 s (`CLIPBOARD_WAIT`) loses its paste, said in the
pane (`[paste dropped: the clipboard did not answer in 5 s]`), and what
waited behind it goes; its answer, if it comes later, is dropped. A write
redraws the terminal immediately if it clears a selection or an IME
composition, or returns the viewport to the bottom. Otherwise the
session's output drives the next draw. The terminal key context reserves
Tab and Shift+Tab for the same PTY input path as the other terminal keys.

- Keys (`keys.rs`): xterm's encoding, from its control-sequence reference: the
  modifier parameter on cursor, editing and function keys, SS3 under DECCKM,
  Ctrl and Alt characters, LNM. Alt with an arrow alone is the page's (Ctrl's
  sequence, so a word left or right; ESC b and ESC f on macOS). Printable keys
  are left to gpui's input handler, so they arrive as text (IME commits, dead
  keys, AltGr). A key the platform wants as text is left to it before any
  named key is looked at: AltGr comes as Ctrl+Alt, and AltGr+Space would be
  ESC NUL. Ctrl with a letter goes by gpui's key name, which on Windows is
  the virtual key's own letter (`MapVirtualKeyW` gives A-Z for VK_A-VK_Z in
  every layout), so Ctrl+C and Ctrl+V work on a Cyrillic layout as the page's
  physical-key match does. The keypad half of DECKPAM is in the encoder, but
  gpui 0.3.0 does not tell keypad keys from the main ones, so nothing
  reaches it. Ctrl+Backspace is BS to a Windows console, which ConPTY turns
  back into the key, and ESC DEL (Alt+Backspace) to a Unix program: a Docker
  environment, or a Linux or macOS host.
- The pane's own keys, as bindings in its key context: Ctrl+C copies a
  selection and clears it, and goes to the session as ^C without one;
  Ctrl+Shift+C and Ctrl+Insert copy; Ctrl+V, Ctrl+Shift+V and Shift+Insert
  paste; on macOS Cmd+C and Cmd+V as well. Shift+PageUp and Shift+PageDown
  page the scrollback.
- The IME through gpui's input handler, registered in paint: the composition
  is drawn underlined at the cursor and sent when committed; the candidate
  window goes to the cursor's cell, moved by the composition's width before
  the range; UTF-16 ranges never split a surrogate pair.
- The mouse (`mouse.rs`): modes 1000, 1002 and 1003, SGR (1006), UTF-8
  (1005) or X10. X10's coordinates are raw bytes and `write_session` takes
  text, so they stop at column and row 95, the last a byte of ASCII carries
  (xterm stops at 223); past it, a position is reported there. Each
  button is tracked on its own so overlapping presses release the right one;
  Shift bypasses them. Otherwise drag, double-click and triple-click select
  (simple, word, line). On the alternate screen such a selection copies each
  row as a line of its own, whatever the grid marks as wrapped (`copied.rs`):
  the CLIs place every row themselves, and ConPTY marks real line ends as
  wraps after a resize. A copy of several rows from a CLI that takes the
  mouse says in the pane's strip how a drag without Shift copies a wrapped
  line whole. Whether Ctrl+C belongs after it goes by the Copy on select the
  chat was started with, which its core's launch record holds
  (`copied::copies_on_select`). Where that is not known, the words hold either
  way: the setting left to the account, a value that could not be written, a
  core that does not say, or a Claude Code chat started under another setting
  than today's, since another chat's start may have rewritten the account's
  file since. A change made in the CLI's own settings is not seen. An editor
  opened from a CLI looks the same to the pane, so the words name the CLIs.
  The wheel scrolls the scrollback, reports buttons 64 and 65 to a program
  that takes the mouse, and sends arrows in the alternate screen with mode
  1007.
- Focus in and out (mode 1004) go as writes of their own, so the core tells
  them from keys; the focus follows the window's activation.

**Paste rules** (`paste.rs`), on what the host's clipboard holds
(`Desktop::read_clipboard`, read off the window's thread; it says files
before text before an image, and leaves out a file list it cannot type):

- Files (Explorer's copy): their paths, each quoted for the CLI on this OS
  (double quotes on Windows, POSIX single quotes elsewhere, bare when nothing
  needs quoting), space-separated, as a paste. A path that cannot be typed
  whole (not Unicode, a control character, a `"` on Windows, where POSIX's
  single quotes hold one) is left out, and so is the list it is in.
- Text: line ends as CR, every other control character but tab dropped, C0,
  DEL and C1 alike (ESC, ETX, DEL, which would act as Backspace, and U+009B,
  CSI's C1 form, among them), with
  bracketed paste (2004) off as well as on, so a paste can neither end itself
  early nor act as keys; with 2004 on, framed by CSI 200~ and 201~
  (alacritty 0.17.0 filters ESC and ETX the same way). No dialog asks first:
  both CLIs take bracketed pastes, as the page did.
- An image, or nothing the window reads (no text, no file): the CLI's own
  image-paste key, which reads the clipboard itself (Claude Code's Alt+V,
  Codex's Ctrl+V), as the page presses it. Whether an image is there is asked
  of the formats on offer (CF_DIB, CF_DIBV5, PNG; on macOS PNG and TIFF);
  none of it is read.
- Files dropped on the pane from outside the window are typed as pasted
  files. The drop is taken by position (`on_drag_move` and a mouse-up
  listener of the element's), not by gpui's `on_drop`: a drop from outside is
  no mouse input to gpui, so after a key press its hover test fails and
  `on_drop` would drop nothing.

A copy goes to the host's clipboard too (`write_clipboard_text`). In the
test build, with `LUNA_TEST_CLIPBOARD` naming a file, the host reads and
writes that file instead (native/desktop.rs `test_clip`), so a smoke run
never touches the clipboard of the person at the machine; an image or
nothing there reads as the text `[test clipboard: image key]`, since the
real key would have the CLI read the person's clipboard.

For an environment chat, the live output sink also recognizes a direct
OSC 52 clipboard write (`term/osc_copy.rs`). A successfully reported left
drag across cells or multiple-click release opens one 250 ms grant in
the focused pane of the active window. Luna infers selection from the
mouse reports because the CLI sends no selection state. A fresh Claude
Code Ctrl+C, or Codex Ctrl+C or Ctrl+O, can open another grant only after such a
release and before other local input. Pointer motion with no button held
is not such input. A button pressed or the wheel turned anywhere in the
window is, and so is motion with a button held since elsewhere: the element
listens for them in the capture phase, before the board's divider or
another pane takes them. Focus or attachment loss clears that evidence. Native
Shift selection uses the direct grid copy path.

The scanner follows the live stream across chunks, including OSC framing
before the gesture. Backlogs, held output and chunks straddling the
attach point advance framing with clipboard writes disabled. An escape
left open there must end before a new gesture can grant a write. A
clipboard request spends the grant even when its
payload is invalid. The scanner discards a malformed OSC through its
terminator and never treats embedded bytes as a fresh clipboard request.
The clipboard limit is 133,336 encoded bytes and 100,000 decoded UTF-8
bytes. The terminal parser retains its general 64 KiB OSC cap. The
clipboard path normalizes CRLF to LF, removes one trailing LF and rejects
other controls except tab and LF, along with bidi controls and the
specified invisible format and separator characters. Clipboard queries
receive no answer. Alacritty's OSC 52 handling remains disabled.

The worker obtains a fresh UI focus observation and checks the attachment
before opening the clipboard. After opening it on Windows, or obtaining the pasteboard on
macOS, a nonblocking guard checks revocation and expiry
immediately before clearing the old contents. Windows also checks the OS
foreground window. The UI observation must be younger than 25 ms at the
final check. A focus change between that observation and publication can
still race, as can OS scheduling after the last check. The worker never
waits for the UI with the Windows clipboard open.

Any guest process able to write the pane's PTY can substitute its own
text during the grant. The existing status strip shows the copied
character and line counts and up to 48 characters of the sanitized
first line. [Threat model R17](../security/threat-model.md#8-accepted-risks)

**Drawing** (`element.rs`): background quads merged per run of equal color;
box drawing and block elements (U+2500-259F) as geometry, from each
character's arms (`boxdraw.rs`), so lines meet and blocks tile at any scale;
each row shaped once with font runs only for bold and italic, every glyph
painted on its own cell in its own color. Truecolor, 256 colors, OSC 4/10/11,
bold, dim, italic, underline (single, double, curly, with its own color),
strikethrough, inverse, hidden, wide characters and combining marks. The
cursor is steady: a block, beam or underline, hollow when the pane is not
focused. Colors come from two palettes of the window's look (`colors.rs`),
Gruvbox's hard contrast light and dark (ADR-0036), every entry exactly one
of Gruvbox's and following its own terminal scheme (a test holds both),
every colored entry at 3:1 or better on its ground (Gruvbox's neutral red
is 3.0:1 on the dark one); the selection is the window's own (Gruvbox's
bg0 on its bg2).
The snapshot checks truecolor and xterm indexes 16–255 against the painted
cell background after dim and reverse video. When reverse video swaps in
a theme color as the foreground, the check can adjust that color too.
Foregrounds at or below 1.3:1 before dimming on the theme's ground (black
on the dark one is 1.25:1) use the theme's text color, with dimming applied
when requested. Otherwise the renderer blends toward black or white to meet
7:1 for ordinary text or 4.5:1 for dim text; on a mid-gray ground, where no
color reaches 7:1, it goes as far as the pole. A lookup table supplies sRGB luminance, and the snapshot
caches the last result. Selection and block cursor colors take precedence.
Concealed glyphs and decorations, block graphics, and equal resolved
foreground and background colors supplied by the CLI bypass the check.
Links are plain text.

**The test build**'s smoke runs drive the window through `LUNA_TEST_DRIVE`
(`drive.rs`: a file of lines the window acts on, read every 200 ms while it
is set, a line once its newline is written): keys dispatched through gpui as
if pressed, since keys with modifiers cannot be posted to a window and
global input is off limits, and the board's moves (`row`, `put`, `swap`,
`unseat`, `toboard`) and `dump`, which writes the board's state into Luna's
log; the orphan line's buttons (`orphans show`, `orphans kill-all` then
`orphans kill` or `orphans keep`, and a listed row's `orphans adopt 2`,
`orphans kill 2` then `orphans kill-yes 2` or `orphans kill-keep`) are
pressed only once a frame has drawn them and while the line still would
(`status/orphan.rs` `press`), so a run cannot skip the question a kill asks,
nor press what is not on screen yet. These, the test clipboard and the
tray's test hook are compiled into the test build alone: both build scripts
set the `luna_test` cfg for `LUNA_FLAVOR=test`, and a release has none of
their code.

## Panels

The Environments panel (`environments/`) lists the environments and has a page
for each. `state.rs` maps what is known of one (`Seen`: the registry's row with
its last check, the state of Docker, the window's link, work under way and what
failed last) to what its page and its line in the list say (`Standing`: a
sentence, a hint, the reasons, one main button and the others). It draws and
asks nothing, and its table of states is tested by itself: a state the core
gains needs its sentence there. A state it does not know says that Luna could
not check the environment, never that all is well. The page has one **Update**:
`Environment::intent` picks the core's update or its recovery, and the core
picks the image or the core alone; the button sends the intent it was drawn
with, and the core refuses one that no longer fits. The state's own words from
the core go into the reasons wherever the sentence does not say the same. A
making that failed has no row, so it is listed as "not made" by its name: only
from a list that was read, and never once an environment had that name
(`Store::left_nothing`); Remove and Forget end it on both sides. `store.rs`
reads the list, the checks and the offers; Settings holds a second `Store`,
without the offers, for the trusted folders and CLI versions of each place.
`start.rs` starts one from any other screen, and `way_in` says what such a
screen offers for one that is not up: **Start** for a stopped one, **Open** for
one in trouble.

The panel submits environment operations through the native host. The
window's This PC core model keeps each operation's result and tracks work
from the coordinator while the panel is closed (`work.rs`). Work on one
environment does not hold another environment's workspace. The current
create occupies one slot until provisioning finishes. A new window reads
the coordinator's active phases and latest outcomes before enabling Create.
A command reply and a work snapshot carry the same operation serial. The
window reports it once and acknowledges it to the core. A window that
reopens reports completions the core has yet to see acknowledged.
Core and native commands use the captured attachment serial for Cancel.
A canceled download settles without an error notice.
See [Docker environments](docker-environments.md) for registry and recovery
behavior.

Library and shared Settings use the This PC model even when a guest pane
has focus. Accounts opens on the focused target. Paste from captures
the source and destination links independently. The trusted-folders
groups in Settings read and write through each target's own link.

The library, settings, accounts and environments panels open one at a time on a
layer
over the whole window (root.rs
`panels`, `panels/mod.rs` `PanelLayer`) that takes every click and hover
while one is up (`occlude`), framed like a window of the period with a title
bar and a close box. Esc (the `LunaPanel` key context's `Close`) closes it,
unless a question, a drop-down list or a rename is open, which goes first,
or the library's editor holds text not saved, which asks once. Every way
the editor's text is replaced or closed goes through that one question
(`LibraryPanel::guard`, `Next`): picking another entry, a rename, Delete...,
Go back to Luna's version..., the library's
folder changed or set back to Luna's own (its first item is picked then),
restoring a draft, and Esc. Another view of the panel leaves the text. The editor takes no
input until its file is read. The title bar's Menu opens Accounts, Library,
Environments (where the host offers them) and Settings through `panels::open`. The demo scenes and the test driver use
the same entry point. The layer starts below the title bar, keeping the
Menu and the window controls reachable while a panel is open.

Each panel has its own module. The host dispatch test in `native.rs`
checks its commands (`panels::cmd`) alongside `cmd::ALL`.

| Module | Shows | Commands |
| --- | --- | --- |
| `library/` | a list and a page for each skill, instructions file, hook of an account and text of Luna's, with gpui-component's Markdown editor; **Check a session**; Review ([Library](library.md#the-window)) | `library_*`, `set_library_draft` (sent), `account_hooks`, `account_hook_effects`, `change_account_hook` |
| `settings/` | a list of six pages with a line on how each stands, and the page chosen (`view.rs`): Window, New chats, Helpers, Trusted folders and This PC (`parts.rs`), Updates with Luna, its core and each CLI (`updates.rs`) | `window_prefs`, `set_window_prefs` (sent), the helpers', `codex_trusted_roots`, `copy_on_select`, `set_copy_on_select`, the accounts' folder and the library's, `cli_status`, `cli_versions`, `cli_update_now`, `cli_roll_back`, the updater's |
| `accounts/` | the accounts of every place in a list, and the page of the one chosen: how it stands, its limits, who may use it, its settings, hooks and trusted folders; what the accounts of a CLI share; names kept from helpers without an account | `list_accounts`, `create_account`, `account_selectors`, `rename_account`, `move_account_selectors`, `account_identity`, `delete_account_checked`, `account_limits`, `codex_limits`, the settings sync and accounts folder commands, `agent_blocked_accounts`, `set_agent_account`, `account_hooks`, `claude_trusted_folders`, `claude_untrust_folder`, `codex_trusted_roots`, `ensure_*_session`, `kill_session`, the ADR-0038 editor commands |
| `panels/properties.rs` | a session's Identity, Launch, State, MCP, and Library | `session_properties` (core), `open_session_folder` (window host) |

Session Properties opens for the exact ID picked in the pane or chat row
menu. Its Aqua sidebar follows the contents as they scroll. Values use
wrapping, read-only GPUI inputs so they remain selectable. The window uses
its saved chat for basic identity when no core reading is available. The
core reads the session by ID, checks Git HEAD through bounded marker
reads, and returns the launch record captured at spawn. The core retains
only the redacted command. PTY chats can show launch intent for permission
settings. Headless Claude Code reports its permission mode in its init
event, and headless Codex reports approval and sandbox when opening the
thread. The panel describes those reports at the time they were received.
Provider, account, role, and MCP cues accompany selectable values. The
model reading combines matching launch and answer details. The launch
record captures the account catalog's alias resolution at spawn. If it
has no resolved model, equality is unavailable. Unrecognized model and
effort selections display their byte length. A provider reroute is shown
separately until there is evidence that the new model answered.

The panel refreshes on reopen. At launch Luna captures the entry verified
by the pre-launch account layout pass, followed by role instructions,
additions, and skills. For a This PC session the panel links each
recorded Library entry to its editor using its validated kind and exact
name, including spaces in skill names. Guest receipts are read-only and
cannot address entries in the native Library. Constraints open in Identity. Hand-edited account files have no
Library entry. Codex reports a local instructions override when present.
The transcript path can be copied or opened in the read-only viewer when it
is available. The viewer applies its usual local path checks and display
limit. MCP shows the last authenticated request for the current
Luna token. Headless startup reports provide other
servers' status when present. A Codex helper with connectors enabled also
requests one page of tool counts and authentication states on its existing
thread. The optional reading runs after the provider accepts the turn. The
panel uses standard reasons derived from reported states because provider
error strings can contain credentials. Copy icons on the redacted command
and IDs provide a shortcut alongside text selection.

Properties reads Codex model, effort, context and cwd from bounded rollout
samples. It takes the thread ID from the filename and pending questions from
the activity tracker's last completed read. An app-server model observation
takes precedence. Effort is unavailable when Luna cannot associate a reading
with that same answer.

Settings lays out all four cards in one Aqua scroller. The selected item
comes from the scroll handle's measured card positions. Wheel and scrollbar
movement update it after layout. The buttons animate the offset over 350 ms
and align to the section immediately with reduced motion. The extra space
after Updates lets its header reach the top. Below 900 logical pixels at
100% window scale, the navigation narrows and the ten scale choices move
below their description.
Descriptions wrap beside their controls, and labels that run out of room
show their full text on hover. The muted text meets 4.5:1 on the cards and
hovered rows in both themes.
The updates preserve the existing install and rollback confirmations, and
the core restart uses the same direct action as the core banner.

The host forwards data commands to `corecmd.rs`. Its typed dispatch reads
each path argument through boundary.rs's `AbsPath`, `AccountPath` or
`OrEmpty`. The desktop preferences, drafts and local openers stay in
`native/panels.rs`.

Library placement uses the backend's selectors directly. Account files
accept positive selectors and resolve conflicts at the chosen scope through
`library_choose_instructions`, which names that scope alone;
`library_set_instructions` sets the reach of instructions for some roles. If settings were edited by hand and several
choices tie, the backend chooses None first, then the first file by name.
The panel reports the tie and lets the user choose a single file or None.
The backend collapses redundant positive skill
selectors and retains more specific selectors alongside exclusions. Folder
reaches replace the outside reach. The window seeds a new folder reach from
the accounts with effective inherited placement and edits it with positive
ticks. Older folder reaches with exclusions still resolve until edited.
The overview includes the nearest outer folders in layout order,
so a page names the folder that actually supplies the reach. It
reports saved placement decisions alongside the matching host copy status
and known source or role-specific problems. Codex role instructions carry
a project-config qualification because launch resolves settings with the
actual work folder and trust context.

The window reads the library on open and runs a pass for missing or
outdated copies and pending removals. The backend also runs layout for placement and file
changes and before session start. An external edit appears at the next
read or pass. The overview carries the current copy state, so the status
shows that state without a last-layout timestamp. `library_sync` takes a
confirmation token only through the
displayed removal or replacement action. The backend validates the token
against the current source identity and removal candidates.

The native design uses the existing desktop folder picker for adding one
folder at a time. A page scrolls as one, the editor at its end with a height
of its own. Under 800 units of width the list and the page take turns, and so
do Review's list and an edit. What to fix, the project folders, New, Rename, a
hook's form, a shared hook's approval and every question are dialogs over the
panel.
The editor can switch between source, a native Markdown preview, or both. Split
keeps the panes side by side in short windows. Preview
links are inert and images use a fixed bundled placeholder. System texts use
the regular source editor with Luna's read-only text above it when it is
shown. When a role change moves a file between account and per-session
instructions, the backend keeps the whole reach on a
successful role change.

The panel commands include the following. Their owners are listed above.

- `app_version`, Luna's version (the window crate has its own).
- `window_prefs` and `set_window_prefs`, its own preferences (the
  notification sound and how the new-chat dialog's boxes start), stored in
  `window.json`
  beside its theme, through a writer of its own (`update_settings` keeps the
  writers' read, change and write one at a time). `import_window_prefs`,
  called by the workspace as 0.19's store is read, writes 0.19's choices
  where the file holds none yet and answers the preferences.
- `library_write_checked`, the editor's save. `library_read` answers the
  library's folder by path and by its identity on the drive, and the sha256
  of what it read (`root`, `rootId`, `revision`), the file read through the
  root's handle held once (no link on the way), so the text and the identity
  are of one folder whatever the path does meanwhile, and the save writes only
  into that folder, through a handle held to that identity, and over that
  revision, checked under the library's lock and again right before the
  file is replaced (docs/architecture/library.md): a file changed, made or
  deleted on disk since, or a library folder changed meanwhile (another
  path, a link retargeted, a folder made again), writes nothing and answers
  `conflict`. A save that went through but whose layout after failed
  answers `layoutError`, and the editor says it was saved and why the
  layout failed.
  The editor keeps the text and offers Reload (the file as it is now) and
  Overwrite (the same save, `force`, which lets a changed file go but never
  another library). The editor uses `library_write_checked` for saves.
- `library_draft` and `set_library_draft` (sent): the editor's text not
  saved, with what it was read from and the id of the editor that keeps
  it, kept as it changes in `<data>/library-draft.json` (private, one
  writer, drained as the app quits; read back only as a private plain file
  of Luna's, no link, at most 8 MB, `secret::read_private`) and forgotten
  once saved, reloaded or thrown away. A forget names the draft's id
  (`{ draft: null, forget }`), decided in the order sent: throwing away a
  draft on offer leaves one another editor has kept since. A clear that
  names no draft is refused and logged: only a named draft is cleared. A window that
  goes with it unsaved (the tray's Quit or Restart window, which ask nothing
  of the window, or a crash) leaves it there, and the library offers it at
  its next open (Restore, Throw away); restored, its save is held to the
  revision the draft was read from. The last keys before a crash may be
  missing from it.
- `library_rename_skill`: a skill's folder, the `name` of its SKILL.md and
  what the settings say of it (reach, audience, folders, and its left-out
  places). Refused with nothing changed where the skill's folder or anything
  in it is a link, a junction or not a plain file or folder, where the new
  name is taken, and where SKILL.md names the skill but its `name` (quoted,
  folded or literal) cannot be rewritten to read as the new one. The folder
  moves without replacing (a folder of the new name made meanwhile fails the
  move), then SKILL.md, then the settings; a step that fails undoes those
  before it. It answers `committed`, `rolledBack` (as it was) or
  `rollbackFailed` (with what is left where), and the window says which.
- `account_identity` and `delete_account_checked`: Delete... names the
  account's folder by its path and its identity on the drive (volume serial
  and file id, or device and inode), and the yes deletes only that folder:
  under the library's lock the accounts root in Settings is checked to be
  the one asked about, the provider's folder and the account's are opened
  as themselves (any reparse point refused, on Unix on the root's device),
  the account's held to that identity, and it is emptied and removed
  through its handle (`src/held.rs` `remove_tree`), a link inside removed as
  itself and a mount on another device inside refused before anything goes
  (on Unix a bind mount on the same device is not seen: threat model, B5);
  both are held to
  `boundary::account_in` first (no link, inside the accounts root). The question
  names the chats set to the account (`Workspace::chats_on`, up to five and
  how many more), which have nowhere to start once it is gone.

Sync is one acting pass of the core's (`library_sync`), the same as runs
before every session's start, as ADR-0030 has it: Luna's own copies are
written over with the library's or put back, those no longer wanted taken
out, a changed one backed up first, and a place holding a file Luna did not
write is left alone (library.md). The overview it answers carries what the
pass did (`written`, `removed`, `notRemoved`; empty on a look), and the
window says from it how many copies it wrote and took out, how many places
it left alone (`taken`), and, a line each with why, every copy it could not
write (`failed`, or `behind`/`missing` still: saved there while the pass was
at it) or take out. "Every copy Luna manages holds what the library says"
only when there is no such line.

**What the panels hand the window's other parts.** The preferences Settings
writes (`window_prefs`) are the workspace's too (`Workspace::prefs`,
`new_chat_start`): asked for at start, replaced as Settings changes them, so
the new-chat dialog starts its boxes from them in a folder with no start of
its own. A rename updates every chat set to that account on the same target
(`WindowState::rename_account`, as the page's store does), and a rename,
a new or a deleted account, or a new accounts folder, has the workspace list
the accounts again (the chats' sessions start on what it lists). The
workspace takes the answer to a rename, a new or a deleted account on a task
of its own (`rename_account_on_attachment`, `accounts_changed_by`), so the chats
follow and the list is asked again even when the accounts window was closed
before the answer came.

**The Accounts panel** (`accounts/`). `view.rs` has the list, which page is up,
the menus, the form of a new account and the question before another accounts
folder. `place.rs` has a `Place` for each place there is: what is read of its
core, what is asked of it, and the windows an action of its opens over the panel
(the rename and delete questions, the sign-in, the editor, the copy of
settings). `page.rs` draws the pages and `state.rs` words how an account stands,
so that its sentence, its line in the list and its main button never part.

- A `Place` is kept while its models are the same (`follow_places`): an
  environment attached anew is another, and what goes away ends its sign-in. An
  answer that comes for a place shows only there, whatever page is up.
- What came of something asked on a page is said on that page (`Place::tell`).
  With another one up by then, or a narrow window's list in its place
  (`page_up`), it is a line over the list that names the account
  (`Late`), until **OK**. The form of a new account is told apart by an `Rc` that
  dies with it: an answer to a closed one neither touches the next form nor opens
  the sign-in.
- The account the others copy counts as gone once the list has none of its name
  (`Place::source`): nothing is then called a copy of it. The core forgets it
  with a deletion, an older one does not.
- The page chosen stays while its place is not read, and says why. Once the
  account is gone, the first of the same place comes, never one of another
  place (`settle`). A new account and a new name are followed (`Moved`).
- While a window or question is over the panel, `accounts-target` and other
  screens' links leave it on the place it is on.
- An account's hooks and trusted folders are read as its page is first shown,
  and again each time it is chosen (`read_details`). The accounts and limits of
  every connected place are read as the panel opens and on Refresh.
- A trusted folder taken back is told by what the core said of it before
  (`ClaudeWithout`, [accounts](accounts.md#trust)): Luna says that Claude Code
  asks again only where the core knew it.

**The switch for helpers** ("Helpers and leads may use it") goes over This PC's
core's own list of accounts kept from agents (`agent_blocked_accounts`, as
`provider/name`, in the core's settings; the spawn code reads it,
`agents/spawn/account.rs`), on the pages of every place. The list is asked as
the panel opens and on Refresh, and the switch stays off limits until it has
come. Flipping it sends `set_agent_account` (`{ provider, name, allowed }`) and
takes the list the core answers. It is refused with the update freeze's reason
before the core is asked (`Workspace::unfrozen`), as a rename is. A name in it
that no account listed has gets a page of its own.

A lost connection closes a login. A healthy reader can keep a login through a
coordinator change. See [Accounts](accounts.md) for the shared rename decision.
Folder changes use the host picker and refresh the panel and workspace account
lists. The panel clears an open rename, delete question and editor when changing
the root. Rename takes the folder's identity before accepting the new name. The
host serializes root changes, rename, delete, and editor writes with the shared
account-settings lock. The on-start sync choice applies to both providers. The
backend provides a copy report for manual syncs in the current panel session.
Reset labels show the local clock time. Codex sync preserves account-specific
trust and skips a child whose TOML is invalid.

**Editing CLI settings** (`accounts/editor.rs`, ADR-0038). The editor
obtains the account folder identity and checks its path against the
account chosen. The editor's held walk checks the root filesystem under
the platform policy in threat-model B5. Read, Check, Format, and Save
all carry that identity.
The JSON and TOML editor uses GPUI's tinted gutter and diagnostic
underline. The scrim uses a flat tint. The editor displays normalized
text and writes the more common LF or CRLF ending from the opened file,
with LF on a tie. Save compares the opened revision
and shows the result from the backend. The backend returns a revision
and save status in place of a timestamp.
Overwrite compares the revision in the conflict response. Saving text
that fails to parse requires a confirmation for that text and revision.
The host keeps the latest unsaved edit and its original revision in
`<data>/account-settings-draft.json`, with the same private writer and
shutdown flush used for Library drafts. Automatic restoration matches the
provider, folder path, and folder identity, with a read-only copy if the
settings file cannot be read. If another account occupies the slot, an
explicit review can show and copy that draft. Discard checks a digest of
the reviewed draft before clearing it. A successful rename or deletion
clears the matching draft. A successful root change clears the draft.
Default resolves the Documents directory before writing the root setting.

**Signing in** (`accounts/login.rs`): Sign in, offered on an account whose
limits say signed out or could not be read, and opened by itself for the
account `create_account` answers it made (`Place::create`, as the
page's store did) and bound to that folder's identity, which the login's
start carries (`accountId`) and the core checks, opens a window over the Accounts
one with a `TermPane` on the account's login session. The host calls `ensure_claude_session` of a bare `claude` (model
`sonnet`, permission `default`) or `ensure_codex_session` with `login: true`,
both in the account's folder on the account's own (`accountPath`), under the
id `login:<cli>:<name>`. The pane tells when its session exits (`Exited`,
with the CLI's exit code, which `pty://exit` carries): the window closes on
a code of 0 (or none readable) and the account list and the account's
limits are asked again; any other code leaves the window up with what the
CLI said until it is closed. Closing puts the pane in `Closing` before
cleanup waits for every outstanding start, including superseded attempts.
Only a window still waiting for a previous sign-in can start when that
cleanup finishes. Reconciliation and backlog replay cannot restart a
closed pane. Cleanup sends
`kill_session` on the same reader's current binding once those starts
settle. A session that already exited needs no kill. A guest UI connection
owns only the sign-ins it launches. On EOF the core marks the connection
closed, ends those logins under their spawn gates and rejects late starts.
Registration checks for disconnect again to cover a launch already in
progress. Neither a stale kill nor a fresh attachment can take another
reader's login. Chats survive the disconnect. The id is the
account's, so a window opened
on it while the last one's kill is unanswered waits (`Ending`, keyed by target and login ID) and
starts its own once it is gone: it would attach to the very process being
killed. Esc goes to the CLI while the terminal has the keyboard (the layer's
`Close` propagates), and closes the window otherwise.

A CLI's pass comes as `cli://status` (`panels::event`), which the inbox takes
and hands to the settings window while it is up. `cli://canary` (the canary's
rollback, a version through its canary, **Back to…**) has it read that CLI's
status and versions again, as no pass tells of those. The host answers each
read on a thread of its own, so the reads of each CLI's status and versions
are numbered (`settings::Fresh`): an answer to an earlier read that comes back
after a later one's is dropped, and a `cli://status` outranks every read asked
before it. Long work is said in words
(Syncing..., Checking…, Downloading 0.171.0: 50%), never spun, and a time
(a check's, a limit's reset) is said as the clock time it falls on, so that
nothing counts down: the panels run no timer. The library's editor checks a
SKILL.md or a system text 250 ms after the last key, then nothing more.

The test build's driver (`drive.rs`, compiled in under `luna_test` alone):
`LUNA_TEST_DRIVE=<file>` names a file of lines the window reads every
200 ms and acts on through gpui's own dispatch, keys typed into it
(`keys ctrl-s`, `text ...`) and the panels' own lines (`panel library`,
`select skill review`, `new instructions <name>`, `rename skill <from>
<to>`, `save`, `reload`, `overwrite`, `restore`, `source <folder>|default`,
`sync`, `page updates`, `setting sound off`, `cli-check claude`; in Accounts, on
the nth account of the place it is on (`accounts-target <place>`), `account
<n>`, `signin <n>`, `rename <n>`, `delete <n>`, `edit-account <n>`, `hooks <n>`
and `paste-settings <n>`, and `add-account claude <name>`, `account-shared
claude`, `account-closed <cli>/<name>`, `accounts-menu <menu>`;
`config check|format|save|reload|overwrite|yes`, `library-hook find <text>|add|edit <n>|remove
<n>|account <key>|event <name>|matcher <text>|command <text>|timeout
<text>|save|reload|yes`, `shared-hook <action> [text]` (`drive_shared` in
`library/view/shared.rs` lists them), `library-check <session>`, `library-rule <environment>|pc
[folder]`, and `yes` for the library's and the accounts' questions;
`panels::drive`), so a smoke run drives the background window
with no global input. `settings-ask <question>` puts a question of Settings' up; no
line answers one: Luna's update takes a person's click, and so do a CLI's way back, a
restart of the core and another accounts folder.

Settings shows nothing it has not read. A setting of the core's (`Page::of_core`) is drawn
only while the core is up and reads Luna's settings (`known`): meanwhile its page says why
in the banner's words, its value is not known and its control is off, since what the core
answers over a file it cannot read are the defaults. Once they read, all of it is asked
again. A read that failed is kept with the page it is for (`failed`), which says so with
**Try again**; what the window keeps itself (`settled_prefs`) can be changed throughout.
Where Luna keeps things is asked for as its page is first shown, as the core looks through
the library to answer.

## Dialogs

New chat, quick chat, delete chat, the helpers popover and the crash screen
are in-app too (`dialogs/`, `dialogs/mod.rs` `DialogLayer`, root.rs
`dialogs`, over the panels' layer): one at a time, over a scrim that takes
every click (`occlude`), in the `LunaDialog` key context, where Esc closes
the dialog (a list open, a folder browser, a helper being watched, a chat
being made goes first) and Enter does what its main button does, but for a
control of New chat the keyboard is on. A dialog plugs into the
window through `Workspace::seams` (workspace.rs): the New chat button and
Ctrl+N, Ctrl+Shift+N and a chat's Delete, set when the layer is made. When
it closes, the keyboard goes back to the terminal it belongs in.

While a dialog is up the keyboard stays in it (`DialogLayer::keep_keyboard`). A
panel or the board can take the focus late, as a reply comes or a timer ends:
after each draw, and at a key that comes before the next one, the layer takes it
back to where it was in the dialog, and drops that key. What took it has the
focus once the dialog is gone, but for the window's own frame, which a click on
the title bar gives it to: then it is what had it before. This is the one guard,
so what is behind need not ask whether a dialog is up. The menu of a dialog's
text field, drawn over the window on Linux, keeps the keyboard while it is open,
so Esc closes the menu first.

- **New chat** (`new_chat.rs` knows and does, `new_chat/view.rs` draws,
  `new_chat/say.rs` puts it in words, `new_chat/keys.rs` is its keyboard,
  `new_chat/targets.rs` its places; the design is in
  `docs/design/screens-clarity`). One page: the sentence that says what the
  chat will be (`say::sentence`, from `Facts` alone, so its wording is tested
  without a window; `Modes` and `Sandbox` take what may let the chat go
  further, and `NewChat::in_force` gives them nothing from the files where one
  did not read), the alerts under it, the places, the folders beside the
  accounts, and a card with a line for each setting.
  With multiple targets, the places stand in sidebar order, as segments up to
  four and as a drop-down past that. An explicit folder carries
  its target. This PC's `newChat.lastEnvironment` records only the last
  successful human creation, including quick chat. Native creation and
  confirmed removal clear that ID. Folder and account history stay in
  each target's catalog.
  Switching targets replaces the entire dialog entity. Old subscriptions,
  pickers, drafts, trust answers and consent cannot populate the new one,
  even on a round trip to the same target. A rebuild on the same target
  keeps the folder supplied by its **+** button or selected in its list or browser.
  Choosing a stopped environment asks nothing of it (`choose_target`); the
  page's Start does (`start_place`). One that failed or is down offers Open,
  which opens its page (`panels::open_environment`), as Sign in and Add account
  open Accounts on the same target. Both keep the dialog's entity, with all
  that was chosen in it (`DialogLayer::park`), and show it again as that panel
  closes (`panel_gone`); another New chat opened meanwhile, or its place gone,
  lets go of it.
  The Environments panel, the sidebar and New chat observe one `EnvironmentStart` in
  the target workspace. A stale click rechecks registration, link state
  and write access without calling back into the initiating view.
  Choosing a target already starting follows that operation. Once Start
  settles, a connected UI link opens a fresh draft even if the command
  lost its reply. A failed or timed-out start shows its reason until
  a retry or connection. Closing or switching before submission cancels
  the dialog's request. A submitted Start finishes independently and
  cannot create a chat. Start chat still requires the current attachment.
  The lists cover the folders (the ones a person launched in, a
  picker for others, remembered once browsed to, Forget for one holding no
  chats) and the accounts (which say the CLI, with how full their limits are:
  `say::used`, `say::spent`, from what the status bar has). The card has
  model, effort and `permissions.defaultMode` for
  Claude Code, model, reasoning effort, `sandbox_mode`, `approval_policy` and
  `approvals_reviewer` for Codex, then the worktree box and Luna's tools. The
  opening folder, the last creation folder for this target, or the sole listed
  folder is selected. The rows stand by folder name, then by where they are
  (`NewChat::folder_rows`), so a click moves none, and one chosen elsewhere is
  scrolled into view. The same choice runs when the catalog arrives
  late. With no selection, Start chat is disabled and trust and folder checks
  wait, while the settings are asked for with no folder, so the account's own
  show. In an environment Browse starts at the selected folder or at
  `~/projects` when the selection is empty. The browser can select that root.
  The account of the last chat made is preferred (an account renamed since is
  followed there too, `WindowState::rename_account`), with the boxes as the
  folder's own start says, else as Settings' new-chat defaults
  (`Workspace::start_in`); a flipped one offers Back and Keep for the folder
  (`Workspace::keep_start`, which drops a start that is Settings'
  anyway), each box by itself. What is picked for a chat and what the
  CLI's own files say for the account in that folder are kept apart
  (`Draft::picked`, `Draft::said`). The controls show the pick, else the
  files' value, asked of the core (`claude_defaults`, `codex_defaults`,
  `claude_models`, `codex_models`), else none; the end of each line says whose
  settings give it, with the file and key in its tooltip, or that the CLI
  picks ("not known" where a file did not read), or offers "Back to" what it
  was once something is picked. A value with no control, such as Codex's
  `granular`, is said there as the file spells it. A pick stays through another
  account or folder. Only the picks go into the chat, and so to the CLI
  ([ADR-0048](../adr/0048-chats-run-on-the-clis-own-settings.md)). The effort
  shown follows the model: a full id's as the core gives it, none for an alias.
  Where no file names a model, the CLI's own is shown and its effort with it
  (`NewChat::own_model`): the first of Codex's list, and for Claude Code what
  `claude_default_model` answers, asked once the list of models is in, since
  both may take the one ask of the CLI. The files are read once more where they
  gave no level for that model, read before the CLI had listed it. It is never
  passed.
  A model in the files that the CLI's list does not have is said to be
  missing from it (`choice::unlisted_claude`, `unlisted_codex`): a CLI maps a
  retired model to another by a table of its own, which Luna cannot read. One
  the Codex catalog still has with an `upgrade` shows that model's name, since
  Codex asks at start whether to move. Nothing is said before the list is in,
  or where it is empty.
  A file the core could not read, or no answer at all, is named in the dialog
  and does not keep Start chat shut. The worktree box shows only where a
  worktree can be made: the dialog asks `chat_folder_check` as the start would
  ask it, whose answer is the folder's refusal and whether it is in git
  (`inGit`); outside git the line says so instead. It is a flag the CLI is
  given; Luna makes no worktree.
  A folder the account has not trusted shows the trust box, unticked. One
  Claude Code trusts through another folder names that one, and where the
  core cannot tell (`unknown`) the page does not say that the CLI would ask. A
  ticked Claude Code box writes the account's mark (`claude_trust_folder`)
  before the chat exists. A new Claude Code worktree requires account trust.
  The Codex trust lookup returns the project key and its directory identity
  where available. The dialog names the project folder when it differs from
  the selected folder. A tick saves that grant as `codexTrust` on the chat,
  sent as `trustFolder` on each `ensure_codex_session` start. Start chat waits
  for every answer (settings, trust, the folder's check) and goes through
  create.rs, the one path of the dialog, the quick chat and a helper opened as
  a chat: the folder is checked once more as the start would, Claude Code's
  trust is written, the chat
  named `chat N`, listed and seated (`Workspace::add_chat`), and the folder
  and account remembered. A refusal or a failed write is said in the dialog
  and nothing is made. Cut from the page's dialog: the wait guard, Codex's
  hooks box and the auto-handoff (ADR-0030); the start asks for none of them.
  **Its keyboard** (`Keys`): every control has a focus handle by its id, drawn
  with the kit's ring. Tab is taken on its way down (`capture_key_down` on the
  dialog's layer) and steps until the focus is inside the dialog again, so it
  never reaches the window below; an open list and the folder browser hold it
  the same way. gpui-component's root binds Tab for the whole window, and a
  binding goes before any key listener, so the layer has a context of its own
  while New chat is up (`NEW_CHAT_CONTEXT`) where Tab is bound to nothing. A list is one stop, with Up and Down inside it. Enter is the
  focused control's only while the keyboard was used last (`Keys::by_key`): a
  click focuses what it lands on too, and Enter after it starts the chat. When
  the focused control goes from the page (a "Back to" once used), focus goes
  to the first control of its part, or to the dialog, so Esc keeps working.
- **Quick chat** (create.rs `quick_chat`, Ctrl+Shift+N): takes the folder and
  account of the chat on screen together. With no chat on screen or when
  the core reports that its folder is unavailable, it uses New chat's
  selection on the focused target. It uses the files'
  settings and the folder's start, its
  worktree box only where the folder check says it is in git (the dialog's
  box is shown only there too, and a hidden one carries no value into a chat).
  With the focused target offline, it opens New chat on that target
  without sending a command. It also opens the dialog where it has
  nothing to go on, where the folder is
  not trusted in the account (whether to trust is the person's to say) or
  where creating fails, so the reason has a place to be said.
- **Delete chat** (`delete.rs`): the question
  every Delete goes through, the sidebar row's and a pane's menu's. It says
  what goes and what stays (the transcript), lists the chat's helpers
  (`background_helpers`, hanging from the chat through helpers, as the page
  lists them) with what each is doing that a delete would cut off
  (`background_at_stake`), and has the boxes "also delete its helpers" (left
  alone, they answer to no chat and delete themselves once idle) and "also
  stop the ones still working". Each box is a yes of its own; the core holds
  the same line (`agents/teardown.rs`). Delete sends `background_delete` for
  the helpers chosen (`stopWorking`, `ofChat` the chat), `delete_session` for
  the chat (`{ id }`: the session and its scrollback, the transcript staying;
  the core also clears attachments a 0.19 window left). The workspace
  takes the chat off every board and out of the list and the dialog closes
  immediately. Until the core replies, the orphan scan still knows the chat
  ID and the core still has its name for worktree removal notices. A reply
  triggers a fresh orphan scan. A failure shows a notice naming the chat and
  the error. A session still running on its own can be adopted from the
  orphan list. When the core refuses because the session is a helper being
  opened, the notice says the session stays with its helper. A lost
  connection keeps the ID known and the name available until a different
  core process comes up. The core can still finish the original delete.
  An update's last write waits for the reply or loss of the connection
  (`Workspace::admit`).
  Worktree removal is up to the CLI (ADR-0030). Passing a helper to another
  chat is cut.
- **Helper approval** (`approval.rs`): a core's request to the person about a
  helper ([Agents](agents-and-tools.md#authority)), of This PC's core or a guest's
  (`event::HELPER_APPROVAL`), one sent again known by its id. The request comes
  first: how far a yes goes (`Reach`, on the button too), the tool or the mode,
  the folder, and each detail in a sunken box. Who asks, for which helper and
  from where stand below. Every line has its label in a column of its own.
  Line breaks, characters that show as nothing (`kit::text::unsafe_text`, the
  rule Review goes by too), right-to-left letters and long runs of spaces are
  spelled out (`kit::text::show`), each by its number or count, and a text that
  spells one itself has its first character spelled out, so no two requests show
  alike. A detail's further lines open with `| `.
  Names a session can choose (`name`) lose their runs of blanks and are cut at
  60 characters, one line on a ground of their own, the id beside them. Allow
  opens only once the dialog has been up for `ARM` (500 ms) and the end of the
  request has been in view (`View::end`, noted as it is laid out); until then
  it says there is more below. It answers yes and stays up until the core has
  taken it: **Deny**, Esc and closing do nothing meanwhile, so that an error is
  always told, and no answer within ten seconds counts as one. Before that they
  answer no.
  **Its keyboard** (`dialogs/keys.rs` `Keys`) is the one of every question whose
  yes gives something: a helper's request, a chat's changes, a held Docker
  request (`held.rs`) and the approval of a shared hook in Library. Each has a
  `Keys` of its own, tells it with each frame whether its yes is open
  (`Keys::drawn`) and puts the element that holds its focus `keys::under` it,
  which hands it each key before any control has it. `kit::scroll_key` scrolls the request, and an
  end reached that way opens Allow as the wheel's does. Tab and Shift+Tab go
  round Deny, Allow and the close box, each left out while it takes no click;
  they come to Deny first from either side. A Docker request's **Remember** is a yes
  too and comes after Allow. A request can come up under the hands of
  someone who types for a chat, so its keyboard is asleep as it comes up and
  wakes only once no key has gone down for 500 ms (`QUIET`). Asleep, every key
  but Esc does nothing and starts that time again. Awake, Allow takes a press
  only when no key at all, Tab and the scroll keys included, went down in the
  500 ms before it. A press is one key that goes down afresh and up again on the
  same button of the same dialog. A key that is none of the dialog's takes the
  focus off the buttons and puts the keyboard to sleep, as do the repeat of a
  key that did not go down while it was awake and a window that was left. One
  that a binding takes is one of those, and so is one that goes to a dialog over
  this one: `Keys::heard` has each key from an interceptor, before the bindings. The times are the presses' own where the
  platform tells them, which is on Windows (`diagnostics::keys::message_age`),
  so a window that hung is no pause there. The mouse takes the focus off the buttons without the sleep, and
  the focus goes back to the dialog, so that no ring stays on a button no key
  presses. The driver's `keys` lets each key go too, so it presses a button here
  as a person does, after the same pauses.
  Requests wait in `DialogLayer::approvals`. One comes up over the helpers
  popover and the crash notice (`Dialog::gives_way`), also as one of them opens
  while it waits, and `DialogLayer::under` keeps that as it was until the
  answer. Over any other dialog `waiting_banner` says
  that one waits and counts its time down; its **Show it** puts the request
  over the dialog the same way, but not over a Docker question, which has a
  time limit of its own. A dialog that takes a request's place puts it back at
  the head of the queue with the time it has left. The
  answer goes only to the attachment the request came on. The dialog goes when
  the core takes the request back, its time runs out or that link is replaced.
  Each new request sends a desktop notification with a fixed text, a guest's
  at most once in 30 s an environment.
- **Helpers popover** (`helpers.rs`): `DialogLayer::open_helpers(chat, opener)` opens it,
  for the status bar's working helper pill (all of them, through
  `Seams::helpers`) and a pane's helpers chip (that chat's, through
  `dialogs::open_helpers_from`). `dialogs::open_waiting_helpers_from`
  selects Waiting when the yellow pill opens the popover. It hangs from the control that opened
  it: each opener carries `dialogs::opener(owner, name)` (a pane's chip
  named by its pane and chat, `pane_opener`), which marks it there as its
  view renders and notes its bounds as it is laid out; the view's render
  starts with `openers_of(owner)`, so a chip it no longer draws (its chat's
  last helper gone, the chat moved) is gone and let go of once the render
  is done, not kept at its last bounds,
  and the popover stands in the bottom right corner instead. Presence goes
  by render, not by frame: the board and the status bar are cached views,
  which draw again without rendering. An open popover is redrawn when its
  opener moves or goes. `place` puts the popover under the control, or over it where it
  does not fit under and there is more room above (the count, a bottom pane's
  chip on a low window), its right edge on the control's where that leaves
  it in the window, else its left edge on the control's left, at most as tall
  as the room on that side, through gpui's `anchored`, which keeps it inside
  the window. Where neither side has room for its tabs and a whole card
  (`LEAST`), it may take the window's height under the title bar, hung under
  the control and moved up over it from the bottom edge. With no control noted (`dialogs::open_helpers`, the driver
  without an opener) it stands in the bottom right corner. A mouse-down
  outside its frame closes it (`on_mouse_down_out`); the layer's scrim keeps
  that click from what is under it. The pill counts (`rows::HelperCounts::of`) come from the
  core's rows as `Workspace` keeps them: asked of `background_helpers` as the
  core comes up, then every change the core sends (`agent://background`,
  `event::HELPERS`). A chat whose turn is over while helpers under it still
  owe it an answer reads `background`: the core's power state counts them per
  session (`SessionLife::helpers`, from the agents' registry,
  `agents::helpers_owing`), and `SessionActivity::status` folds them in.
  The Working tab lists running turns, Waiting lists questions and
  permissions, and Idle includes jobs left running and gone helpers.
  Each helper is a `kit::card`
  built from the kit alone: a capsule in its state's status fill
  (`Helper::status`, as a chat's status is colored) with its turn's length
  (`turn_line`), its name, setup, what it does now (`now_line`: when it was
  last active at work, how long it has been idle), what it asks as an
  attention `kit::alert`, the task preview the core sends (its first line,
  cut at `TASK_CHARS`) clamped to two lines (`line_clamp`; a click lifts the
  clamp, kept per helper in the view), and how many jobs it left running
  and whose it is (`Helper::ownership_line`: who watches it,
  from the row's `watchedBy`, and who manages it, from `parent` and `top`,
  named by the chats' rows and the helpers' names, `rows::Names`), wrapped
  rather than cut; the read-only view says the same above the conversation.
  Each card has **Watch** (its conversation as plain text,
  read-only, tailed through `background_transcript` from a cursor, every
  second while a turn runs and every five between; it follows new messages
  only while the reader is within 24 px of the end, measured before they lay
  out, so one scrolled up to read stays put, its offset moved up by what
  goes from the top past `VIEW_KEEP`), **Open as chat**
  (after a question: `background_promote`, a row with the helper's own id
  made through create.rs and listed, the core told it is made with
  `background_promoted` once the host says the list holding the row is
  written (`Workspace::written`; retried on `SETTLE_RETRY`, about two minutes), then
  seated; a row that could not be made tells the core why and the helper
  stays its agent's; one the core gave up on is let go; one the core never
  answered stays listed, unseated; the gel), **Stop** (`background_kill`; the
  red gel) and **Delete** (`background_delete`). As the window starts and each time it
  finds a core, `Workspace::settle_openings` settles from the core's list
  what a window or core gone meanwhile left unsettled, skipping what this
  window is opening (`begin_opening`), and each later list settles the rows
  made again; a frozen list waits for `thaw`. The popover observes the
  workspace, so an opening's end redraws it. The delete dialog refuses a row
  still held for an opening (`held_by_opening`), by the current core's list
  alone (`of_this_core`: a list of a core since replaced is dropped), asked
  again while that core is up and has given none (`HELPERS_RETRY_FIRST`, 3 s,
  doubling to 30 s), an answer not come within `HELPERS_ASK` (10 s) counting
  as a failure;
  with the core not up it says so (`NO_CORE`) and deletes nothing. The list is asked of the core when
  the popover opens and every 2 s while it is up: the page was sent every
  change, the window looks only while someone does. Moving a helper and
  handing a chat's context off are cut.
- **Crash screen** (`crash.rs`): when the window starts and the run before
  did not end by itself, it says so, with the reason, when it was last alive
  and where the log is, and offers Restart window (the tray's: a new window,
  the core and its sessions left alone) and Continue. A render that panics
  cannot be caught (gpui offers no way), so the next start is how it is known:
  the panic hook (log.rs) keeps the panic's text and place in the run's
  record (lifecycle.rs `note_panic`), and the exit watcher writes the exit
  code it read (`ended`, a kill told from a crash by its code); the next
  start's `begin` finds a record that never said goodbye and keeps what the
  two saw, or else what it knows (the freeze, the PC going down), for
  `crash_report`. A person killing Luna in Task Manager shows the same screen,
  with the watcher's words for it.

The defaults, models, trust read and folder check go to the board's core
alongside the sessions' and helpers' commands. The recovery dialog's
`crash_report` and `restart_window` stay in `native/dialogs.rs`. The test
build's driver takes lines for them
(`dialog new-chat`, `newchat target <name>`, `newchat start`, `newchat folder <path>`, `newchat account <n>`, `newchat
create`, `dialog quick`, `dialog delete <n or id>`, `deletechat yes`, `dialog
helpers <n or id>`, `helpers watch|stop|delete|open <id>`, `dialog crash`,
`dialogs`; `dialogs::drive`), so a smoke run drives the background window
with no global input; no native picker is opened by a line, `newchat folder`
stands for the folder the picker would return.

## Theme and font

Two palettes (`theme.rs`) from Gruvbox's hard contrast, dark and light
(ADR-0036), on a tone ladder in which every level reads against the one
below: dark, ground `#1d2021` → region `#282828` → card `#32302f`; light,
window ground `#f9f5d7` → region `#ebdbb2` → card, pane and terminal
`#fbf1c7` (a warm bg0, the terminal's background too). A row, a list item
or a menu line under the pointer steps to bg2 (`Palette::raise`), nothing
else. Gruvbox's bright accents are the status fills, with its darkest
ground as text on them; every color is exactly Gruvbox's (a test holds it),
shadows, glosses and fades being black or white (or a palette color) at an
opacity. Every part is the kit's (`kit/`, below): Mac OS X Snow Leopard's
Aqua. Body text is at 7:1 or better, text on a status fill and on the gel
at 4.5:1 (a test holds them). The theme is system, light or dark, as on the
page, and system follows the window's appearance. The import takes 0.19's
`luna.theme` (the same three names) where `window.json` keeps no theme, and
the window shows it at once (`ThemeTaken`, `Shell::take_imported`) unless
the theme button was pressed meanwhile. gpui-component's theme is set to
match (colors, the buttons' rounding, no shadow, no motion, a steady caret,
its scrollbar's colors), for the widgets of it the window hosts: fields and
the editor.

Nothing is ruled off with a line. A level is told from the one below by its
tone and a soft shadow (a card, a pane, a menu, a dialog), by an inset
shadow and a thin soft ring (a well: a track, a list's ground, a row of
choices), or by a fade line (`kit::fade`: a hairline whose ends fade
out, between a section's heading and its rows). The radius ladder is the
window 8 (the OS's) > region 14 (a dialog, a panel) > pane and card 10 >
inner well, row, header 6 > selection bar and control 5 > capsule; a child
that hugs its parent's corner takes the parent's radius less its padding.
What a click or a key changes is told by a line all round it, 3:1 on its own
well and on every ground but a lit row's (`paint::sunk_edged`, held by a
test): a box or a switch that is off, a field and a drop-down's face. One that
is disabled has none.

Motion is the window's own (`motion.rs`, ADR-0036). A dialog fades in with
its scrim (`fade_in`), a panel's question comes down as a sheet and the
status bar's panels rise into place (`come_in`), each once, in 180 ms, as
it first appears (gpui's one-shot animations). The controls' answer to the
pointer is `glow.rs`'s `Face`, an element that paints the control's face
itself and eases it over the mockups' durations and curves (the "Motion"
table: ease-out `cubic-bezier(.2,.7,.2,1)`, spring `(.34,1.56,.64,1)`,
ease-in; `motion::Curve`): a gel lifts 1 px and its glow and caustic
brighten (140 ms), sinks and loses its gloss while the left button is held
(60 ms in, 140 out); a capsule swells (160 ms, spring); a chosen segment, a checkbox and a radio pop (200 ms) and a check
mark springs in; a toggle's knob slides (160 ms) and widens while held; a
drop-down's caret turns (180 ms); a list row steps to its hover fill
(100 ms, linear). The face is the control's first
child and the label draws over it. It keeps where it stands in its element
state, keyed by the control's id, asks for a frame only while a change
eases and redraws its view only when the hover or the press changes, so it
handles no click and lets every event through, and an idle window still
draws nothing. The crash report and incoming Docker questions appear
immediately. A working chat uses a steady green dot, so its status alone
requests no frames. The terminal and editor carets are steady too. The
shots set `reduce_motion` and catch each change at its end.

The kit (`kit/`) is the one place a face is painted. `paint.rs` holds the
tokens: the heights (a control's 22, a small button's 20, a capsule's 19, a
badge's 16), the radius ladder, the shadows (a card's, a well's, a dialog's,
a menu's, under a bar), the focus ring (`Ringed`) and the
`Gel`: the Aqua lozenge's colors for each use (neutral, the blue gel for
what is main, the same with less light for the chosen one of a row of choices,
the red one, the status fills, Claude Code's
orange, Codex's gray). `glow.rs` paints a gel as the recipe has it: a body
at 95% that is deep at its top edge, steps to a deeper band at the half and
lightens toward the bottom (the silhouette painted twice, under a mask of
each half, which gpui's two-stop gradients need), a white gloss capsule over
the upper half, a caustic pooled inside the bottom edge (an ellipse of light
drawn as columns that each fade upward, since gpui has no radial gradient), a
rim one shade darker round the outside and a tight drop shadow beside one
tinted with the gel's own color. Under the pointer the glow round it deepens,
and the body and the caustic brighten only as far as its words keep 4.5:1: no
caustic does under light words, and a red body stays as it is (a test in
`glow.rs` works both out for the buttons). The numbers are the mockups' CSS, and three
things of CSS's are not gpui's, which `paint::shadow`, `paint::stack` and
glow.rs's `drop_shadows` settle: a blur radius is twice the standard
deviation gpui takes, the first shadow listed is the topmost, and a spread
grows the corners it rounds. What still differs from the mockups, and why, is
listed in [docs/design/ui-polish](../design/ui-polish/README.md).
The components: `Button` (plain, the gel, the red gel, flat, on, disabled,
small), `link` (an action in a line of text: bold words in the text's color over
a line in the accent, on a shade of their own under the pointer) and `Segmented`
(flat segments in a well, the chosen one a gel that pops); `check`, `radio` and `switch`, drawn, never a font's glyph;
`stepper`; `Dropdown`, a sunken field with the choice and a caret whose list
is a `menu`; `menu`, a rounded window whose hover changes the selection
background and text color together, with a tick, a heading and a fade
line. The hover gradient and the theme-specific red for destructive text
meet 4.5:1 contrast with their text and surface, respectively. `list` is the
source list of the sidebar, Settings' pages, the Library and the new-chat
dialog's folders, whose chosen row is Snow Leopard's selection bar (a blue
gradient, a lighter line along its top, inset 2 px from the list's edges,
gray while the window is not the active one: `Palette::active`); `field` and
`well`, sunken; `capsule`, `badge` and `dot`, and `tag`, a flat quiet capsule
that names a kind where a gel would claim a status; `quoted`, a box with a
line round it for a name an agent chose, which none of Luna's own words has; `frame` with its close box and
`Confirm`'s sheet; `card`, `alert`, `marked` (a colored dot before words that say
what is wrong, which red or yellow words could not say at 7:1), `meter`, `section`, `note`, `row`, the
tooltips (`tip`) and the window's controls (`window_controls`:
`native_controls()`, the seam that selects AppKit's traffic lights;
`control`, one button, a thin glyph, a rounded tonal step under the
pointer and the red accent on close). Layout tooltips and scale help use
the primary modifier from `keys.rs`, shared with their bindings. `scroll` is the Aqua
scrollbar of every scrolling area the window has: an inset well for a
track, a gray gel thumb, thin while idle, wider while the pointer is over
the lane and blue while dragged, in a gutter beside the content. The
sidebar reserves that gutter while its scrollbar is visible. Long
menus and drop-downs use the same scrollbar. The wheel scrolls as gpui's
own does and a handle can be kept with `.tracked`.
A test (`kit::tests`) refuses a gradient or a shadow built outside the kit,
and the `kit` shots show every part in every state in both themes: `kit` the
controls at rest, `kit-states` each under the pointer, held, with the keyboard
and off (`glow::posed` holds them so), `kit-surfaces` the frames, cards, lists,
menus and scrollbars (`kit/gallery.rs`, the shots' build only).

One font for the whole window, Cascadia Mono, carried in the exe
(`font.rs`, `include_bytes!`) so macOS draws the same letters: the static
Regular and Bold of Microsoft's release 2407.24, under the SIL Open Font
License 1.1 (`assets/fonts/OFL.txt`, and in the third-party notices).

**Scale** (`scale.rs`). GPUI draws at the display's scaling already: the exe
is per-monitor DPI aware (v2, gpui's manifest) and gpui_platform_windows
answers `WM_DPICHANGED`. On top of that the window has one scale of its
own, the person's choice (`WindowState::ui_scale`, kept with the chat list,
one of 80% to 250%) times the system's text size: Windows' "Text size"
(`HKCU\Software\Microsoft\Accessibility\TextScaleFactor`, 100 to 225),
which WebView2 applied to 0.19's page as a zoom and GPUI ignores; 1
elsewhere. It is read as the window opens and each time it is activated,
since Windows sends the window nothing when it changes. GPUI has no zoom of
a window's own, so the scale is the views': every length of the chrome is
written at 100% and goes through `scale::u`, the chrome's text is
`TEXT_SIZE` (12 px) times the scale, GPUI's rem (gpui-component's inputs)
and gpui-component's text sizes follow it, and widths the views add up
themselves (the title bar's and the status bar's breakpoints, a pane's
width) compare the window's width divided by the scale (`scale::width`)
with their 100% figures. The terminal's text is `FONT_SIZE` (14 px) times
the scale: its metrics are keyed by the font size, so a change measures the
cells again and the next frame sizes the grid and the PTY to them. The scale
drawn is held to the window's room (`scale::fitted`): never more than leaves
it 683x400 in the chrome's units, the fit test's smallest screen, so no
choice puts a control (Settings' own steps included) out of reach; never
below 100% for that. The root view applies a change (`scale::apply`, then
`window.refresh`, which redraws the cached views too) from its observers of
the workspace and of the window's bounds, never while a frame is drawn.
Ctrl+0 goes by the physical key on Windows, as the digits do (`DigitKey::ResetScale`). The scale is a thread local of the window's thread; the
crate's tests take no system text size, and the shots none either
(`--scale` names theirs). Borders stay 1 px.

## Background mode

The test build with `LUNA_TEST_WINDOW=background` (`test-build.ps1
-Background`) opens the window past the right edge of every display
(`offscreen.rs`), without focus, having turned on the patched
gpui_platform_windows' switch for unattended windows
(`gpui_platform_windows::set_unattended_windows`; the shots harness does too). That
crate keeps such a window where it is put, shows it there without activating
it or moving it in the z-order, keeps it off the taskbar and has a click not
activate it (vendor/PATCHES.md, patch 2). Without the switch a `focus: false`
window is upstream's. gpui's cap of 30 frames a second for an inactive window is off
(`inactive_frame_interval: None`): a background window never is active.

## Screenshots

`scripts/gpui-shots.ps1` builds `luna-window-shots.exe` (the crate's `shots`
feature) and runs it: every scene of `demo.rs` opened in turn, off screen,
over a fake host, and its frame rendered to a PNG with
`Window::render_to_image`, into `test-build/shots/gpui/<scene>-<theme>.png`.
A scene of a panel opens it and runs driver lines in it (`Scene::drive`) on
the fixtures in `panels/demo.rs`, and the dialogs' (`dialog-*`) the same on
`dialogs/demo.rs`; `accounts-signin` opens the login terminal
(`Scene::output` prints the CLI's screen into it) and `accounts-delete` names
the fixture's chats. A shot with nothing drawn fails it. `-Scale 100,125,175` shoots each scene at
those window scales, as `<scene>-<theme>@<pct>.png`, in a window grown by
the scale so it lays out as at 100%; a scale off the steps is refused. `render_to_image` is behind gpui's test
support, which is why the harness is an exe of its own: the app's exe never
carries it. A new surface adds its scenes to `demo.rs` (or its own module's, as
`status/demo.rs` does: `Scene` carries the host's extra answers and failures,
the events told once the window is up, an `act` on the status bar's
model, and a `window_act` on the window's own views: `title-menu` opens the
title bar's Menu, `sidebar-rename` puts a row's name in edit). The dialogs'
scenes include New chat with three targets
(`dialog-new-chat-targets`), on a stopped, starting, failed or lost one
(`-stopped`, `-starting`, `-start-failed`, `-place-down`), with its worktree
box ticked (`dialog-new-chat-worktree`), without it for a folder not in git
(`dialog-new-chat-no-git`), with accounts at their limits or signed out
(`-accounts`, `-signed-out`), with a list open (`-models`, `-perms`,
`-sandboxes`, driver line `newchat menu <field>`), on a model its CLI no
longer lists (`-retired`, `-codex-retired`), under the keyboard (`-keys`,
driver line `keys`), and a quick chat (`dialog-quick-chat`); the
accounts' the form of a new one (`accounts-add`, driver line `adding`), a name in
edit (`accounts-rename`, `rename <n>`), none yet (`accounts-first`), a folder that
cannot be opened (`accounts-unlisted`), the list of whose settings to copy open
(`accounts-parent`, `accounts-menu parent`), that account gone
(`accounts-shared-gone`), a sign-in that ended (`accounts-signed-out`), a refusal
that came late (`accounts-late`) and the form for a place that takes none
(`accounts-add-elsewhere`); the board's the peek's menu (`peek-menu`) and
a bottom pane's of four (`pane-menu-bottom`); the
helpers' fourteen at work under one chat (`dialog-helpers-many`), and the
popover hung from what opened it (driver line `dialog helpers <chat>|all
<opener>`): a top pane's chip (`dialog-helpers-badge`, one task shown whole
in `dialog-helpers-badge-task`, driver line `helpers task <id>`), a bottom
pane's of four (`dialog-helpers-badge-bottom`) and the status bar's count
(`dialog-helpers-status`).

**Fit.** `fit_tests.rs` checks that the window fits small screens: every
light scene opened as the shots open it (its act, menu, click and driver
lines), afresh at each of `SIZES` (their size and display scaling, its default and
minimum sizes and scaled laptop displays, down to 683x400 at 150%). Every element named with `.selector(..)`
(`selector.rs`, in place of gpui's `debug_selector`) that is drawn must show
whole: inside the window, with some size, and inside the content mask it was
painted under, so a control cut off by its dialog's or panel's edge is
caught though the frame is on screen; and a hit test at its middle must
reach it. gpui's `debug_bounds` give only where an element was laid out; in
the crate's tests `.selector` also draws a probe over the element,
positioned out of the flow, that notes `window.content_mask()` (every
clipping ancestor's bounds intersected) and inserts a hitbox that blocks
nothing (`HitboxBehavior::Normal`), with the order it was laid out in. A
control cut off is wheeled toward (`ScrollEvent`s over the nearest point of
its mask, or the mask's middle or corners where something inside takes the
wheel; never a step longer than the room beside it) and fails only if that
does not bring it whole into view. What a popup or modal covers is meant to
be covered: a scene that opens a frame holds to the hit test only what its
probe laid out after the frame's, inside it. The title bar's and the status
bar's controls must be drawn in every scene (on a narrow window Clear board
and Auto-tile only in the scene whose Menu is open); a scene that acts must
draw what it opens, its frame fitting as opened (`OPENS`; the status bar's
"..." list only where the window is narrow, the only place it is); a
drop-down must
close once its face is wheeled out of view (`SCROLL_AWAY`); what is out of
reach today is listed exactly with why (`KNOWN`), and fails once it is in
reach. The test platform lays text out at 0.6 em a character, a little
wider than Cascadia Mono, so it errs toward failing. Selectors are recorded
only in debug builds: CI's Linux and macOS jobs run it, the release-built
Windows tests do not. `gpui-shots.ps1 -Fit` runs it, then, passed or
failed, shoots every scene at those sizes into `test-build/shots/gpui/fit/`
(`luna-window-shots --size WxH`).

The status bar's scenes (`status-*`, `orphan-*`; the clock stands still at
2026-11-19T12:00:00Z): the bar with counts, two accounts and the awake chip
(`status-bar`), with an update on offer, a CLI downloading and one failed
(`status-chips`), every chip at once with a countdown (`status-chips-all`),
and the same with the "..." list open (`status-more`),
the update's confirmation (`status-update-panel`) and its
refusal as unsaved (`status-update-unsaved`), a countdown with its Cancel
(`status-countdown`), the power panel (`status-power-panel`), five accounts
moving whole pills into overflow (`status-accounts-many`), and the orphan line, as it asks
before it kills (`orphan-line`, `orphan-ask`), with its rows listed
(`orphan-list`) and as a row asks before it kills (`orphan-ask-one`).

The terminal's scenes (`term-*`) feed a pane the demo session's output
through the fake host: colors and attributes, box drawing and blocks, a
selection, an IME composition, an exited session, and one waiting for the
core. The board's scenes keep the synthetic 0.19 fixture's chats
(`fixtures/storage-0.19.json`, imported as on a first start): each layout
(`chats-1` to `chats-4`), the sidebar pinned, as a strip, as a hover overlay and with its row menu, the peek, a pane's menu
open, and the notice of an import that failed. The chat list's own notices:
a file that could not be read (`notice-read`, with Retry), one that read
only in part and was kept aside (`notice-kept`), and one put aside as no
list (`notice-aside`).

`luna-window-shots --bench SECS OUT.json` is the terminal's burst bench
(`term/bench/`): a pane in an off-screen window fed the GPUI spike's synthetic
bursts (a port of `tb-feed.js`'s generator) through the same seam as a
session's output, every 16 ms from a thread of its own, its frames timed
(render start to paint end), the latency from parse to frame and to the pane
taking the parser's wake, the frame's lock wait and hold, and the grid's
checksum against a Term fed the same bytes headless. It is in the harness only, never in the app's exe.

`luna-window-shots --load SECS OUT.json` is the load bench (`term/bench/load.rs`):
the demo's four chats in one window, those of a scenario writing as a CLI's
spinner does. It counts the frames and presents, and the window thread's own
cycles by part of a frame (`term/bench/frames.rs`: the terminals' render, copy,
build and paint, gpui's own share, the upload, the present), marked where each
part begins and ends. The marks are in the harness only.

## Tests

The crate's tests run the window on GPUI's test platform over the fake host
(`tests.rs`): what the host says reaches the models and only the views showing
them redraw, a state older than the one shown is dropped, nothing redraws
while nothing happens, the theme button goes round and the host is sent each
choice, system follows the appearance, the banner's wording per state, and
Restart asks the host for the state shown. `panels/tests.rs` holds each
panel's controls to the commands and arguments the page sends (the editor's
load, dirty state, check, save bound to its source and failed save, a
conflict's Reload and Overwrite, the draft kept and offered, every
transition that replaces the editor asking first, a skill rename's three
outcomes, Sync's report; new, rename and delete; reach,
audience and each account's instructions; folders; system texts' compare,
reset and adopt; every settings row; a CLI's Check and its pass;
the accounts' add, rename, delete,
limits and settings sync), Esc's order, and an editor left alone that neither
notifies nor asks the host anything. desktop.rs's tests hold a
notification and its click's request and event, the close to the tray (the
place kept, the window not closed; closed without a tray), the place kept
once after a burst of resizes, and the bounds the window opens with.
`host.rs`'s own tests hold the
inbox to the events the window takes, the core's state to one waiting with
the newest revision, and a batch to its bound. The tests that click
the buttons where they are drawn need debug assertions (gpui records the
selectors only then): the Linux and macOS runs have them, the release-built
Windows tests do not.

The status bar's tests (`status/tests.rs`) run the window over the fake
host: the counts from the chats' state and gone with the core, Waiting's jump
and the seams, each account asked in its turn and on the page's cadence (a
minute, three after a 429), the usage sent to the core once per change, the
update through every state (offer, download with its progress, install with
and without the stop, a failed download, a failed stop, the `unsaved:`
refusal with Retry, Install anyway and Cancel, a failed check), the CLI chips,
the freeze and the acknowledged write before an install (the Settings'
Update... taking the same steps through the bar's one confirmation), Retry looking at
the core again, Cancel starting the stopped sessions again, the power chip,
its panel, the countdown's one-second clock and its stopping, the rule
unknown while the core is down, a late answer dropped by epoch and revision,
a failed Cancel with Retry, the tray told once per change, the orphan line
(asking, a changed set asking again, killing only what was asked about, one
look at a time with only the latest answering, none while the core is down,
gone with the core), a refresh that moves only the time drawing nothing, and
the whole bar not redrawing through an hour of idle polls. `usage.rs`, `power.rs` and
`updates.rs` have unit tests of their own (instants, the cadence, the fit,
the chip's words).

`dialogs/tests.rs` holds the dialogs to the commands and arguments the page
sends: the new-chat dialog opening on what the account's files say and
creating through the one path (the flag the CLI is given, the folder
remembered, no trust written unasked and written before the chat when
ticked, Claude Code with a worktree held for it, a refusal keeping Create
shut, no worktree box where none can be made), effort following the model, a
pick surviving another folder while the boxes start afresh, each Codex
setting picked and passed by itself, nothing passed that was not picked;
the quick chat made at once, handing
over to the dialog for trust or a failure; delete asking first, keeping the
helpers unless told, each box its own yes; the popover's list, watch, stop,
delete and open as chat (and a row that could not be made); and the crash
screen at start. Their pure rules (`dialogs/choice.rs`, `rows.rs`) have unit
tests of their own, and lifecycle.rs's hold what the crash screen says of a
panic and an exit code.

The terminal's tests (`term/tests.rs`) drive a pane through gpui's own
dispatch and the input handler its element registers, over the fake host, its
output through the real sink and parser thread: keys with modifiers and
DECCKM, Ctrl+C both ways, AltGr text, paste with 2004 off and on and in
order with the keys typed while it reads (encoded by the modes they go
with), a clipboard that does not answer and the queue's bound, files pasted
and dropped, a bitmap per CLI, SGR mouse with overlapping buttons, selection
and copy, the wheel and the scrollback, the IME, the size in cells and
pixels and a size refused, a fresh start, a reattach and what came during
it, an exact reattach by offsets (overlap cut, the tail and its query taken
once, an escape cut by the backlog finished), history across repeated
repaints (including Codex reflow on both resizes), the repaint nudge (held
against the next frame, ended by the CLI's erase and by nothing smaller,
given up with one warning, ended with its pane, kept for a pane not drawn
yet, two rows for a PTY a row short, started again on another line, no
erase waited for in a Windows console or a sign-in), a refused nudge
retried on the same attachment, alternate screens and a trimmed entry, older
fullscreen sessions, viewport cuts across wide characters, a change in
pane dimensions during replay and restored modes, output missed after the
backlog, a reattach past its bound, failed, or answered late, a core replaced
between two states and the core's start-over, the exit and refused input,
the wait for the core, focus reports, color queries, theme reports and the
reply lane, output past the bound, a synchronized update left open or too long, and an
idle pane drawing nothing. A test waits
for the parse before it lets the window's thread run, and tells gpui's test
scheduler to expect the parser's thread (`allow_parking`). The encoders, box
drawing, colors, paste rules and the bench's checksum have unit tests of
their own.

## Platforms

Windows is home. The exe's Windows manifest is gpui's, linked in by
gpui's build script, for every mode of the exe (the window, the core,
the watcher): Common Controls 6, per-monitor DPI awareness (v2),
`asInvoker`, Windows 10 as supported OS, and the segment heap. build.rs adds
the exe's other resources and no manifest, as two would be a duplicate
resource: the icon as resource 1 (the one Explorer and the shortcuts show,
and the one gpui loads for the window's class) and the version resource
(this build's version, its flavor's product name and publisher from
identity.rs), compiled by embed-resource with the toolchain's llvm-rc, so a
Linux host cross-builds them. It also links the Visual C++ runtime
statically and the Universal CRT dynamically (`static_vcruntime`). The exe
runs without a separate `vcruntime140.dll`. macOS is built and tested in CI only
(`.github/workflows/gpui.yml`): GPUI's Windows crates and their patches are not in
its graph, and gpui_platform's `font-kit` feature gives it CoreText
(without it no glyph is drawn) and `runtime_shaders` compiles the Metal
shaders at startup. Linux compiles and runs the tests, with no window system
of its own: gpui's X11 and Wayland backends are not turned on.

### Platform gaps

What the window still assumes of Windows, left for the Fedora and macOS
work:

- Session Properties opens folders through the platform file manager. On
  Windows the folder check is limited to direct, fixed local drives, like
  the file viewer's path check. On macOS, the file manager can launch an
  application bundle for a folder whose name ends in `.app`.

- Windows uses system hit testing for caption buttons. macOS reserves room
  for AppKit's traffic lights. Linux uses GPUI's minimize and zoom methods
  and shares Luna's native close handler. The real Linux compositor paths
  await a build with the X11 and Wayland backends.
- Layout uses Cmd+Option+1–4 on macOS to avoid the system's screenshot
  shortcuts, and Ctrl+Shift+1–4 on Windows and Linux. Scale uses Cmd on
  macOS and Ctrl on Windows and Linux.
  Windows resolves digits by their physical keys. The other platforms use
  the names GPUI receives from the keyboard layout.
- The desktop host reads Windows' client-area animation setting and
  AppKit's Reduce Motion setting at startup and after their change
  notifications. The Linux build uses GPUI's default while it has no
  GTK/GNOME settings-change integration.
- Accounts uses the existing host folder picker. Linux compositor and
  folder-picker behavior await the Fedora window build.
- The viewer uses the platform's native paths and plain local file checks.
  Windows paths must use a fixed, unmapped drive. The existing drive
  remapping residual is recorded in the threat model.
- The folder chip shares the Library's file-manager launcher. It uses
  Explorer on Windows, `open` on macOS, and `xdg-open` on Linux. Opening
  folders in the native window on macOS and Linux awaits platform testing.
- Library uses the desktop host's platform folder picker and file opener.
  Its native placement and preview controls are shared across platforms.
- Settings shows NVIDIA G-SYNC status where the Windows host detects the
  driver. It reads the effective setting off the window thread.
