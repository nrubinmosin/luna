# pty and launch

How a session is started, what it is started with, and how its terminal is run.

## Responsibility

- Lay out each CLI's command line and environment from what the start has
  settled: `claude/launch.rs` and `codex/launch.rs` are pure (they read no
  environment, disk or Luna state, and log, write, register or mint nothing).
- Settle a start under the chat's spawn gate (`pty/start.rs`; a helper's turn in
  `background/command.rs` through the same functions): the MCP token and
  registration, the settings, MCP and instructions files, and the
  library pass, what the sandbox takes from this machine; then spawn in
  a pty (`pty/spawn.rs`).
- Keep the scrollback, answer terminal queries, read the screen, and write
  input the way each CLI needs it.
- Say what each start applied: the builders return `applied::Applied` items
  beside the arguments ([ADR-0016](../adr/0016-luna-is-a-runtime.md)), and
  `Launch` carries them. The goldens check that every flag, `-c` key and
  variable of a start is named by an item (`Redact::assert_shown`). The core
  keeps a redacted launch record for Session Properties with the chat's
  registry entry or the helper's entry. It stays there when the process
  stops. Codex helpers add the ledger of thread overrides when the prepared
  request is sent.
- Finish a process's spec in one place, `pty::finish_spec`: `TERM` for a
  pane's CLI, the folder it starts in, and the variables it goes without
  (`removed_env`), each as applied. `Launch::finished` runs it before the
  golden capture, and `command_for` at the end of a helper's turn.

## Key modules

| Path | What it holds |
| --- | --- |
| `pty/mod.rs` | the session map, `PtyManager`, `manager()` (the one per process) |
| `pty/start.rs` | `ensure_claude_session` / `ensure_codex_session`: what a start settles under the chat's spawn gate, then the command line |
| `pty/spawn.rs` | the shared spawn, scrollback (`Scrollback`), `pty://output` / `pty://exit`, cursor queries answered |
| `pty/control.rs` | write, resize, keys, kill, quitting the way a person would, delete, orphans |
| `pty/screen.rs` | the screen drawn (`vt100`) and kept per session (`Drawn`), composer and draft, terminal modes and title, Codex key events on Windows; `SessionMeta` |
| `pty/probe.rs` | `ActivityProbe::working_dir()`, `sessions_meta` (every chat's look, one call a tick) by provider, tails, sweep of hook and MCP files |
| `stamped.rs` | what is read off a file, kept while its length and change time stand (`ByStamp`) |
| `patience.rs` | work on a disk that may not answer, waited for only so long, on 4 threads at most for each kind and account folder: with all of a folder's stuck there is no answer from it either, and the others go on |
| `claude/launch.rs` | Claude Code's arguments and environment (`chat_args`), the settings file's hooks and `tui`, the helper's settings (`HelperSettings`; the helper's command itself is built in `background/command.rs` `command_and_open`) |
| `codex/launch.rs` | Codex's arguments and environment, approval, reviewer and sandbox overrides, the profile for `read-only` with its network, `TUI_NOTIFICATIONS`, `copy_on_select_override`, Luna's MCP server |
| `applied.rs` | the items Luna may apply, each with its class and why |
| `editor.rs` | the editor of Settings as a program: for Open in editor, and as `VISUAL` for a chat's Ctrl+G |
| `golden.rs` | placeholders that make launch golden tests stable |

## Command lines

A chat's model, effort and modes go as flags only where the person picked them
for that chat, at every start and resume alike. The window sends an empty
value for the rest, and no flag goes: the CLI goes by its own files, and on a
resume by the modes it saved ([providers](providers.md#defaults)).

**The editor for Ctrl+G.** Both CLIs open the prompt in the editor `VISUAL`
names. The window sends the one of Settings with a chat's start on This PC
(`editor`, none to an environment), and the core gives it as `VISUAL` where
neither that nor `EDITOR` is in its environment or in the `env` of a Claude
Code settings file, or where one of those files will not read and may name
one (`editor.rs` `for_chat`): the program by its full path, as
Open in editor finds it, so that neither CLI looks for it in the project. Helpers
and sign-ins get none. `EDITOR` is never set: git reads it, but not `VISUAL`, in a
terminal that says it is `dumb`, as the shell of a Codex agent does, and a `git
commit` without a message would wait there for a window nobody told the agent
of. In a Claude Code agent's shell `GIT_EDITOR` is `true`. Another program that
reads `VISUAL` by itself would open the editor from either shell.

While the editor is open, a message typed in would be lost (Codex) or sent with
the prompt (Claude Code). So a chat whose prompt is in the editor counts as
holding a draft (`pty/control.rs` `has_draft_at`). Three things say it is:

- Bracketed paste went off after it had been on (`pty/screen.rs`
  `Modes::away`). Both CLIs turn it off for as long as the editor has the
  prompt, whatever key opened it.
- The CLI's own line (`editor_open`), taken only where the CLI draws it: for
  Claude Code between the composer's two rules, for Codex in bold under the
  composer. The same words in a reply hold nothing.
- The key itself, until the screen has answered it (`Session::editing`,
  `opens_editor`): Ctrl+G, and for Claude Code Ctrl+E right after Ctrl+X. A
  key in a paste or a terminal's report is none. If the CLI has not let go of
  the terminal `EDITOR_SETTLE_MS` (10 s) later, the key opened nothing and its
  hold is over, also where a dialog covers the prompt.

Meanwhile Luna presses no Ctrl+S either, to type around a draft that a slow
Claude Code still shows (`agents/delivery.rs` `stash_and_type`).

Once the editor has had the prompt, the hold ends when the composer is back, which is read as a message is about
to be typed in, so it needs nobody to focus the pane. The text that comes back
is a draft like any other.

**Claude Code:**

```
claude [--model <id|alias>] [--effort <a level of the model's, or ultracode>]
       [--permission-mode <mode>] [--resume <uuid>] [--worktree[=<name>]]
       --settings <data>/hooks/<chat>.json [--agent <name>] [--mcp-config …]
       [--append-system-prompt-file <data>/hooks/<chat>/CLAUDE.md]
       [--system-prompt-snapshot off] [--plugin-dir …]
```

A chat is given no `--add-dir` of Luna's: since 2.1.326 an interactive
session asks at every start whether to trust each added folder, "No, exit"
focused, and keeps no answer. Its notes folder is readable by a `Read` allow
rule in the settings file (`claude/launch.rs` `notes_rules`), and its role
layers are appended to its system prompt. A chat with role layers, Luna
tools, library plugins, or a named agent passes `--system-prompt-snapshot off`
(`FRESH_PROMPT`) so its prompt can reflect changes between starts. Resuming
a plain chat also renders fresh if the latest snapshot since compaction
names Luna's MCP server or if the 8 MiB transcript tail leaves that
undetermined. Other plain chats use Claude Code's default `on`, which
replays the recorded system prompt to keep the prompt cache warm and reduce
uncached input tokens.

The settings file asks for the fullscreen renderer with `tui: "fullscreen"`.
Fullscreen auto-scroll follows Claude Code's settings. On Windows, with the
account's theme at `auto` or `custom:luna`, it names Luna's own theme too
([accounts](accounts.md#themeslunajson-lunas-light-or-dark-on-windows)).

`cwd` is the chat's folder; `CLAUDE_CONFIG_DIR` is the account folder;
`DISABLE_AUTOUPDATER=1`; `CLAUDE_CODE_NO_FLICKER=1`, which asks for the
fullscreen renderer above the CLI's own `fullscreenAutoDisabled`. Every CLI
process Luna starts first loses it from what it inherits (`pty/spawn.rs`
`removed_env`), so a core started from a fullscreen chat's shell does not hand
it to helpers, and only a Claude Code chat or login is given it again.

`<chat>` here and in every other file or folder named for a session (`mcp/`,
`hooks/<chat>/`, `media/`, a note's name) is the id as `paths::id_file_name`
spells it: Luna's own ids as they are, any
other byte as `.` and two hex digits, so the login pane's
`login:<provider>:<name>` could never make a name Windows refuses. What a crash
leaves of them for a session that neither runs nor is a helper goes with the
periodic sweep (`pty/probe.rs` `prune_session_files`), ten minutes old at least;
of `hooks/<chat>/` only a real folder with nothing but Luna's `CLAUDE.md`. A login
session (its folder the account folder) is no chat and writes no file at all:
no hooks, tools, notes or library, and its one setting, the
core-folder deny and `tui`, goes inline as `--settings {"permissions":{…},"tui":"fullscreen"}`. A worktree chat whose worktree is known resumes from
the project folder as `--worktree <name> --resume <uuid>` rather than starting
inside the worktree, because Claude Code removes a clean worktree on exit and,
given the name, makes it again with the same name and branch. `--resume` is
passed only when the transcript exists; otherwise the chat starts afresh.

**Codex:**

```
codex [resume <uuid>] -C <cwd> --no-daemon [--worktree] [--model <m>]
      [-c model_reasoning_effort="<e>"] [-a <on-request|never>]
      [-c approvals_reviewer="<user|auto_review>"] [-s <sandbox>] [-c …]
      -c check_for_update_on_startup=false -c tui.notifications=false
      [-c tui.copy_on_select="never"|"always"] -c tui.terminal_title=["thread-id"]
```

`CODEX_HOME` is the account folder. The three `tui`/update `-c`s are what a
Codex TUI is told at every start instead of a line in the account's
`config.toml` (keys seen in 0.169.0). `tui.copy_on_select` follows Settings →
New chats → Copy text as you select it: `"never"` for off (the default), `"always"` for on,
and no `-c` at all where it is left to the account (0.171.0 takes `auto`,
`always` or `never`). A helper's `app-server` has no TUI and
takes the update check alone. A background helper passes `-c projects=…`
keyed by its Git checkout root, its main repository for a verified linked
worktree, or its own folder outside Git. A chat can get a grant from
Settings or from its saved choice (`codexTrust` in window state and
`agents/persist.rs`'s `SavedChat`). At start and resume, Luna checks the
current project against the approved path and filesystem identity when
available. The same resolved key goes to Codex and to Luna's config readers.
The core uses its saved copy for the launch's compaction estimate. Codex consults the account's trust when there
is no Luna grant.
`never` + `danger-full-access` becomes
`--dangerously-bypass-approvals-and-sandbox`.
`--no-daemon` keeps the session in this process and pty rather than in Codex's
shared server (which the `-c` overrides rule out anyway). Codex refuses
`--worktree` on resume, so a worktree chat resumes as `resume <uuid> -C
<worktree>`; a worktree gone fails the start. Sign-in runs `codex login` in
the account folder. A core with an environment volume adds `--device-auth`
because the host browser cannot reach the guest's loopback callback.

The core does not start a folder that does not exist: portable-pty would
silently substitute the user's profile. Before anything of a start is made
(files, token, registration, the library pass), `pty/folder.rs` `folder_check`
refuses only where Luna can be sure the CLI could not start: a folder that is
not there, and a start that passes `--worktree` (Claude Code: any, by name too;
Codex: a new session) in a folder with no `.git` in it or above it, which both
CLIs exit on at once (Claude Code 2.1.319, Codex 0.167.0). Claude Code also makes
a worktree outside git through a `WorktreeCreate` hook; Luna does not look for
one and offers no worktree there. The refusal is the start's error, which the pane
shows as `[failed to start session: …]`. The same check answers the new-chat
dialog (`chat_folder_check`, off the window's thread, asked for every folder):
its refusal disables Create, and its `inGit` decides whether the Git worktree
box is offered at all, so a folder outside git is never asked for one;
`createChat` asks again before it writes trust. It refuses a helper's spawn
(`agents/spawn`) in a folder that is not there. A login runs in its account
folder and is not checked.

Nothing else assumes a repository ([ADR-0030](../adr/0030-scope-of-0-20.md),
"Not in git"). Where Luna looks for git it looks for a `.git` (folder or file)
in the folder or above it and runs no git, so a folder without one is the
ordinary case, not an error:

- `folder_check`: no refusal unless a worktree is asked for; `inGit` false.
  `quickChat` asks it too and drops a kept worktree start outside git rather
  than be refused and open the dialog.
- `background/command.rs`: a Codex helper opens its thread through
  `app-server` with the folder in the request, and needs no
  `--skip-git-repo-check`; Claude Code `-p` needs nothing either.
- `codex/config.rs` `project_root_and_layers`: no `.git` (with a `HEAD`) and no
  `project_root_markers` hit means the folder is its own project root and
  only its own `.codex/config.toml` is a layer, as Codex has it.
- `codex/trust.rs` `override_key`: outside Git the key is the chosen folder,
  even when a custom marker gives Codex an ancestor project root. A
  registered linked worktree uses its main repository's key.
- `library/folders.rs` `claude_names_taken`: with no repository root to stop
  at, the skill names a folder's own `.claude/skills` take are read all the way
  up.
- `checkout.rs` runs `git check-ignore` only for a folder below a
  Claude Code worktree's root. It verifies the worktree registration with
  bounded reads of regular marker files on plain paths, then compares the
  registered directories by identity before checking for a nested repository.
  Short Windows paths and different case spellings can therefore identify
  the same checkout or repository. For rollout matching and library skills, Luna
  resolves links along the accounts and project roots chosen in Settings,
  checking each target before access. On Windows this excludes UNC and
  device paths and drives that Windows reports as remote.
  A session path or marker can use a checked root but cannot name a new one.
  The process uses an absolute Git executable from the core's `PATH` and
  a private Git directory under Luna's data directory. It reads worktree
  `.gitignore` files after a 100 MiB size limit and type check. Copies of the
  common directory's `info/exclude` and the user's global excludes have a
  4 MiB cap each, below Git's own 100 MiB limit. The probe uses
  Luna's config, private home paths, and an empty index and object directory.
  The child clears inherited Git overrides and sets `GIT_NO_LAZY_FETCH=1`
  and an empty `GIT_ALLOW_PROTOCOL` as defense in depth. The core removes
  private probe directories left by an earlier core at startup.
  A tracked path in an ignored directory counts as ignored. An absent
  sparse `.gitignore` from the index is not seen. A repository override of
  `core.ignoreCase` can differ from Luna's platform default. Luna uses the
  user's global excludes file or Git's default ignore file. Ordinary Git
  can also take `core.excludesFile` from system or repository config.
  Luna checks and copies global config files one at a time, including
  unconditional includes, and asks Git to parse each copy with private
  homes and includes disabled. Repository-conditional targets are skipped.
  Each Git run has its own deadline and process tree cleanup.
  Personal exclude links may resolve to checked regular files outside the
  worktree. Relative settings and links below the worktree use no-follow
  checks. Relative home environment paths are interpreted from Luna's
  private Git directory. An inherited `GIT_CONFIG_GLOBAL` is scrubbed and
  makes classification indeterminate, as does a refused network home on
  Windows. Missing Git, deadlines, diagnostics, or indeterminate sources
  fall back to the checkout.

The live suite runs a helper, a lead and a chat on each CLI in a folder
without git (docs/testing.md, "3. Live").

The box is a flag for the CLI and nothing more: Luna does not fetch origin
first, does not make the worktree and does not remove it (it reads where the
CLI works, to find the conversation and resume it there), with its chat or otherwise. Claude Code 2.1.325 takes
`-w, --worktree [name]`, Codex 0.169.0 `--worktree`; both are in the box's
tooltip, which says Luna does not remove the result.

## Golden tests

The goldens run the real start, not the builders alone.

- **In a pane** (`pty/start.rs`, `golden_claude_*`, `golden_codex_*`): the
  start runs through `ensure_*` and `pty::spawn` under the spawn gate, side
  effects and all, and `pty::spawn::capture` (test builds only) takes the
  `Launch` in place of creating the process. A start runs in a project folder
  of its test's own (`golden::project`: in the temp folder, with a `.git` of
  its own, removed as the test's thread ends), put as `/golden/project` in
  what is compared. Each test compares the whole
  argument list, the environment, the cwd, the resume decision and the session's
  description, and reads back the settings, MCP and instructions files written
  for it, and what it applied (`Started::applied`, placeholders in). Cases:
  chats, permission modes, resume only with a transcript, worktrees by name,
  login, no guard or hook-trust bypass in any start and a Codex chat's status
  hooks trusted, chats with tools (Luna's
  MCP, role; none of a helper's items), a `windows.sandbox` of the user's kept, Codex
  approval / sandbox pairs, library folders (skills, instructions, plugins,
  hidden skills, the other added folders' memory left out).
- **Headless** (`background/command.rs`, `golden_headless_*`): a helper turn's
  argv, folder and environment, and the settings and MCP files where the CLI takes them, for both CLIs: first turn,
  resume and worktree, sandboxes and the reviewer, tools, library folders,
  and a Codex turn's `thread/start` / `thread/resume`, the same in and
  outside a repository. What goes on stdin (the prompt, Luna's note, slash commands kept out of a
  command's arguments) has tests of its own there.
- **Redaction is strict** (`golden.rs` `Redact`): only what changes per run is
  replaced, and each placeholder is first checked to be what it stands for. The
  hub's URLs, the data-dir files and the notes folder become `<hook-url>`,
  `<mcp-url>`, `<settings-file>`, `<mcp-file>`,
  `<instructions-dir>`, `<notes-dir>`; `LUNA_MCP_TOKEN` becomes `<token>` only
  once it is the token the registry knows this session by; a sandbox's `PATH`
  becomes `<sandbox-path>` only if it is this process's minus the Store's app
  aliases; the `GIT_CONFIG_*` TLS entries (Windows) become one
  `<git-ssl-backend>` only if they are exactly this process's plus the backend;
  the random name of Luna's profile becomes `<profile>`. What was applied
  is checked to hold neither the session's token nor a hub URL
  (`Redact::applied`), and to name every flag and its value, every `-c` key,
  every variable set and the cwd of the process as it runs
  (`Redact::assert_shown`), so the two cannot drift.

Any change to a launch path shows up as a reviewed diff of the expected values.

## Hooks

Every Claude Code chat starts with a `--settings` file adding status hooks
that run a Codex chat's curl command (`claude/launch.rs` `hook_command`,
`codex/hooks.rs` `command`): the curl at an absolute path found at the launch
(`codex_hook_curl`), with `-q` and `--noproxy "*"`. Curl reads the URL and
the chat's secret from `LUNA_HOOK_URL` with `--variable`, keeping the secret
out of command lines and files. Claude Code takes exit 2 as a block, so the
command ends with `; exit 0` and gives curl `--stderr` before any option it
may refuse. On Windows, Git Bash or PowerShell runs curl directly with
`--stderr NUL`. If curl is deleted after discovery or killed during the hook,
the shell may print a diagnostic on stderr while the hook still exits 0.
Claude Code 2.1.330 takes model-facing success content from stdout alone.
On Unix, `sh` redirects both streams before starting curl.
The `onFailure: "continue"` setting
lets the event proceed if the hook fails before that exit. `Notification` runs only for
`permission_prompt|elicitation_dialog`, the two Luna reads. A settings `env`
that sets `LUNA_HOOK_URL` sends these hooks elsewhere; accepted as the
project's own reach (threat model R12). The hub answers every hook it lets in
204, a body it reads nothing in too. The one settings file also
carries the library's `skillOverrides` and `claudeMdExcludes`
(`claude_settings_file`), since only one `--settings` flag is taken. With the
library's instructions, a helper's `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`
would have Claude Code read the memory of every added folder, so
`claudeMdExcludes` also names the memory files of the others: the user's
`permissions.additionalDirectories` (`claude/launch.rs` `memory_excludes`),
each unless it lies above or below the folder worked in. A chat, its role
layers in its system prompt, is given neither the variable nor these
patterns. A chat or helper with tools gets one more rule there:
`permissions.allow` `Read(//<data>/agents/<session>/**)`, the folder of what Luna
writes for it (`notes_rules`). One that resumes a conversation begun before the
last of the files straight in that folder was written, when sessions had no
folders of their own, also gets `Read(//<data>/agents/*.md)` while any is left:
`*.md` and not `*`, which would open the folders too. A chat's began at the first
time in its transcript (`began_ms`), a helper's when it was spawned. Each of
these rules, the `core/` deny too, comes twice where the data folder is reached by a link,
as it is spelled and as it resolves, and has `*`, `[` and `]` of its path escaped
(`read_rules`).

Luna gets a helper's status from its stream. A Codex chat gets Luna's status hooks as
`-c hooks.<Event>` overrides, each trusted for that run alone by a `-c
hooks.state` entry of its key and the hash Codex computes for it
(`codex/hooks.rs`), their URL in `LUNA_HOOK_URL` rather than on the command
line, posted by the curl at an absolute path found at the launch
(`codex_hook_curl`), with `-q`, `--noproxy "*"` and its output and errors to
the null device: Codex takes a hook's exit 2 as a block only with a reason on
its stderr. The curl is, for both, curl 8.3 or later: on Windows
`%SystemRoot%\System32\curl.exe` alone, elsewhere the first that will do in
the absolute entries of PATH, resolving symlinks to regular executable files
with paths that can stand bare in a shell. The version probe
(`curl -q --version`) gets a clean environment, with only `SystemRoot` set on
Windows. Discovery has a three-second deadline and budgets one second
per candidate. A verdict is reused while file identity, modification time and
size match, and a failure is retried after 30 seconds. No such curl and
a chat of either CLI uses its files and screen for status. `luna.log` says so
once.

`codex/project_hooks.rs` reads project hooks from `hooks.json` and
`config.toml` at launch. By default (`trustCodexHooks`), each process gets
fresh hashes for eligible declarations. For both the working folder and
the hook source, `Decisions::layer_decision` checks the directory, project
root and repository root in order. Only the system and account layers
count toward this route. An unrelated ancestor's saved decision cannot
qualify a nested clone. A registered worktree needs a local `.codex`
directory to discover the corresponding main checkout declarations.
Luna's Settings roots qualify independently. Both routes require Codex
to load the layer after launch overrides and managed policy. A helper's
automatic folder override alone grants no hooks.
For a new `--worktree` chat, Luna requires a main checkout and uses its
declarations. Codex picks the destination and uses the main checkout's
keys. Luna grants no additional folder trust there. On resume the known
rollout folder must match the launch folder. A pin from a new isolated chat
includes the main checkout identity, even when it has no hooks yet.
For trust from Settings alone, both locations must fall under configured
roots. An isolated chat's saved worktree can be outside them if Git still
registers it to the same trusted main checkout. Only redirected sources
qualify for that exception. The log records the grant
count for a new worktree and reasons for withholding grants.
Held directory handles and relative opens refuse links and junctions while
reading the source. Each grant binds Codex's effective source key, event and
handler position to a hash of its normalized declaration. Codex opens the
configuration independently when it loads. The hash takes in the fields that
Codex hashes ([the list](../cli-compatibility.md#what-codexs-hook-hash-holds)).
Codex leaves a field it does not know out of its hash and still runs the hook,
so `for_roots` grants none that has a field Luna does not know, on the handler
or its group. It names the field as the reason instead. `unsure` decides this
for the grants and for the account's list alike. The chat combines project and status
trust in a single `-c hooks.state` table. The helper puts project trust on
the app-server command line for each turn and returns the skipped hooks from
its first launch plan. Luna pins the first set of keys and hashes in the
chat's private ties or the helper's specification. The pin also keeps
up to 64 digests of key and hash pairs that exceeded the 8192-byte limit
so the helper's first recheck can report the size limit accurately. If
more were dropped, the pin records truncation and later unrecognized
handlers get a general omission reason.
Those digests confer no trust. Promotion transfers the
helper's set before its pane can start. With the switch off, only Settings
roots qualify and each later process can use only the initial keys and
hashes that still match. A missing pin then counts as an empty set.
Codex compares the hashes again when it loads hooks. Luna adds no account
configuration writes.

## Scrollback and terminal state

- The output buffer (2 MB cap) lives in the core, so moving a chat between panes
  or recreating an xterm restores the screen (`ensure_session` answers with the
  backlog and the session's spawn number, `Attached`). Output streams as
  `pty://output`; termination as `pty://exit`, with the spawn number.
- **Output offsets.** Each `pty://output` chunk
  carries `offset`: where its text starts in all the text the session has
  sent, in UTF-8 bytes (a byte that is not UTF-8 goes out as the three of
  U+FFFD), counted from 0 at each spawn. The emitter counts a chunk before it
  sends it (`screen.rs` `Sent`, under its own lock), with the modes read off
  the same bytes. A start that reattaches takes the backlog under the
  scrollback's lock and then that one (`backlog_at`): what is kept up to the
  last byte sent, so a backlog never ends inside a character, and answers
  with it `backlogEnd`, the offset it ends at, and `modes`, the escapes that
  put the modes back as of there. The pair `alternate` records whether the
  alternate screen was active at the start and end of the backlog. The
  first comes from tracking trimmed bytes, keeping a partial mode switch
  intact at the cut. The second comes from `Sent` even when the reader has
  already seen a later switch. The `parts` list pairs each reattach's end
  offset with the PTY rows and columns at that snapshot. The pane echoes
  the generation and offset on its repaint nudge (`resize_session`), so
  only a completed reattach contributes a previous viewport clear. The
  core reports up to 128 previous cuts still inside the retained text,
  plus the current snapshot. It filters cuts by raw byte offset before
  replacing invalid UTF-8. Trimming keeps a split character whole. When
  a cut falls out of the list, pane replay skips the stretch ending there
  and starts on the screen active at that cut. The core's other readers
  keep their full buffer. Sizes between reattaches are not recorded.
  A fresh session answers `backlogEnd: 0`.
  Everything sent before the backlog was taken is in it, everything after
  carries an offset at or past its end, so the native window's terminal takes
  each byte once ([native window](native-window.md#the-terminal-pane)).
- **ConPTY and the cursor.** portable-pty opens ConPTY with `INHERIT_CURSOR`:
  until the terminal answers `ESC[6n`, ConPTY lets out nothing. A chat started
  with no pane attached would hang. The core cuts each `ESC[6n` out of the stream and answers
  with the cursor position per `vt100`; the query never reaches the scrollback.
- **The screen is drawn once and caught up.** The scrollback counts every byte
  ever written to it (`Scrollback::written`, the output's generation). Each
  session keeps one `vt100` terminal (`Drawn`) drawn to a generation at a size;
  a look at the screen (`ask_of`'s Codex dialog, `send`'s refusal on a dialog,
  `has_draft`, `at_prompt`, `composer`, `luna_session_get`'s screen, a cursor
  query) feeds it only what was written since. It is drawn anew from the whole
  scrollback when the pty's size changed or what was written since has been
  trimmed off already. Locks: `Drawn`, then the scrollback, held only to copy
  out the new bytes; a look copies nothing under the session map. Both CLIs go
  through it. Kept, the terminal has seen output from before where the
  scrollback starts now, as a pane that stayed attached has.
- **What is read off disk is kept by stamp.** `sessions_meta` and the records' reads
  ask after every live chat every few seconds. What they read of a file (a
  Claude Code registry entry, the titles in a transcript's tail; a rollout's
  tail, its first line's cwd and the limit its last turn met; Codex's
  `session_index.jsonl`) is kept by the file's length, change time and identity
  (inode, or creation time on Windows) (`stamped::ByStamp`) and read again once
  those change, and in any case once a minute, which catches a file a tool put
  back with its length and change time. A read that failed keeps nothing. A file
  changed in the last 2 s is read every time, as git treats a racily clean file:
  a change time is as coarse as the file system keeps it, and a registry entry
  going from `busy` to `idle` keeps its length. An entry unused for 10 minutes
  goes, swept at any look, and each cache has a cap. At idle a look is a `stat`
  per file and a read a minute.
- **Queues are bounded.** A session's input waits for its writer thread in a
  queue of at most 8 MB (`InputTx`): past that, keys, pastes and Luna's text
  are refused with an error, and so is everything after until the writer has
  caught up, so what goes in keeps its order with no gap; one write alone may
  be larger, and resizes always go. The first refusal of a stretch is logged
  and sent to the window as `pty://input-refused`, which the pane shows as
  `[keys not delivered: …]`: a keystroke is a send whose answer nobody reads.
  The core's own answers to its CLI's cursor queries (`InputTx::reply`) are
  never refused, or a CLI waiting on one would wait for good. Every byte bound
  takes its room in one step under a lock (`backlog.rs`). The reader hands
  output to the emitter through 512 reads (4 MB) at most; past that the
  reader waits, and the CLI's writes with it, which the log says once:
  output is never dropped or reordered.
- **Input to Codex as key presses.** ConPTY turns each character into a key
  press on the console's layout, and a character the layout lacks (on a Russian
  layout brackets, `< > ' ~ @ # $ ^ & |`, backtick, dashes) never reached Codex.
  For Codex the writer sends printable characters as win32-input-mode sequences
  (`ESC[0;0;<utf16>;1;0;1_` and the release; surrogate halves press only), and
  Ctrl+letter as the Latin letter with Ctrl held (`ESC[67;0;99;1;8;1_` for
  Ctrl+C). Backspace, Tab, Ctrl+J, Enter and escape sequences go as is. Claude
  Code reads text and needs none of this.
- Codex's thread is found by the terminal title: Luna starts it with
  `-c tui.terminal_title=["thread-id"]` and reads OSC 0/2 off the output
  ([providers](providers.md#reading-a-codex-session)).
- The composer and draft are read off the screen (`pty::read_composer`): the
  cursor stands at the caret in both CLIs. Claude Code's `❯` sits under
  a rule. Codex requires a visible cursor in the composer outside
  synchronized output (`?2026`). Older Codex on the primary screen can
  show a lone `›` with the first blank row ending the input. On the
  alternate screen, and for Ultra's bold `»` on either screen, Luna
  requires two rules (each may leave up to two blank cells at the right
  edge) or blank padding above and below a bold prompt. Inside the
  rules, a dim `↑` on the first input row or `↓` on the last means
  part of the draft is hidden. Luna holds delivery in either case.
  In a padded composer the cursor must be in column 3 or later.
  A background fill identifies the block across blank input lines.
  With plain padding the first blank row ends the input. An empty
  padded prompt requires a dim placeholder (words, no arrow) and the cursor
  in column 3 on that row.
  Neither CLI's placeholder is told by its words, which change with the
  version and with what the chat has just done: Codex's is dim, and Claude
  Code's dim or a plain gray (`claude_placeholder`), with the caret, where the
  pane has the focus, on its first letter. Text a person typed is in the
  default color or a hue. The mode scanner follows the
  same bytes as the emulator so a partial repaint cannot clear a draft.

## Invariants

- `claude/launch.rs` and `codex/launch.rs` are pure; everything with an effect
  happens in `pty/start.rs` (or `background/command.rs` / `background/run.rs`
  for a helper's turn) before them, under the chat's spawn gate.
- A session is registered (`register`) before its process is created. A chat
  the window starts is the person's, never a helper: it is registered with no
  parent and starts with no opening prompt, helper note, `--strict-mcp-config`
  or connectors turned off. Helpers start in `background/`.
- MCP tokens are never written to disk; the config names `${LUNA_MCP_TOKEN}`.
- `cwd` must exist.
- A delete (`PtyManager::delete`) holds the chat's spawn gate from before it
  takes the session until its cleanup is done: what it clears goes by the
  chat's id alone (the registry entry and token, the hooks and MCP files, the
  claim on its Codex rollout and its trackers; the rollout file stays), and
  would clear a session spawned under that id meanwhile. A start that waited
  out the delete is refused while the core remembers the id (a set of 4,096,
  emptied when full).
  A start of a deleted chat waits for the delete and is refused ("this chat
  was deleted"): the window never gives a chat id out twice, and a pane that
  had not let go would otherwise bring back a session the delete had just
  cleared. Luna removes no worktree.
- How a session is ended decides what its CLI may do to its worktree
  (`pty/control.rs` `Quit`, `asked_by`). A delete, and the login window's
  close, are `Quit::Exit`: the keys a person types (Esc, Ctrl+C three times,
  Enter while an exit dialog may be up), Claude Code's own exit. In a
  `--worktree` session that exit removes a worktree git sees as clean, its
  gitignored content (nested worktrees) with it, without asking; a worktree
  with changes gets "Exiting worktree session", where the Enters take Keep.
  Every other end — Quit, an update, a core's restart, the PC going down, a
  launch an update's stop sealed off, an orphan's Kill — is `Quit::Stop`: a
  Claude Code session gets a signal instead (`ask_by_signal`: on Windows the
  Ctrl+Break key event in win32-input-mode, which the pseudoconsole raises as
  CTRL_BREAK_EVENT whatever the input mode; SIGTERM to its pid elsewhere), and
  its shutdown runs its exit hooks and never the removal. Codex gets the keys
  on every end: it removes no worktree on exit.
- `shut_down` waits `GRACE` (10 s) for the CLI to go, then ends its tree.
  A removal Claude Code has begun is never cut. The session's reader
  latches the line Claude Code writes as it begins one (`pty/removal.rs`:
  "Removing worktree…" alone on a line of the main screen, from the first
  column, for Claude Code since 2.1.332, the version seen to write it), so
  it counts however far it has scrolled since. A session already removing
  (the person's `/exit` just before) is sent nothing, neither keys nor
  signal: 2.1.332 stops waiting for its removal on SIGBREAK, SIGTERM or
  SIGHUP. The latch is read again right before the kill, after a moment
  (`READ_SETTLE`, 250 ms) for the reader to read what Claude Code wrote
  last, and a removing session is handed on instead (`see_removal_out`): a
  thread of its own waits for its exit, then the rest of a delete follows
  (its exit said, the chat's registry entry, token and files cleared). While
  it runs the window's notice names the chat as removing (the
  `pty://removing` event). The delete dialog closes on confirmation. At
  `REMOVAL_WAIT` (11 minutes: 2.1.332's 10-minute budget and its exit
  hooks) it is logged and left running, not killed, still listed, with its
  terminal held for as long as the core is up. Past its grace, a deleted
  chat's Claude Code is also held off the kill while a git of its own runs
  (`git_under`, looked for every `GIT_SAMPLE`, 200 ms, and seen within
  `GIT_QUIET`, 3 s), up to `REMOVAL_WAIT`: its look over a large worktree can
  outlast the grace, and a version that words the line otherwise still
  removes with git.
- Every session taken out of the map to be ended — a delete, a stop, the
  orphan line's Kill, a launch an update's stop sealed off — is counted
  (`PtyManager::outside`, control.rs `Outside`) from before it leaves the
  map, under the map's lock and the count's at once, until its CLI is gone
  and what follows its end has run; a removal let finish is the same entry,
  marked removing. What a core leaving and an update's stop read
  (`PtyManager::pending`) is the count and the map's removing sessions,
  under both locks: a session is never in neither.
- A core leaving (`coreproc::leave`, `see_removals_out`) waits up to
  `REMOVAL_WAIT` for everything counted, a delete still asking its CLI to go
  among it, which may begin a removal: it holds each session's terminal, and
  its end would close them mid-removal. A removal already past its own
  `REMOVAL_WAIT` is waited for again, as long, and the core says in the log
  if it leaves it running. A chat's job is not tied to the core (procs/), so
  untying it would save nothing; the terminal is what ends the CLI. Its
  answer to the window's shutdown carries how many it waits for, and so does
  a second answer as it begins to wait, after the sessions' stop; the window
  waits as long before it kills the core (`corelink::stop_as`). An update's
  stop (`update_stop`) is refused while anything is counted, before it stops
  anything, and called off where anything is after it (the person's `/exit`
  during it, a delete begun meanwhile), with a reason naming the chats. A
  PC going down does not wait.
- A window learns of the removals from the `pty://removing` event, and asks
  the core for them (`worktree_removals`) as a core comes up: one opened, or
  one that found its core again, while a removal runs heard none of the
  events before it. An answer older than an event heard since is dropped.
- A session's exit goes by its chat id, with its spawn number. Whoever takes
  a session out of the map (a delete, a kill, a start over a session that
  exited by itself) waits under the gate, up to 5 s (`READER_WAIT`), for its
  reader thread to have said it exited (`ReaderEnd`). Each start gives the
  chat a new number before its launch (`next_generation`), and one that
  comes to no session takes it back (`Numbered`); the reader says
  the registry's exit and the `pty://exit` event under that number's lock
  and only while its number is the chat's, taking it away as it does, so
  one already saying it when the wait ran out is through before the start
  goes on, and one later says nothing. A taker done waiting (`retire`)
  says the exit itself, with the code if the process has one, where the
  number is still there: a reader stuck past the wait would otherwise leave
  the pane or the login window never told the session is gone. Each exit
  is said once: by the taker where the reader had not begun by the end of
  the wait, or began and comes to the word after the taker; by the reader
  where it came first. A
  respawn never hears the old session's exit, and the window applies an
  exit only to the session whose start answered with its number. The
  reader asks for the exit code by `try_wait` rather than holding the
  child's lock in a `wait`, which a shutdown asking whether it exited
  would block on.

## Failure modes

| Failure | Behavior |
| --- | --- |
| Hub not listening | hooks fail open; status falls back to Claude Code's registry, or Codex's rollout (and its approval screen for an ask) |
| ConPTY waiting on a cursor answer | answered by the core |
| Worktree of a resumed Codex chat gone | start fails, nothing re-creates it |
| Claude Code ignores the stop's signal (not yet listening, hung) | killed at `GRACE` with its tree, its exit hooks unrun; the worktree stays, its lock left to the next start to take over |
| Claude Code has not yet installed its SIGBREAK handler when the stop comes (just launched) | Ctrl+Break's default action ends it at once, its exit hooks unrun, as a kill would; its worktree stays. The fullscreen "pending" record it may leave costs the next launch its renderer, which the keys were brought in to avoid |
| A removal begins after the latch's last look and before the kill | the latch is read again right before the kill, after `READ_SETTLE` for the reader to catch up, and the kill then does not come |
| The line is written but not read by the time of that last look (the reader held up longer than `READ_SETTLE`, a machine starved of CPU) | residual: the kill comes and cuts the removal; for a delete, the git hold-off usually holds it off first, as the removal runs git |
| A delete's removal begins after `GRACE` (a slow look over a large worktree) | held off the kill while Claude Code's git runs, looked for every `GIT_SAMPLE`; one whose look runs no git for `GIT_QUIET` at a time is killed |
| Git runs only in commands shorter than `GIT_SAMPLE`, more than `GIT_QUIET` apart, or in a process the listing cannot see under the CLI | residual: the hold-off lets go and the kill comes, as it did before the hold-off |
| The person's `/exit` begins a removal between the latch's look and the Ctrl+Break of a stop (Windows queues the key event; elsewhere SIGTERM lands at once) | residual: 2.1.332 takes the signal as stop waiting for its removal, and the worktree is left half removed. The window is milliseconds wide: the look is made right before the signal is written |
| A Claude Code version words the line otherwise | not latched: Luna falls back to the git hold-off, and a stop signals it as before. The line is checked at each CLI upgrade (`docs/cli-compatibility.md`) |
| A removal outlasts `REMOVAL_WAIT` | logged and left running, not killed, still listed: a core leaving later waits for it again, up to `REMOVAL_WAIT`, and closes its terminal only past that, saying so in the log |
| The core crashes or is killed during a removal | the terminal goes with the core, and the removal with it: nothing in Luna can hold it |
| A removal is under way as Luna quits or the core restarts | the core waits for it before it leaves, and the window waits with the core, up to `REMOVAL_WAIT` past its usual `STOP_WAIT` |
| A removal is under way, or a deleted chat's CLI is still being asked to quit, as an update starts | the update is refused before anything stops, naming the chats; it can be installed once the notice is gone |
| A window opens, or finds its core again, during a removal | it asks the core (`worktree_removals`) and shows the notice at once; a core older than this change does not know the question, and its removals show from its next event |
| An older window (before this change) stops a core that waits for a removal | it kills the core at its own `STOP_WAIT` (30 s), cutting the removal short |
| Hook shell cannot parse the command | prevented by quoting; a failing hook lets the call go ahead |
