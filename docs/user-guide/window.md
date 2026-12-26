# The window and panes

Luna stays connected to **This PC** and all running Docker environments.
A single board can hold panes from several targets. A disconnected
environment can still have running sessions. Only This PC can open files on the desktop,
install app updates or control power.

Notices above the board name the target they belong to. If Luna cannot
read an environment's chat list, restore the file and click **Retry**
on that line. You can do this while working in another pane.

Luna's native window has a sidebar of chats, a board of terminal panes and a
status bar. The title bar holds the board controls, Menu and the theme switch. Drag it
to move the window or double-click it to maximize. In a maximized window, close
answers up to the very top right corner of the screen. The window uses Cascadia
Mono and offers light, dark and system themes. On Windows and macOS Luna
follows the system preference for reduced motion. Screen readers are unsupported.

**Size.** The window follows the display's scaling (Windows' "Scale" for each
monitor, including a move to a monitor with another), and on Windows its
"Text size" (Settings, Accessibility) as well, as the 0.19 window did. On
top of both, **Size of everything** in Settings (80% to 250%, 100% to start)
makes everything in the window bigger or smaller, the terminals included:
Ctrl+= (or Ctrl++) and Ctrl+- step it, Ctrl+0 puts it back to 100% (Cmd on
macOS). The
choice is kept with the chat list and applies at once; each terminal
measures its cells again and the CLI is told its new size. A change to
Windows' text size applies the next time the window is brought to the front.
At 100% the window's text is 12 px and the terminal's 14 px, times both. A
window too small for the scale is drawn at the largest one that leaves every
control in reach (as much room as a 683x400 window at 100%), and grows to
the full scale as the window does; Settings says so while it is held back.

Closing the window hides it to the tray while the core and its sessions keep
running. The tray menu offers **Open**, **Restart window** and **Quit**.
Starting Luna again from the same data folder opens its existing window. Luna
remembers the window's placement, including which monitor it was on. If the
window cannot open, for example when no usable graphics device is available,
Luna reports the error and where to find its log. An existing core keeps
running its sessions.

## G-SYNC and other variable refresh

Luna draws only when something changes. On a monitor with variable refresh (NVIDIA G-SYNC, AMD FreeSync)
that follows a window's frames, the whole monitor would then slow down to
Luna's pace, its lowest refresh, and everything on it would stutter, most of
all with Luna maximized. So, on Windows with an NVIDIA driver, Luna turns
G-SYNC off for its own `rm-luna.exe` in NVIDIA's settings the first time
it starts, as NVIDIA does for browsers and Windows Terminal: it adds a
profile of its own, "rm-luna native window (G-SYNC off)" with a short code
after it, holding `rm-luna.exe` from the folder Luna runs from and one
setting, "G-SYNC - Application State" at Force Off. It changes no other profile, not even the
one NVIDIA ships named "Luna" (for a game of that name), unless you say so
(below). It does this once:
if you change the setting there afterwards, Luna leaves your choice alone.
If you move a portable Luna, it adds the new folder's exe to the same
profile. Uninstalling Luna removes the profile, or, if you added settings or
programs of your own to it, only Luna's part. If NVIDIA's driver does not
let the uninstaller do that (it may want administrator rights), or the
uninstaller cannot tell that Luna has closed or that it removed all of
Luna's part, it says so; the profile then does nothing without Luna's exe,
and you can remove it in the NVIDIA Control Panel. Luna run as
administrator, and its uninstaller run that way, leave NVIDIA's settings as
they are. While you type, click or scroll, Luna also keeps
drawing at the monitor's full rate for a second after each input, on any
graphics card.

A profile of NVIDIA's that holds the exe's name lets no other profile have
a program of that name: NVIDIA's own "Luna" profile (driver 621.24 has it,
for a game of that name) holds `luna.exe`, which is why Luna's exe is
`rm-luna.exe` since 0.21. Where Luna runs under a name such a profile holds
(a copy you renamed `luna.exe`, say), it cannot have a profile of its own
and asks in a line at the top of the window: NVIDIA's "Luna" profile holds
`luna.exe`, so Luna can't turn G-SYNC off for itself alone; turn it off in
that profile? That setting applies to every program in the named NVIDIA
profile, including programs with other exe names.

- **Turn off** sets "G-SYNC - Application State" to Force Off in that
  profile, and nothing else: no other setting, no program added or removed.
  Luna remembers the change and leaves later choices in the NVIDIA Control
  Panel alone. Uninstall leaves the shared profile as it is. To change it
  again, use the NVIDIA Control Panel's **Program Settings** for that profile.
- **Not now** asks again the next time Luna starts.
- **Don't ask again** hides the notice on future starts. You can still
  turn G-SYNC off in **Settings → Window**.

The **NVIDIA G-SYNC** row reads the current setting for Luna. If you changed
Luna's own profile, **Turn off** can reapply Force Off there. When the driver
uses a shared profile, the row tells you which profile the change affects.
If Luna already changed that shared profile, Settings gives the manual
Fixed Refresh steps.
Luna hides the row when there is no NVIDIA driver. A test build or a Luna
running as administrator can show the status.

If NVIDIA's driver does not let Luna change the setting at all, Luna says so
in Settings and may show a notice at the top of the window. Then,
or if you would rather leave NVIDIA's "Luna" profile alone, or if the screen
still stutters while Luna is open, set it yourself: in the NVIDIA Control Panel, open **Manage 3D
settings**, **Program Settings**, add Luna's exe from the folder Luna is
installed in (`rm-luna.exe`, or the name the window's line gives), set
**Monitor Technology** to **Fixed Refresh**, click **Apply**, and restart
Luna. If the Control Panel then shows a profile of NVIDIA's for it, the
setting applies to every program in that profile. Choosing "Enable for
full screen mode" instead of "windowed and full screen mode" under **Set up
G-SYNC** helps too. With another graphics card or driver, turn variable
refresh off for `rm-luna.exe` in its own settings (AMD Software: a profile
for `rm-luna.exe` with FreeSync off), or give the monitor a fixed refresh rate in
Windows' display settings (no "Dynamic" rate).

## Chats and boards

**Your chat list comes along.** It is imported from Luna 0.6.31 or later
only. Coming from an older version, first install [Luna
0.31.0](https://github.com/nrubinmosin/luna/releases/tag/v0.31.0) over it
with its installer and start it once, then update; do not go through a
release from 0.6.32 to 0.19 on the way, or the old list is not read. The
first time the native window starts, it reads the chat list the 0.19 window
kept (from a copy of its storage; the
original is left as it was): the chats, their folders, what sat in each
group's panes, whether the sidebar was pinned, the new-chat and
notification choices, and the theme. Those choices go into Settings (the
theme to the title bar's theme button), unless you already changed them
in this Luna; coming from 0.20.0, whose import ran already, they are taken
at the first start of 0.20.1 the same way, a setting 0.20.0 still had at
its default counting as unchanged. On Windows it reads the list from Luna's data folder
(its `webview` folder), where every 0.6.32 to 0.19 kept it; that is the
folder beside Luna's exe, or `%LOCALAPPDATA%\rm-luna` where Luna could not
write beside it. A portable copy in a folder it cannot write to also uses
that fallback. It shares the chat list and other state with any install
that keeps its data there. Only if there is none there at all, it reads the
one a Luna last started on 0.6.31 left in `%LOCALAPPDATA%\rm.luna`, as 0.19
itself took it for any copy (the test build reads its own, `rm.luna.test`).
It moves or changes none of them. One that is there but cannot be read, or that is
reached through a link or junction, is not passed over for an older one:
the window says so instead. Chat colors, handoff marks, the wait guard, the delete
dialog's worktree box and the splits are not kept. Groups VI to X are gone: their chats are listed on board V. If the old
list cannot be read, the window starts with an empty list and says so in a
line under the title bar: **Retry** tries again, OK hides the line, and the
next start tries again too, for as long as the list stays empty. Chats or
folders it cannot read (a chat with no CLI or account, a folder with no
path) are left out, and a line names how many and where the old list was
copied as it was. A list a Luna before 0.3.0 left, in a format older than
0.19's, is not imported: a line says the chat list from an older Luna could
not be imported, with OK only, as trying again cannot help; OK records that
you have seen the line, and nothing else is written. Sessions
still running stay in the core. A 0.19 that never kept a chat list (only
its theme, say) has no chats to import, and nothing is said; its theme is
still taken. Once imported,
the native window keeps its own list, in `window\chats.json` in Luna's data
folder, and the 0.19 list is never read again.

**The list is kept safe.** It is the only copy of your chats, so the window
never writes over a list it could not read: if `chats.json` is there but
cannot be read (another program holds it, say), a line says so and nothing
is saved until **Retry** (or the next start) reads it. A list that reads
only in part (one from a newer Luna, or with a chat of a CLI this Luna does
not know) is used for what can be read, and the file as it was is kept
beside it as `chats.kept-<time>.json`; a file that is not a list at all is
put aside as `chats.unreadable-<time>.json`. A line names the file either
way. If a save fails, a line says so and Luna keeps trying until it works.
A list grown past 64 MB, which Luna could not load again, is not saved
either: the line says so, and deleting chats or folders you no longer need
makes room.
Luna does not quit while the list is not saved: Quit (from the tray, an
update, or closing the window where there is no tray) waits for the save,
and where it fails the window comes up with a line saying so, **Retry** and
**Quit anyway** (which quits without what was not saved). Signing out or
shutting Windows down does not wait: Luna tries once more and notes it in
its log. The window's size and place have a file of their own
(`window-state.json`), so a resize never touches the list; a file there
that is not a window's place is put aside as
`window-state.unreadable-<time>.json`, not written over, and one that
cannot be read at all is left alone and the window's place not saved that
run.

**Shared boards.** The five boards and their dividers belong to the
window. Open a chat from any target in the sidebar. If it opens over the
board, use **To board** to give it a pane. Switching focus leaves the
other terminals running. Stopping an environment leaves its places on
the board. Removing the environment clears just its places in every layout.

On the first start with saved layouts for separate targets, Luna combines
them board by board. It keeps existing positions and divider sizes where
they conflict, then fills free places. Chats that do not fit remain in the
sidebar. An empty window can inherit an environment's layout and focus.
Older versions ignore environment panes and can lose their positions if
they save the board again.

**Title bar.** Five fixed boards, I to V (the 0.19 window's groups, no more
added or removed), the layouts 1 to 4 (panes), **Clear board** (empties the
board's panes and evens out its dividers, every chat stays listed), **Auto-tile** (on: a new chat with
no free pane grows the board by one pane, up to four, and taking a chat off
the board shrinks it), and the theme. In a window narrower than 980 px the
captions "Board" and "Panes" go and Auto-tile and the theme button say less
(Auto-tile is pressed in while on), so every button stays in reach at the
smallest size. **Menu** opens Accounts, Library, and Settings. In a window narrower than 800 px, Clear board
and Auto-tile move into Menu too. A board's or a layout's button names itself (and the layout's
key) when the pointer rests on it. You can click any board's button, including
one whose sidebar is empty.

**Sidebar.** The current board's chats are grouped by target, then launch
folder. Use the arrow beside a target to fold its list. A stopped
environment has a **Start** button, and one in trouble **Open in
Environments**, which leads to [its page](environments.md). Click a folder header to fold it or open it. Its **+** starts a
new chat in that folder on that target. **+ New chat** lets you
[choose the target](chats.md#creating-a-chat) and start a stopped
environment. The pin beside it keeps the list
open. Unpin it for a narrow strip of status dots, with a marker on the
selected chat. Hover over the strip to open the list across the board,
then move away to close it. A steady green dot marks a working chat.
Yellow (amber in the light theme) means waiting for you, aqua means busy in the background, and a
hollow ring means resting. A smaller ring means Luna cannot tell, because the
chat's core is not running.

A chat row shows its account, any draft in its composer, and its pane
number. With one pane, the number is its place in the focused target's list (what
**Ctrl+digit** reaches). Folded groups and folders have no row shortcuts. On the selected row or the row under the pointer,
the pencil and bin take the place of the account. Use them to rename a
chat or open the delete confirmation. The right-click menu also offers
**Copy Luna ID** and **Copy session ID**, each with an ID hint. The second
item copies the full Claude Code session ID or Codex thread ID and is
disabled until Luna knows that ID. [Luna's tools](agents-and-tools.md#talking-to-sessions)
can use either full ID to find the chat. Rest the
pointer on a row or dot for the full chat name, account, and any draft
badge, or on a folder header for its path.

Press **F6** to focus the sidebar, then **Tab** to move through rows and
their buttons. On a row, **Enter** opens the chat, **F2** renames it, and
**Delete** opens the confirmation. **Shift+F10** or the **Menu** key opens
the row menu. Use the arrow keys to choose an item and **Enter** to run it.
Press **F6** again to return to the board.

The row menu's **Pane** buttons send the chat to a pane of the board on
screen. A chat that is not on the board takes the pane; the chat that was there
leaves the board, runs on and stays listed. A chat already in another pane
swaps places with the one there. The pane it is in now is marked. **+** adds a
pane for it, up to four. **Left** and **Right** move along the buttons.

**Dragging.** Drag a chat's row onto a pane to put it there by the same rules,
or a pane's title bar onto another pane to swap the two. The pane it would land
in is marked. **Esc**, letting go anywhere else, switching to another window or
a dialog opening cancels the move.

**A chat whose CLI has exited.** While it stays on screen, its pane says so,
also after it swaps places. Once it has been off screen, bringing it back
starts its CLI again, whether you click its row, use a **Pane** button or drag
it onto a pane.

**Panes.** The title bar shows the status, draft indicator, name, helper
counts, launch folder, model, effort, provider-colored account and context
use. Click a helper count to open the Working or Waiting tab for that chat.
Click the folder chip to open the launch folder, or hover for its label and
full path. A Git folder's chip
shows its repository name, with ⎇ for a worktree.

The **…** menu always offers **Copy Luna ID**, **Copy session ID**,
**Rename** and **Delete**. Use
**Move to pane N** and **Swap with pane N** to arrange chats on the board, or
drag the title bar onto another pane.
**Minimize** takes the chat off the board. As a pane narrows, the helper
counts shorten and effort, context, Minimize and then model move into **…**.
The model, effort, account and context are shown whole while the bar has room
for them, and shorten with an ellipsis where it has not; a long folder name
can be cut sooner. The menu offers
**Open folder** when its chip is hidden. Header **Close** and menu
**Delete** open the same confirmation as the sidebar's **Delete**.
Press **Shift+F6** to focus the pane controls, **Tab** to move between them,
and **Enter** or **Space** to use them. A bottom pane's menu opens over its title bar
where there is no room for it below, and scrolls where the window is too
low for all of it. The panes sit on the board, Gruvbox's warm tan in the
light theme and a near-black a step lighter than the terminals in the dark one,
which shows in the gaps between them as their separator. The
dividers between panes are: drag one to give the panes on either side more or
less room (each keeps at least 15% of its row or column). Each layout of each
board keeps where its dividers were left, across restarts too. A click
on a pane puts the keyboard in it. A pane whose core is being found or
replaced waits and says so; it never fails for it.

**Peek.** A click on a chat that is not on the board opens it full size over
the board, which stays as it was. **To board** seats it (a free pane, a new
one by auto-tile, or else the pane you last worked in), the menu puts it in
a pane of your choice or deletes it (**Delete**, the same dialog as a pane's
**×**: nothing goes until you confirm), and **Close** puts the board back. A click on a chat
that is on the board holds its pane up the same way (**Back** puts it
back), and so does Alt+1 to Alt+4 for the chat in that pane: the same key,
Esc or **Back** puts it back, and another pane's Alt+digit holds that one
up instead; with one pane, the click shows the chat in it. A peek opens without
giving its terminal the keyboard, and Esc closes it then. Click in its
terminal, or start typing (what you type goes to the CLI), and Esc is the
CLI's again, to interrupt it or turn a prompt down; Shift+Esc closes the
peek whatever has the keyboard. The peek's top line says which it is now.

**Keys.**

| Keys | Action |
| --- | --- |
| Ctrl+N / Ctrl+Shift+N | new chat / quick chat |
| Ctrl+Shift+1..4 (Cmd+Option+1..4 on macOS) | layout |
| Ctrl+1..4 | the keyboard into that pane; with one pane, that chat of the list |
| Alt+1..4 | hold the chat in that pane up over the board (the peek); the same key again puts it back |
| Ctrl+Shift+W | the next chat waiting for you |
| Ctrl+Tab | the next board with chats on any target, wrapping from V to I. Chats in folded folders count. If no other board has chats, stay on the current board. Ctrl+Shift+Tab is Claude Code's. |
| Esc | close a menu, a rename, or a peek whose terminal you have not clicked or typed in; otherwise it goes to the CLI |
| Shift+Esc | close the peek |
| Ctrl+= or Ctrl++ / Ctrl+- / Ctrl+0 (Cmd on macOS) | window scale a step up / a step down / back to 100% |

On Windows the digits are the keys of the digit row (or the keypad) whatever your
keyboard layout prints on them: on a French keyboard, Ctrl+1 is Ctrl with
the `&` key. A key that means nothing at the moment (Ctrl+3 with two panes,
Alt+2 with one pane or an empty second pane, Esc with nothing up) goes to
the CLI as typed. Ctrl+C and Ctrl+V are the terminal's. Neither CLI binds
Alt+digit, Ctrl+= or Ctrl+0, and the terminal sends nothing for Ctrl+=,
Ctrl+- or Ctrl+0, so the window takes them wherever the keyboard is.
Claude Code's undo is Ctrl+_ (Ctrl+Shift+-), which goes to it; Ctrl+- is
the window's, as it is Windows Terminal's.

When Library, Settings, Accounts, a chat's properties or a dialog closes, by
Esc, its ✕ or a button, the keyboard goes back to the active pane. A dialog
closed over one of those windows gives it back to that window.

While a target's core is unavailable, its chats show **no core** and
Ctrl+Shift+W skips them. Chats on other targets keep working.

A chat that starts waiting sends a desktop notification if enabled in Settings.
With multiple targets the notification names the target. Click it to open that chat.

### Chats that ask you something

A chat can end its turn with a question in its report. If the report's last
line says so, Luna shows the chat as waiting for you, in the list, in its pane
and in the status bar, and Ctrl+Shift+W goes to it. By default it looks for
`AWAITING OPERATOR` and for `QUESTIONS: 1` or more, at the start of that line,
after `STATUS:`, or after a ` · ` in it. Change the texts or turn this off in
**Settings → New chats**. Ask your agents to end their reports
that way, for example in your instructions file.

- A chat that works on with a question open (`STATUS: WORKING · QUESTIONS: 1`)
  stays **working**, with a yellow **1 question** beside it.
- The status bar counts the questions of all chats in a pill of their own, those
  that wait for the answer and those that work on.
- The notification says with how many questions, and whether the chat waits or
  goes on, where the report says either: `STATUS: SESSION COMPLETE · QUESTIONS: 1`,
  or `QUESTIONS: 1` alone, says neither. A chat that waits notifies you each
  time. Any other does when it has more questions than before, or the first
  since you last wrote; so a bare `QUESTIONS: 1` in one report after another
  notifies you once.
- It ends when you write to the chat, a command file or a skill
  (`/review`, `$review` in Codex) included, when a newer report has a status line
  without a question (`STATUS: WORKING`, `STATUS: SESSION COMPLETE`), or with
  **Clear question** in the chat's menu, in the list or the pane. Luna's own
  notices typed into the chat do not end it, nor does a message from another
  session, a command such as `/model`, or a report with no status line. After a clear, the same question repeated by a chat that goes on
  stays away.
- It stays when the chat's CLI ends and when Luna restarts, without a second
  notification, whether you open the chat again or not. A fork of the
  conversation keeps it too.
- Helpers are not marked: their parent chat hears their questions. A chat whose
  helpers still work is.
- It keeps neither the PC awake nor
  [an action set for when every session is done](power.md) waiting.

## The status bar

The row along the foot of the native window says what Luna is doing and what
needs you, and nothing in it moves: it changes only when something happens.
In a window narrower than 800 px the chat counts say `work`, `wait`, and `bg`.
Idle and background counts appear there only when positive. The update's
and the CLIs' chips gather under a **...** button.

- **Working, waiting, idle, and background chats**: each dot is the one the
  chat list marks that state with, and gray while the count is zero. A chat
  counts as background when its turn has ended and its CLI still has a
  background job running. The counts follow the core:
  a session whose state is unknown (such as a shell with no hooks) counts as
  working, as it keeps the PC awake. A chat whose CLI starts with a prompt of
  its own (folder trust, a review of hooks, a sign-in) counts as waiting, and
  a Codex chat ready for its first prompt as idle, though it keeps the PC
  awake. **Waiting** counts chats across all
  connected targets. Click it or press Ctrl+Shift+W to go to the next one,
  even on another target. The other chat counts follow the focused target
  and show zero while it is disconnected.
- **Helpers**: the aqua **N helpers** pill counts the helpers with a turn
  running and opens the list for all chats. The yellow **waiting for you**
  pill appears when a helper needs an answer or permission. Click it to
  open the Waiting tab. The status bar keeps both labels at narrow widths
  and moves account pills into **+N** as needed.
- **Review N**: Library edits waiting for review on This PC. One click opens
  **Library → Review**; the button goes once nothing waits. It keeps its
  room the way the helper pills do; on a bar too full for it and the power
  chip, it is listed under **…** instead. See [Library](library.md).
- With multiple targets the bar names the focused target.
- **Accounts**: each Claude Code account has an orange pill and each Codex
  account has a gray pill. A red dot signals an account agents are blocked
  from using. A hollow dot and muted pill signal a signed-out account.
  The meter shows the most-used window, including when several windows
  share a reset. It is green below 70%, yellow from 70% to 89%, and red
  from 90%. The percentage rounds down. The reset time rounds down to days,
  hours, or minutes. Hover for the full name, every reported usage window,
  and each reset's remaining time and local clock time. Click **+N** to
  see the accounts that did not fit. Luna refreshes the numbers about
  once a minute when the providers are reachable, and takes a Refresh
  or completed sign-in in the Accounts window right away. Open Accounts
  from the title bar's menu. The bar's account area is empty when there
  are zero accounts.
- **A new Luna** (`update 0.20.1`): click for the release notes and what the
  update does to your sessions (the ones it stops, by name, those at work
  first), then **Download and install**, or **Later** to close the panel. The
  chip then says `downloading 25%`, `stopping sessions…` and `installing…`.
  While the sessions are being stopped the panel offers **Call off**, which
  resumes the chats and leaves the update on offer. Luna closes to
  install and starts again. If it cannot first write what it holds (the chat
  list, the theme, the window's place) it does not install, the chip says
  `update: not saved`, and the panel says why:
  **Retry**, **Install anyway** (what could not be written is lost), or
  **Cancel** (sessions stopped for the update start again in their panes,
  resumed from their transcripts). Luna holds to what the panel said when you
  clicked, and stops no session it did not count: if its core has changed
  since (it restarted, say), a session started meanwhile (a chat you opened,
  a helper an agent spawned), or the installer turns out to need to stop
  sessions the panel said keep running, nothing is stopped or installed, and
  the panel shows again with what an install would do now; **Retry** and
  **Install anyway** do the same once the core is not the one the sessions
  were stopped, or kept running, in. While Luna's core is not connected the
  panel cannot tell which sessions run: it says so and offers no install
  until it can. From the
  last save until Luna closes for
  the installer, or the update is called off, the chat list takes no
  changes: a notice above the board says so.
- **A CLI downloading or failing to update** shows `CC download 31%` or
  `CX update failed` (`CC 31%` or `CX failed` where the bar has no room);
  click a failure to try again.
- **Power**: **Power** opens the panel. *Keep the PC awake while sessions
  work* is the switch; *when every session is done* arms a shutdown (or, on
  Windows, a restart, hibernate or sleep) once nothing has run for the quiet
  time you pick, with the option that agents start nothing new meanwhile.
  The chip says `awake · 2` while sessions hold the PC, `shutdown when done`
  while armed (adding `· draining` while agents start nothing new, and
  `· 2 waiting for you` while sessions wait for you, which holds the rule) and, for the last minute, `shutdown in 42s` with a **Cancel**.
  A Cancel that does not reach Luna's core says `cancel failed` with
  **Retry**: until it goes through, the shutdown is still on. While the core
  cannot be reached the chip says `power: no core` and shows no countdown,
  as none is known. While sessions hold the PC, the tray icon carries a dot
  and its tooltip says so as the chip does (`Luna — awake · 2`); the chip's
  panel names them.

Above it, **N orphan sessions** appears only while a session runs that no chat
reaches (a chat lost to a damaged list, say). **Show** lists them, each with
its title, folder, CLI, status and process: **Adopt** makes it a chat again,
seated on the board on screen, its running terminal and scrollback with it
(the session goes on; nothing is started again), offered for a session on an
account Luna lists, and **Kill** ends that one after one more question. **Kill all** ends them all after one more question;
their transcripts stay on disk. Only the sessions it asked about are ended: if
they changed meanwhile it asks again, and one a chat has taken over since is
left alone. Esc closes a panel.

## The terminal

Each chat's pane shows its CLI in the native window's terminal and takes its
input.

Luna adjusts low-contrast 24-bit and 256-color terminal text against the
cell's background in either theme. The minimum is 7:1 for ordinary text
and 4.5:1 for text the CLI marks as dim. Text that nearly matches the theme's
background uses the theme's text color, with dimming applied when requested.
With reverse video, Luna checks the swapped colors and can adjust the
displayed foreground even when it comes from the theme. Concealed text
stays hidden. Block graphics and matching colors set explicitly for both
foreground and background keep their colors.

When Luna turns from light to dark or back, a running Claude Code chat in an
environment, or on This PC under Linux or macOS, changes its own colors with
it, if its theme (`/theme`) is set to auto. On Windows, a Claude Code chat on
This PC cannot see Luna's colors for itself, so with the theme at auto, or at
**Luna**, Luna keeps a small theme file in the account for it ([what Luna writes](accounts.md#what-luna-passes-at-every-start)).
Codex takes its colors as it starts and keeps them.

- **Ctrl+Backspace** deletes the word before the cursor, on This PC and in a
  Docker environment alike.
- **Tab:** Tab and Shift+Tab go to the CLI when its terminal has the keyboard,
  including in the peek. To move through the pane controls, press Shift+F6
  first, then use Tab or Shift+Tab.
- **Copy:** select with the mouse (drag; a double-click takes a word, a
  triple-click a line). Ctrl+C over a selection copies it and clears it; with
  nothing selected it interrupts the CLI. Ctrl+Shift+C and Ctrl+Insert copy and
  clear it too. Where the CLI takes the mouse, as both do in a chat, a plain drag
  selects in the CLI and Shift+drag in Luna's terminal. To copy a command,
  drag without Shift: the CLI knows which line breaks it only drew, and a
  command it wrapped over several rows comes out as one line. Shift+drag
  copies the rows as you see them, each on a line of its own, and says so
  when there is more than one. Selecting with Shift alone copies nothing;
  whether a plain drag copies by itself is
  [Copy on select](settings.md#sections), and Ctrl+C copies it otherwise (in
  a Docker chat, see [Terminal input and clipboard](chats.md#terminal-input-and-clipboard)).
- **Paste:** Ctrl+V, Ctrl+Shift+V or Shift+Insert (Cmd+V on macOS). Text goes
  in as a paste the CLI can tell from typing, without the control characters
  it may hold (all but tabs and line breaks), so a pasted text never acts as
  keys. What you type while the clipboard is being read goes in after it. If the
  clipboard does not answer within 5 seconds the paste is dropped, the
  terminal says `[paste dropped: …]`, and what you typed goes on. While
  the terminal is coming back to a running chat it says
  `Reattaching to the session...` and takes no keys until it has caught up;
  if that takes too long, or output went missing on the way, it starts the
  chat over.
- **Files on This PC:** files copied in Explorer and pasted, or dropped on a terminal from
  outside the window, are typed in as their paths, each in quotes, the way
  the CLI attaches them. The paths point to the original files. A path with a
  control character in it (or, on Windows, a `"`) cannot be typed whole, and
  the files are not pasted.
- **Images on This PC:** a screenshot or another picture on the clipboard, with no text
  and no file beside it, presses the CLI's own image-paste key (Alt+V for
  Claude Code, Ctrl+V for Codex), which reads the clipboard itself; so does a
  paste when the window can read no clipboard format.
- **Files and pictures in Docker chats:** paste a picture or copied files,
  or drop files on the terminal. Luna copies the selected files into the
  environment and pastes their guest paths into the original pane. If the CLI recognizes a path
  as an image, it attaches the picture. You can keep typing while the
  transfer runs, and text pastes still work. You can switch focus or open a
  dialog while it runs. The chat leaving the board, ending or restarting,
  or the environment connection closing or changing stops the transfer.
  Leaving the board shows a Luna notice and leaves a message in that chat
  when it is shown again. **Cancel** closes the progress strip immediately
  and stops the paste before Luna sends it. You can send up to 20 files at
  a time, 32 MiB each and
  100 MiB total. Put folders in `projects` or clone them there. Deleting the
  chat removes its copies. Each environment keeps up to 1 GiB and 1,024
  published batches, removing the oldest first when a batch is published.
  Active transfers can temporarily use extra space.
- **Scrolling:** the wheel, or Shift+PageUp and Shift+PageDown, go through the
  lines above the screen; typing goes back to the bottom. Where the CLI takes
  the mouse, the wheel is its.
- **Look:** the window's font (Cascadia Mono), at the window's scale, and its light or dark theme;
  the cursor never blinks, and is hollow while the terminal does not have the
  keyboard. Box drawing and block characters are drawn as shapes, so frames
  join up at any size.
- **Links are plain text:** nothing in the terminal opens a browser.
- **The core:** while Luna's core is being found or replaced the terminal
  says it is waiting for it, and starts or resumes the chat once it is up;
  so it does when the core closed every chat for a shutdown of the PC that
  you then called off.
- **A flood of output:** if a CLI writes faster than the terminal can show
  for long, the terminal drops the excess rather than eat memory, and says
  `[dropped … of output: the pane fell behind]`.
  When a chat ends, the terminal says `[session exited]`; keys the CLI did not
  take are said there too.

![Four chats in one window](../screenshots/panes.png)

![The dark theme, two panes](../screenshots/dark.png)
