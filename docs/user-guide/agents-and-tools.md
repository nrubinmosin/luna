# Agents: sessions that run sessions

A chat created with **Luna tools** ticked (off by default) gets Luna as an MCP
server, and with it sixteen shared tools, each named for the thing it acts on and what it does
(`luna_<resource>_<verb>`; a `list` gives compact rows, a `get` one item whole):
`luna_session_list`, `luna_session_get`, `luna_session_spawn`, `luna_session_send`,
`luna_session_answer`, `luna_session_wait`, `luna_session_stop`, `luna_session_delete`,
`luna_message_list`, `luna_report_get`, `luna_account_list`, `luna_account_get`,
`luna_run_list`, `luna_guide_get`, `luna_notification_send`, `luna_power_set`. The names
before Luna 0.11 (`luna_list`, `luna_spawn` and the rest) are gone: called, one answers with
the tools there are now. A lead (a helper spawned with `tools: true`) is offered fourteen of these tools,
not the last two, which only your chats may call, and no `scope` argument, since a lead
reaches only the sessions under it.

On This PC both chats and leads get two additional tools.
`luna_library_incoming_list` lists staged edits with a short diff.
`luna_library_incoming_decide` asks you to review one edit in
[Library](library.md#edits-from-docker-environments). A request cannot
accept or reject an edit. After two minutes the request expires and
the edit stays pending. Guest sessions have neither tool, even with `scope` set to `all`.

Your chats on This PC get two more. `luna_settings_get`: ask a chat which accounts
a skill goes to, how many helpers you allow or which CLI version runs, and it
looks it up. `luna_setting_set`: ask it to change some of that, up to 20
settings in one go, all or none. It can

- keep the PC awake while sessions work, or not;
- set copy on select and when helpers shorten a long conversation;
- allow more or fewer helpers in a chat, choose whether helpers and leads may
  use an account, and choose the accounts and kinds of session that get a skill.

Three lists hold paths of your projects: the folders you set as trusted for
Codex, those a Claude Code account's config marks as trusted, and those with
rules of their own in the Library. A chat gets one only by asking for it by
name, for Claude Code one account at a time and none that helpers and leads may
not use. A long list comes in part, with how many were left out. It can change
none of the three.

What takes away happens at once. **What gives anybody more asks you first**,
whatever mode the chat runs in: more helpers, an account opened, a skill for one
more account. Luna opens **Change Luna's settings?** with every change of the
call in a list, those that give more on top: the value now and the one it would
be, who gets it and who no longer does, and where it holds. **Allow all changes**
opens once you have scrolled to the end; there is no choice within the list.
**Deny**, closing the dialog, or no answer within two minutes changes nothing.
So does a value that moves while you read. The dialog also works
[by the keyboard](#unrestricted-helpers). If another list comes up right after,
the dialog says so, and its **Allow all changes** opens a few seconds later.
Should changes you allowed not be made after all, a notice above the board tells
you. If a setting has changed since the
chat read it, the chat is told the new value and nothing is changed.

An open page shows a chat's change at once, and `luna.log` has a line for each,
with the chat, the value before and after, and whether you allowed it.
Everything else you change in Luna's window yourself.

Leads and environments have neither tool, and **Let chats read and change
Luna's settings** in [Settings → Helpers](settings.md#helpers) turns both off,
at once for a chat that is already open.

The model can start a helper session (another model, another account, Codex
instead of Claude) with an opening prompt, wait for its reply, send follow-ups,
answer what it asks, and delete it when done. Luna does not create or remove
worktrees: for isolation the agent creates one itself with `git worktree add`,
passes it as the helper's `folder`, and removes it when done. The tools and a short instruction cost
about 2,500 tokens with every request of a tooled session ([what Luna adds to a
model's context](context.md)); the manual is `luna_guide_get`'s, read only when
the model asks, a topic at a time (a tool's name, `notices`, `restart`,
`helpers`, `moving`), or with no topic its opening and the topics. A chat without the box
knows nothing of Luna, and neither does a background helper spawned without
tools. Such a chat can still receive: another of your chats with Luna tools
can type into it and answer its model's questions with `scope: "all"`
([Talking to sessions](#talking-to-sessions)).

- Arguments past the obvious: `luna_session_wait` waits `until` a turn is done
  (`turn_done`, the default), the session waits (`waiting`) or it exits
  (`exit`), for `timeoutSec` (600 unless set, 1,800 at most), and `afterTurn`
  skips turns already seen. `luna_message_list` gives the newest `last`
  messages (1 unless set) or those after `since`, as many as fit in one
  answer (the rest from the cursor it returns), `toolCalls` marking a Claude
  Code session's tool calls. `luna_session_list` filters by `ids`, `state`,
  `provider`, `account`, `group` and `q`, 50 rows at a time (`limit`, `cursor`);
  `luna_run_list` searches with `q`, 10 runs unless `limit` says otherwise. A
  spawn, a send and a delete take a `requestKey`, so a retry with the same key
  and arguments does not do it twice while the core keeps the first result
  (up to an hour, never past a core restart). `luna_session_answer` refusing a permission (`allow: false`) takes a
  `note` saying why.
- `luna_notification_send` raises a desktop notification mid-turn, titled with the chat's
  name and opening it when clicked, at most one every 10 seconds.
- `luna_power_set`, for when you ask for it, arms the same "when done" shutdown,
  restart, hibernate or sleep as the power chip, which shows and cancels it; the
  action `cancel` disarms it too.
- A lead (a helper given Luna's tools) does not wake its parent with what it
  writes while its own helpers or background work are still at it; that waits
  for the notice that comes once they are done, unless a message opens on
  `DONE`, `BLOCKED`, `QUESTION`, `FAILED` or `PLAN`. Once they are all done and
  it has said nothing, Luna wakes the lead itself, once, and its parent hears
  what came of that, or that it seems stuck.
- **Shorten long conversations** in Settings → Helpers starts on
  **CLI decides**, which leaves compaction to each CLI.
  **At a size** sets the limit at each delegate CLI start, including resumes.
  Codex starts a process for each turn. Claude Code can take follow-up turns
  in the same process, so a change in Luna takes effect at its next CLI
  start. Claude Code compacts roughly 33,000 tokens below the selected
  window, which is capped by the model's window. An `env` block in its
  settings can override Luna's window. Codex's default scope compacts at the
  smaller of the selected limit and 90% of the model's window. Luna leaves
  the scope to Codex. The setting applies until a delegate is opened as a chat.
  When Luna can calculate the estimate, session get diagnostics give the
  delegate's remaining tokens before auto-compaction as `contextToCompact`.
  After a core restart, the estimate is omitted until the delegate starts
  its next turn.
- When a helper or lead ends a turn with nothing of its own running (no job,
  subagent or helper of its own still at it,
  nothing waiting to go into it),
  its agent's notice adds `[idle; send to resume]`, whatever its last words said it was waiting for.
- A send may ask for no reply (`expectReply: false`): the helper's answer then
  wakes the agent only for a status, ask, or failure.
- An agent reads, waits on, sends text to and answers its own helpers. One of
  your own chats reads and waits on your other chats and other chats' helpers
  only by saying so (`scope: "all"`). It sends text to and answers only your
  other chats that way, and what it sends them, an answer typed in as a
  message too, arrives opened `[From session <id> via Luna]`, so that chat
  knows the words are not yours. Another chat's helper takes text and answers
  only from the sessions above it (its chat, and a lead it works under): a
  chat that tries is refused and told whose the helper is. A helper with no
  chat takes text from no agent. A chat that writes to another is told when the answer to its text
  comes, as a parent is. A helper, even one given Luna's tools, reaches
  only the helpers under it: never your chats, its own parent or another
  chat's helpers, and it cannot send desktop notifications or set the PC's
  power. What it has for anyone else goes in its answer. Only its own helpers
  can an agent interrupt, stop or delete.
- A helper starts without its account's MCP servers and connectors (claude.ai's
  Gmail, Slack and the like; Codex's apps and the servers in its account's
  `config.toml`), so that what an agent briefs it to do stays inside Luna. A
  spawn with `connectors: true` keeps them. A Codex helper also goes without the servers of the project's
  `.codex/` folders and of Codex's machine-wide config, and without plugins
  but the library's (their skills too, as a plugin goes whole). One whose
  config Luna cannot read, or whose managed config sets servers, plugins or
  apps (which no single run can turn off), is not started without
  `connectors: true`.
- A helper runs without memory, connectors or not: a Claude Code helper with
  auto-memory off, a Codex helper with Codex's memories off (neither read nor
  written, even where the account's own config turns the feature on). What it
  saved would reach every later session of the account unseen. Managed
  settings come above Luna's: your organization's managed settings (Claude
  Code) or managed config (Codex: `/etc/codex/managed_config.toml` on Linux and
  macOS, or macOS MDM config) can turn a helper's memory back on, and Luna
  does not undo that. Codex's cloud config sits below what Luna passes and
  cannot.
- Codex uses `luna` for Luna's MCP server. Luna supplies the URL and
  bearer-token variable ahead of ordinary account and project settings.
  Other keys can merge. A configured HTTP header helper can run a local
  command during MCP setup even with connectors off. A conflicting stdio
  transport can cause Codex to report a launch error. Organization-managed
  settings can replace the endpoint or require ChatGPT apps or plugin
  maintenance to stay enabled.
- A tool called with an argument it does not take, or of the wrong type, is
  refused with what it does take, rather than run on a default.

## Helpers

- Every helper runs in the **background**: no row, no pane, no terminal. Each
  turn is one run of the CLI's headless mode (`claude -p`, `codex app-server`); the
  next resumes the conversation. It needs no open window. Its parent's pane
  shows how many are working and, when there are questions or permission
  requests, how many are waiting for you. In a narrow pane the two pills
  shorten to forms such as `2` and `!1`.
- A chat that a helper, or a helper's helper, still owes an answer reads
  **background** between turns ([Chats: Status](chats.md#status)), also while
  that helper asks something. The waiting pill counts it, and the list shows the
  question.
  Helpers another chat started never color it.
- A click on either pill opens the corresponding Working or Waiting tab
  under **Background helpers of this chat (N)**, hanging just under the pill
  (over it where a low window leaves more room above). The aqua helper count in the status bar opens
  **Background helpers (N)** for every chat. Click the yellow **waiting for
  you** pill to open directly to **Waiting**, where the helpers that need
  an answer or permission are listed. **Working** lists turns that are
  running. **Idle** includes helpers between turns, helpers with jobs
  left running, and gone helpers. Click outside the popover or press Esc to close it.
  Each helper is a card: a capsule with its state (**WORKING**, **WAITING**
  when it asks, **JOB RUNS** between turns with a job it started still
  running, **IDLE**) and how long its turn has run, its name, its model,
  effort and account, what it is doing now (when it was last active, or how
  long it has been idle), what it asks, the start of its task (the first
  line, up to 100 characters) cut at two lines (a click lifts the cut,
  another puts it back), how many jobs it left running and whose it is, and
  offers:
  - **Watch:** its conversation, read-only, as it goes: what its agent asked and
    what it said, tool calls marked, updating every second while a turn runs.
    A long conversation shows its latest part, and very long entries (a tool's
    whole output) are left out; the view says when it did either. At its end it
    follows what comes in; scrolled up to read, it stays where you are, also as
    its oldest messages make way for new ones. Nothing typed there reaches it.
  - **Open as chat** (between turns, once nothing it left runs, and not while
    a turn from before Luna last restarted may still be running): it becomes a
    chat of your own, for good, a row in its folder seated in a pane, going on
    with the same conversation. Its agent loses it: it can no longer send to it,
    wait on it, read it as its own, stop or delete it, and is owed nothing more.
    The agent hears so once, in a notice that survives a restart. Text still
    queued for the helper is not delivered: whoever sent it is told, and the
    notice names the file it is in. Luna asks before it does this. If Luna
    cannot finish opening it (the window or the core closed midway), it
    finishes when the window starts again or finds the core again: the chat
    opens if its row was made, and the helper stays its agent's if not. If
    that never happens, the helper goes back to its agent after 15 minutes,
    and the agent is told. Its row cannot be deleted until it has opened or
    the helper is back with its agent; the Delete dialog says so, and should
    the core still hold it, the deleted row comes back. Just after Luna
    starts or finds the core again, any chat's Delete waits a moment for that
    core's list of helpers, which Luna keeps asking for until it has it.
    While the core is not running, the Delete dialog says so and deletes
    nothing.
  - **Stop** and **Delete**; Delete waits while it is at work.
- Each helper's line says which of your other chats is waiting on it
  (`watched by <chat>`) and who manages it: `managed by chat <top>`
  last for a chat's own helper, `managed by <parent> · chat <top>` first for a
  helper's helper, `managed by <parent> · no chat above it` for one under a
  helper whose chat was deleted. A long line wraps, and the helper's read-only
  view says the same above its conversation.
- Each of your chats has a number of places for the sessions at work under
  it, its helpers' helpers included: 32 unless you change it in Settings →
  Helpers (1 to 64). Only a helper at work takes a place: a
  turn running or waiting on a question, and a spawn under way. A helper
  between turns takes none, even with a background command it left running,
  so a chat may keep more helpers than it has places. `luna_session_get` with
  `include: ["places"]` says how many are in use (`places`: `inUse`, the helpers
  at work and spawns under way on the chat's line, of `of`, `underYou`, and
  `waiting`, the turns waiting for a place). A spawn past the limit is
  refused: the helper is told which of its own are at work, to wait for or
  stop, and your chat is told too, as only it can free the rest. Text for a
  helper between turns is never refused for want of a place: it is queued,
  and its turn starts as soon as one frees, in the order such turns came,
  across the chat's line. Luna's own notices to a lead (a helper's answer, a
  question one asks it) start its turn even when every place is taken, so a
  lead never waits on places its own helpers hold. A helper's helpers get no
  tools.
- Every session gets its id as `LUNA_SESSION_ID`, a helper its parent's as
  `LUNA_PARENT_ID`. `LUNA_SESSION_ID` is the one to use in a project's
  scripts: set for every session under Luna, on both CLIs, and the same for
  the session's whole life (a Codex `shell_environment_policy` that filters
  the environment can keep it from Codex's tools). The CLIs' own variables
  (`CLAUDE_CODE_SESSION_ID`, `CODEX_THREAD_ID`) are theirs: Luna removes one a
  session would inherit and promises neither. A lead or helper is told of its role in its instructions
  ([the library](library.md#what-a-session-is-told-of-its-role)), and a note
  after its task says the task comes from another agent, not a person: after
  the first task on Claude Code, after each on Codex. A prompt opening with a
  slash command goes without the note.

## Spawning options

- `readOnly: true` makes a checker: it takes Edit, Write and NotebookEdit from
  Claude Code (whose Bash can still write: a tool list, not a sandbox) and puts
  Codex in `read-only`, with the network if `networkEnabled` asks for it.
- `agent: "<name>"` runs Claude Code as an agent the project or account defines
  (`--agent`); Codex has no such thing and refuses it.
- `account` can be a list of one provider's accounts: the first signed in with
  every usage window under 95%, else the one with most room. `accountChoice`
  says which and why.
- There is no `worktree` argument: Luna does not create or remove worktrees, and
  a spawn that passes `worktree` is refused with a message saying to pass a
  folder. For isolation create a worktree yourself with `git worktree add`, pass
  it as `folder`, and remove it when you are done. A helper spawned without a
  `folder` from a chat that runs in a worktree works in that worktree.
- A `folder` that does not exist is refused at the spawn, and so is one that is not an
  absolute path with no `.` or `..` part, or that is in or above Luna's own folder.
  On Windows a folder on a network share (`\\server\share`) is refused too, as Luna
  would connect to the host an agent named: map the share to a drive letter and pass
  that. The folders you pick in the window are not affected. A blank `folder` is none
  named: the helper works where its caller does, which is refused in Luna's folder too.
- The spawn's `sameFolder` counts other live sessions in reach that share the
  directory, files and git state. Get diagnostics for the model that answered.
- A helper runs in the mode its spawn names, never in or above Luna's data
  folder. What a mode or a sandbox lets through is the CLI's own, and Luna
  ranks none of them, with one exception: a helper runs **unrestricted** only
  if the session starting it does, or you allow it
  ([Unrestricted helpers](#unrestricted-helpers)).
- A `model` is passed on as named, and none named leaves it to the CLI's
  settings. Luna checks it against no list: the CLI takes it, or the helper's
  turn fails with what the CLI says. `luna_account_get` lists the ids.
- A Codex helper whose spawn names a model and no effort runs at the
  `model_reasoning_effort` of its config. Where none is set, it runs at the
  model's own default.
- When a spawn omits `permissionMode` for Claude Code or `approval`,
  `approvalsReviewer` and `sandbox` for Codex, Luna leaves a configured mode to the CLI
  (`settings.modeFrom: "cli"`). If no config sets a mode, Luna passes the
  CLI's own **Auto**: `auto` for Claude Code, `on-request` in
  `workspace-write` for Codex, whose approvals then come to the session above
  the helper (`modeFrom: "luna"`). A helper never takes over the mode of the
  chat that starts it. If Luna cannot read a Codex config layer or it
  names an unsupported mode, Luna passes `on-request` with `read-only`
  (`modeFrom: "closed"`). See the effective defaults in `luna_account_get`
  and the mode source in session get settings.
  Managed settings count as configured modes. `auto` and `bypassPermissions`
  in a project's own Claude Code settings do not: Claude Code ignores them
  there. If Claude Code's settings
  cannot be read or its `defaultMode` is no plain word, the mode stays
  with Claude Code (`modeFrom: "cli"`), and the helper counts as one that may
  run unrestricted.
- A Codex helper takes Codex's own settings: `approval` is `approval_policy`
  (`never` or `on-request`, `on-failure` being read as it),
  `approvalsReviewer` is `approvals_reviewer` (`user` or `auto_review`) and
  `sandbox` is `sandbox_mode`. `networkEnabled: true` goes with
  `read-only` alone. An `on-request` helper's parent receives a permission
  ask and answers a spawn with `allow` and the current `askId`
  ([Approving a helper spawn](#approving-a-helper-spawn)), unless
  `approvalsReviewer` is `auto_review`: then a reviewer model answers.
  `auto-review` and `read-only-net`, words Luna once had for such
  combinations, are refused with what to pass instead.
- `constraints` is text the helper and every session
  it starts in turn are told, last among their instructions, at every start,
  and resume. A spawn adds its own to the ones its caller carries, word
  for word; none is ever taken off (4 KB a spawn, 16 KB in all). They show in
  the helper with `luna_session_get` and `include: ["settings"]`.
  They are instructions, not permissions: what a helper may do is still its
  mode's. A helper you open as your own chat leaves them behind.
  They bind for good: no later send, brief or resume lifts one, for the
  helper or anything it starts. So only invariants go there (a folder never
  to touch, the account to stay on); a ban for one task ("push nothing")
  goes in the prompt, or the helper refuses that step when a later brief
  asks for it.
- A helper started with Luna's tools is a **lead**, one without them a
  **helper**: each is told of its role as described in
  [the library](library.md#what-a-session-is-told-of-its-role), and the
  library's **For** column can give instructions and skills to leads or
  helpers alone.

## Talking to sessions

- **Copy Luna ID** copies the chat's Luna ID. **Copy session ID** copies the
  Claude Code session ID or Codex thread ID once it is known. Give either
  full ID to another chat in the same Luna core to find or message
  the chat. `luna_session_get`, `luna_session_send`, `luna_message_list`,
  `luna_report_get` and `luna_session_wait` accept it as `id` with the same
  rights as Luna's ID. For example, to find another chat, use
  `luna_session_list` with `scope: "all"` and the full ID or at least its
  first eight characters in `q`. The search returns all matching rows.
  If several sessions share the full CLI ID, use the Luna ID from the
  row you want. A tool taking one `id` refuses ambiguous IDs. Use Luna IDs for
  `ids` and for sessions whose CLI ID is still unknown.
- **Rights:** an agent kills and deletes only sessions it spawned (and theirs).
  By default it lists, reads and sends to its own helpers only, though a
  person's chat may look up another session's row by its id (`ids`,
  `luna_session_get`). With `scope: "all"` a chat lists every other session
  with `luna_session_list` (filtered by window `group`, account, state or
  `q`), gets details with `luna_session_get` (request `paths` or
  `diagnostics` in `include` for folders, transcripts and CLI session IDs), reads or waits on any of them,
  and types into your
  other chats with `luna_session_send` and answers their models' questions
  with `luna_session_answer`, so you can tell one chat to pass word to
  another. This holds for every chat of yours, also one created without Luna
  tools: the box decides what a chat can do through Luna, not what it can be
  sent. Text sent, and an answer typed in as a message, opens
  `[From session <id> via Luna]`; an answer to a question in a dialog is
  pressed in as keys. Another chat's
  helpers take text only from the sessions above them. `luna_session_list`
  narrows to one group (`group: "mine"`) and to rows with some text (`q`), so
  chats in one group can settle something between themselves.
- **Your draft is safe.** Into a chat you are typing in, `luna_session_send` does not
  type: Luna holds the text and types it once you stop. Over an unsent draft in
  Claude Code it stashes the draft (Ctrl+S), sends, and the CLI puts the draft
  back, pastes and images included, unless a draft is stashed already. Codex
  (0.169) has no stash, so the text waits for the draft to be sent or cleared,
  and goes in then. A chat with a
  draft wears a **draft** tag with the count of messages held, and a balloon says
  how many wait. If Luna cannot see the Codex prompt, **2 · no prompt**
  means two messages are waiting. Close the overlay or press Esc to return
  to the prompt. Luna checks again automatically. While a chat's CLI starts by
  asking you something (folder trust, a review of hooks), messages for it wait
  until you have answered.
- `luna_session_send` to a background Claude Code helper mid-turn joins that turn at its
  next tool boundary (a long tool or subagent delays it: the result's
  `behindTool` names the tool the turn is in, since when it has run, and that
  a send with `interrupt: true` asks to stop the turn instead), as does one to a lead
  whose CLI has answered and stays up for its own background subagents (see
  Notices); if the CLI finishes first, the text starts the next turn; if that
  fails, it returns to the sender.
  After a core crash Luna looks for it in the transcript rather than send twice.
  Text to a Codex helper mid-turn steers that turn: it reads it at its next
  step and answers within the same turn. Sent just as the turn ends, it starts
  the next one instead.
- `luna_session_send` with `interrupt: true` asks the helper's turn to stop, and
  the text starts the next turn, behind any text queued for it before: in the
  agent's own helpers only. If the turn does not stop (it ended first, or never
  got a process), the result says `queued`. Its CLI is asked to
  stop the turn itself first (a Claude Code helper's as Esc stops it, a Codex
  helper's by its server's interrupt), and is killed only if it does not
  within a few seconds. `luna_session_stop` stops a turn the same way.
- A message longer than 8,000 characters reaches one of your chats as a file it
  is told to read; a helper takes any length on its stdin.
- Luna types into a terminal one thing at a time (notices, sends and answers), so
  nothing lands inside a paste or in the way of a draft coming back. A send that
  cannot get its turn in time is held like one a draft is in the way of.

## Questions and permissions

`state` says `working`, `waiting` (a permission), `question`, `idle` and so on,
and `ask` carries the question with its options or the command up for
permission: Claude Code's `AskUserQuestion` and permission prompts, Codex's
questions and approvals. `luna_session_answer` answers: an option's number or label, own
words, or `allow` true or false.

A Claude Code helper puts its questions and permission prompts to Luna instead
of a screen, over its own input and output, so its agent answers them. Allowing a
permission is the exception: it takes a session that runs unrestricted itself, or you
([Unrestricted helpers](#unrestricted-helpers)). Text that a CLI reads as a command (opening with `/` or `!`) an agent sends
only into its own helpers. Each has an `id` in `ask`, which
`luna_session_answer` takes as `askId`, so an answer cannot land on the next prompt; an
id it never had is refused as unknown, and without one an answer is taken only
when a single prompt is held. The command up for permission is shown whole, up
to 8 KB, and marked where it is cut (`ask.detailCut` counts what is left out);
that is one field of the call, the command, path or URL, so a file's new
content or a subagent's prompt is not in it. A notice quotes only its start,
marked where shortened, line breaks shown as `⏎`, and `luna_session_get` has
the rest. Where Claude Code says
so, `ask.source` tells whether the helper itself asks or one of its subagents
does. A Codex helper's approvals come the same way, as permissions, by the
effective approval it was spawned with. With the reviewer `auto_review` a
model answers instead.
In
one of your own chats an agent may answer only a question its model asked
(`scope: "all"`); a permission there is yours.

### Unrestricted helpers

A session runs **unrestricted** when nothing contains it: Claude Code in
`bypassPermissions`, or Codex in the sandbox `danger-full-access`, whatever
its approval. Without a sandbox, Codex runs most commands without asking even
in `on-request`. Every other mode counts as held, and Luna does not compare
held modes with each other. For your own chat, what counts is the mode it was
started in. If you move an unrestricted Claude Code chat to another mode, it
counts as held until you start it again. Luna does not see such a change
in Codex, so start a Codex chat again to narrow it.

A session that does not run unrestricted cannot give a helper more than it has.
Two things come to you instead:

- **Starting an unrestricted helper**, because the spawn names such a mode, the
  account's or project's CLI settings set one, or Luna cannot read those
  settings.
- **Allowing a helper's permission**, at every level. If no session above the
  helper runs unrestricted, Luna asks you as soon as the prompt comes up. If
  one does and has been told of the prompt, it answers, and Luna asks you once
  it has been idle for 30 seconds, has not answered for two minutes, or is
  gone. Any session above the helper can still deny.

Luna opens a dialog. At its top is all that your answer covers: the command with
its folder and arguments, or the patch. Below it are the session and the helper
it is for. Line breaks and hidden characters are spelled out, and so are Hebrew,
Arabic and other right-to-left letters, whose order on the screen is not always
that of the text. A line break shows as `\u{a}`, a tab as `\u{9}`, and text that spells such a
thing itself as `\u{5c}u{a}`, so the two cannot be mistaken. Long names are cut. Choose **Deny** or allow within two
minutes. The button to allow says how far your yes goes:

| Button | Covers |
| --- | --- |
| **Allow once** | This one request |
| **Allow for this turn** | The extra permissions a Codex helper asks for, for all it does until its turn ends |
| **Allow leaving plan mode** | A Claude Code helper goes on to carry out its plan |
| **Start it unrestricted** | The new helper, in every turn it takes under the session that asked |

The button becomes available after half a second, and only when you have
scrolled to the end of a long request. The dialog counts the time down, and
closing it, or no answer, denies the request.

#### By the keyboard

The arrows, Page Up, Page Down, Home and End scroll the request. Tab and
Shift+Tab go round the buttons, with a ring on the one the keyboard is on, and
Enter or Space presses it. Tab goes to **Deny** first, and the button to allow
is passed over until it is available.

So that nothing you type for a chat answers a request that comes up meanwhile,
these keys work only once you have pressed no key for half a second. A key the
dialog has no use for, such as a letter, stops them again for as long, and so
does coming back to Luna's window. To allow, wait half a second after your last
key, Tab and the scroll keys included, and then press Enter or Space. A key you
were already holding down does nothing. Esc denies at any time before you allow.

Once you have allowed, the dialog stays until Luna has the answer, a moment as a
rule, so that you see an error. If no answer comes within ten seconds it says so,
and you can close it.

The other questions whose yes gives something work the same way: the list of
settings changes above, a
[held Docker request](settings.md#docker-commands-in-an-environment), whose
button to remember is one to allow too, and the approval of a
[shared hook](library.md#shared-hooks), where Tab goes to **Back** first.

#### When a request waits or is denied

A request too long to show whole is denied without asking you, and so is a Codex
file change that asks for a whole folder with it.

The dialog comes up over the helpers popover, which is back after your answer.
If you are in the middle of something else, such as a new chat, a yellow line
over that dialog says that a request waits and how long it still does. Choose
**Show it** to answer; what you had begun stays as it was.

The session that asked is told why: a spawn is refused with both modes, where
each came from and how to start the helper in a held mode. A permission is
denied to the helper, which goes on without it.

Luna also sends a desktop notification. For sessions on This PC it comes even
if Luna's window is closed: open Luna to answer. For a Docker environment it
needs Luna running, in the tray at least, and connected to that environment,
and comes at most once in 30 seconds for each environment. Otherwise the
request is denied after two minutes.

If you move an unrestricted chat to another mode, the helpers under it that run
unrestricted finish their turn but allow nothing more for their own helpers.

After Luna's core restarts, a chat counts as unrestricted once it is started
again in that mode. A Claude Code chat whose mode comes from Claude Code's own
settings counts by what they say then. If you had moved it to another mode, it
comes back in that one: move it back before its next prompt, and it counts once
that prompt is sent. Until then its unrestricted helpers run in their CLI's
Auto, turn by turn, and get their own mode back by themselves. A helper that
goes on by itself after the restart waits up to a minute for its chat first.
A Codex chat whose sandbox comes from Codex's config counts as held if you had
narrowed it with `/permissions`, as Codex brings that sandbox back.

Luna checks an unrestricted helper again at each turn. If the session above it
no longer runs unrestricted, for example because you moved it to another mode or
the helper passed to another session, the helper runs in its CLI's Auto from then
on and that session is told. A helper you allowed yourself keeps its mode under the session
you allowed it for. If a helper's CLI says it runs unrestricted without that
leave, because its settings changed, for example, Luna ends the turn and says
so.

If your leads ask too often, start your chat in a mode that asks less, or give
their helpers one, such as Claude Code's `auto`. A chat started unrestricted
settles its helpers' prompts itself.

### Approving a helper spawn

When your CLI asks to run `luna_session_spawn`, its approval box appears in
the chat pane with the tool name and arguments. Luna shows a **WAITING**
badge, turns the chat's row yellow, counts it in **N waiting**, and sends
an “is waiting” toast. Choose **Yes** or **Allow** in the pane to start the
helper.

When a lead or helper asks, its parent sees `state: "waiting"` and a
`permission` ask naming `luna_session_spawn` (with the MCP prefix in Claude
Code). Its `ask.detail` contains the call's arguments, with the usual 8 KB
limit and a visible cut marker. The parent answers with
`luna_session_answer {id, askId, allow, note}`. The spawn answer requires
the current `askId`. Set `allow` to `true` to let the call proceed or
`false` to decline. Claude Code can receive the optional reason in
`note`. Codex's spawn approval form takes the decision alone. Allowing it is
yours unless the parent runs unrestricted
([Unrestricted helpers](#unrestricted-helpers)).

- **Claude Code** in `default` asks. In `auto`, the classifier checks the call.
  In `bypassPermissions`, the mode allows the call. Settings rules still apply.
  Changing modes in the pane takes effect for the next call.
- **Codex** in `on-request` asks. With the reviewer `auto_review`, a model
  decides.
  Luna pre-approves spawn at launch when it passes `never` and can rule
  out managed approval overrides. A helper can use the policy Codex reports
  on its first turn when it resumes. If the saved thread is gone, the new
  thread uses its own policy. A `never` policy supplied only by
  config can reject spawn with a requires-approval error without full disk
  write, including on a helper's first turn. Managed policy uncertainty
  can cause the same error.

  A Codex chat keeps its launch-time spawn setting when you change modes in
  `/permissions`. A chat launched with spawn pre-approved keeps it
  pre-approved after you switch to **Ask for approval**. Start a chat in
  the new mode to apply that mode to spawn.

## Getting the answer

- `luna_message_list` reads the transcript, not the screen. `luna_session_wait` returns the
  report by default, with how many other messages there are (`rest`) and a file holding them
  all; `reply: "all"` returns everything, `"none"` nothing. `luna_report_get` gives the report
  alone and, with `ack: true`, collects the answer so no notice follows. The report is the
  message the CLI marked as its turn's final answer, or, without that mark, the longest of the
  turn, which a read then marks (`reportGuessed`).
- No answer of a tool is longer than 30,000 bytes, which both CLIs take whole. What has no room
  is never dropped unsaid: `luna_message_list` says how many messages are left (`rest`) and where
  to go on (`cursor`, or `restSince` after `last`), and anything else names a file with all of it.
  A wait on several sessions keeps a row for each, whatever is long in it a file away.
- `luna_session_wait` takes several sessions (`ids`, `mode: "any"` or `"all"`) and says
  which finished; the terminal comes only with `screen: true`. `luna_session_list` gives
  compact rows a page at a time with filters. `luna_session_get` accepts `include` for details. Accounts
  are `luna_account_list` and `luna_account_get` (defaults, usage, models).
- **Notices.** An agent that asked and ended its turn is not left idle: once the
  answer comes (or the helper asks something, stops on a permission, or exits),
  Luna types a one-line `[Luna notice, not typed by the user]` into the agent's
  chat, as soon as it is between turns and you have not typed into it for 20
  seconds. When another helper it is waiting on is mid-turn, the notice waits up
  to 20 seconds more for that one's, so helpers finishing together make one
  notice and one turn of the agent; a question or a permission prompt never
  waits. A draft you left there is stashed the same way (Claude Code) or holds
  the notice (Codex). A `luna_session_wait` still out for that answer hands it over
  instead, and the notice follows only if the wait has not within 10 seconds
  (Claude Code moves a call past two minutes to the background). A wait the
  agent's CLI cancels or interrupts hands nothing over, and the notice comes as
  usual. A subagent the agent left working in the background does not hold the
  notice back. That goes for a Claude Code lead too, whose CLI stays up past
  its answer while its own background subagents run: the notice goes in on its
  stdin and it answers it at once, or right after a turn its CLI is at (one it
  starts by itself when a subagent ends), for up to 3 hours after that answer
  (later ones wait for its CLI to end). A Codex lead's process ends with its
  turn, its subagents with it, so nothing holds its notices.
- A CLI's own background subagents live inside the helper's turn and end
  with it. When a Claude Code helper's turn ends with some of them still at
  work (its CLI killed, gone on an error, or out of time to wait for them),
  the agent's notice, and its wait or report, says so by name: "2 background
  subagents ("Implement slice A", "Implement slice B") ended with its turn
  without finishing; their work is not done", never that they finished, and
  that a send has the helper check what they left and carry on. When a
  Codex helper's turn ends with its subagents unfinished, the
  notice says that too. When the turn was stopped (Stop, an interrupt, an
  update), it says only that they were cut. Only subagents the helper
  started itself are named; theirs end with them.
  Work that must outlive a turn belongs in Luna helpers.
- The notice quotes short answers. For longer ones, it gives a first-line preview
  and `Report <path>:1–N` for the report's lines in the full file. A numbered
  header summarizes the requests it covers. The file puts the report (the longest
  message, or the last when all are short — but a short turn the CLI started by
  itself, on a background job's end, leaves the report to the long message
  before it) first, then the last, then the rest.
  A `luna_message_list` collects the answer only when it returns all of it, uncut, from a
  finished helper.
- Text sent to one of your chats mid-turn may join that turn or start the next,
  so Luna gives the CLI 8 seconds after a turn ends before taking it as the
  answer.
- A turn that stopped on an error (a usage limit, an API error, a crash, a kill
  not of Luna's) is reported as that, with the reason; `luna_session_wait` has it
  as `failed`. One Luna stopped (`luna_session_stop`, Stop, a send with
  `interrupt`) is no error: the notice says it did not finish, and the wait has
  the reason as `stopped`. What the
  helper said before it stopped comes with it. A helper whose CLI quit before its
  model did anything (an unknown `agent`, a model that is not there) is idle, not
  busy, and goes like any other.
- A fresh report opening on `DONE`, `BLOCKED`, `QUESTION`, `FAILED` or
  `PLAN`, an ask, a failure or an exit wakes the caller. Interim turn ends and
  plain replies to `expectReply: false` stay in the report. A late status Luna
  finds in the transcript stays owed while its notice waits.
- Each task gets one stall notice when the session is idle and an unanswered
  request that wanted a reply has run. It carries what the session said. Queued
  input and outstanding work keep it back. A `PLAN` covers the turn that
  ended with it and later turns started by an FYI. A later independent turn
  can stall. Failures, exits and restart interruptions still reach the caller.
  The 30-minute quiet
  check has its own allowance and leaves the idle stall available.
- Work a turn left running appears as `leftRunning` in get diagnostics. It
  keeps the helper from being deleted by itself, not the PC awake
  ([power](power.md#what-active-means)). The 30-minute quiet check respects a
  command's deadline plus five minutes. Luna still wakes a lead that has
  nothing to say when its delegates finish.
- **Breaker:** past 12 turn-end notices about one session in 15 minutes, Luna
  stops telling the caller of that session's turns and jobs until you type
  into either chat. Luna tells the person's chat at the top of the line,
  logs the trip and shows a desktop notification. Prompts, questions, exits
  and a pair's first failure still come. Typing lifts the breaker, so the
  caller can hear the replies and the current outcome.
- Your chat hears when an account crosses 90% or 95% of a usage window while
  it has live helpers on that account at any depth. The first reading above a
  threshold counts as a crossing, and Luna reports the higher threshold if
  the reading crosses both. Starting helpers later cannot repeat the notice.
  Use `luna_account_list` for the current usage. Your chat also hears when
  a delegate turn starts without its folder skills or a delegate's spawn is
  refused for want of places. The caller still gets the spawn error. A
  delegate that stops on a usage limit is reported to its parent as usual.

`luna_session_list` shows each helper's ID, name, state, turn count and any ask ID.
It includes the parent's ID when the parent differs from the caller.
`luna_session_get` adds the full ask and other core fields. Use `include` with
`paths` for the transcript, `diagnostics` for activity, context, model and CLI
details, `settings` for effective flags, and `places` for the caller's line capacity.
`luna_account_list` names the accounts agents may use (the account alone is enough: it brings
its own CLI) with their usage as the Accounts window shows it; `luna_account_get` adds the
settings a helper would get there (read from the account's and the project's settings the way
the new-chat dialog reads them) and its models. A `folder` it is asked about is held to
the same rules as a spawn's; left out or blank, it is the caller's. A model a Codex config names
that does not read as a model id (up to 256 letters, digits and `-._:/@+`) is given as none.

## Lifetime

- A helper goes by itself (`autoDelete`, on by default) once its answer reached
  the agent and it has sat idle 30 minutes with nobody reading or writing to it.
  A silently settled answer holds deletion until read or for up to 24 hours,
  even if its caller is slow to reopen after a restart. Get diagnostics show
  `deletesInMin`. It waits for jobs it left, however idle,
  and helpers of its own.
- A helper stopped mid-turn with `luna_session_stop` stays 72 hours instead, to go on
  from where it was; restarting Luna does not start that over. Its next turn makes it
  30 minutes again. One you opened as a chat is yours and stays.
- `luna_session_delete` removes the helper and nothing of a worktree: a
  `dropWorktree` argument is refused, saying Luna removes none, and a worktree the
  agent made for the helper is the agent's to remove.
- Deleting a chat by hand lists its helpers with what each is doing, and leaves them alone unless you tick the box to take them
  along. Left alone, each of the chat's own helpers answers to no chat from
  then on and deletes itself half an hour after it is done and no helper of
  its own is left; the helpers under it stay under it, and go only when
  deleted or, if they were started to delete themselves, once done. With the
  box ticked, a helper still at work (in a turn, on a question, a job it left
  running) is stopped only if you also tick that; Luna checks again as
  it deletes. Only the helpers the dialog listed are deleted. Helpers an
  agent deletes are gone (transcript aside); what they
  spawned passes to that agent. A helper with no parent is listed under
  "Helpers with no chat" and goes half an hour after it is done.
- Every spawn is recorded in `agents.jsonl` (when, by whom, where, account,
  settings, the start of the prompt, how it ended), so `luna_run_list` shows what ran
  before, and a run can be repeated. A deleted
  helper leaves its transcript path and the first 400 characters of its
  last message.

## Codex sandbox notes

What a sandbox holds is Codex's own, not Luna's; these are what was seen of
it (Codex 0.169.0, [CLI compatibility](../cli-compatibility.md)).

- In Docker environments that block user namespaces, `luna_session_spawn`
  refuses Codex's sandboxed modes. If Luna cannot resolve
  Codex's own setting, Codex applies it at startup. Choose
  `danger-full-access` explicitly to run within the container's limits,
  or use **This PC** for a sandboxed helper.
- Codex under `read-only` or `workspace-write` runs commands in its Windows sandbox, without the Store's app
  aliases on its PATH. Where the account names no `windows.sandbox`, Luna
  passes the unelevated one (no administrator, no extra accounts), as Codex
  runs no command in those sandboxes without one; one the account names is
  left as it is.
- `danger-full-access` has the network, and `read-only` with `networkEnabled`.
  `read-only` and `workspace-write` do not by default, but on Windows Codex only points proxy
  variables at a dead port, so ssh and raw sockets still connect: that keeps
  tools off the network by accident, not data in. `networkEnabled` is passed
  as a permission profile for the run (`extends = ":read-only"`,
  `network.enabled = true`), never written to `config.toml`.
- On Windows, schannel TLS (built-in `curl`, `Invoke-WebRequest`) and Git's
  bundled ssh fail under the sandbox; `gh`, Python, plain http and git over https
  work (Luna sets git's `http.sslBackend=openssl` there unless you chose one).
  For git over ssh set `GIT_SSH` to Windows' own `ssh.exe`.
- Luna's `core` folder (in the data folder) holds nothing that lets anyone
  in: `core.json` names the running core's process and the pipe or socket it
  listens on, beside the lock that keeps the core single and, on Windows, the
  copies of the exe the core runs from. The core lets in only your processes
  the OS does not mark as confined, so Codex's sandbox on Windows and Linux is
  refused whatever it can read. Sessions are still kept out of the folder
  where the CLI allows it, as a second wall (off Windows the core's socket is
  there): off Windows, `read-only` sessions cannot read
  it. `workspace-write` sessions, and every sandbox on Windows, still can:
  Codex offers no way to deny them a folder that keeps your other settings for
  those sandboxes. Claude Code's file tools are denied it everywhere; its Bash
  is not, and like any program of yours that runs unconfined, it can reach the
  core.
