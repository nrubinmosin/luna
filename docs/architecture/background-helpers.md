# Background helpers

What `luna_session_spawn` makes, every time: no chat row, no pty, all in the core, so no
window is needed. The person watches one read-only or opens it as a chat of
their own, which hands it over for good. Also: how helpers, and what agents are
owed by the person's chats, outlive a core restart.

## Responsibility

- Run each turn as one headless CLI process and parse its event stream.
- Queue, join and reserve text sent to a helper; hold the permission prompts
  and questions its CLI asks for `luna_session_answer`, and answer them where
  the CLI asked.
- Stop a turn by the CLI's own interrupt where it has one, by a kill where
  not.
- Track what its turns leave running, and end it with the helper.
- Persist helpers and agent ties so the next core can take them up.

## Key modules

| Path | What it holds |
| --- | --- |
| `background/mod.rs` | the helpers' registry |
| `background/types.rs` | what a helper is made of (`Spec`, `Entry`, `Observed`) |
| `background/queue.rs` | text queued, joined and reserved; command text re-checked against its sender |
| `background/places.rs` | the places a line has for helpers at work: the check every turn passes as it is claimed, spawns' promised places, turns waiting for one (`wake`) |
| `background/command.rs` | a turn's argv (golden-tested) |
| `background/run.rs` | a turn's process, `OutReader` |
| `background/appserver.rs` | a Codex turn's JSON-RPC with its `codex app-server`: the thread and turn requests, steers, interrupts, the server's asks |
| `background/events.rs` | Claude Code's JSON stream and a turn's end |
| `background/control.rs` | kill, interrupt (the CLI asked first, `ask_to_stop`), leftovers |
| `background/ask.rs` | log as screen, transcript, held asks and their answers on stdin |
| `background/rows.rs` | `agent://background` rows, the read-only view (`background_transcript`), the person's delete (`background_delete`, `background_at_stake`), opening one as a chat |
| `background/persist.rs` | `helpers.json` across cores |
| `agents/persist.rs`, `agents/held.rs` | chat ties, text held for the person's chats |
| `agents/handover.rs` | a helper opened as a chat, handed over to the person |

### Test-only provider selection

Under `luna_test`, a typed marker in the test build's own accounts tree can
select the test executable with a fixed provider prefix. Helpers check the
marker before waiting for a managed install. The executable receives the
same provider arguments, environment and working directory from the same
launcher. Claude's fake takes stream-JSON input and gives a correlated control
response or an init, assistant message and result. Codex's fake uses the same
stdio app-server exchange as a real helper, including `config/read`, thread
start or resume, and terminal turn completion. The same turn ID appears in
the app-server exchange and the rollout. Its supported interrupt case
keeps a turn pending for a fixed scripted prompt. The smoke stops that turn
through Luna's real app-server driver and checks the corresponding abort.

The fake does not implement tool-use negotiation, user questions, project
config layering, or permission policy. The recorded real-provider fixtures
and live checks remain the oracle for those behaviors.

## A turn

- One process per turn: `claude -p --output-format stream-json --verbose`,
  resumed by the session id the first turn printed, prompt on stdin (no
  command-line limit); or `codex app-server`
  ([ADR-0032](../adr/0032-codex-helpers-on-app-server.md)), spoken to in
  JSON-RPC on its stdio (`appserver.rs`): `initialize`, its reply, the
  `initialized` notification, then `config/read` with the thread's actual
  `cwd` and `includeLayers: true`. The process already carries the helper's
  run-scoped trust override. Luna uses the loaded configuration to prepare `thread/start`
  (the folder as `cwd`, the model, the role layers as
  `developerInstructions`) or `thread/resume` of the thread an earlier turn
  started (the same), then `turn/start` with the prompt and the effort. At
  `turn/completed` Luna closes its stdin and the server goes (`see_out` ends
  it, and only it, if it is still there 10 s on). The conversation lands in
  the CLI's own transcript or rollout.
- A Codex thread is the helper's conversation (`Entry::session`) only once
  `turn/start` is answered: Codex writes a thread at its first turn, and
  resuming one never given a turn says "no rollout found" (0.169.0, seen
  live). Until then the opening prompt stays saved as what the helper is to
  start on, whatever stops it (a core's death, a stop, a refused
  `turn/start`). A `thread/resume` refused so, or answered with another
  thread's id, starts a new thread with the turn's text, once.
- The approval and sandbox Luna passes, including any default pair, go in
  the startup flags and as typed settings in `thread/start` and
  `thread/resume`. The thread request also carries connector suppression,
  Luna's MCP settings, and any Windows sandbox fallback. A replacement
  thread keeps those settings and drops the missing thread's saved approval
  exception. Typed settings take precedence over a resumed thread's saved
  settings. The server's answer is checked against them (`settings_differ`); a thread that
  answers with another approval, reviewer or sandbox does not start its turn
  (fail closed), its error saying which. Luna's own profiles (`read-only` with
  the network, a core deny) are defined by `-c` and named typed as `permissions`, which
  the answer's `activePermissionProfile` is checked against (0.169.0, seen
  live, a new name on every start and resume alike).
- Each message goes with a `clientUserMessageId`: `turn/start` the id of its
  batch's first text (`Queued::line`), a steer its text's own. Its text is
  kept until the server has it, a Codex send that starts a turn included
  (`in_flight`), and saved as sent (`Queued::sent`) before `turn/start`
  goes (`send_turn`); a refused `turn/start` hands it back. The rollout keeps
  the id as the `client_id` of the message's `UserMessage` item (0.169.0,
  seen live), so a core taking the helper up settles each text sent with no
  word back by its thread alone (`settle_sent`, `stopped_lines`): there, the
  model's; not there, or no rollout, handed back to its sender as one that
  may not have arrived (`maybe_reached`). Luna never sends it again by
  itself; what was only queued goes on as ever. A first turn's opening with
  no thread saved for it is handed back the same way, not started again in a
  new thread: the server may have made one Luna never heard of (an orphan
  thread, its residual).
- A turn whose server breaks the protocol (a request of Luna's refused, a
  thread or turn with no id, a turn that never completes while Luna did not
  stop it) ends failed and counts as a failed session of its version for
  the CLI canary, whatever it exits with (`went_wrong`). A server that does
  not answer `turn/start` within 3 minutes of the run's start is ended failed
  the same way (its canary watch held until `turn/start` is answered, so it
  counts however late, `session_awaits_start`): with no turn id to interrupt,
  its process tree is killed (`watch`, `stalled`). A turn that has started is
  never ended by the clock, however long it is quiet (one long command can
  be): its parent hears of the silence as of any helper's, "written nothing
  for N min" once the turn has said nothing for 30 minutes (`QUIET_TURN_MS`,
  off `turn_quiet_ms`, which every message of the server moves), and decides
  whether to interrupt or delete it.
- Busy is the process running, not stdout open: a job the turn left may have
  inherited the pipe, so `OutReader` reads on its own thread and the turn ends
  with the process once the reader got through what the CLI wrote (it ended, or
  sat 500 ms in one read, 30 s at most for each pipe). An event is checked
  under the lock against the turn being over. The reader thread itself stays
  for as long as the job holds the pipe, and ends with it: with the job's own
  end, a second stop or the helper's delete. So there are never more of them
  than there are such jobs. It is not let go earlier on purpose: closing
  Luna's end would break the pipe under the job, whose next write could kill
  it, and one shared drain for all of them would put every helper's job behind
  one thread to save an idle one each.
- One line of a turn's stdout is held up to 256 MB (`run.rs` `LINE_MAX`; 8 MiB
  while a Codex server starts up), for either CLI: a resumed Codex thread can
  come back whole in one. A longer one ends the turn with an error that says
  so, as any failed turn ends: what is queued starts the next, and what Claude
  Code had not said it took in goes back to its senders, marked as text it may
  have got (`give_up_on`). A line of stderr past 1 MiB is left out, as the log says.
- A turn about to start takes the helper's run under the same lock that found
  it free (`claim`), so text arriving before the process is up queues. In that
  hold it passes its line's places ([agents: places](agents-and-tools.md#spawning),
  `places.rs`): with none free its text stays queued and it waits, in order,
  for one (`waits_since`, `wake`). A stop
  that finds a turn claimed but with no process yet marks it `stopped`. A turn
  that cannot start counts as an ended turn with its error; text queued behind
  it fails with it.
- On Unix each turn's process leads its own process group.
- `send` mid-turn to a Claude Code helper joins that turn: stdin stays open
  until the turn's first result and the text goes in at the next tool boundary;
  it counts as delivered when the CLI says it took it in. If the CLI goes
  first, the text starts the next turn; if that fails, it returns to its sender.
  The main thread's tool calls under way (`Run::open_tools`: a `tool_use` of
  its own `assistant` message until its own `user` message carries the
  `tool_result`; a subagent's calls are inside the parent's) give the send's
  result its `behindTool`: the one running longest, since when (its
  permission's answer echoed, or a Bash call's `task_started`, where the
  stream has one; else its `tool_use`), and that `interrupt` asks to stop the
  turn. Read under the helpers' lock with the send's own text, and only while
  that text is on stdin untaken and the run has neither exited nor is being
  stopped (`events.rs` `waits_behind_tool`). Not for a
  Codex helper: its tool calls yield (code mode's `exec` cells,
  `exec_command`) and `wait_agent` ends on a steer, so a steer does not wait
  out a long command or subagent (docs/cli-compatibility.md, 0.172.0).
  To a Codex helper it steers the turn (`turn/steer`, `queue.rs` `write_line`)
  once `turn/start` has answered with the turn's id, and counts as delivered
  once it is a `userMessage` item of the turn (its `clientId`), not when the
  server answers the steer: an interrupt before the model reads it drops it
  (Codex clears its pending input), and it goes back to its sender as
  undelivered. One the turn does not take ("no active turn to steer": it
  ended first) starts the next turn the same way. Before
  the turn has an id, while it is being stopped, behind queued text, and for
  a notice, text queues.
- `send` with `interrupt` puts the text behind the queue and stops the turn,
  and the reader's end of turn starts the next (`background::interrupt`); a
  turn with no process yet after 3 s, or not over 15 s after it was stopped,
  leaves the result `queued`. `luna_session_stop` stops a turn the same way,
  dropping the queue. A Claude Code turn whose model is at work, its stdin
  still open, is asked first (control.rs `ask_to_stop`): Luna writes the CLI's
  own `interrupt` control request on its stdin and closes stdin behind it, and
  the CLI stops its tools as Esc does, writes the turn's `result` and goes
  (2.1.325: the `result` at once, the exit about 2 s later). The conversation
  is the CLI's to keep, and the next turn resumes it. Luna gives the `result`
  5 s and the exit 5 s more (`ASKED_RESULT_WAIT`, `ASKED_EXIT_WAIT`), then
  kills the turn's process tree (`end_turn_process`), as it does at once for
  one past its `result` (what keeps it up then is background
  work, which an interrupt does not end) or one whose stdin has closed; what
  the turn left in the background goes with that kill. A stop's wait runs on
  a thread of its own; an interrupt's is part of its own wait. The `result` of
  a turn so asked is the stop's, not a failure: its record's outcome is
  `stopped` (`STOPPED_BY_STOP`, `INTERRUPTED` its reason), never `failed` nor
  finished, `luna_session_wait` gives the reason as `stopped`, not `failed`,
  and the notice says the turn did not finish, with it, whether the CLI
  stopped it or the kill did. The reason outlives the start of the next turn
  (`Observed::stopped`, control.rs `stop_of`), which a send with `interrupt`
  starts at once, until a later turn ends; an end the stream wrote before the
  stop, read after it, does not overwrite it, and a turn stopped before its
  process started ends `stopped` too. The canary (cli/canary.rs) counts an
  interrupt's exit as Luna's doing, as a stop's.
  A Codex turn is asked by `turn/interrupt` (appserver.rs
  `ask_server_to_stop`), its stdin left open for its `turn/completed`, and
  its tree killed only if no `turn/completed` comes within 5 s
  (`INTERRUPT_GRACE`) and it has not completed either (a server that lingers
  past `turn/completed` is `see_out`'s to end, alone). The items an
  interrupted Codex turn leaves open (0.169.0 sends no `item/completed` for
  them) are closed in its log. 0.169.0 leaves the interrupted command running
  until its server goes (seen live), so once the turn is over Luna ends what
  the turn started and left (`end_stopped_turn`): on Windows what in the
  helper's job descends from the server and was born in the turn, elsewhere
  what the keeper's listing of the job (its groups, sessions and mark) holds
  that earlier turns had not left.
- A `claude -p` with a `run_in_background` task or a background subagent open
  waits for it and takes its end up in the same run, so the helper reads
  `working` and its caller gets one notice. Its stdin stays open past the
  turn's `result` while a background subagent or workflow of it runs, for at
  most 3 hours (`LISTEN_MS`, below), and with its stdin closed it waits only `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`
  (10 min by default, 2.1.319+) and then stops that work, subagents' unfinished
  and uncommitted edits with it; a helper's turn sets it to 3 hours
  (`background/command.rs` `BG_WAIT_CEILING_MS`, the
  `helper.background-wait` item): subagents and gates run long, but `0` would let a
  forgotten watcher (a dev server, `tail -f`, a Monitor with no end) hold the
  turn, and every message to the helper, for good. Until then the turn is
  busy; once its result is in (`Run::after_result`) and its stream has been
  quiet for 30 min, the caller is told it waits on its background work (what
  its job does is not measured), by the calls its transcript has open
  (`claude::session::background_calls`)
  and the processes in its job (`waits_on_background`), and `luna_session_stop`
  ends it; with a subagent among them the line does not call it a hang. The
  stream does show a subagent's steps (2.1.322 writes a `task_progress` event
  for each tool call of one) but not one long command of its, which the job
  does. When the CLI stops that work, its stderr line ("Background tasks still
  running … stopping them") is caught (`run.rs` `stops_background`) and kept
  as a loss of that turn (`Observed::losses`, persist.rs `record_loss`: the
  turn it ended, its cause, the subagents it took, the callers owed an
  answer as it came, taken then: a message one of them queues behind that
  turn moves the turn its debt counts from, not who it is), saved across
  cores with those told so far and kept across later turns (a queued
  message starts one at once). A later loss is one of its own, with its own
  cause. Every line that settles the debt of one of them says each loss it
  has yet to hear of, by its own cause, to that caller (rather than "it has
  said nothing"), the "seems stuck" line of a woken lead included, as does
  a wait, read or report that hands the answer over (`backgroundStopped`,
  owed.rs `background_stopped_note`). A delivered notice marks that caller
  told of each loss whose line it carried (notifier `settle_delivered`,
  lines.rs `loss_line`; never a line without one, such as an exited
  helper's); a hand-over, of the losses its reply said as it was put
  together (`hand_over_said`), so one recorded while a `wait_many` waited on
  others is still to be said. A reply that never reached its caller unmarks
  that caller alone, and only for those losses; a loss is done once every
  caller still owed has been told, and goes when the next is recorded. What
  is saved is no stop to 0.19, which reads none of `losses` and fails all of
  `helpers.json` on a `stopCause` it does not know; a stop 0.19 saved comes
  back as a loss with no names (`take_legacy_stop`), and a cause a later
  Luna adds reads as `ceiling`. The quiet notice of a turn that has
  answered and waits on its background work is told once per turn apart
  from the plain quiet one (`Owed::told_background_wait`).
- A Claude Code helper's background subagents live inside its turn's
  process, and go with it. From the turn's stream Luna keeps the
  subagents the process started (`Run::subagents`, events.rs
  `track_subagent`), one entry per run: a `task_started` of `task_type`
  `local_agent` not said to run in the foreground (`is_backgrounded`
  false; a start that does not say counts), or a `task_id` not seen yet
  that a `background_tasks_changed` lists (one moved to the background
  since), by its `task_id`, `run_id` and `description`. Only top-level
  ones: a subagent's own subagents (`spawn_depth` past 1, a
  `parent_task_id`) live inside it and go with it, so their parent is the
  one named. A resumed subagent keeps its `task_id` under a new `run_id`:
  its start is a run of its own, and a listing never touches a run already
  kept, so one late from an earlier run stands for nothing. Only a run's
  own `task_notification` ends it, never its absence from a listing, whose
  order against the notifications the CLI does not fix; one that names no
  run ends the one run of that `task_id` still open, and none while two
  are. `completed` or `failed` is done, as is `stopped` while the main
  thread is at work (the model's `TaskStop`); `stopped` with nothing from
  the model since the turn's `result` (`Run::model_done`) is the CLI
  stopping it on its way out, and marks it cut for good (`Subagent::cut`).
  Any other status, or none, ends nothing. The stderr line above marks
  nothing by itself: the exit thread reads all of stdout before the turn
  is over (`turn_over`), so a subagent's end still in that buffer as the
  line came counts. When the process exits with any cut or not done
  (killed, gone on an error, or stopped at the ceiling), `turn_over`
  records them in the turn's loss, named by description, once per
  `task_id`, with the callers owed an answer then; the cause stays
  `Ceiling` when the stderr line came in that turn, and otherwise says how
  the process went (`Loss::by`: `exited`, or `stopped` when Luna stopped
  it: a stop, an interrupt, its own going, `Run::luna_stopped`). The line
  its callers get names them, and never says they finished (lines.rs
  `subagents_lost`): "2 background subagents ("Implement slice A",
  "Implement slice B") ended with its turn without finishing; their work
  is not done", with the cause for the ceiling, and that a send has it
  check what they left and carry on, with Luna helpers for work that must
  outlive its turn; after Luna's own stop it says only that. It also keeps
  a lead's "all delegates done" wake from standing in for the notice.
- A core that leaves (`stop_all`) gives each turn it stopped up to 2 s for
  its exit thread to record that end (`keep_unrecorded_ends`); one still
  unrecorded keeps its Claude Code subagents known not done as lost to
  Luna's stop, at the turn the next core counts, whose cut-short notice
  says them. What that cannot cover: a subagent whose start was still
  unread in stdout, and a Codex turn's subagents, read from its rollouts
  only at `turn_over`; the next core says only that the turn was cut short.
- A Claude Code lead whose CLI stays up past its result for its own
  background tasks hears of its helpers meanwhile (issue #73). At a `result`
  with tasks running (the last `background_tasks_changed` event lists some),
  a lead's stdin stays open (`events.rs` `keeps_listening`,
  `Run::listening_since`), and the notifier counts it as ready for a notice
  between its CLI's turns (`takes_notices`). The notice joins on stdin
  (`Placed::Joined`, as a `send` mid-turn does), and the CLI takes it at once
  and answers it in a turn of its own with its own `result`, the background
  work running on (2.1.325). That is no Luna turn: the process is one turn,
  counted at its exit as ever, so the notice marks no turn as one on a
  notice (`notice_turn`), and the lead's parent hears of the turn as it would
  of any other. A notice that finds the lead mid-turn at the look waits for
  the next look. The CLI's own turn on a task's end counts as one from its
  `task_notification`, ahead of that turn's first `assistant`. Not the end
  of a shell or a monitor one of its subagents started (its `task_started`
  names that subagent's task as `parent_task_id`, or, a shell's, says
  `owned_by_subagent`) while that subagent still runs: the CLI hands such
  an end to the subagent, and its main thread takes no turn on it. Once the
  subagent has ended, the CLI hands the end of what outlived it (a monitor)
  to the main thread, which takes a turn on it, and that counts as at work
  again (2.1.332, `MTt`; `Run::subagents_tasks`, `Run::agents_running`,
  events.rs `subagents_task`). A nested subagent's or a workflow's end
  counts as at work whoever started it: the CLI hands it to its current
  owner, which a resume moves to another agent, ended or not, while
  `parent_task_id` keeps the first, and the stream never names the owner. A shell known only as
  a subagent's (`owned_by_subagent`, no parent read) counts as that
  subagent's: the CLI kills a subagent's running shells as it ends. An end
  whose owner is not known running counts as at work: a notice then waits
  for the `result` rather than land in a turn of the CLI's own. Counted as
  the lead's, a subagent's own task's end kept the lead from its notices
  until its CLI's next `result`, which a subagent at work for hours put off
  for as long (issue #138). While a
  line written to stdin is still to be taken in (`Entry::fed`) the lead
  takes no other notice: a `result` before then is of a turn the CLI started
  by itself. A notice that the look found taking notices but that finds the
  CLI at a turn by the time it goes in (`send_as` checks `listening` again)
  is queued, and the next `result` that finds the lead taking notices moves
  the queue onto stdin in order (`feed_queued`), up to text a CLI would read
  as a command, which waits for the next process and its sender's reach
  asked again (`settle_batch`); what is sent meanwhile queues behind it, not
  past it. Such a notice marks no turn either (`send_marked` says it was
  queued for that stdin). A send moved so is answered within this process,
  not the next one its debt was put past as it queued: the move is kept
  with that process's count (`Entry::drained`) and the debt brought back to
  this process (`agents/owed.rs` `moved_onto_stdin`), by the event's reader
  under the registry's lock or, when the move came between the text queuing
  and its debt going in, by the send itself (`send_tracked` gives it the
  text's id). The last `DRAINED_KEPT` moves outlive their process, so a send
  whose text was taken in and answered, and the process gone, before its
  debt went in still finds it; a line the process never took in loses its
  move as it goes (`sort_out_untaken`). Not while more of that sender's text waits
  for a later process (queued, or with that one gone, started on or fed to
  the next), which answers it. A wait going by the count the send returned goes by the
  debt's (`Owed::moved_from`), and a line that goes untaken with the process
  is put past it again (`retry_deliveries`). With stdin open the CLI never goes by itself, and
  its own ceiling does not count, so Luna closes stdin once the last task
  ends (`background_tasks_changed` with none), at a `result` with none left,
  when nothing is owed to the lead any more between its CLI's turns (the
  notifier's look, `listen_only_while_owed`, under the registry's lock so
  that a debt made meanwhile is not missed), or after 3 hours (`LISTEN_MS`, as long as
  the CLI's own ceiling, which counts from there). None of these but the
  3 hours closes it while a line written to it is still to be taken in, a
  `result` included (`holds_untaken`): that `result` is of a turn the CLI
  started by itself, and the line's own turn's `result` is the one judged.
  What it was given before then it still runs, then goes; what it never took
  starts the next turn, as for any joined text (`sort_out_untaken`), and a
  core gone meanwhile settles it against the transcript like any fed line
  (persist.rs `settle_lines`). Every helper's stdin also stays open past a
  `result` while a background task that may ask runs, for its asks
  ([Asks](#asks)): a subagent or a workflow (`task_type` `local_agent`,
  `local_workflow`, or a task that says no type; `Run::asking_tasks`, events.rs
  `may_ask`), not a shell or a monitor, which ask nothing and which the CLI's
  own wind-down ends with stdin closed, as before. What counts is the latest
  `background_tasks_changed` listing: one that names no such task closes
  stdin, unless the turn the CLI takes the end up in has already begun (its
  model has written since the `result`, `Run::model_done`), which may ask too:
  then that turn's `result` closes it. A `task_notification` alone keeps
  nothing open, as the CLI may take no turn on it. Residual: a turn the CLI
  begins after the listing that names none finds stdin closed, and an ask in
  it fails at once ("Stream closed"), which its model reads as a refusal. A lead
  owed nothing keeps it while one runs too, and a helper without Luna's tools
  takes no notices and is never closed for "nothing owed". None of the closes
  but `LISTEN_MS` comes while an ask is held on that stdin: one closed under
  it fails the ask (2.1.325: "Tool permission request failed: AbortError:
  Stream closed"), and `LISTEN_MS`'s close lets the held ask go with it. So a
  forgotten subagent holds a helper's turn up to 3 hours with stdin open,
  then the CLI's own ceiling, 3 hours more, as it holds a lead's; a forgotten
  shell, only the CLI's own wind-down.
- A Codex helper's server has no such ceiling: its turn ends at
  `turn/completed`, and the server goes as Luna closes its stdin. Its
  subagents run in that process and go with it. At a Codex helper's turn
  end, before it counts, Luna reads the rollouts of
  the subagents begun in the turn, and one whose last turn, begun since
  the parent's, aborted `interrupted` with the parent's end (codex::session
  `subagents_cut_at_turn_end`) is recorded as a loss as above
  (`StopCause::TurnEnd`), with the callers owed an answer then. A server
  killed or crashed takes those still at
  work with it, its own turn's end written or not: a subagent whose turn,
  begun since the parent's by a timestamp that reads, is still open counts
  the same. A thread with no turn begun since then cuts nothing, and each
  rollout's header is read once. A subagent's own subagent cut counts as
  the top-level one it is under, once, as Claude Code's do. Each is named
  as its rollout's `session_meta` names it (`agent_nickname`, else
  `agent_role`; none, ""), and the callers hear the Claude Code line's
  words, "N subagents (…) ended with its turn without finishing; their
  work is not done", with a send to have it wait for any subagent it
  spawns before it ends its turn, or, Luna having stopped it, that alone
  (lines.rs `subagents_lost`; `SUBAGENTS_INTERRUPTED` for a stop 0.19
  saved uncounted).

## Asks

A Claude Code helper's turn runs with `--permission-prompt-tool stdio`, tools
or not. Its permission prompts and `AskUserQuestion` arrive on its stdout as
control requests (`{"type":"control_request","request_id","request":
{"subtype":"can_use_tool","tool_name","input","tool_use_id",...}}`,
events.rs `permission_request`). The reader of the process running takes
each one under the registry's lock (ask.rs `take_ask`), so an ask belongs to
that process's turn and to no later one, and holds it in the helper's record
with where its answer goes (`Held::reply`): no thread waits on it. It is held
until `luna_session_answer` (allow / deny, or `answers` by question text), the
turn's end, or 30 minutes (`ASK_TIMEOUT`, checked at each read of the records,
`expire_asks`, then a deny). `answer` writes the answer then and there on the
stdin of the process that asked, as the control response the CLI takes
(`{"type":"control_response","response":{"subtype":"success",
"request_id","response":{"behavior":"allow","updatedInput"} | {"behavior":
"deny","message"}}}`), one escaped JSON line, and the ask goes. Refused at
once, never shown to the caller: an ask read with that stdin closed (the CLI
has failed it; nothing is written), the same request id again, one about a
tool call this turn's stream has not shown (`Run::tool_uses`, the newest
1,024 ids: the CLI writes the call's message first; a deny is written), and
one past `ASKS_PER_TURN` (8) held at once (a deny). The tool-call check is on
order, not on who wrote the line: a process that can write to the stdout can
write both lines. It applies only to an ask that names a call: one naming
none, and the sandbox's network ask (`SandboxNetworkAccess`, under an id the
CLI makes up for it, `MACHINERY_ASKS`), are held as they are. An ask the CLI
withdraws (`{"type":"control_cancel_request","request_id"}`, when its own
wait ends) goes at once, its place freed; a late answer to it is refused. An ask whose stdin closes while it is held, or whose process
goes, is let go (`drop_dead_asks`), and an answer to it is refused. Its stdin
is kept open for them while it may ask: through the turn, and past its
`result` while a background subagent or workflow runs ([A turn](#a-turn)). The CLI's other requests on stdin (an MCP server's
elicitation) are refused at once, as nobody is there to answer them. Luna's
MCP server is a helper's only with Luna's tools (`tools`), as for Codex: a
helper without them has no token and no server. Several asks at once queue;
the oldest is shown.
Whose `allow` counts is in [Agents](agents-and-tools.md#authority).
Each has an opaque `askId`: one no longer open is refused, one never had
(`Registry::asked`, which forgets a helper's with its turn's end) is unknown, and without an id an answer goes through only
with a single ask held. A permission's `detail` is kept whole up to 8 KB and
marked where cut, and its `source` says whether the helper itself or one of
its subagents made the call: the call names only its `tool_use_id`, and the
helper's latest 64 tool calls are kept with who made them, as their stream
messages say (`Entry::calls`), an ask held before its message comes in being
named when it does (agents-and-tools.md, "State and asks").

A Codex helper's server asks as JSON-RPC requests of its own (`appserver.rs`
`server_request`), held the same way: `item/commandExecution/requestApproval`
(the command), `item/fileChange/requestApproval` (the files of the item it
names), `item/permissions/requestApproval` and 0.169.0's v1
`execCommandApproval` / `applyPatchApproval` as permissions,
`item/tool/requestUserInput` as a question. A thread of its own waits for the
answer (`reply_when_answered`) and replies on the turn's stdin: `accept` or
`decline` (v1: `approved` / `denied`; a permissions grant is the profile asked
for, for the turn, or none), a question's answers by its id, in the order
asked (one with options and no `isOther` takes only those; an `isSecret`
answer goes into the reply alone, written nowhere else); unanswered at
ASK_TIMEOUT, a refusal; the turn gone, nothing. A request the server settles
itself (`serverRequest/resolved`: an interrupt, its own timeout) closes its
ask at once, and a late answer to it is refused, saying so. An MCP server's elicitation is
declined and any other request (a dynamic tool, a token refresh) refused at
once, as a Claude Code helper refuses its CLI's own requests. What it asks
follows the named approval or the config. Where neither approval nor sandbox
is named and the config sets no mode, Luna starts it in `on-request` and
`workspace-write` with the reviewer `user`, so its approvals come here. The
`on-request` and `read-only` fallback still applies to unreadable or
unsupported config. A reviewer the spawn names goes with every turn, as `-c`
and typed; with `auto_review` a model answers instead. Helpers do
not run in plan mode, the only one where 0.169.0's model has its question
tool, so its questions come only should Codex give the tool elsewhere.

## Leftovers

Each helper has one job for its life. Every turn's process joins it.
On Windows `procs::Work` observes the job during turns and excludes desktop
apps and their descendants at turn end, between turns, on reopening a
kept job and after a stop. A fallback walk uses the same rule. A new
core rebuilds the history from what it can still verify. A fallback walk
can retire only on a fresh snapshot after the turn ends. Job footers
snapshot the helper's job handle and turn count, read the processes outside
the registry lock and validate both before delivering the notice.

Raw job occupancy
still prevents automatic deletion and promotion, and keeps the helper
eligible for an explicit stop. Cleanup and handoff use raw membership.
The Unix keeper has no such exclusion.

Between turns each remaining worker (`Leftover`, by name, pid and start)
counts as a shell in `life_of`. Its CLI is gone, so it is a process some
command detached: it holds neither the PC nor a power-off
([ADR-0044](../adr/0044-the-cli-says-what-holds-the-pc.md)). `luna_session_get` diagnostics show it as
`leftRunning`, and autoDelete waits for it.
A stop between turns sweeps the job and holds the helper (`Entry::ending_left`),
so a send queues rather than start a CLI in a job being emptied. A turn whose
CLI went before its model did anything (`Observed::acted` false: an unknown
`--agent`, a missing model) first ends what descends from that CLI
(`procs::end_tree_of`), sparing what earlier turns left. The CLI's resident
helpers (`codex-code-mode-host` and its `conhost`) are furniture, never counted.
See [power and lifecycle](power-and-lifecycle.md#the-lifecycle-record) for the
record.

## The window's view

The window gets the list as `agent://background` and lists a chat's helpers on
its row's chip.

- **Watch** reads the helper's conversation off its transcript
  (`background_transcript`, by the same readers `luna_message_list` uses, tool calls
  marked) from a cursor, and again every second while a turn runs, every five
  between turns (the Watch dialog, `dialogs/helpers.rs`, passing back the
  file and cursor it was given). The file is the helper's own, from its
  record, never one the window names: a cursor is used only while the file
  the window passes is still that one. A look reads at most 2 MB back from the
  file's end into memory (`VIEW_SCAN`), from a line's start, passes over a line
  longer than 256 KB (`VIEW_LINE`), and parses the rest with the readers that
  work on bytes (`claude::session::messages_in`, `codex::session::messages_in`);
  it keeps the newest 200 messages, each cut at 20,000 characters, and says
  when it passed anything over (`passedOver`). Read-only: nothing it shows takes
  input.
- **Delete** (`background_delete`) refuses a helper at work unless
  `stopWorking` (agents/teardown.rs `delete_by_user`); a worktree it ran in
  stays as it is. A chat's Delete dialog asks first what each of its helpers
  has at stake (`background_at_stake`: its turn; one call checks the first 32
  ids) and offers each as a box of its own. A delete from a chat's dialog names the chat (`ofChat`). Under
  the delete's hold, Luna checks that the helper still belongs to that chat
  or has been left with no chat above it.

## Opened as a chat: handed over

Between turns, with nothing it left running, the person can open a helper as a
chat of their own, in two steps so a failure leaves the helper its parent's:
`background_promote` marks it `promoting` (no turn starts, sends queue, its
parent's kill and delete are refused) and returns the row's data (same id,
session id to resume, no parent); the window answers `background_promoted`. On
success `agents::take_over` changes its hands under one registry hold, then
takes its record with what was queued for it, and tells its parent and every
other sender once ([agents](agents-and-tools.md#rights)); on an error it is unmarked and
goes on, unless it is being handed over on an earlier word that the row was made
(`handing`), which stands: undone then, its next turn would start beside the
chat. The window seats the row in a pane only once the core has let go, and
`ensure_*_session` refuses a helper's id until then. It tells the core again on a
failure (the window's `dialogs/helpers.rs` `SETTLE_RETRY`, up to about two
minutes; an update's last write of the list waits for the first 7.5 s of them),
keeping the row listed and unseated if no word gets through, and as it starts
and each time it finds a core it settles what was left unsettled
(`Workspace::settle_openings`): a row made, the core is told again; none, it
is told the row was not made; a row whose helper the core no longer holds for
an opening is let go of. One opening of a helper at a time: a click's and the
settling's share `Workspace::begin_opening`. The window says a row is made
only once the host has written the list holding it (`Workspace::written`), so a
window gone after that word leaves the row for the next; one that could not be
written is let go of and the core told it was not made. A row still held for an
opening is not deleted (`Workspace::held_by_opening`), and a row gone meanwhile
is never said made; the core's `delete_session` refuses an id it still holds as
a helper, and the window refuses any delete until the current core has listed
its helpers. Only the current core's list counts for that: the event is
stamped with the core that sent it (`status::event::stamp`, `LISTS`) and an
answer goes by the core it was asked of (`Workspace::of_this_core`), so a late
list of a core since replaced, which would omit a helper the new one restored,
is dropped. Should the core still refuse a row's `delete_session`
(`rows::HELD_AS_HELPER`), the row is listed again where it stood
(`Workspace::relist`). `background_promote` refuses a helper taken up `unsure` (a core
that did not end its turn went away, and its CLI may run on untied), and so do
a send and an interrupt that would start its next turn, until that turn's CLI
is seen gone (`Entry::settle_unsure`) or a later core's look says its tie saw
it out. Each word to the core about
an opening waits at most `SETTLE_CALL` (3 s), and the settlings a window starts
by itself count as work an update's last write waits for, as a click's held
tries do. All of that part, from the helper asked for (`background_promote`),
the account's defaults and the list's write to the word that it failed and the
held tries, ends within `OPENING_HELD` (20 s, under the update's 25 s): each
word is bounded to end by then (`bounded_until`), the word that it failed kept
its 3 s, and a word to `background_promote` left unanswered is followed by that
one, since the core may hold the helper by then. Each opening has the
window's id (`opening`), in its begin and in the word that it failed: a failure
that comes before its begin is kept (`Entry::called_off`) and that begin, when
it lands, holds nothing (`background_promote_as`); a failure of another opening
undoes nothing of the one under way. Once that write is made
nothing a settling hears changes the list.
Past a core's coming up, each later list of helpers, the popover's own looks
included, settles
the rows made again, so one whose every word went unanswered is not left until a
restart; a core come up while an update froze the list is settled when the
update is called off. `promoting` and since when are saved in
`helpers.json`, so a core restarted meanwhile holds the helper the same way. An
opening unsettled for 15 minutes (`PROMOTE_TIMEOUT_MS`, counted on the core's
monotonic clock from where the saved wall time left off, so a clock set forward
lapses nothing; checked at each read of the records, `lives`), and not being
handed over (`handing`), goes back to the parent, which hears so (`handover::opening_lapsed`);
a row made for it after that is refused (`background_promoted` answers false)
and the window lets go of it.

## Worktrees

Luna makes, inspects and removes no worktree for a helper
([ADR-0030](../adr/0030-scope-of-0-20.md)): `luna_session_spawn` takes no
`worktree`, and a caller that wants isolation makes one with `git worktree add`
and passes it as `folder`. A helper handed a worktree runs in it, filed under
its project (`SpawnTaken::in_worktree`). `Entry::cwd` is where its CLI says it
works (its first `init`'s cwd; a later one says where the shell went, `home_of`
maps it back): a turn with no conversation yet starts there, and a conversation
resumes from the folder it ran in, as Claude Code finds it by that folder. A
`helpers.json` of 0.19 that has a worktree's name or flag in a spec reads all
the same: they are let go.

## Outliving the core

### Background helpers: `helpers.json`

Every 2 s, as the core leaves (`stop_all`), and at once on what a killed core
must not undo (a spawn, a conversation named, a delete, a question, a
handover, a stop mid-turn), the registry is written to `<data>/helpers.json` when changed, one
save at a time. It holds the spec without its token, the session id, the
turn count, queued text with each sender (`Queued`; a `send` or
`interrupt` past 16 MB waiting for the helper is refused, saying why and what
makes room, `room_for`: what is queued, on its way in a batch, joined on its
stdin and not yet taken in, or undelivered and not yet collected by its
sender; Luna's own notices have 1 MiB more, so that a lead whose queue is
full still hears of its helpers. A deleted sender's text still goes to the
helper; what turns out undelivered, then or later, goes to a file the log
names, but not while a turn a core cut short may go on with it: `sender_gone`,
`keep_for_deleted`; a send under way as its sender is deleted looks once more
itself, `agents/delivery.rs` `send`), and the
agent ties (`agents::Ties`: parent, name, settings, debts, counts shown, all
helpers' read in one hold of the agent registry, `ties_of_each`); the
conversation itself stays in the CLI's transcript ([what Luna keeps of
conversations](#what-luna-keeps-of-conversations)). A `send` that queues writes
at once. A batch a turn claimed is
saved as `Entry::in_flight` until stdin has it.

The next core reads it before the hub listens (`background::restore`,
`agents::tie_back`, fresh tokens). A turn that ran then counts as ended, and the
helper is `cut_short` until its next turn. Nothing is written before `restore`
has read the file, so an empty registry never overwrites it.

- A debt comes back ahead of the chat it is owed to: a debt for an unknown
  caller is dropped only `CALLER_RETURN_MS` (10 min) into the core's life
  (`owed_stands`).
- Text queued behind a stopped turn stays, never run; only its sender hears of
  it (`Entry::undelivered`, `undelivered_text`), and `read` / `wait` name it as
  `undelivered`. Text that may have arrived (`Queued::maybe_reached`) is told
  as that wherever it is told (`Queued::told`, `undelivered_said`): to be
  looked into, not sent again unseen. `luna_session_stop` drops the queue. Text that waited
  through a hold (`go_on`: an opening as a chat or a delete)
  or through a stop ending what its turns left (`kill`), and whose turn
  then cannot start, is kept the same way (`run_waited`).
- A helper stopped before any turn named its conversation keeps its opening
  (`Entry::opening`); the notice says it never started (`never_started`).
- **`resumeOnRestart`** (in `settings`, so in the ties): `resume_stopped`, once
  the hub listens, starts a turn on each `cut_short` helper with a tagged line
  and the text known to be undelivered (text that may have reached the model
  stays with its sender; a helper with no conversation yet needs its opening
  text, and a turn with no free place waits); debts on it move past the counted turns
  (`resumed`), and the caller gets one "cut short, resumed" notice
  (`Settled::Resumed`). An unrestricted helper whose parent has not said its
  mode yet waits for that, 60 s at most ([Authority](agents-and-tools.md#authority)). It runs only where nothing of the old turn can overlap
  (`Entry::resumable`: the old core stopped it itself, or its processes were in
  a job tied to the core, `Entry::tied`; off Windows only if `end_last_ties`
  finds nothing left; or the old turn's CLI is gone). Otherwise the helper is
  `Entry::unsure`, and no turn starts on it, nor is it opened as a chat, until
  that CLI is seen gone: each turn's process is saved by pid and start time
  as the OS counts it (`Entry::cli`, `procs::started_of`), the pid no longer
  that process being the evidence, on the system's word alone (`procs::gone`:
  no process of the pid, one started at another time, or its exit; a look that
  fails otherwise, out of descriptors or handles, is no exit), on Windows as
  elsewhere (no record of the
  job says so there).

### The person's chats: `chat-ties.json`

`agents::save_chats` keeps, for each chat of the person's that an agent is owed
an answer by or holds text for, or with a helper that may run unrestricted, its `Ties`, turn count and transcript, and the
sends Luna holds (`Held`); and the lines still to be told (`Registry::news`,
such as a parent's "the person took over your helper"), so one is said once
whatever comes between; and what each chat's reports ask of their person
(`questions`, `agents/question.rs`). `restore_chats` reads it; a chat is `Known::waiting`
until the window starts it and `register` clears the mark. The count goes on
(`activity::keep_count`). A debt the count had not passed is one whose turn went
too (`Owed::cut_short`). A chat not back within `SESSION_RETURN_MS` (1 min) is
reported as not started again. A chat is never anyone's helper: one an earlier
Luna saved with a parent (a visible helper) comes back with none, and none of a
helper's settings. `save_chats` stops while sessions are being stopped
(`freeze_chats`), so the next core does not read what quitting did to them.
Each save takes its snapshot and writes it under one lock (`save_in_order`),
so the newest snapshot is the one left on disk, and the freeze takes the same
lock: a save under way is written before the stopping starts, and none after.
Each stop holds the freeze for its own reason (`Stop`) until its caller knows
the process goes on, and only then lifts it (`thaw_chats`), once no other
stop holds it: an update whose install failed (the window's
`update_called_off`, which, said while the sessions are still being stopped,
takes effect as the stop returns), a PC shutdown the OS is seen to take back
(power `start_over`). An update's freeze is lifted too by a panic in its
stop, and by a window of the core's own build coming once the window that
asked for the stop is gone, which says no install came; never by the clock,
as an installer may wait on UAC for as long as nobody answers. It is kept on
disk while it stands, so a core of the same build started meanwhile starts
with it ([power and lifecycle](power-and-lifecycle.md#updates)). A call-off
said before the update's stop has begun (the window reconnecting during the
save `stop_all_sessions` makes first) is not remembered. The core leaving never
lifts it, and neither does a shutdown
whose fate is unclear, whose chats stay closed for the next core to take up.
A session starting or running meanwhile (a pane asking for its chat again, a
helper's turn) is no sign the process goes on, and lifts nothing: a save
then would write what the stopping did.

Neither CLI continues a turn a core killed (Claude Code's `--resume` needs an
environment variable Luna does not set; Codex's continuation lives in the daemon
`--no-daemon` keeps out), so the window restarts chats between turns, and the
person carries them on.

### Text a core went in the middle of typing

A held send is marked on disk as it goes in (`Held::going_in`: first words and
the transcript's end). The next core checks the transcript (`reconcile_held`):
found, it is not typed again and the sender is owed a cut-short turn; not
found, it goes in as usual; no transcript, it is not typed and the notice says
Luna cannot tell (`Owed::unsure`). A debt told "NOT done yet" comes back so on a
background helper (`Ties::told_pending`): on Windows what it had running went
with the core, so its notice says the core restarted.

### A spawn under way

`spawn` writes a `SpawnTaken` (`SpawnUnderWay`) to `chat-ties.json` before
anything is made. `spawn_is` names the helper as it registers. Left in the
file, it means the core went mid-way: `take_up_spawns` owes the caller from the
saved helper (`helpers.json` is read first); `settle_spawns` gives up the rest
(`settled`), after which `spawn_is` refuses a late helper. With
`resumeOnRestart` `spawn_afresh` asks again. Otherwise the caller is told it
never completed, prompt in a file (`never_completed`).

## Invariants

- No turn starts after `stop_all`; `stop_all_sessions` before an update stops
  turns too and ends what helpers' turns left running (`stop_for_update`), and
  a core says which of its sessions are only such leftovers
  (`running_counts`, `Welcome.left_only`), or the updated window, counting
  them as sessions, would not replace it. No turn starts from before that stop
  lists the turns until the install, or the update is called off (the start
  gate, `starts.rs`, [power and lifecycle](power-and-lifecycle.md#updates)): a
  turn's claim is in the registry before it asks the gate, so the stop either
  stops it or it is refused, its batch queued again (`requeue_refused`; a
  send to an idle helper is its turn's batch, `in_flight`, like queued text)
  and a new helper's spawn refused. Nor does text go onto a running turn's or
  a listening lead's stdin meanwhile: it is queued. The stop waits only for what it stopped
  (`Run::claim`), ends only what helpers between turns left, and leaves a
  turn stopped and not over as the session it is. Off Windows the keeper lists
  what helpers left (`procs/unix.rs`), and an end it cannot verify stays
  unknown.
- A core that dies takes each helper's whole job with it
  ([power and lifecycle](power-and-lifecycle.md#process-jobs)).
- Luna never copies a transcript; the text it does keep is listed below, each
  with when it goes.

## What Luna keeps of conversations

Luna does not mirror a CLI's transcript, but it does keep text of its own:

| Where | What text | Kept until |
| --- | --- | --- |
| `<data>/helpers.json` (`background/persist.rs`) | a helper's opening prompt (while no turn has named its conversation), and text queued, in flight or undelivered, word for word with its sender | the text is delivered or handed back |
| `<data>/chat-ties.json` (`agents/persist.rs`) | sends Luna holds for a draft (`Held`), a spawn under way with its request and prompt (`SpawnTaken`), lines still to be told (`news`) | the send goes in / the spawn settles / the line is told |
| `<data>/agents.jsonl` (`agentlog.rs`) | the first 300 characters of each spawn's prompt; on its end the last message, up to 3,000 (`luna_run_list` shows 240) | at 2,000 lines, cut to the newest 1,000 before the next line |
| `<data>/agents/<reader>/<id>-<hash>.md` (`agents/said.rs`, `agents/delivery.rs`) | a notice's or cut `wait`'s full answer (every message since the question), long prompts and messages sent as files, undelivered text named to its sender: a folder to each session they are for (`notes_of`) | swept after a week, a folder with its last file. Copies of what the conversation holds too (`copy_file`, named `….copy.md`: an answer, or a message or reply of its own cut in a tool's result) may take 1 GiB together (`agents/keep.rs`): past it the oldest are emptied down to 768 MiB, a line in each naming the session and the tools that read it. A file that may be all there is of a text (sent, a sent one cut in a result, undelivered, an answer with such a text behind it, any other tool result) goes only with the week |

What is never kept: the CLIs' own transcripts and rollouts (Luna reads them in
place), and chat text in `luna.log`, which names sessions. A helper's turn that
failed (its process gone with anything but success, or its stream saying it
failed) is logged on one line (run.rs `log_failed_end`): how the process went,
why the turn failed, and how many lines came on stderr. Why, in Luna's own words
where they are its own (a stop, a server that hung). Where they are the CLI's,
which can repeat the conversation, only the kind (`Entry::cli_error`, set by
events.rs `cli_failed`): Claude Code's `result` subtype and the status the API
answered with, Codex's `codexErrorInfo` with its HTTP status or the code of a
refused request, and the cause outside the CLI those words name if Luna knows it
(`cli::cause_outside`: a sign-in, a usage limit, the network). The words are in
the helper's own record, the lines `luna_message_list` gives with `screen`
(`ask.rs` `screen`), and in its last error: `turn failed:` or `error:`, and each `stderr:` line, 300
characters of each and the newest 200 lines. That record is in the core's memory
and goes with the core or the helper, so a failure read back later has its kind
alone. Luna's own stop is logged as info, any other as a warning.

The end of a turn's stderr that the canary reads is held without what may be a
secret (`redact_lines`: the word after `Bearer` or `Basic`, values under a
credential's label, a URL's user info and everything after its host, any run of
24 or more letters, digits, `-` and `_` with a digit in it), taken out before a
line is cut or let go.

## Failure modes

| Failure | Behavior |
| --- | --- |
| Core killed mid-turn | turn counts as ended; caller told "did not finish"; optional auto-resume |
| Core killed between claim and stdin | `in_flight` neither forgotten nor replayed |
| Disk full | letting go of a tied job is one unlink (`tied-jobs/`), which a full disk does not refuse |
| Claude Code does not stop a turn it was asked to | killed 5 s after the ask with no `result`, or 5 s after the `result` with the process still up, or at once once the helper is deleted under the wait, which says nothing of its process (`end_turn_process`, `kills_after_asking`) |
| Claude Code stops a turn as asked and goes, a tool's child left running | what that CLI started in the helper's job is ended at the turn's end, as the kill would have ended it (`turn_over`, `ends_its_tree`, `procs::end_tree_of`): on Windows by parent links, elsewhere by the turn's process group and session (`keeper::listed_of`). Residual: on Windows a worker whose launcher went before it is spared, and one outside the job is not seen; elsewhere one that left the group and session stays, in the job by its mark; a turn in no job has nothing to walk it by |
| An ask's stdin closed under it | the CLI fails the ask itself; the held ask goes with the turn, or with `LISTEN_MS`'s close |
| Window gone while opening one as a chat | the next window settles it by whether the row exists |
