# Power and lifecycle

How Luna knows what each session is doing, keeps the PC awake for it, powers
off when everything is done, and how its own processes start, update and end.

## Responsibility

- Keep one lifecycle record per session, chats and helpers of both CLIs, made
  of what the CLIs themselves say, and derive every view of liveness from it.
- Hold the PC awake exactly as long as a session is active, and fire the
  "when done" rule only when none has been for the whole quiet window.
- Make sure nothing a session started runs on unowned after it is gone.
- Start, link, update and end the window and core processes, and say why a run
  ended.

## Key modules

| Path | What it holds |
| --- | --- |
| `activity/record.rs` | the record (`Life`, `Phase`, `Outcome`, `Background`) and how each CLI's words fold into it |
| `activity/mod.rs` | each terminal session's track and record, the turn count (`turns_ended`, `keep_count`), the views (`TurnState`, `SessionLife`, `Summary`) |
| `activity/hooks.rs` | the hooks of either CLI's chats, applied to the record at once |
| `codex/hooks.rs` | Luna's status hooks for a Codex chat, as `-c` overrides, each trusted by a `hooks.state` entry of its hash |
| `activity/reconcile.rs` | the 5 s read of the disk, the board power/ follows |
| `background/rows.rs` | a helper's record (`life_of`), every helper's (`lives`) |
| `procs/` | Job Object per session, its members and their start times, leftovers; `win.rs`, `unix.rs` |
| `keeper/` | off Windows: the `--keep-ties` process, job records, `end_last_ties`, `end_tree` |
| `power/` | `mod.rs` state; `rule.rs` each read; `machine.rs` firing and OS calls; `admission.rs` what a draining rule lets in; `commands.rs` incl. `luna_power_set` |
| `coreproc.rs`, `corelink.rs`, `ipc.rs` | the core's life, the window's link, the frame protocol |
| `elevation.rs` | no CLI as administrator: the window's de-elevated core start, the refusal everywhere a CLI starts |
| `lifecycle.rs` | exit reasons, the `--watch-exit` watcher, `luna.run`, Restart window |
| `log.rs`, `log/queue.rs` | `luna.log`; the queue of lines on their way to it |

## The lifecycle record

One `activity::Life` per session ([ADR-0031](../adr/0031-one-lifecycle-record-per-session.md)):

| Field | What it says |
| --- | --- |
| `phase` | `running` (a turn runs), `asking` (a turn, or a subagent of it, is held on a question or permission), `ended` (no turn runs), `unknown` (nothing read yet, or what was read does not say) |
| `outcome`, `error` | between turns, how the last one ended: `ok`, `failed`, `usageLimit`, with the CLI's error word, or `stopped` with the reason Luna stopped it (a helper's: `luna_session_stop`, Stop, a send with `interrupt`) |
| `turnStartedMs` | while a turn runs or asks, when it began |
| `background` | what runs beside the turns: `shells`, `crons`, `subagents`, and `names` where Luna can tell (a task's description, a Codex command, a helper's leftover "tail.exe (pid 22104)") |
| `turnsEnded` | turns ended, across respawns and resumes; only grows (`keep_count`, `count_at_least`) |
| `atPrompt` | a Codex chat at its composer that has had no turn: its phase is still `unknown`, so it is active, but it is shown and told to agents as idle |

`Life::active` is the one liveness test: any phase but `ended`, or anything in
`background`. **Unknown is active.** A chat that is active holds the PC; a
helper does only while its phase is not `ended`, or its last turn is in doubt
(`SessionLife::of_helper`, `Entry::in_doubt`).
Nothing is measured: no CPU, no I/O, no output, and no process is looked at for
a chat ([ADR-0044](../adr/0044-the-cli-says-what-holds-the-pc.md)). Luna reads a screen for two things only: Codex's approval dialog, while the
rollout says a turn runs, and what either CLI shows before its first turn
(both below). What a CLI does not say is not seen.

### Where each CLI's record comes from

- **Before a chat's first turn, either CLI.** Neither says a word of the
  prompts it starts with (folder trust, a review of hooks, a sign-in, a theme):
  Claude Code writes its registry entry only once they are answered, and Codex
  writes no rollout and posts no hook before the first turn. So while nothing
  else has spoken for this process (`Track::unheard`), each read looks at the
  screen (`pty/screen.rs` `at_start_on`). No composer, words of a prompt Luna
  knows (`start_prompts`), and Enter or
  Esc named in the last rows (they wrap in a narrow pane) or, in Claude Code, a
  numbered list with the cursor on it, is a prompt that waits for the person:
  `asking`, with no turn begun and none
  counted. What the CLI before it under the same id said goes with that CLI
  (`take`), told by its time: a hook of the new one may come before the first
  read of it. Codex's composer is `atPrompt`. Once the composer has
  stood on the screen for two reads (`COMPOSER_STANDS_MS`), a later dialog is
  one the person opened (`Track::opened`), not a start-up prompt; one read is
  not enough, as Codex paints its composer for a moment before such a prompt
  covers it. A screen that shows neither leaves the record `unknown`.
  `ask_of` gives such a prompt as the list on the screen, never as a tool's
  permission, and one that is no list Luna can read as no ask at all. No text
  is typed into one ([agents-and-tools.md](agents-and-tools.md)).
- **Claude Code, a chat.** Its hooks, posted to the hub through the
  `--settings` file and applied at once (`on_hook`): `UserPromptSubmit`,
  `PostToolUse` → running; `PermissionRequest`, `PreToolUse` of
  `AskUserQuestion`, a `Notification` of `permission_prompt` or
  `elicitation_dialog` → asking; `Stop` → ended, with what it lists of
  `background_tasks` (shells, background agents) and `session_crons` kept as
  the record's shells and crons until the next `Stop`, `SessionEnd` or a
  respawn; `StopFailure` → ended, failed or usage limit. A subagent's hooks
  carry its `agent_id` and are never the turn's: from `SubagentStart` (or its
  first tool) to `SubagentStop` it counts in `subagents`; one on a prompt of
  its own makes the record `asking`; each is the session's latest word, as a
  turn's hook is (`hook_at_ms`). Every 5 s the registry
  `sessions/<pid>.json` is read (`claude::session::status`): its status word
  (`turn_of`; `shell` is idle with a background shell running, seen on 2.1.352) and
  when it was set (`statusUpdatedAt`). It settles a hook
  missed: the registry beats an "idle" from a hook; a hook's "waiting" beats
  the registry's "busy" (a permission prompt is inside a turn); the registry's
  `waiting` beats a hook's "busy". No mark is eternal, and each ages only
  from the later of the two words: a hook's "busy" against a registry idle for
  15 s since the hook is a `Stop` missed, and that turn counts as ended; a
  hook's "waiting" at once when the registry's idle is newer; but an idle
  overrules a hook only when the registry set it after that hook
  (`statusUpdatedAt`): an idle from before, or of no known time, never ends
  the turn a hook began, however long it is read. The registry's "busy"
  against a hook's "idle" stands when the registry set it after the hook (a
  turn whose start hook was missed), else is no turn anyone waits on after
  60 s. It may still be one that the account's own `Stop` hook sent on into a
  long command, so the record stays active, its work not known
  (`background.unlisted`), until the registry says otherwise or the turn
  ended on an error. An idle registry set after the last hook, a subagent's included, and
  read for 15 s means no subagent is left. A `Stop` that arrives after a read
  counted its turn as ended (`read_counted`) counts nothing. The registry entry is the one named
  by the CLI's pid, else the one resumed, else the one live `cli` entry for
  its folder and start; with several live candidates none is taken and,
  without hooks, the record is `unknown` (one chat must not read another's
  status). A registry that says a dialog is up while the
  transcript's last line is an API error (`last_api_error`) is a turn ended
  on that error, not a question. A turn whose end no hook said (a `Stop`
  missed, a start hook missed, no hooks at all) counts as its record goes from
  a turn to none; a registry left busy after a `Stop` begins and ends none.
  Its shells are what its last `Stop` and its registry say: the registry's
  status is `shell`, in place of `idle`, while a background shell runs between
  turns. A background task that ends starts a turn, whose `Stop` lists what is
  left; one ended by hand starts none, so a `Stop`'s tasks also go once the
  registry, set after that `Stop`, says `idle`. A registry that does not read,
  or gives no time, leaves them. A monitor, an MCP task, a cloud session or a
  kind Luna does not know the registry may have no word for
  (`Task::in_registry`), and it stands until the next `Stop`. A usage limit
  clears them all: its dialog hides what the registry would say. Tasks are named by the model's description,
  never by their command, as the names go to the log.
- **Codex, a chat.** Luna's status hooks and its rollout. The hooks
  (`codex/hooks.rs`), given at launch as `-c hooks.<Event>` and trusted one by
  one for that run by a `-c hooks.state` entry naming each by its key and the
  hash Codex computes for it (nothing written into the account, whose own
  `hooks.state` stays its own), post to the hub as a Claude Code chat's do,
  the URL in `LUNA_HOOK_URL`, by the curl at an absolute path resolved at the
  launch (`codex_hook_curl`), with no curlrc and no proxy. Its rollout, read
  every 5 s by its own boundaries (`codex::session::rollout_read`):
  `task_started` with no end yet → running, or asking while a
  `request_user_input` holds the turn; `task_complete`, `turn_aborted` → ended,
  failed when the rollout says why, usage limit when `rollout_limit` names
  one; its count of completed turns is the turn count. The rollout alone ends
  a turn (`fold_codex`): Codex runs `Stop` before it decides to go on or to
  compact, so a `Stop` or an `Interrupt` only moves the activity stamp. The
  hooks give what the rollout cannot. A prompt (`UserPromptSubmit`) later
  than the latest turn end any read showed (`prompt_ms`, `end_seen_ms`) is a
  turn running until the rollout writes an end after it, so an older end a
  rollout whose writes stopped still shows never masks it; a tool's hook says
  running while the rollout says nothing (none yet, unreadable, no turn
  read); else a `Stop` there leaves it not known. A `PermissionRequest`
  (`asked`, by the command it names; 0.169.0 gives no call id) is asking
  whatever the rollout says of the turn, until the call of exactly that
  command has its output in the rollout (a long command approved: the output
  its yield writes; a denied one: its refusal) or its `PostToolUse` comes, a
  turn ends after it, `Stop` or `Interrupt` (the turn's model done), or the
  next prompt; one that named no command is answered by any tool's output
  after it; a parallel call's output, or a command only like it, answers
  nothing. Under `--approve-for-me` it is asking while the reviewer model
  decides. An approval dialog on its screen (`codex::session::approval_on`,
  looked for while the rollout says a turn runs) is asking too, whatever hooks
  came: the `PermissionRequest` post may be the one lost. Hooks that do not
  run at all (the listener down, `features.hooks` off in the account, no curl
  8.3 or later) leave the rollout and the screen, as before them.
  Which lines are this process's is told by position, never by the clock:
  for the thread it resumed, the file's length at the spawn
  (`codex::session::note_spawn`); a line past it is new whatever its date.
  Elsewhere a line's date against the spawn decides, and a `task_started`
  dated before it is in doubt (`Scan::doubt`), `unknown`: an earlier
  process's turn, or this one's under a wall clock set back.
  Missing evidence is `unknown`, never ended: no rollout found (it appears
  with the first turn, so a chat just started has none, and holds the PC
  awake until its first turn ends, though at its composer it is shown as idle:
  no hook of Codex's speaks before its first
  prompt, `SessionStart` firing inside that turn), one
  that will not open or breaks off mid-read (`pty::lines_from`; the scan read
  before is no word on what came since), or one with no turn event read yet.
  Its subagents come off their own rollouts (`children_at_work`), found in
  one listing of the account's day folders for all its chats (`Listings`),
  made anew in every pass, a due power-off's own among them, and only after
  every chat's own rollout was read, so it holds what a turn read as ended
  had begun. Which rollout a chat is on is asked once in a pass, for its turn
  and its subagents alike. A switch (`/new`, `/resume`) after that is the next
  pass's: it takes a key, which moves the last activity before it reaches the
  terminal (`write_for`), and a due power-off reads that after its pass
  (`barrier`), so it holds whether or not a hook or the title told of the
  switch. One begun
  dated before the spawn counts when it was not there at the first look; one
  found is kept for the process's life, past the two weeks of folders looked
  at; a folder that will not list or a subagent's rollout that will not read
  is one subagent not seen (`NOT_SEEN`), at work; one a hook said is on a
  prompt of its own stays so across reads until its next hook. Its shells: the
  ones its rollout says its turns left running (`codex::session::Shells`: code
  mode's printed `exec_command` result with a `session_id` and no `exit_code`,
  or the plain tool's `Process running with session ID N`, until the
  `CommandExecution` item of that `process_id` completes), of this process's
  lines only, and only off the output of a call that runs a command (an
  `exec_command` call, or a cell whose script calls it), matched by its call
  id; named by their command. One stands
  until its end is written, or until the CLI's exit: its `SessionEnd`
  turns the record `unknown` (active) until the first read taken after it
  (`exited_ms`, `settle_exit`), which takes the claims it shows as the exited
  process's and lets the rollout's own word on the turn stand. A claim is never
  ended by the clock. So a Codex 0.169 chat whose legacy rollout writes no
  `CommandExecution` end stays awake, its claim standing, until its Codex
  process exits. A result printed by a call
  made before an end starts nothing; one made after it is a new process, the
  id reused.
- **Not the job, for either CLI's chats.** What a chat's processes are is not
  read: a process its CLI does not name is the CLI's own (an MCP server,
  Claude Code's resident `rg --ant-search-server`) or one a command detached,
  and neither is the chat's work.
- **Windows desktop apps in a helper's job.** `procs/work.rs` excludes
  GUI images (PE32 or PE32+ Subsystem 2), owners of visible non-console
  top-level windows and their descendants from a helper's leftovers. `ConsoleWindowClass` and `PseudoConsoleWindow` can
  belong to the client. A console build or server in its own window still
  counts. `pythonw`, `javaw`, `wscript`, `cscript` and `mshta` cannot start
  an excluded tree. The same applies to `devenv.exe` with `/build`,
  `/rebuild`, `/clean` or `/deploy` (either `/` or `-` prefix), or when
  its command line cannot be read.
  The CLI root cannot seed a tree. The filter leaves CLI
  reports, raw membership, cleanup and handoff alone. Linux and macOS
  retain the keeper's listing without this filter.

  Each pass shares lazy window and parent snapshots. A parent must be in
  the tree and born no later than its child. A job's history pins verified
  identities across reads, including during turns. A hidden app or a worker
  whose parent exited stays recognized. For a newly seen child of a departed
  parent the pinned handle must confirm the birth falls within the parent's
  lifetime. Only a successful walk covering the current births drops
  departed identities. An exited process missed in a read is skipped.
  A live process whose identity cannot be read leaves the job unknown. Respawn
  starts fresh. A launcher missed between reads or a broken chain leaves
  uncertain work counted. Unreadable images are retried and a tray icon
  alone cannot identify a console process by PID.
- **A helper, either CLI.** Its turn's process and its events, Claude Code's
  stream-json, a Codex `app-server`'s requests and notifications
  (`background::life_of`): a turn's process → running, a question or
  permission its CLI asked on its stdout held → asking, its process gone → ended,
  failed with the error it ended on (a limit as its word, outcome
  `usageLimit`: a Codex helper's off the `codexErrorInfo` of its failed turn,
  else its message (`codex::session::limit_of_message`); a Claude Code helper's off its stream's
  stand-in `assistant` message's `error`, `rate_limit` as a chat's
  `StopFailure` says it). Between turns, every process its turns
  left after filtering its job (`procs::Work`) is a shell of its record for as
  long as it is there. It is shown, told to its parent and ended by Stop, and
  keeps the core and autoDelete waiting; it holds no PC and no power-off, and
  its changes do not restart the quiet window. Re-read at every read of the records
  (`lives`) and at a turn's end; a job that will not list is
  `background.unlisted`, and so is a turn whose process could not be put in
  the job (`procs::adopt` or, on Windows, `join` refused: `Entry::outside`),
  from its end until a walk below its CLI by parent links, of processes born
  since the turn began, finds nothing left. Only a snapshot taken after
  observing that turn end can settle the walk. Off Windows
  there is no such walk, and it stays unknown. On Windows the next core
  reopens a job kept by the one that left, and reads what it holds right away.
  Work seen out with the previous core's tie, by `stop_all`, or by the job
  keeper is known gone. It stays so through later cores until the next turn.
  Older records for untied jobs had no way to recover the handle. Work those
  records could not account for still reads as unknown and active.
  A helper whose last turn an earlier core left with no tie (`Entry::unsure`)
  may still be in it, so it does hold the PC until that turn's CLI is seen gone
  (`settle_unsure`, at every read), or, with no process of it on record, until
  a stop.

### Views

Every consumer reads the record, and none keeps a verdict of its own:

| Consumer | Its view |
| --- | --- |
| The power rule and keep-awake | `Summary.busy`: chats active and helpers in a turn, or whose last one is in doubt (`SessionLife::busy`); `last_activity`: the one monotonic activity stamp (below) |
| `luna_session_wait`, `read`, the notices ("NOT done yet", "[idle; send to resume]") | `TurnState::of`: `turn` (`Life::turn`; unknown reads busy), `busy` (turn not over), `turns_ended`, `children_busy` (`Background::any`) |
| The rows' status (`sessions_meta`) | `Life::status` as the power board reads it: `busy`, `waiting`, `background` (turn over, work of its own beside it), `idle`; the disk's own word until a record exists; a live session with nothing on disk yet answers the record's word alone (unknown reads `busy`), not no meta |
| `luna_session_get` diagnostics' `leftRunning` | the background's names, else its counts |
| The person's Delete dialog (`at_stake`) | a helper's phase and background |
| autoDelete (`reap`) | not active, with no live helper under it, no answer owed and no wait on it, for 30 min, 72 h for one stopped mid-turn (the clock starts over when one of these stops holding) |
| The core's idle exit, `Welcome.sessions` and `left_only`, `close_if_left_only` | helpers active (`background::running_counts`); left only = active between turns, with only processes left in its job |

## Process jobs

Only a helper's job is tied to the core (`procs::tie`,
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`): a chat's CLI goes with its terminal when
a core dies, a helper's has none and would run on unowned. Every orderly exit
lets go first (`let_go`, `Drop for Job`); only a core's death kills windows a
helper's turn opened. When a session goes (delete, kill, Quit, a respawn),
the cleanup ends what is still in its job, sparing visible Windows programs
and their descendants. Liveness still counts a spared program for as long as
the session tracks it.

Each chat launch has one reaper shared by the process watch, PTY reader,
and explicit stop. The first to confirm exit sweeps the job and caches the
CLI's status, then lets go of the process and job handles: the entry of an
ended chat stays for as long as its pane, and its pid may be another
process's from then on, so nothing is sent to it (`ChatExit`). A program
the sweep spared runs on. The process watch can do this while a leftover
holds the PTY open. Login skips the exit sweep so its browser can remain open.

Windows spares visible windows and their descendants and rechecks job
membership on the handle it terminates. A failed job, window, or parent
listing skips the pass. Unix sweeps before reaping, while the CLI's PID
still identifies its group and session. It also looks for each launch's
distinct environment mark on detached processes and follows descendants
through fresh parent, group, and session links. A detached process with
a display address (`DISPLAY` or `WAYLAND_DISPLAY`) is treated as a GUI
program, even if it is headless. Membership and start time are checked
again before stopping or killing a candidate. Unix freezes parents
before their descendants, looks again for new children, and signals
descendants before ending their parents.

The 500 ms budget limits repeated scans and admission of new stop or
kill signals. An in-flight system query or termination attempt, a final
diagnostic scan, or restoring a stopped process can finish after the
deadline.
This work holds only that launch's wait lock and can delay its exit
notice, without blocking the session map or other chats. Luna logs
remaining candidates or a failed listing. A helper keeps its job and
any leftovers between turns.

An orderly Windows core exit blocks new turns and saves the jobs as untied
before clearing their kernel ties. It hands jobs with surviving members to
detached copies of the core executable (`procs/win/keep.rs`), even while a
turn reader is finishing. Each private receipt in `kept-jobs/` records the
keeper's pid, exact creation time, handle values, Windows boot identifier,
and the user's logon-session LUID. The next core verifies the process,
duplicates the job handle, and asks the keeper to release it. It lists the
job immediately. It retains earlier keeper identities across another
handoff and waits until every tracked keeper has exited before it records
the tie. A failed attempt can be retried while the keeper's identity
still matches. A turn that starts while Luna is still trying to reopen its
job is tracked by a parent walk until that turn's processes are gone.

When the job empties before a handoff, the keeper writes an empty receipt
and exits. A different Windows boot or logon-session LUID in the receipt
or helper snapshot confirms the old session's job ended. Signing out
changes the LUID, including when Fast Startup logs the user off and
preserves the kernel boot. A failed handoff without one of these proofs
leaves activity unknown. An empty or absent job and pending walks for
turns outside the job are tracked independently.

Off Windows the tie is the **keeper** (`keeper/`): this exe with `--keep-ties`,
one per core once a helper has a turn, reading a pipe only the core writes; EOF
is the core's death, on which it ends every job not let go of. It also checks the
core by pid and start time every 2 s (on macOS a pipe becomes close-on-exec a
moment late). Not `PR_SET_PDEATHSIG`: it fires when the spawning thread ends,
reaches one child, and macOS has none. A job there is what carries its mark
(`LUNA_JOB`; for Codex also `CODEX_THREAD_ID`, set after its environment
filter), the turns' processes by pid and start time with their groups, and all
below by parent link. Stops go top down; on Linux each signal through a pidfd,
never to a group by number. A process whose first thread is over is a zombie in
`/proc` while its others work: its pidfd tells the two apart (`procs/pidfd.rs`),
and another thread shows its mark. Each tied job is a file in `<data>/tied-jobs/`, so letting go is one unlink a
full disk does not refuse; the next core ends what is left before it takes
helpers up (`end_last_ties`). A pid whose start time differs is another's and
left alone, a file of another boot names nothing, and a job not seen out stays
written down for the core after. A job lists there through the keeper's own
walk (`keeper::listed`), and `end_leftovers` ends what it lists, each by pid
and start time (`keeper::end_listed`); nothing tells a window from a job
there, so none is spared. `kill_tree` there is `keeper::end_tree`, the equivalent of `taskkill /T`: the
process, what it started, and what is in a group or session one of those leads,
stopped top down and looked below again so nothing forks out, then killed. So
`luna_session_stop`, an interrupt, a core's stop and a chat that would not quit take the
tool commands with them. In the core a live pid that is no child of the core is
another program's and is left alone; the kill of a helper's turn also goes by
when the turn's process started, as another CLI of the core's may have the pid
(`background/mod.rs` `TurnProcess`).

## Power across targets

This PC owns the rule. A Linux guest publishes the same session records
used locally, including Claude Code hooks and Codex rollouts. Linux has
no Windows desktop-window classification. Processes in the guest still
count after a turn until Luna sees them finish. Only Windows excludes a
detected GUI app and its descendants after the turn.

The native observer requests activity on each live control link every
four seconds even with no rule armed. A v2 guest advertising power
returns the core incarnation, rule epoch, increasing sample number,
activity stamp, active and waiting counts, admitted calls, pending work
and up to four session names with reasons and two process names each.
The target name comes from the registry. `power/targets.rs` folds them into
`Summary` for the hold, countdown, status panel and `luna_power_set`. A
stamp change resets the quiet window even for work between polls. A stale
guest reader (15 seconds), missing heartbeat (20 seconds), unavailable
engine, incompatible build, lost connection or unconfirmed recovery counts
as active. A stopped container or clean coreless inspection clears that
hold. Settings delivery and pending operations can also hold the rule.

The low bit of each rule epoch requests drain. A new guest gets it in
the launch envelope before restoration. Its provisional drain expires
after 18 seconds without a peer. A live guest acknowledges on the control
pipe. The rule cannot count quiet until every live guest has acknowledged.
A lost pipe releases admission on that guest and blocks the host rule.

At countdown expiry `environments/monitor/power.rs` takes exclusive
coordinator admission and freezes registry receipts. Inactive inspections
run first, then live observers lend their control pipes to the barrier
in parallel. Even without drain, every live guest must close admission
(including answers and pane input), then sample afresh. A changed stamp,
incarnation, membership or epoch, a stale sequence, admitted work, loss
of a lease or timeout cancels the decision. A second numbered read on the
same pipes follows OS preflight just before the machine call. A guest
keystroke during closure invalidates that owner and shuts its socket.
The pane reports the dropped input and cancellation request. After the
last reply the host checks every pipe for EOF, unexpected data or errors.
On OS consent the host immediately sends `PowerCommit` on every
closing pipe in parallel. Each guest checks the owner and epoch under
the input lock. From that acknowledgment through wind-down, input is
refused without revoking the lease. The host checks all pipes again.
A veto during the call makes it withdraw the request during the OS grace,
before session cleanup. Failure to withdraw is logged and reported, and
Luna continues winding down under the outstanding OS request. A veto
before commitment resets quiet time, preserving the rule and its drain
epoch. The native
deadline is 15 seconds overall and 12 seconds per closure, within the
guest's 18-second connection timeout. Dropping the pipes releases the
leases on cancellation, refusal or wake. Shutdown and restart call the OS
first. Only on consent does Luna ask guests to wind down in parallel
(up to 15 seconds together), then close local sessions.

## Keep-awake and "when done"

- **The chip's state** (`power://state`) goes to the window only when it
  differs from the last one sent (`power::publish`). Its `summary.sessions`
  carry each record whole (`life`), with `busy` (active), `turn`, `procs`
  (what runs beside the turn) and `stalled` (the error an ended turn ended on).
  Each state sent carries a `revision`, one more than the last, from 1 in each
  core run, and the commands' answers carry the revision of the state they
  leave: the native window drops a state older than the one it shows
  (native-window.md, "The status bar"). The window's reader of the core's line
  stamps the state with the core it came from, since the numbers begin again
  with each core.
- **Keep awake** (Windows only; off Windows there is no hold): `PowerSetRequest(SystemRequired)` with a reason visible in
  `powercfg /requests` while any session is active, released 60 s after none
  is. An armed rule holds the same request from its arming until it fires or
  is disarmed, whatever the sessions do and whatever keep-awake is set to
  (`rule::arm_holds`; logged as "armed: holding the PC awake until it fires or
  is canceled"). A shutdown or restart keeps it while it fires, through the
  grace and the CLIs' closing, and lets go a minute after a refused or
  canceled one is over. Sleep and hibernate keep the hold through the
  last verification and the explicit suspend call. The request prevents
  idle sleep and the rule stays armed after wake. Disarming releases a
  hold used only by the rule once no action is firing.
  Windows does not restart its idle timer for the request: past
  the sleep timeout it sleeps the moment the hold goes, which is how an armed
  rule without a hold of its own (0.20.0) let the PC sleep inside its quiet
  window and never fired.
- Arming through `luna_power_set` takes a fresh reading after drain
  settlement, serialized with periodic reads and firing checks by
  `activity::fresh`, outside the power lock. The report separates the
  caller's running turn from blockers, including its own background work,
  and gives admitted calls and pending notices alongside session details.
- **The activity stamp:** one moment on the monotonic clock
  (`activity::last_activity`, an `Instant`), moved by every signal: any hook,
  a read that found a session active or any input of a record changed (a
  registry word or its time, a rollout growing, a turn
  count, a session gone), a helper's turn claimed or ended (`touch`), an agent's call that may start work coming in or going
  (`power::enter`), a helper's turn about to start, Luna's text into a pane
  (`PtyManager::write`), a person's key into one (`write_session`, before it
  lands). Activity that comes and goes between two reads moves it
  all the same. The reader starts it over on a sleep or a clock step: the
  monotonic gap past six reads, or the wall clock off the monotonic one by
  30 s between two reads (`clock_moved`); the barrier checks the same over the
  countdown (`span_moved`: both clocks from its start, a suspend during a
  read being what the reader's check cannot see). On that wake `power::woke`
  drops a countdown under way and, with a rule armed, logs that its window
  starts over: nothing fires on a wake, and the window counts from the stamp
  the wake moved.
- **The rule:** no session active and the stamp a whole quiet window back
  (`quiet_s`, held to 30 s to 6 h, and from the arming at the earliest) → a 60 s countdown with a
  notification → due. Any activity after the countdown began, or a session or
  an agent's call (`admitted`) active at a read, cancels it, not the rule, and
  the window starts over from that activity. Due, it is decided behind a
  barrier (`power::barrier`): admission closes first, under the power lock
  (`State::closing`, and for whoever asks under other locks the start gate,
  `starts.rs`, which an update closes too: [Updates](#updates), and
  [settings never read](overview.md#settings-never-read)):
  agents' sends, spawns and answers are refused with "Luna is shutting down",
  a helper's turn does not start (`spawn_turn`; its batch is queued again,
  not ended as an error, and started once admission opens: `requeue_refused`,
  `resume_waiting`), Luna's writes into panes are refused up front
  (`power::typing`: a notice or a send with its draft stash is one piece of
  work, let in before its first key and counted until its last, so text is
  never pasted and its Enter then refused). Each of those
  moves the stamp before it asks, so it either lands before the decision or
  finds the gate shut. Then a fresh read (`power::confirm`), then the stamp,
  read after it under the lock: it fires only with no session or call active
  and the stamp no later than the countdown's start, and neither clock having
  moved across it (a suspend or a clock step during a read: `Effect::Moved`);
  else admission opens again and the window starts over, also when the read
  or the firing panics (`Reopen`). Fired, admission stays closed until the firing
  is over (a refusal, a shutdown taken back, a wake). On This PC a person's
  keys move the stamp. On a guest they also veto an outstanding closing
  lease and require a retry. The CLIs are
  closed and the OS asked only after the barrier. Every span is
  on the monotonic clock: a wall clock set forward shortens nothing. Unknown
  is active: better not to shut down than to shut down wrongly.
  Shutdown and restart ask the OS first (`power_off`, `machine.rs`): on Windows
  `InitiateShutdownW` with `SeShutdownPrivilege` turned on in the core's token
  first, `SHUTDOWN_POWEROFF` (or `SHUTDOWN_RESTART`) `| SHUTDOWN_FORCE_SELF`, a
  planned reason, and a grace of `SHUTDOWN_GRACE` (30 s). Not `SHUTDOWN_HYBRID`,
  so the PC shuts down fully whatever Fast Startup is set to; not
  `SHUTDOWN_RESTARTAPPS`; not `SHUTDOWN_FORCE_OTHERS`, so Windows refuses while
  another user is signed in. A refusal closes nothing and is logged with its
  Win32 error. The privilege is on for the call alone: its previous state is
  taken from `AdjustTokenPrivileges` and put back after. On a yes the core winds
  down inside the grace (`coreproc::wind_down`: helper turns stopped, the chats
  frozen until a cancellation is seen, each CLI asked to quit with
  `pty::GRACE`, 10 s). `InitiateShutdownW`
  returns at once and the shutdown follows on its own, or not at all, so what
  became of it is read off the OS (`Fate`), never off the clock: from the grace's
  end the core polls `GetSystemMetrics(SM_SHUTTINGDOWN)` ("nonzero if the
  current session is shutting down") and, seeing it, leaves the rest to Windows
  however long it takes; still zero `SHUTDOWN_OVERRUN` (60 s) past the grace, it
  reads the System log (`EvtQuery`) for the User32 shutdown events after the mark
  it took before asking (the latest `EventRecordID`, so no earlier cancellation
  and no clock change can pass for this request's), read to the record's end
  (only `ERROR_NO_MORE_ITEMS` is the end; an error or the cap short of it is no
  reading): its own 1074 — the record names the process by its exe and keeps the
  message passed, and both must be Luna's — then a 1075, which winlogon writes
  when an `AbortSystemShutdown` (`shutdown /a`) takes a pending shutdown back
  (`fate_of`). That order alone means canceled: the RunOnce
  value goes, the helpers' jobs are tied to the core again and the stopped ones
  settled — their stdin lines reconciled with the transcript off the lock, as
  `restore` does — and resumed (`background::reopen`, `settle_stopped`,
  `resume_stopped`), and the window starts every chat over (`pty://start-over`,
  handled by the native window), as a new core would. Another 1074 in between (another
  program's request, whose cancellation the 1075 may be), a 1075 only before the
  mark, or no reading at all undoes nothing: the RunOnce value stays, the chats
  stay closed, and a notification says how to bring them back by hand. Restart
  (Windows only: refused elsewhere at arming, `admission::unsupported`) sets the RunOnce value with the
  window's exe (`--window-exe`) before asking. Off Windows the ask is
  `shutdown -h|-r +1` run to its end with stderr in a private file of a fresh name
  in the data dir (`secret::create_private_rw`, never a planted link followed;
  not `.output()`: macOS's `shutdown` forks a child that keeps the pipe open for
  the whole delay), read back through its own handle, its exit status and what it
  said logged; nothing there tells a canceled shutdown from a slow one, so
  recovery is by hand. Sleep / hibernate is `SetSuspendState`, Windows only like
  restart: off Windows the panel offers neither (`vitals::actions`) and arming
  refuses both, the window's and `luna_power_set`'s alike, as the core has no
  suspend call there. Sessions live on, and the clock jump on wake resets the
  window and countdown.
- **Drain** (`Armed::drain`, "start nothing new") refuses agents' `luna_session_spawn`
  and `luna_session_send` in `mcp::run` and narrows `luna_session_answer` to structured answers;
  a person is never refused. Calls are counted under the lock that arms
  (`power::enter`); arming waits up to 120 s for those in flight (`settle`),
  and one still running then holds the rule until it ends.
- The test build and unit tests dry-run shutdown, restart, sleep and
  hibernate (`power::dry`), and the countdown's notification says the PC stays
  on (`countdown_notice`); a Windows test build still holds the PC awake, and
  the ignored Windows shutdown rehearsal calls the OS.
- An armed rule that does not fire logs `armed, not firing: <chat> <why>` on
  change (at most once a minute) and every 10 minutes; the hold logs
  `awake hold set: <who>` / `let go: … last held by <who>` and every hour what
  keeps it (`HOLD_LOG_EVERY_MS`). Arming, disarming and these lines are INFO.
  `<why>` says what a chat does without the names of the commands and tasks it
  runs, names a helper by its id alone, and of an environment's sessions says
  only that they work or wait, as their words are the guest's
  (`power/rule.rs` `blockers`).

## Core and window lifecycle

- The core: `--core`, one per data dir (`core.lock`), from a copy of the exe on
  Windows. The one that has the lock goes over the data folder's permissions
  (`hold_data_dir`): that pass keeps folders from being renamed, which a CLI
  update in the running core does, so a second core leaves without one. It exits after 10 minutes with no window and no session; a helper in
  a turn counts, and so does one with what its turns left still in its job
  (`background::running`, `Life::active`). Leaving, it stops every helper's turn with its
  process tree (`background::stop_all`) and takes `core.json` (and off Windows
  its socket) along.
- The native core also stays up during environment creation, guest
  preparation and lifecycle operations. `Welcome.environmentWork` blocks
  automatic replacement across builds. Idle exit and endpoint shutdown
  take exclusive admission in `environments/coordinator.rs` so they cannot
  race a newly admitted operation. Unconsumed start reservations also
  hold the core open. The coordinator reads the registry before publishing
  discovery and rechecks it under shutdown admission. A new, changed,
  recovering or unreadable receipt starts out unknown. A newer registry
  schema of the same flavor is an exception. The old core refuses registry
  operations and defers observation to a compatible build without holding
  exit or replacement. Missing or incompatible control links, live reports
  older than 20 seconds, active guests, maintenance seals and pending
  launches prevent idle exit and replacement. A verified stopped or missing
  container, a clean coreless inspection or a fresh idle reply clears the
  preliminary hold.
  Inactive targets get up to five minutes between checks. Under exclusive
  admission, automatic shutdown rechecks inactive targets in parallel,
  then requests live guest seals in parallel so slow inspections cannot
  spend the six-second lease. Any refusal, lost reply, expired
  lease or timeout vetoes the decision. Admission holds the seals through
  the decision. A busy settings writer holds automatic shutdown until
  delivery settles. A revision change during the check vetoes shutdown.
  **Restart core** and `--stop-core` skip guest confirmation. They still
  exclude in-flight operations but can end the native core even if Docker
  is unavailable. An armed or closing power rule prevents automatic exit
  and replacement. It is in the core's memory alone, so a restart the person
  asks for ends it, and the window says so before
  ([native window](native-window.md)). A rule armed in the instant between the
  last state the window got and the stop ends without a word; at worst the PC
  stays on. Control pipes never count as guest windows.
  A window-only update can keep an older native core with the same
  fingerprint. Docker operations require the exact release too. On
  Windows the executable copy key for Docker-enabled builds hashes the
  fingerprint and release version together so the next start loads the
  updated core. Other builds use the fingerprint as their copy key.
- **The endpoint** ([ADR-0021](../adr/0021-core-endpoint-by-os-identity.md)).
  The core listens on a name it draws afresh at each start (`endpoint/`): on
  Windows a named pipe, `\\.\pipe\rm-luna-core-<32 hex>`, made with
  `FILE_FLAG_FIRST_PIPE_INSTANCE` and `PIPE_REJECT_REMOTE_CLIENTS`, a protected
  DACL of the user and SYSTEM (and Administrators, read and write) and a medium
  no-read-up, no-write-up label; one instance always waits for the next
  client, made before the last one is handed on, and each must read back the
  first one's DACL and label. Every handle is overlapped and not inheritable,
  so a read and a write wait at once on one connection, each to its own
  deadline. Off Windows, a socket `core-<16 hex>.sock` in `core/` (`0700`),
  stale ones swept at the core's start. `core.json` holds the core's pid, its
  creation time, the protocol (2) and the endpoint's name: no token.
- **Who is let in** (`peer/`), read before the first byte: on Windows the
  token the client opened the pipe with (the core impersonates the client
  for one `OpenThreadToken` and reverts at once; a window opens at
  identification level); on Linux `SO_PEERCRED` and `/proc/<pid>` (user
  namespace, `no_new_privs`, seccomp mode and filter count, a pidfd where the
  kernel gives one); on macOS the uid and pid. Refused, with nothing said back
  and the pid, image and reason logged: what cannot be read, a restricted or
  AppContainer token, another user namespace, `no_new_privs` where the core
  has none, a stricter seccomp state than the core's (a higher mode, or more
  filters: a heuristic that holds along the core's own chain, as for a sandbox
  it launches, not between launch contexts; ADR-0021), another user, a lower
  integrity. Then the stranger's limits: 32 connections before their hello, the
  hello within 5 s and 4 KiB. A core that itself runs with `no_new_privs`
  (started under Flatpak, systemd's NoNewPrivileges, a container) logs so once
  at its start: a client confined by Landlock alone in its namespace cannot be
  told from a window there.
- The window (`corelink.rs`) finds the core of its own build or starts it,
  holds the connection (losing it, the window first tries to rejoin a core of
its build and reattach its panes; a core also drops a window that falls 8,192
frames or 64 MiB behind; with no core answering: banner, Restart), skips a
  `core.json` whose pid is dead, runs restarts one at a time. Before it says
  anything it checks that the endpoint's server is the pid `core.json` names. An
  endpoint name of another shape (0.20's `\\.\pipe\luna-core-<32 hex>`) is
  never opened: that core counts as one that does not answer, and the core the
  window starts writes its own `core.json` over it. A stale `core.json` alone
  (its pid gone) blocks nothing; an old core still running holds `core.lock`,
  so the new one leaves at once and no core comes up for the window. A
  core of another build with no sessions is replaced at once as the window
  starts; with sessions, or met after a restart (`meet`), only on a button. So is one with `Welcome.environment_work` (`coordinator::busy`):
  work on an environment goes on, a power rule is armed, or an environment is
  not known to be idle, as with a chat open in it. An update through the
  updater or by Setup meets it the same way: it stops the sessions of This PC
  and none of an environment, and the new window decides by the same `verdict`.
  The restart on the button ends no guest. A core of an older version whose sessions were stopped for an
  update (`Welcome.stopped_for_update`: `Stop::Update` not called off) and
  are all helpers between turns counted only for what their turns
  left running (`Welcome.left_only`, read with the count under one lock,
  `background::running_counts`) is replaced too (`Verdict::ReplaceLeftOnly`):
  the person agreed to that stop, and the core's going ends those jobs. One no
  update stopped (left running by a newer Luna installed by hand beside it, say)
  is asked about as ever. It is asked to stop only so (`ifLeftOnly`,
  coreproc.rs `left_only_now`): it looks again, closing helper turns off under
  the registry's lock as it looks, and refuses with a pane or a helper in a
  turn, which leaves it running for the window to ask about. A pane or a
  helper's turn is work to ask about; so is any session of a newer version's
  core or one of the same version built otherwise (a dev build), and of a core
  older than the field (0.19 and before), which says none are left only. While a core is
  being found, started or replaced (a restart, or another build's), the window's
  calls wait for it rather than fail, for a budget of the old core's stop and
  the new one's start (`LINK_WAIT`, 59 s, the sum in its comment; a budget, not
  a bound, as each step's timeout is per read or per call, `taskkill` given
  5 s, `pty::KILL_WAIT`); with no core coming (`down`, `mismatch`,
  `elevated`) they fail at once. A `core.json`
  with a token is a core of Luna 0.11 or before (protocol 1,
  `corelink/v1.rs`): the window says hello on its loopback port
  with that token, to learn its session count, and stops it if it has none;
  nothing else is ever sent it. `luna --stop-core` (the uninstaller's) goes
  through the endpoint like a window, or a protocol-1 core's port.
- **Never elevated** (`elevation.rs`). No CLI runs with administrator rights.
  A window that finds its own token elevated (or above medium integrity) starts
  the core with the desktop shell's token: `GetShellWindow`, its process's
  token checked to be this user's and not elevated, duplicated as a primary
  token and used with `CreateProcessWithTokenW` (the SeImpersonatePrivilege an
  elevated admin holds, and the Secondary Logon service), suspended until the
  new process's own token is seen to be ordinary. Its environment is the
  user's own from their profile (`CreateEnvironmentBlock` with that token, not
  the window's, whose PATH or TEMP an elevated start may point at an
  administrator's places), with the window's `LUNA_*` variables alone on top
  (a test build's dev caller); the working folder is the data dir. It is
  asked out of the window's job (`CREATE_BREAKAWAY_FROM_JOB`, retried
  without where a job forbids it); whether it landed in the window's job is
  checked while it is suspended and logged, not assumed: Secondary Logon
  creates it, and that path has not been run elevated here. No shell, a shell of another
  user (over-the-shoulder credentials) or an elevated one (UAC off, the
  built-in Administrator) and no core is started: link state `elevated`, the
  banner without a restart button. The core reads its own token too: elevated,
  it starts nothing of its own (no hub, no restored helpers), answers `info`
  and `shutdown` only, and says why in `Welcome.refused`; `pty::spawn`, a
  helper's turn and `codex debug models` (which the window runs too) refuse
  in an elevated process whatever asked; so do the unit and live tests, which
  read the OS's answer too (a test may add a refusal, never lift one; only a
  launch a test captures, never run, goes past). A running core whose token
  reads elevated or cannot be read at all (`ERROR_ACCESS_DENIED`: above this
  window's integrity; off Windows its effective uid, from `/proc/<pid>/status`
  or `ps`) is never attached (`verdict`): replaced with no session, else the
  banner asks for a restart. The peer check (`peer/`) turns a client of
  lower integrity away, which would leave an ordinary window no way to stop
  an elevated core; so a core that refuses work lets a plain one (not
  restricted, not an AppContainer) in to stop it and nothing else
  (`Verdict::StopOnly`): only `shutdown` is answered on that connection, and
  it is sent no events. An elevated administrator of another account is let in
  the same way, to stop it only. One that can still be neither reached nor
  stopped (an older build's, another user's) leaves, with no session, ten
  minutes after its last window; the banner says so. Off Windows, euid 0 is
  refused the same way, with no de-elevation.
- **One window per data dir**: lib.rs `run` claims the single instance
  (`desktop/single.rs`) before the window starts anything; a second launch
  brings the running window up and exits.
- **Restart window** (tray) starts a new window as `--after <pid>`, the core
  left running; the new one waits up to 30 s for the old one's exit, then
  tries for up to 15 s more to claim the single instance without handing
  over, and stops, logging why, if it cannot. A loaded window starts the new one only once it
  has written its chat list (or the person chose Quit anyway after a failed
  write) and quit, from the app's quit hook; a window with nothing loaded yet
  quits at once, and where no window takes the quit request the host starts
  the new one itself (native-window.md, "Persistence").
- **Quit** takes a separate path from both restarts. The window finishes
  saving its workspace (Retry or Quit anyway on failure), freezes UI
  reconnects and records the connected guest IDs. Only a matching native
  client can send `quit_all`. The window opens a dedicated `ui-quit`
  connection, which cannot consume buffered window events. A connection
  admitted only for local shutdown uses the existing local stop, leaving
  guest stops unconfirmed. The core closes environment admission
  and waits up to eight seconds per attempt for work already accepted.
  The window retries until the 16-second admission deadline. The flush
  request confirms admission. A final refusal or missing answer invokes
  local shutdown, with a fresh connection after a timeout. The window
  names unconfirmed guests and warns if This PC could still be running.
  Discovery retains its ticket through control
  connection. Every observer queues Quit behind any poll and uses its
  current connection or a fresh attach-only inspection.
  On commitment the core closes starts and requests a final writer flush
  (six seconds). It sends the explicit v2 wind-down to live guests in
  parallel, waits at most 16 seconds and logs a result per target before
  closing local sessions. A missing reply, including a target reachable
  only by UI, is unconfirmed. A guest committed to leaving first records
  a private Quit marker. It confirms clean wind-down only after starts
  settle, removals and keeper ties clear and discovery is removed. The
  container stays up. The next coordinator honors the marker until a
  seeded launch clears it. An ordinary idle exit leaves no marker.
- **The session's end** (sign-out, shutdown, Restart Manager): the window's
  hook writes what the host holds before anything else, and marks
  the run as ended on purpose only once it has, with how that went
  (`sysmenu.rs`, native-window.md, "Desktop services").
  The detached Windows core has a hidden top-level window and records
  the confirmed session-end reason when the OS notifies it.
- **`LUNA_DEV_TOKEN`** (a scripted test build beside the Luna in use) turns
  off the single-instance claim and the run record and registers the dev
  caller (agents-and-tools.md), in the test build alone (`lifecycle::dev_beside`,
  `agents::register_dev_caller`, compiled in only under `luna_test`); any
  other build ignores it.
- **Why Luna stopped** (`lifecycle.rs`): its own exits with a reason (tray Quit,
  an update, OS sign-out or shutdown); the `--watch-exit <pid>` watcher logs the
  exit code (a kill from outside vs. a crash, and whether Task Manager was
  open); `luna.run` (the core's: `luna.core.run`) holds the last sign of life
  for the next launch, which reports event-loop hangs, machine sleep and
  reboots in between.
- **The heartbeat** (`lifecycle.rs` `Heart`), every 10 s, keeps that file fresh
  and pings the window's event loop, one ping at a time. Every age is measured
  on a clock that only goes forward and stands still while the machine sleeps
  (`diagnostics::awake_ms`).
  - "The event loop has not answered for N s" is the age of a ping the loop has
    not run, from 30 s on. The core has no loop, sends no ping and never says it.
  - "The heartbeat itself was held up for N s" is its own thread coming 20 s or
    more late, in either process. That beat warns of nothing in the loop, which
    may have been held along with it: the next one does, by the ping's true
    age. Nor does the record then give the loop an age that the next start
    would report as a frozen window.
  - "Woke after N s asleep" goes by the system's count of its sleep, from 60 s on.
  - A ping dropped without a run means the loop has ended: a long quit is not
    taken for a hang.
- **The run's record** is written by one thread (`Keeper::write_out`), always as
  it is by then, and changed under a lock no write is done under. So an old
  heartbeat cannot replace an exit's record, and whoever needs the file
  written (an exit, the panic hook) waits for it only as long as it chooses to.
- **The time of a way out** (`lifecycle::deadline`): its waits for the record and
  for the log share 2 s, by the clock from `mark_exit` on, and each gets 50 ms
  once those are over. A Quit's window marks its record and waits for it only
  after the core has gone (`exit_written`), as the core does after its
  sessions, so the two wait for a drive at the same time. This bounds those
  waits alone: the chat list has its own limits (native-window.md), and other
  file calls on the way out, such as removing `core.json`, have none. A way out
  taken back (an install that failed) has 2 s of its own to get that into the
  record, and gives its limit up. A panic with no way out noted has 2 s of its
  own too, so one that was caught takes none from a later way out. At the end of the Windows
  session the time the window's writers took counts as well, and what is left
  bounds the last try at the chat list, since Windows gives the whole of it
  about 5 s.

## Updates

- The app checks `latest.json` on GitHub Releases at startup (endpoint in
  `src-tauri/updater.json`); a release lights a chip and
  installs only on a click. A release whose `core_fingerprint` (a hash of
  what the core is compiled from: `src-tauri/src`, the manifest and lock, `build.rs`,
  the system texts in `resources/` and `updater.json` (the CLI floors are in `src/`); `fingerprint.rs`, run by `build.rs`) matches the running core restarts only the
  window: the one the installer's signature names once it is downloaded, not
  `latest.json`'s, which is not signed and only words the confirmation (0.19
  took that one). Any other stops the sessions (each asked to quit with its exit hooks,
  `stop_all_sessions` also stopping helper turns and then, once those turns are
  over or 15 s on, ending what every helper's turns left running,
  `background::stop_for_update`; a turn still not over then is left as it is,
  its job untouched, as its end may start what was queued behind it in that
  same job) and the chats resume from their transcripts. What a helper's turns
  left counts as a session (`background::running`, in `Welcome.sessions`), and
  as left only (`Welcome.left_only`), which the updated window replaces the old
  core over all the same (above), its going ending them: what a turn that
  ended late left among them. On Linux and macOS a job lists through the
  keeper's walk (`keeper::listed`), so what helpers' turns left is seen,
  counted and ended there too, every process of it, as nothing tells a window
  apart. Nothing new starts from before the stop lists anything until the
  update is installed, its window then replacing this core, or called off:
  the start gate (`starts.rs`), which a power-off closes too, is closed with
  the freeze below (`freeze_for_update`) and opens as it lifts. A helper's
  turn asks it after its claim is in the registry (`spawn_turn`), so the stop
  either lists the claim and stops it or the turn is refused, its batch
  queued again: the stop touches only the turns it listed, by claim, and the
  helpers it listed (`background::running_for_update`, `stop_for_update`),
  so a claim made after it looked is left to the gate's refusal, never taken
  as interrupted work (`requeue_refused`; a send that would have started a turn of
  an idle helper is in `in_flight` for it, `queue::place`): the next core
  keeps it as undelivered, a call-off starts it (`resume_waiting`). A new
  helper's spawn is refused with "Luna is updating". Luna's own text goes
  into no pane and no running helper meanwhile: a notice stays owed (the
  notifier skips its caller), a send to a chat is held as for a draft
  (`deliver_held` waits), Luna's writes are refused (`pty::write`, the
  typing in `delivery.rs`), and a helper's text is queued rather than put on
  the stdin of its turn or of a lead that listens (`send_as`,
  `feed_queued`). An update alone never refuses a person's keys. A pane's launch, of
  either CLI, asks the gate before anything of the launch is built and is
  counted until it is registered (`starts::launching`): the stop waits for
  the launches under way, up to 10 s (`starts::seal`, `LAUNCH_WAIT`), before
  its snapshot, so each is stopped with the rest. One that outlasts that
  wait would be a session nobody was asked about: nothing is sealed, the
  stop is refused before it stops anything and the update called off, as
  for a session the confirmation did not count (`stopped_for_update`), and
  the launch registers as it would have. Once sealed (none under way), a
  process created or registered under a launch counted since, which the
  closed gate lets none be, would be refused (`Launching::create`,
  `PtyManager::register`). A power-off does not refuse a pane: a person
  starts it. Text queued behind a turn the stop ended before it began is
  kept as undelivered (`run_turn`). It is the outgoing core's code that
  stops the sessions and answers the hello: an update from 0.19 runs 0.19's
  `stop_all_sessions` and says no `left_only`, and may still ask for a
  restart once when a helper left processes running.
- **What lifts an update's stop.** The chats' ties stay frozen, and the gate
  closed, from that stop until one of these, and nothing else; never the
  clock, as an installer may wait on UAC for as long as nobody answers:
  - the window says the install failed (`update_called_off`; said while the
    stop is still under way, it takes effect as the stop returns; said after
    the stop was asked but run before it freezes, during the save
    `stop_all_sessions` makes first, say, as each request runs on a thread
    of its own, it is counted, and the stop, stamped with the count as its
    request was read, is refused as it would freeze:
    `freeze_for_update`);
  - the stop panics (`UpdateStopping`'s drop);
  - a window of the core's own build says hello (`Hello.fingerprint`) while
    the window that asked for the stop is gone (`window_came`; the asker is
    the window process whose `stop_all_sessions` froze the chats, by pid and
    creation time, `freeze_for_update`; a stop asked again while the freeze
    stands, by any window, does not change it): no install came, which would have
    brought a window of another build. The asker's going alone lifts
    nothing: on Windows the updater ends the window itself as it hands the
    installer over, before UAC asks, and the core runs on through the
    install (it runs from its own copy of the exe) until the updated window
    replaces it. Releases carry a Windows setup alone (`latest.json` names no
    other platform, so Linux and macOS are offered nothing); off Windows
    `install` answers with the setup to install by hand, and the stop is
    called off.
  While it stands it is kept on disk (`update-stop.json`, the core's build
  and the asker), so a core of the same build started meanwhile (a restart
  of the core during the update, or a crash) starts with it before it
  restores anything (`restore_update_stop`) and lifts it the same ways; a
  core of another build, the one installed, lets it go. Meanwhile the
  protocol's `shutdown` (Quit, a restart of the core, the uninstaller's
  `--stop-core`, all the same command) stops the core only for the asker,
  on any of its connections, or for a caller whose hello names another
  build of a newer version (`Hello.version`, `agents::newer_build`: what
  the window the update installs says as it replaces the core, and what a
  newer dev build says too; a compatibility exception, the caller's word,
  not proof that the install came); anyone else's is answered with an error
  and the core stays (`agents::admit_shutdown`, coreproc.rs `requests`), as
  an install may be under way on it. A `shutdown` and an update's stop are
  decided under one lock and exclude each other: once one is admitted the
  core is leaving and a stop asked then is refused (`freeze_for_update`), so
  the window does not install as if the core stayed. The window whose Quit
  or restart meets the refusal logs it and goes on at once (corelink.rs
  `stop_as` returns on the error, never waits for the core to go nor kills
  it): its Quit ends the window with the core left running, its restart
  finds the same core again, and one of another build that meets a held
  core leaves it alone as another build's (`meet`) rather than start a
  second. `--stop-core` is refused the same way and then exits with code 3
  (`STILL_RUNNING`); the uninstaller removes the core's folder only on exit
  0, so a core left running keeps the `core.json` windows find it by and
  its lock (windows/hooks.nsh), and leaves by itself ten minutes after its
  last window. An elevated core never holds an update's stop, so its
  stop-only connection is not affected; the core's idle exit and a PC
  shutdown or sign-out are not the command and go as ever. Every other core
  command is answered as usual.
- The CLIs update separately ([providers](providers.md#cli-binaries)).

## Logging

`luna.log` beside the exe (or in the data dir fallback) takes warnings, errors
and INFO events only: session start / exit / delete, helper turns, one line per
MCP call (caller, tool, target, outcome, duration, steering arguments, never
text: a search by its length; a call whose arguments do not fit by the argument's
name and what is wrong with it, without a value; a `luna_session_answer` that
failed because the answer does not fit what is asked in fixed words, since its
error quotes the question; of a result, numbers, ids and single words, any other
text by its length, and a failed turn a wait tells of by its kind), notices, and
the awake hold at INFO.
The automatic restart countdown is INFO, and countdown cancellation or action failure still warns.
Successful launch handovers, announced exits, ordinary build-to-build
core replacements, and event-loop recovery are INFO. A stalled event loop, a
held heartbeat, a lost core connection, and an unannounced exit are WARN.

An MCP call refused for what its caller asked (an unknown session, a scope it
may not use, arguments that do not fit) is INFO; one that was allowed and
failed warns (`mcp/dispatch.rs`).

A helper turn's line gives the CLI's arguments that vary between helpers and
turns, with the chat's hook URL, which carries its secret, as `<hook-url>`
(`background/run.rs` `args_for_log`).
What was written for a session (a prompt, `constraints`, what a subagent was
for) is logged as a count, or as the path of the private file that holds it.
A failed helper turn is logged by its kind, its exit code and Luna's own words;
the CLI's are in the helper's record alone (`run.rs` `log_failed_end`).
Sessions are named by id, and by name where a person or a caller gave it
(`agents::label`; `Registry::given`): one that Luna or a CLI made from what was
asked stays out. `agents::shown` is the name for a person or a session that may
see it, and `agents::for_log` takes made names out of a text that has them. An
earlier version's log lines stay as they were written. Every line names the
version; each launch opens with a `START` line. gpui's and the window crate's
own warnings and errors, and the window crate's information, come in through the
`log` facade (native.rs `ToLunaLog`).

**The queue** (`log/queue.rs`). In the window and the core one thread writes the
file, under the lock the processes share and across its rotation; the exit
watcher, the keeper and the short-lived launches write their few lines
themselves. Whoever logs a line hands it over and waits about 10 ms at most
for it to be in the file, as it is while the file answers. The first line past
that marks the file as behind, and nobody waits for it again until the queue is
empty. What that leaves of a process that ends:

| The end | The lines so far |
| --- | --- |
| A way out, a panic | `log::flush` waits for the queue as long as the way out has left (`lifecycle::deadline`); what the file has not taken by then is lost |
| A crash, an abort, a kill, while the file answers | in the file before their callers went on |
| The same, behind a file that does not answer | what is still in the queue is lost |

The queue holds 1,024 lines and 1 MiB. INFO and DIAG lines are refused at three
quarters of either, WARN and ERROR once it is full; the newest are the ones
dropped. Once the queue is through, a line says how many of which level and
from when to when. An append that failed part way leaves a piece of a
line: the piece counts as refused, and the next line, whichever process writes
it, starts on one of its own (`log.rs` `cut_short`). Lines the file refused (a full disk), and what a panic of the
writer's own thread would have logged, are counted in the same way and said
after the next line the file takes. A message is cut at 16 KiB, with how much
is missing.
A line keeps the time it was written at, so the two processes' lines may stand
out of order after a wait.

The settings' notice of choices they are about to drop (`log::write_checked`) is
written by its caller: the settings are saved only if it is in the file.

## Failure modes

| Failure | Behavior |
| --- | --- |
| A missed `Stop` hook | hook "busy" goes stale 15 s into an idle the registry set after the hook; its `Stop` arriving late counts nothing |
| A registry idle older than the hook, or of no known time | never ends the hook's turn nor drops a subagent whose hook came later: active until a later word |
| A forgotten `tail -F` or idle server in the background of a chat's CLI | the chat stays active, and holds the PC and a power-off, for as long as the CLI says it runs: ending it there, or closing the chat, lets go |
| A process a chat's command detached, or a helper's turn left | holds neither the PC nor a power-off; a helper's is shown, and `luna_session_stop` between turns, or a delete, ends it |
| A hook missed and no registry to settle it, a rollout not found after a key was typed | `unknown`: active until the CLI says otherwise |
| A start-up prompt Luna does not know (`start_prompts`), or whose last rows name neither Enter nor Esc | what the CLI's own record says, else `unknown`, shown as working; text sent to it is held all the same, until the composer is up or the CLI is heard from |
| A Codex pane too narrow to show "esc to interrupt" whole, hook and rollout both missing | a turn at work may read as `atPrompt`, shown idle; it still holds the PC |
| A Codex turn on an approval dialog | reads `asking` from its `PermissionRequest` hook or from its screen: active either way |
| A Codex chat's hook not posted (curl failed, the listener busy) | nothing ends early: the rollout alone ends a turn; a lost `PermissionRequest` is read off the screen |
| A Codex rollout whose writes stopped after a turn, a new prompt in | running from the prompt's hook until an end after it is written |
| A Codex chat's rollout gone or unreadable after a `Stop` | `unknown`, active; never ended |
| A shell Codex's rollout names whose end it never wrote (0.169's legacy rollouts write no `CommandExecution` end) | counted, active, for as long as the Codex process lives, however long: nothing ends it by the clock. Its exit reads `unknown` until the next read settles it; the chat is the person's to stop |
| The wall clock set back after a Codex chat started | a turn begun past where the resumed rollout ended at the spawn reads running; elsewhere one dated before the spawn reads `unknown`; a subagent begun since, dated before it, counts as not at the first look |
| A rollout or a subagent's folder that will not open, list or read through | `unknown`, or a subagent not seen (at work); never the last scan's ended |
| A known subagent's rollout that is no longer there (not a read that failed) once the session's own turn has ended | that subagent is ended with the turn: Codex writes no end for a thread it archives. While the turn runs it stays not seen |
| A helper taken up with its old job not seen out, no job and no turn of its own to walk | `ended` with `background.unlisted`, active, until its next turn or a stop: `luna_session_stop` walks what it can (turns in no job, by parent) and, finding nothing, settles it as gone |
| Suspend during the barrier's read, or a clock step across the countdown | no firing; admission opens and the window starts over |
| A panic in the barrier's read or the firing | admission opens again, the firing over (`Reopen`) |
| A pane's launch under way as an update's stop begins | the stop waits for it, up to 10 s, and stops it with the rest; past that the stop is refused and the update called off, the launch registering as it would have (`starts::seal`, `stopped_for_update`) |
| Luna's settings never read by this core | the start gate stays closed until they are: helpers' turns kept from the last core wait, no pane starts, the banner says why, and nothing the last core left is given up; the first good read resumes them (`settings_read_late`) |
| An update's stop panics, or the install fails | the update is called off and the start gate opens at once (`UpdateStopping`, `update_called_off`) |
| An update that never comes (the window gone mid-stop, UAC declined, the PC restarted before the install) | the gate stays closed until a window of this build comes (`window_came`), however long; a core of this build started meanwhile starts closed (`restore_update_stop`) |
| A helper turn that could not be put in its job | `background.unlisted` past its end, until a walk below its CLI finds nothing (off Windows a job is never refused) |
| A hook arrives, a key is pressed or Luna is asked to start work as a countdown runs out | the stamp moves or admission is shut first; the barrier cancels, or refuses the work |
| Core dies | chats' CLIs end with their terminals; helpers' jobs end with the core (Job Object or keeper) |
| Keeper gone with its core | the next core ends tied jobs from `tied-jobs/` (`end_last_ties`) |
| Luna started as administrator, and the shell's token cannot be had (no shell, another user's, elevated) or `CreateProcessWithTokenW` fails (Secondary Logon disabled) | no core started; the banner says why; nothing runs elevated |
| An elevated core runs that this window can neither reach nor stop | the banner says so; it has no session and leaves ten minutes after its last window, or an elevated `luna --stop-core` or a sign-out ends it |
| The OS refuses the shutdown or restart | nothing closed; the Win32 error logged and shown; a restart's RunOnce value removed |
| The shutdown is taken back after the sessions closed | the System log's User32 1074 then 1075 after the mark, read 60 s past the grace; RunOnce value removed, helpers' jobs tied again and the stopped ones resumed, every chat started over from its transcript |
| The shutdown has neither begun nor been recorded as canceled 60 s past the grace | nothing undone: RunOnce kept, chats closed; a notification says how to bring them back (restart the core, or Luna) |
| A shutdown taken back, then the core dies | its helpers' jobs were tied again on reopening, so their processes die with it; the next core's `tied` is true to the state |
| Restart's RunOnce cannot be set | logged; the PC restarts anyway |
