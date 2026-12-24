# Chats

A board can show chats from **This PC** and Docker environments side by
side. When you have more than one target, each pane shows the target name
before the chat title. Click a pane to work in that target. Quick chat
and [Accounts](accounts.md) start on the focused pane's target. With no
target in focus they use **This PC**. You can switch targets inside Accounts. If the window is still loading a saved
environment pane, wait for that target or select a connected pane.
If quick chat opens a dialog after you switch panes, the dialog still
uses the folder and accounts of the target where you started it.
If that target is offline, quick chat opens **New chat** there. You can
start a stopped environment or wait for the connection.

The sidebar lists **This PC** first, then environments in the order you
added them. Each group shows its connection state and the current board's
folders and chats. Click the arrow beside a target to fold or expand it.
Luna remembers each group separately. **Start** beside a stopped
environment starts it and shows progress. Opening the group or a saved
chat leaves the environment stopped.

To start your first chat on a target, click its name in the sidebar. If
there is no pane for it on the board yet, Luna opens an empty pane over
the board. Choose **New chat** or **Accounts** there. Press **Esc** to go
back. Each target has its own chats and accounts, even when names match.

If a target becomes unavailable, its listed chats stay visible. Its
panes block input until the connection returns. Point to a dimmed control
to see why it needs a connection. Typing in a disconnected
pane never sends text to a neighboring chat. Other targets keep working.

When a pane reconnects to a running chat, you can scroll back through up
to 5,000 lines of earlier output still in the core's buffer. The CLI can
clear or redraw that history when it resizes.

With multiple targets, waiting notifications name the target. Each
environment can send one per 30 seconds. Click to open the chat on its
board, even after reconnecting. If Luna is still reading the board or
chat list, the last click wins across all targets. Removing the environment or the chat
disables that shortcut. Use **Retry** in a group if its chat list could
not be read. New chats also need the board on This PC to finish loading.
Docker approval questions show their target too. Switching panes leaves
the question and your answer with the connection that asked it.

## Session Properties

Choose **Properties…** from the pane's **…** menu or the chat row's context
menu. Open the row menu by right-clicking or using Shift+F10. The panel reads
the session when you open it. Its Luna ID identifies the chat on its target.
Its conversation ID is the one Claude Code or Codex uses to resume.

Select any field to copy its text. IDs and paths also have copy buttons.
**Launch** includes the redacted command and **What Luna applied**, which
explains each setting. Launch details from before the current core may be unavailable.
Unrecognized launch models and effort levels show their length. A Codex
reroute appears under **Current turn** while the last answered model stays
visible.

On **This PC**, choose **Open in viewer** in **State** to read the
reported transcript in the board's read-only file viewer. A guest's
Library receipt does not open a same-named entry on This PC.

**MCP** shows when Luna last received an authenticated request for the
session. Open the panel again to refresh the reading. For a terminal chat,
use `/mcp` in Claude Code or `/mcp verbose` in Codex to see other servers.

**Library** records instructions and skills Luna verified at launch, including
skills it hid and why. Use **Open** by an entry to select it in Library.
Hand-edited account files have no Library entry.

![The new-chat dialog](../screenshots/new-chat.png)

## Creating a chat

**New chat** (Ctrl+N) shows **Target** first when you have environments.
Luna selects the focused pane's target. With no target in focus it uses
the last one where you created a chat, or **This PC** for your first chat.
A folder's **+** opens on that folder and its target. Luna keeps the
opening folder or the folder you chose in the list or browser if that
target reconnects. Choosing a different target loads its folders,
accounts and models. Check the settings again
and confirm any trust choices for that target.

Choose **Start** beside a dimmed environment to start it here. Wait for
the connection, choose a folder and account, then click **Create**.
Opening the dialog alone leaves a stopped environment stopped. If you
already chose **Start** in Settings or the sidebar, the dialog follows
that start. The sidebar shows **Starting…** whichever control you used.
If Start fails, the dialog explains why and recovers when the connection
returns. Canceling leaves no chat, even if the environment finishes starting.

The dialog asks for a folder and an account, plus the **Git worktree**
and **Luna tools** checkboxes. **Luna tools** asks for Luna's MCP tools at the chat's launch
([agents](agents-and-tools.md)), which it gets where Luna can set them up then; a chat without them can still be typed into, and have
its model's questions answered, by another of your chats that has them
([Talking to sessions](agents-and-tools.md#talking-to-sessions)). They start as Settings has them
(worktree on, tools off) or as kept for the folder: flipping one
is for that chat only, "back to …" undoes the flips, and "keep for this folder"
makes them the folder's own start; kept as Settings has them anyway, the folder
goes back to following Settings. Picking another folder starts the boxes the
way that one does, and a chat made with Ctrl+Shift+N takes that start.
The folders are listed in alphabetical order, the selected one highlighted
where it stands. New chat selects
the folder you opened it on, the last folder you made a chat in on that
target, or the only listed folder. If there is no selection, **Choose a
folder** appears beside the disabled Create button. The **x** forgets a folder
that holds no chats. Forgetting the selected folder clears the selection.

In an environment, **Browse...** opens in the selected folder, or in
`~/projects` (`/home/agent/projects`) when you have yet to choose one.
Choose **Use this folder** to select it, or browse elsewhere. The browser
accepts absolute Linux paths, `~`, and paths
starting with `~/`. To make a project
folder, open its parent under `~/projects`, choose **New folder**, enter
its name, and choose **Create folder**. Luna selects the new folder.

The window uses `~` for `/home/agent`. Hover over a shortened path to
see the full path. The pane menu's **Copy folder path** copies the full
working directory Claude Code or Codex reports. Docker approval always
shows the full working directory.

The account decides which CLI runs, and the rest of the dialog follows. An
account the status bar knows to be signed out is marked "signed out" in the
list: a chat on it opens on the CLI's own sign-in. Renaming the account the
dialog last opened on keeps it the one it opens on.

A folder a chat could not start in is said under the folder list, and Create
waits until another is picked: one that no longer exists. A chat whose folder
has gone since says so in its pane instead of starting.

**Git worktree** is offered only for a folder in a git repository: both CLIs
make their worktree with git, so outside one the box is not there and the chat
starts in the folder itself. Ticked, it is a flag passed to the CLI
(`claude --worktree`, `codex --worktree`) and nothing more: **Luna does not
create or remove worktrees.** The CLI makes the worktree, and what becomes of it
is the CLI's:

- **Quit, an update, a core restart, the PC shutting down:** the worktree and
  everything in it stay, worktrees nested in it and their uncommitted files
  included, and the chat resumes in it at the next start. Luna ends Claude Code
  with a signal rather than its quit keys, so it runs its exit hooks and leaves
  its worktree alone.
- **Deleting a running chat:** The dialog closes immediately and the chat
  leaves the list and every board while the CLI quits in the background. If
  deletion fails, Luna shows a notice. Claude Code leaves as it would on your
  own Ctrl+C. A worktree git sees as clean (no change to a tracked file, no new
  file git would add, no commit) in a session you never named is removed, its
  branch with it, and what git ignores in it goes too: nested worktrees under
  its `.claude/worktrees/` among them. Anything else is kept: its "Exiting
  worktree session" question is answered Keep. To keep a clean worktree,
  commit to it, or leave a file git would add in it, before you delete the
  chat. Luna lets the removal finish and shows a notice naming the chat while
  Claude Code works. Luna waits for the removal before it quits or installs
  an update.
- **Deleting a chat that is not running:** nothing is removed. No Claude Code
  runs to leave, and Luna does not start one only to delete its worktree:
  remove it yourself with `git worktree remove` if you no longer want it.
- **Codex** keeps its worktree whichever way the chat ends: Codex removes one
  only when you pick Remove in its own worktree picker.

To isolate work some other way, create a worktree yourself with `git worktree
add`, open the chat in it as its folder, and remove it when you are done.

**A folder without git** is a folder like any other. Nothing in Luna needs a
repository: chats, helpers and leads run there on both CLIs, the Git worktree
box is simply not shown, and a chat started without the dialog (Ctrl+Shift+N)
in a folder whose kept start asks for a worktree starts in the folder itself.

These boxes add something to the CLI only when you ask for it:

- **Trust this folder for this account** saves Claude Code's
  `hasTrustDialogAccepted` decision in the account's `.claude.json`. Leave it
  unchecked to decide in the chat. Claude Code requires this choice before
  it can start in a new Git worktree.
- **Trust this project for this chat** lasts until you delete the chat.
  Deleting the chat clears its grant. The project is the Git checkout root,
  the main repository for a verified linked worktree, or the folder you
  chose outside Git. The dialog shows the project folder when it differs
  from your choice. Luna passes the grant on start and resume while the
  approved directory still matches. If it changes, or you leave the box
  unchecked, Codex handles consent. Accepting Codex's own prompt can still
  save an account-wide decision. Existing entries in `config.toml` still apply.

**Ctrl+Shift+N** opens the dialog instead when the folder is not trusted in the
account, since whether to trust it is yours to say.

Under each setting the dialog says where its value comes from: the file that
sets it, or that the CLI picks. Where no file
names a model, the dialog names the one the CLI runs on by itself, where the
CLI says which, and lights the effort that model starts on, where Luna knows
it. Luna passes only what you pick in
the dialog, for this chat alone; the line then offers the way back. The rest is
the CLI's own, as in a terminal: a new chat goes by its files, and a resumed
one comes back in the mode the CLI saved with the conversation (Claude Code
does not bring back `bypassPermissions` or `default`, and goes by its files
there). Modes are named as in the CLI's settings files.
Ticking or clearing **Trust this project for this chat** reads them again,
since Codex takes a project's `config.toml` only where it trusts the project.
Create waits until the files have answered. A file Luna cannot read is named
at the top. A setting no other file gives then reads **not known**, and the
chat goes by that file all the same.

**Claude Code:**

- Model: a drop-down of the models Claude Code offers this account, as its own
  `/model` does, older versions under **More…**. The first line passes no
  model and names the one your settings files give, or Claude Code's own
  default, such as **Default · Opus 5.6**. Claude Code says which that is when
  Luna asks it, which can take a few seconds the first time; until then, and
  where it does not say, the line reads **Default**. So it does for an account
  that is signed out, and where a variable such as `ANTHROPIC_MODEL`, in a
  settings file or in the system, may choose another model. A model you
  pick is passed by its full id, such as `claude-opus-5-6`, so the chat stays on
  that version. To follow a family, set its alias (`opus`) in Claude Code's
  settings. Luna reads the list from the account's own Claude Code cache, or
  asks Claude Code for it in the background. For an account that has never
  signed in, it lists Claude Code's aliases.
- Effort: `low/medium/high/xhigh/max` and `ultracode`, each with the hint
  Claude Code gives it, if any, as a tooltip. The level lit is the one the
  settings files keep for the model, else the model's default; the line under
  it names the file and key. With an alias, a default Claude Code has not
  named, or a model whose default level Luna does not know, none is lit:
  Claude Code picks by its own settings (what `/effort` saved for the model)
  or the model's default. For a full id the dialog offers the levels Claude
  Code lists for it, none for one that takes no effort, such as Haiku 4.5. The
  account's top-level `effortLevel` counts only for older models, as in Claude
  Code; a project's or a managed one counts for every model.
  A level you pick is passed as it is and stays when you pick another model.
  Whether the model takes it is up to Claude Code: 2.1.354 ignores a level it
  does not know and runs at the default.
- `permissions.defaultMode`: `default` (asks before edits and commands),
  `acceptEdits`, `plan`, `auto`, `dontAsk` (refuses what is not allowed
  already) and `bypassPermissions`. In `auto` Claude Code decides
  for itself, with its own review of risky actions. Where that review cannot
  run at all, it starts in its Manual mode, which asks first; where it cannot
  judge one action later on, it refuses that action ("Auto mode could not
  evaluate this action and is blocking it for safety"). With no mode set,
  Claude Code picks: 2.1.354 starts a chat in auto mode. `auto` and
  `bypassPermissions` count only in the account's settings and in managed
  ones. Claude Code ignores them in a project's own files, trusted or not,
  and goes by the account's mode; the dialog shows that one. A value that is
  no mode is dropped too, and the mode of the file below it counts.

Isolation runs `claude --worktree` (Claude Code 2.1.325's `-w, --worktree
[name]`), which makes `<folder>/.claude/worktrees/<name>` on a
`worktree-<name>` branch. Claude Code branches it off origin's default branch as
last fetched, and fetches itself only once a day: Luna does not fetch first.

**Codex:**

- Model: a drop-down from Codex's own catalog, in Codex's order: the list it
  caches for the account (`models_cache.json`), or `codex debug models`
  directly for an account that has never run; never another account's, since
  what an account may run follows its plan. The first line passes no model and
  names the one `config.toml` gives, or Codex's own default, the first model
  of its catalog, such as **Default · GPT-6**.
- Reasoning effort as that model takes it (`low … ultra`, each level's
  description as a tooltip). The level lit is the one a settings file names,
  else the model's default. With neither known, none is lit and Codex picks.
- `approval_policy`: `on-request` or `never`.
- `approvals_reviewer`: `user` (you answer what Codex asks) or `auto_review`
  (a reviewer model approves or declines, and the turn goes on). It matters
  only where Codex asks.
- `sandbox_mode`: `read-only`, `workspace-write` or `danger-full-access`. With
  `read-only` picked, `network.enabled` gives its commands the network. Luna
  passes that pair as a permission profile of its own for the run, since
  Codex has no `sandbox_mode` for it.
- Each of the three is picked and passed by itself. What Codex's
  `--approve-for-me` turns on is `on-request`, `auto_review` and
  `workspace-write` together. `never` with `danger-full-access` is passed as
  `--dangerously-bypass-approvals-and-sandbox`.
- A value of `config.toml` the dialog has no button for, such as a `granular`
  policy or a profile in `default_permissions`, is shown as it is written. A
  config saying `approval_policy = "untrusted"`, which Codex 0.169 refuses to
  start on, is named in an error and the chat is not started, unless a
  project's own config may say otherwise, when Codex decides.
- 0.20.0 started every new Codex chat in `never` with `danger-full-access`
  whatever `config.toml` said, so on its first start 0.20.1 or later moves each
  Codex chat saved with that pair to neither set, once, and names each in
  Luna's log. Luna cannot tell those from one where you chose that pair
  yourself, so pick it again where you meant it: it is not moved a second time.
- What a sandbox holds is Codex's own, not Luna's. Seen on Windows with Codex
  0.169.0: `read-only` writes nothing, `workspace-write` only the folder and
  temp (not `.git`); both read what you can, and their "no network" stops
  only tools that follow proxy variables (see
  [CLI compatibility](../cli-compatibility.md)). Where your account names no
  `windows.sandbox`, Luna passes `unelevated` so Codex can run commands at
  all; one you name is left as it is.
- Isolation runs `codex --worktree` (Codex 0.169.0): Codex checks the current commit out into
  `<account>/worktrees/<4 hex>/<repo>` on a detached HEAD. A resumed chat goes
  back into that checkout.
- **Settings → Agents → Trust hooks in trusted Codex folders** is on by
  default. When you start or resume a chat or helper, Luna approves new
  and edited hooks in the project's `.codex/hooks.json` and
  `.codex/config.toml` for that run. This applies to project layers Codex
  loads. For account trust, Codex checks the folder, then its project
  root, then its repository root. The first saved decision wins. A
  nested clone does not inherit the outer repository's trust. A trusted
  folder in Luna's Settings separately covers its subfolders. Sending
  another turn to a helper starts a new process too.
  **A hook an agent writes in a trusted folder can run outside Codex's
  sandbox in the next session or on resume without asking you.** Luna
  leaves user and plugin hooks to Codex.
- When you start an isolated chat from a main checkout under a trusted
  root, Luna approves eligible hooks from that checkout. Codex can run
  them in the worktree it creates under the account, even outside the
  trusted root. A command that uses a relative path can run a different
  copy of a script there.
- On resume, the requested folder must match the one saved by Codex.
  A registered worktree with its own `.codex` directory uses hook
  declarations from the main checkout. The directory can be empty.
  For trust granted only through Settings, both locations need
  to be under trusted roots, except when an isolated chat resumes in its
  saved worktree under that account, still registered to the same trusted
  main checkout.
- Codex can prompt for hook review in a chat. A helper skips
  untrusted hooks and its spawn result lists up to 64 of them as
  `skippedProjectHooks` with their event, command and `reason`. Long commands
  are shortened. For `folder outside codexTrustedRoots`, start the helper
  in a folder inside a trusted root, including when you create a worktree
  for it. For `.codex directory outside codexTrustedRoots`, check the main
  checkout's location too. Other reasons include `project layer not trusted
  by Codex` and `hook launch state exceeds 8192 bytes`. A hook with a field
  that Luna does not know is never approved for you. The reason names the
  field, and you can review the hook in Codex with `/hooks`. The same goes for
  an MCP tool hook whose `input` has a number with a fraction or an exponent,
  one beyond 64 bits or a negative zero.
  If the list of
  size omissions was truncated, a later skip can say `not granted at
  session start (launch state limit reached)`. A reason alone means
  Luna could not inspect a path, file or declaration. Later skips appear
  when `luna_session_get` includes `settings`. Luna leaves the account's
  saved decisions in place.
- Turn the switch off to restore the previous behavior. Under a trusted
  root in Settings, Luna grants eligible hooks at the first launch and
  keeps only matching original grants on resume. Later changes can show
  as `added after the session started` or `changed since the session started`.
  Elsewhere, Codex handles review. A running process can keep hooks in
  memory. The declaration hash covers the command text, so a script it
  invokes can change independently.
- Luna's New Chat creates a new session and checks its hook declarations
  again. Codex's `/new` opens another thread inside the running process and
  keeps the pane's existing grant set.

**What the dialog shows is read from the CLI's files** for that account in that
folder.
Claude Code: the account's `settings.json`, the project's
`.claude/settings.json` and `.claude/settings.local.json`, then the machine-wide
managed file and its `managed-settings.d` drop-ins. Claude Code
also has registry and server-managed settings, which Luna does not read or
show.
Codex: its machine-wide `config.toml`, the account's, then the
project's `.codex/config.toml` where Codex trusts it, then the managed ones.
What you pick belongs to that chat and is never remembered as a default.

A chat from an earlier Luna keeps the settings it ran with, now in the CLI's
words: `auto-review` is `on-request`, `auto_review` and `workspace-write`, and
`read-only-net` is `read-only` with `network.enabled`.

**Ctrl+Shift+N** takes the folder and account of the chat on screen.
If there is no chat on screen or its folder is gone, it uses the folder
and account New chat would select on that target. It opens the dialog
when you need to choose a folder or account. Quick chat passes no setting, so
the CLI goes by its own files, and uses the folder's saved choices for worktree and Luna tools. A new
chat opens in a free pane or grows the board when **Auto-tile** is on. If
there is no room to add a pane, the chat opens full size over the board.

## The pane title bar

The title bar shows the chat's status, name, helper counts, launch folder,
model, effort, account and context use. Click the folder chip to open the
launch folder in the file manager, or hover for its label and full path. The chip
shows the repository name for a folder in Git. For a worktree it shows the
main repository's name with ⎇.

Open **…** for **Copy Luna ID**, **Copy session ID**, **Rename**,
**Delete**, and the details and controls that do not fit. The copy items
copy the full IDs and show hints where space permits. **Copy session ID** is disabled
until the Claude Code session ID or Codex thread ID is known.
**Minimize** takes the chat off the board.
**Close** asks before deleting the chat.
See [The window and panes](window.md#chats-and-boards) for board controls.

## Status

A chat shows **working**, **waiting** (for you), **background** or **resting**,
and **no core** while Luna's core is not running.
Luna reads status from the CLI's own signals, including Claude Code's hooks
and session files or Codex's hooks and rollout. Background means work such as
a shell or scheduled task is still active between turns; a chat whose own
turn is over while a helper of it still works on its answer reads background
too ([helpers](agents-and-tools.md#helpers)). See
[what counts as active](power.md#what-active-means).

A chat entering **waiting for you** raises a desktop notification when enabled.
Clicking it opens the chat. Configure the notification sound in Settings.

## Titles

Titles are the CLI's own. Claude Code names a session from its opening exchange
(the title it puts on a terminal tab) and writes it to the transcript; a
`/rename` wins over it. Codex threads use their name from
`session_index.jsonl`. The opening prompt stands in until a title exists. Rename
with the pencil on a sidebar row, **Rename…** in its right-click menu, or **Rename** in the pane's **…** menu.
Luna keeps the name you set.

## Going on with a chat on another account

Luna moves no chat between accounts (that went in 0.20). To carry on with one
on another account, say when its account nears a limit, do it by hand. A
chat with Luna tools knows these steps: `luna_guide_get` gives them under the
topic `moving`.

1. Have the old chat write down where the work stands, in a file in the
   project, with the paths of what the new chat will need, its own
   scratchpad included (Claude Code keeps one per session, under the system's
   temp folder). If the old chat runs in a worktree its Claude Code made, the
   file and anything else the new chat needs go outside that worktree (see
   step 2).
2. Start a new chat on the other account in the same project, and point it at
   that file. If the old one is a Claude Code chat running in a worktree its
   CLI made, start the new one outside that worktree: deleting the old chat
   lets Claude Code remove it when git sees it clean ([Creating a chat](#creating-a-chat)).
3. Let the old chat's helpers finish, or stop them, then delete the old chat
   with them: in its Delete dialog, tick **Also delete the N helpers its
   agent runs**.

If the old chat cannot write the file (its account is blocked), another chat
of yours with Luna tools can: it reads the old chat and its helpers with
`scope: "all"`.

What does not come along:

- **Helpers.** They stay on their own accounts and answer only the old chat.
  The new chat, given Luna tools, can read them and wait on them with
  `scope: "all"`, but cannot send to, answer, stop or delete them. Their
  transcripts stay in their accounts' folders.
- **The scratchpad** (Claude Code). It stays where it was, under the old
  session's id, and nothing deletes it with the chat; the new chat has a
  scratchpad of its own and finds the old one only at the path it is given.

## Terminal input and clipboard

[The terminal](window.md#the-terminal) covers selection, copy, paste and
scrollback. Alt+Left and Alt+Right move a word where the CLI supports that
movement. In a Docker chat, Luna copies pictures and files into the
environment and pastes absolute paths such as
`/home/agent/pasted/2ad319/Meeting-Notes.txt`. Spaces and shell-special
characters become hyphens, and duplicate names get a number. Ordinary
paths need no quotes. The window and the environment core must match.
Copies made with the original attachment layout keep their paths until
they expire. Luna deletes environment attachment copies after five days,
even if the chat still exists. Expiry leaves unrelated files in legacy
attachment folders. The CLI's own transcript may still contain what it read.
See [The terminal](window.md#the-terminal) for transfer progress and limits.

In a Docker chat, drag to select in the CLI's fullscreen view. If the CLI
copies on selection, Luna puts up to 100,000 UTF-8 bytes on your clipboard.
After a reported selection and before other input, you can also press
**Ctrl+C** in Claude Code or **Ctrl+O** in Codex. Codex uses **Ctrl+O** to
copy its latest reply. Keep the pane focused until the copy completes.

Guest output can substitute the text during that brief copy window. The
pane shows the character and line counts and a clipped first line of what
reached the clipboard. Check the strip before pasting.

For a long selection or when a CLI copy does not arrive, hold **Shift** while
dragging to select in Luna's terminal, then press **Ctrl+C** (**Cmd+C** on
macOS). In an environment, use this selection method for text you plan to
paste into a shell so you can see exactly what you selected.

When the chat runs on Linux or macOS, **Ctrl+Z** and **Ctrl+Shift+Z** use
the CLI's composer undo shortcut when Luna can verify it. Claude Code uses
Ctrl+_ and supported Codex versions use Alt+Z. Both chords do nothing when
the CLI's version or keybindings leave the undo shortcut uncertain. This
applies to Docker chats even when the Luna window runs on Windows. Windows
chats and sign-in terminals use the CLI's native keys.

In a chat on This PC, **Ctrl+G** opens the whole prompt you are writing, pasted
parts included, in the [editor you set](settings.md#sections), or in Notepad on
Windows if you set none. Save and close it, and the text is back in the prompt.
Both CLIs do this themselves: Luna gives them the editor as `VISUAL`. If
`VISUAL` or `EDITOR` is already set where Luna was started, or in the `env` of
Claude Code's settings, that one stays; if Luna cannot read those settings, it
gives none. On macOS and Linux with no editor set,
Codex says that none is. Until the editor is closed, messages from agents
wait, as they do for a draft, and Claude Code leaves its terminal blank. In a
Docker chat Ctrl+G goes by what the environment has set.

## Opening a file from a chat

Hold **Ctrl** (**Cmd** on macOS) and point to a file path in the terminal.
Luna underlines a recognized path, shows a hand cursor, and displays the
resolved target in the pane. Long targets wrap. If the preview takes more
lines than fit, scroll the wheel over the link while holding the key.
Relative paths use the session's start folder, including a worktree known at launch,
regardless of a later `cd`.
A token counts as a path if it contains a slash or backslash, has a file
name extension, is a dotfile like `.env`, or is a local `file://` URI.
Plain words and dotted version numbers are not links. Docker chats offer
no file links yet: the viewer reads only files on This PC.
Quotes can enclose a path with spaces. Luna recognizes
`path:line:column` and terminal hyperlinks to local files.

Click while holding the key to open the file in a read-only panel over the
board. Text files show line numbers. If the link includes a line number,
Luna scrolls to it and highlights it. Markdown opens rendered unless the
link names a line, and you can switch between Rendered and Source.

A link in rendered Markdown can open another local text file in the same
panel. Relative links use the displayed file's folder. Luna shows a message
for unsupported links and for files it can't read, including missing files,
binary files, and files over 2 MiB.

Source wraps long lines and lets you select and copy text. **Ctrl+F**
(**Cmd+F** on macOS) opens Find when the viewer has keyboard focus and no
panel or dialog is in front. Find switches rendered Markdown to Source.
The terminal keeps the shortcut while it has keyboard focus.
**Open folder** opens the file's parent in the file manager.
**Open in editor** opens the file in the [editor you set](settings.md#sections),
including files the viewer can't preview. Windows uses Notepad for files on
This PC when the setting is blank.
If the editor can't start or the file fails the local-file check, the
viewer shows a message.
If the file changes on disk, **Reload** refreshes the displayed snapshot.

The terminal keeps the keyboard when the panel opens. Click inside the
panel to focus it, or use Escape or the close button to dismiss it.
