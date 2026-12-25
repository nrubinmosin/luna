# ADR-0050: A chat reads Luna's settings, and gives nothing without a click

- **Status:** Accepted
- **Date:** 2026-12-25

## Context

A chat that is asked to "let this skill go to that account" or "raise the
helper limit" has no tool for it. It edits `settings.json` by hand, around
Luna's checks. On 2026-12-23 one such edit had to be made again because Luna
had saved the file in between, and one was lost to shared settings delivery
([#252](https://github.com/nrubinmosin/luna/issues/252)). It cannot read
Luna's state either
([#260](https://github.com/nrubinmosin/luna/issues/260)).

What limits the answer:

- **Some settings give rights.** The account denylist, trusted folders and hook
  trust decide what a session may do. A hook is a command.
- **A skill can carry more than text.** Claude Code documents permissions and
  commands of a skill's own, so which accounts get one is not only a matter of
  text.
- **Luna's check is the only one.** Luna tells both CLIs to run its tools
  without asking (`claude/launch.rs` `luna_allowed_tools`, `codex/launch.rs`
  `default_tools_approval_mode`). No prompt of a CLI stands behind these tools.
- **Plain text passes between chats** (R1), so a held chat can ask an
  unrestricted one to make a call.
- **Each tool costs every session tokens.** The 21 tools there are average 130
  tokens each. One for each of the 58 commands would add about 7,500, against
  the 2,890 a chat carries now.

Decided before this: sessions propose no hooks and only the person approves
one ([ADR-0049](0049-shared-hooks-run-only-what-the-person-approved.md));
Library texts change through Review; no tool carries where an entry runs
([ADR-0047](0047-where-library-entries-run.md)).

## Decision

Two tools, for the person's chats on This PC. **What gives a session more asks
the person each time. What only takes away, or gives nobody a right, happens
at once and is logged. The rest stays in the window.** The setting and the
direction of the change decide which of these it is, never who calls.

### 1. The tools

**`luna_settings_get`** `{names?: [string]}` answers with rows of `name`,
`value` and `change`: `now`, `asks`, `now or asks` (by direction), `window`, or
the tool that changes it. Without `names` it gives every row but the skills',
of which it gives the count, and those that list folders of the person's
projects, whose names it gives (`askByName`). A name that ends in `/` is a
prefix. An answer is held to 30,000 bytes, below what either CLI takes of a
tool's result; what does not fit is a count (`more`).

**Lists of the person's project folders are asked for by their whole name**, and
the row says what they are: those set as trusted for Codex in Luna, those a
Claude Code account's config marks as trusted, and those with rules of their own
in the Library. Claude Code keeps a list for each account: one account in a
request, and no prefix gives them all. An account closed to agents is neither
named nor read, as `luna_account_get` refuses it. Codex has the one list of This
PC for all its accounts. The marks are what the config says, not what Claude
Code will do: it still asks in some marked folders. *A chat asked how many
helpers it may start has no use for the paths of every project.*

**`luna_setting_set`** `{changes: [{name, was, value}]}` makes 1 to 20 changes,
all or none. `was` is the value as read. It answers `{changes: [{name, was,
value}], asked}` with the values now in force. *"Set where these six skills go"
is one request of the person's, so it is one call and one click.*

| Name | Value | Change |
| --- | --- | --- |
| `keepAwake` | true, false | now |
| `delegateAutoCompactTokens` | a number, 0 for off | now |
| `copyOnSelect` | `off`, `on`, `asSet` | now |
| `maxHelpers` | 1 to 64 | lower: now; higher: asks |
| `accounts/<provider>/<name>` | whether agents may start sessions there | false: now; true: asks |
| `skills/<name>/accounts` | list of `all`, a provider, `provider/account`, or an exclusion with `!` | only takes away: now; else asks |
| `skills/<name>/roles` | list of `chat`, `lead`, `helper` | the same |
| `waitingTexts` | on, and the texts | window |
| `instructions/<name>`, `noInstructions` | accounts and roles | window |
| `folders` | This PC's folders with rules of their own; by its whole name only | window |
| `settingsParents`, `settingsSyncOnStart` | as set | window |
| `trustCodexHooks` | as set | window |
| `codexTrustedRoots` | the folders; by its whole name only | window |
| `claudeTrustedFolders/<account>` | the folders the account's `.claude.json` marks as trusted; by its whole name only, one account in a request, none that is closed to agents | window |
| `accountsRoot`, `librarySource` | the folder | window |
| `runsOn` | what runs in one place only | window (ADR-0047) |
| `power` | keep-awake and the armed action | `luna_power_set` |
| `cli/claude`, `cli/codex` | version, the one before, update state | window |
| `luna` | version | window |

- **"Only takes away" is judged by effect**, not by comparing entries. For a list
  of accounts, no account may be in reach of the new list that the old one left
  out: those either list names, and any other of each provider, one added later
  included. So `claude` to `claude/work` takes away, as a new exclusion does.
  For roles, the new set lies within the old. Everything else asks, a change
  that both gives and takes included. Dropping `!claude/work` looks like a
  removal and is a gift.
- **Taking away shows nobody more.** A copy Luna laid out and has not taken out
  yet is hidden from each session the settings do not give it to. Codex's list
  of hidden skills has room for some thirty: a change that would leave a skill
  a rule keeps out no room there is refused, with how many fit, and is the
  person's to make in Library. That weighs This PC's accounts, not an
  environment's, and only skills a rule keeps out: a copy that merely waits to
  be taken out comes last on the list, and may stay visible to a Codex session
  that saw it before.
- **All or none.** Every change is checked before any is made: its name, its
  value, its `was` and which way it goes. One that fails refuses the call, and
  the error names each that failed. If one of them asks, the whole call waits
  for the click; the harmless ones do not go ahead. They are applied to one copy
  of the settings and saved by one write, under the Library's lock where a skill
  is among them, then the settings file's. What follows a save runs once after
  it: the pass over the accounts, and helpers waiting for a place. A copy the
  pass could not lay out does not undo the settings; the answer names it, as the
  window does.
- **Refused before anyone is asked:** more than 20 changes, the same name twice,
  a name not in the table, a skill the
  Library does not hold, an account Luna does not list, a number out of range
  (the window's setter would clamp it, and the dialog would show another number
  than was set), and a row marked `window`, with where in the window it is.
- **One implementation.** Each change goes through the function behind the
  window's command (`set_max_helpers`, `set_agent_account`,
  `library_set_accounts`, `library_set_audience` and the rest). Each is split
  into its check and change on a `Settings` value and what follows the save. The
  window's command does one of them in an `update_checked`; the tool does its
  list in one.
- **What waits still waits.** Taking the last copies of a kind out of accounts
  needs the person's confirmation in Library, as now. The answer says so.

### 2. Who may call

| Caller | Gets |
| --- | --- |
| A person's chat on This PC with Luna's tools, held or unrestricted | both tools, with the same questions |
| A lead | neither: not offered, and refused (`persons_chat_only`), as with power ([ADR-0025](0025-a-helper-reaches-only-its-own-subtree.md)). It says in its report what it needs |
| A helper without tools | nothing, as now |
| Any session in an environment | neither: not offered, and refused before its arguments are read (`tools.rs` `NATIVE`) |
| The test build's dev caller | as a person's chat; it cannot skip the click |

An unrestricted chat asks as well. It could edit the file itself (R3), so for
it the question is a courtesy and a record. The same rule for all callers is
what makes the next list hold.

**How a held session could try to gain rights:**

- **Through another chat.** The other chat's call asks too.
- **Through its lead, or as one.** A lead has no such tool.
- **Hidden in a list.** One change that asks makes the whole list ask, and those
  that ask stand first in the dialog.
- **In steps.** Each change is compared with the value in force. Lowering a
  limit and raising it again asks, back to the old number too. Nothing in the
  `now` class can later turn into a right.
- **Through the text.** A skill's text passes Review, its accounts pass this
  question. Neither yes covers the other.
- **By answering for the person.** The answer is a window command, taken only
  from a window's connection (`helper_approval_answer`). No tool gets the
  question's id.
- **Through the switch** (5). It is a `window` row.
- **Through a handover or a restart.** The caller's token and standing are
  checked again after the click, under the lock the list is saved under.

### 3. The click

The question goes through `agents/operator.rs`, like a helper's approval, as a
kind of its own: "**<chat>** wants to change 6 settings". It is one dialog with
the changes as a list, those that give more first and marked. Luna writes all of
it, for each change:

- the setting by its name in the window, from → to, with the accounts or roles
  that are added and taken away spelled out. The accounts are This PC's by name;
  the others of a provider, an environment's own among them, are one entry. A
  name stands in a box, whole, so that an account called like Luna's words is
  not read as them;
- what that lets happen ("Any chat or lead with Luna tools may then start helpers on this account");
- for a skill, that a skill can bring permissions and commands of its own, with
  its name in the Library to read it there;
- where it holds: This PC, environments or both.

The tool takes no reason from the chat. *A reason written by the one that asks
argues for the yes; the chat gives it in its conversation.* **Allow all changes**
opens once the list has been seen to its end, as now. There is no choice within
it: a no is a no to all, and the chat can ask for fewer. A list that comes up
soon after one that went while it was being read says so, and its Allow opens
only after five seconds: a click meant for the first is not one for the second.
Where this ADR says a click, a press of the button by the keyboard is one too:
it waits for the same end and the same time, and no key typed for something else
is one, nor brings the list to its end. The dialog's keyboard is asleep as the
list comes up and wakes once no key has gone down for half a second; until then
every key but Esc does nothing and starts that time again. A key that is none of
the dialog's puts it back to sleep, a key held since before does nothing, and
the yes takes a press only half a second after any other key, Tab and the scroll
keys included ([threat model](../security/threat-model.md)). A list too long to be
shown whole is refused unseen, as other requests are. A chat has at most one such
question open.

**With nobody there**, the call waits two minutes, with a desktop notification,
and then nothing is changed. No answer is a no, as for helpers. It is not kept
for later: *a yes given hours later meets settings that have moved, and Library
Review keeps texts because a text is work that would be lost. Here the chat
asks again.* The error tells the chat to say what it wanted and where in the
window it is. The question is taken back if one of the values moves meanwhile, the call
is canceled, the chat ends or the tools are turned off. A yes is to the list as it
was shown: under the lock what the changes come to is worked out once more, and
anything else, an account made meanwhile that a wider list takes in too, is
refused. The dialog has closed by then, so the window says that the changes the
person allowed were not made (`settings://not-made`): the chat may keep it to
itself.

### 4. Stale changes and the log

A call is refused if any value is not its `was`, before the question and again
under the lock as all are saved. The error gives each such value as it is now. Lists compare
without regard to order. *A version number would do the same, but a model
copies a value as easily, the row stays shorter, and the dialog and the log
show it.*

Each change writes a line of its own to `luna.log`, once saved: the chat, the
setting, the value before and after, its place in the call ("2 of 6"), and
whether it took effect at once or by a click. A refused or
unanswered question is logged too. The table holds no secret: account settings
files, hooks and sign-ins are not in it. The free text in it, the waiting texts
and why a CLI's update failed, is read-only and never logged.

The core tells the window of a change (`settings://changed`), and an open page
reads again. Without that a page left open would send its old list over the
chat's change at the next click.

### 5. The switch

Settings → Helpers → **Let chats read and change Luna's settings**
(`agentSettings`), **on** by default. Off, the tools are not listed for new
sessions and every call is refused from then on. The way in is already a
choice: **Luna tools** is off for a new chat until the person ticks it, and what
gives more asks regardless.

### 6. What it costs

Measured on the drafts, as `docs/user-guide/context.md` counts (characters
divided by four):

| | Characters | ~Tokens |
| --- | ---: | ---: |
| `luna_settings_get` | 360 | 90 |
| `luna_setting_set` | 747 | 187 |
| Two topics in `luna_guide_get`, separators | 41 | 10 |
| **Added to a chat on This PC** | **1,148** | **287** (2,890 → 3,177) |
| Added to leads and to environments | 0 | 0 |
| The guide's new section, only when read | ~1,100 | ~275 |

Claude Code keeps both behind tool search (`rare`), so a chat that never uses
them carries only their names, about 15 tokens. Codex defers by its own policy.
The names of the settings are not in a description: `luna_settings_get` gives
them with their `change`, and the guide's section **Settings** holds the rule of
three classes, `was`, exclusions, what a no means and what to tell the person.

### 7. Every command and field

**General settings (#252)**

| Command | Gets |
| --- | --- |
| `get_accounts_root`, `helper_settings`, `codex_trusted_roots`, `trust_codex_hooks`, `copy_on_select` | `luna_settings_get` |
| `set_keep_awake`, `set_delegate_auto_compact_tokens`, `set_copy_on_select` | `luna_setting_set`, now |
| `set_max_helpers`, `set_agent_account` | `luna_setting_set`, now or asks |
| `set_accounts_root` | none: another folder brings other sign-ins, hooks and permission rules at one stroke |
| `edit_codex_trusted_root`, `set_trust_codex_hooks` | none: a trusted project's settings and hooks run; see "Left out" |
| `set_window_theme`, `window_prefs`, `set_window_prefs` | none: the window's own, kept in its process, which the core does not read |

**Library placement (#252)**

| Command | Gets |
| --- | --- |
| `library_set_accounts` | `luna_setting_set` `skills/<name>/accounts`, now or asks |
| `library_set_audience` | `luna_setting_set` `skills/<name>/roles`, now or asks; none for instructions |
| `library_choose_instructions`, `library_set_instructions` | none for now: they are the rules that bind the session that asks |
| `library_set_folder`, `library_widen_folder`, `library_set_folder_skill` | none for now: see "Left out" |
| `library_folder_overview`, `library_move_folder_rules` | none: an environment's own rules, and a step of the window's rename |
| `library_set_source` | none: another folder replaces every reviewed text without Review |

**Account settings and hooks (#252)**

| Command | Gets |
| --- | --- |
| `settings_sync_state` | `luna_settings_get` |
| `read_account_config` | none: the file can hold keys and tokens |
| `check_account_config`, `format_account_config`, `save_account_config`, `write_account_config_checked`, `account_settings_paste` | none: the file holds hooks and permission rules; a yes would have to cover a text of up to 4 MiB |
| `set_settings_parent`, `set_settings_sync_on_start`, `sync_settings_now` | none: they carry one account's hooks and permission rules to every other |
| `account_hooks`, `change_account_hook` | none: ADR-0049, extended to an account's own hooks; a hook's command can hold a secret |
| `claude_trusted_folders` | `luna_settings_get` `claudeTrustedFolders/<account>`: the folders marked as trusted, not what Claude Code would do in each without its mark, which takes a look at every one |
| `claude_trust_folder`, `claude_untrust_folder` | none: a trusted project's hooks run, and which folders are trusted is the person's own step in the window |

**State and upkeep (#260)**

| Command | Gets |
| --- | --- |
| `power_state`, `cli_status`, `cli_versions`, `app_version` | `luna_settings_get` |
| `library_check_system` | nothing new: `luna_library_propose` makes this check already (`exchange.rs` `Content::checked`) |
| `library_system_compare` | `luna_library_get` adds Luna's own text to a system text that says something else; no new tool |
| `cli_update_now` | none: Luna looks every six hours by itself, and a failed download is retried from the window |
| `cli_roll_back` | none: it changes what every session runs, may bring back a fixed flaw, and holds the version off afterwards |
| `library_sync` | none: each start and change makes the same pass, failed copies included, so **Try again** only does it sooner; what it asks first (**Take them out…**, **Replace them…**) is the person's |
| `orphan_sessions` | none: which sessions have no row only the window knows, and the command takes its list. `luna_session_list` with `scope: "all"` has such a session among the others, unmarked |
| `update_check` | none: the window looks and keeps the answer in its own process, and the core, which answers the tools, is not told. Nothing speaks against a chat knowing it |
| `update_download` | none: the window's updater, whose next step stops the person's chats |
| `gsync_status` | none: it is about how the driver shows Luna's own window, and nothing a session does depends on it |
| `gsync_turn_off` | none: it writes the display driver's profile, a setting of the PC |
| `create_account` | none: it is of no use before a sign-in, which only the person can do, on the same page |
| `rename_account` | none: it moves the folder with the sign-in, is refused while a session runs on the account, and the window asks whether the blocks and Library rules that name the account go along, which is the person's to say |
| `delete_account_checked` | none: it destroys a sign-in for good (out of scope in #252) |
| `library_rename_skill`, `library_rename_instructions` | none: the command renames at once and takes along who gets the item, while a chat changes the Library only through Review. There it can propose the item under the new name and the old one's deletion |

`waiting_texts` and `set_waiting_texts` came after the issues: read, and window
only, since a chat that turns them off hides that chats wait for the person.

**Fields:** `keepAwake`, `delegateAutoCompactTokens`, `copyOnSelect`,
`maxHelpers`, `agentBlockedAccounts`, `library.skills` and
`library.audience.skills` are read and changed. The other gaps are read only:
`accountsRoot`, `settingsParents.claude`, `settingsParents.codex`,
`settingsSyncOnStart`, `codexTrustedRoots`, `trustCodexHooks`,
`waitingTexts.on`, `waitingTexts.texts`, `library.source`,
`library.instructions`, `library.noInstructions`, `library.folders[].path`,
`library.folders[].skills`, `library.audience.instructions`,
`library.runsOn.instructions` and `library.runsOn.skills`.

**Environments.** Their lifecycle stays out of MCP (threat model B8), though
the goal of #252 names it. A change on This PC to a shared value reaches them
by the delivery there is.

### 8. Left out, and what would bring it back

The first two are decided: not by a tool.

- **Trust, account settings and shared settings behind a click.** The person
  has to be at the window for the click anyway, and there the control is two or
  three clicks away. The tool would save little, exactly where a hasty yes costs
  most. *Back if chats are often asked for trusted folders:* one more row that
  asks, with the folder checked as `luna_session_spawn` checks its own.
- **Which instructions an account gets.** A wrong step takes the person's rules
  from every session without a word, and the choice has rules of its own (one
  file per scope and place) that the question would have to explain.
- **Folder rules for skills.** Inheritance between folders and accounts makes
  "only takes away" hard to judge and hard to show.
- **Renames as one step of Review on This PC.** Rare, and one click in Library.
- **A tool for upkeep.** Each action either runs by itself or needs the person.

## Consequences

- A chat does what it is asked without touching `settings.json`, for 287 tokens
  at most.
- **A chat that gives a skill to an account costs the person a click**, also
  when they asked for it a moment before. Luna cannot tell their words from a
  text the chat read.
- **A misled chat can take away at once**: lower the limit, close accounts to
  agents, take skills out. That stops work and widens nothing. The log has the
  value before.
- **It is Luna's rule, not the system's** (R3): an unconfined session can still
  write the file.
- Any chat with Luna's tools can read the names of blocked accounts, which
  `luna_account_list` leaves out, and, asked for by name, the paths of the
  person's project folders, but of no blocked account. A session that can read
  this user's files could read them all already.
- **An older Luna drops `agentSettings`** at its next save, so after going back
  up the tools are on again. What gives more still asks.
- A new setting needs a row in `capability-map.md` and a class here. Without a
  class it is `window`.

**Amends:** ADR-0046, whose request to the person gets a third kind, asked of
unrestricted sessions too; ADR-0025, whose list of tools for a person's chats
gets two more. ADR-0007's rule holds: no session gains reach by a tool of its
own. ADR-0047 and ADR-0049 stand.

**The tests are to refuse:** a lead's and an environment's call of both tools; a
dropped exclusion, a mixed change and a raise back to the old number without a
click; a list with one change that asks, one stale value, one bad name, a name
twice or 21 changes, each of which must leave every setting as it was; a no, no
answer, a value that moves while the question is up, a handover meanwhile; a
call after the switch goes off; the switch, a place, a trusted folder and an
unknown skill by name; a number out of range.
