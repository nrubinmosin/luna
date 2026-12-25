# Accounts

Open **Menu → Accounts**. Luna starts on the focused chat's target, or
**This PC** if no chat has focus. Choose a connected target at the top
to manage another set of accounts. The choice lasts until you close
Accounts. It leaves your board, Settings and Library alone.

Dimmed targets show their connection state. The page of a stopped environment
has **Start**, and that of one in trouble has **Open**, which leads to its page
in [Environments](environments.md). Each environment keeps its own sign-ins,
usage limits and account files, even for an identical account name.
Switching targets or losing the connection closes a pending sign-in.
The environment also ends the sign-in process when the link drops.
Start sign-in again after reconnecting.

In a Docker environment, **Sign in** starts `codex login --device-auth` for
Codex. Enable [device code login](https://developers.openai.com/codex/auth/#login-on-headless-devices)
in your personal ChatGPT security settings or ask your workspace admin to
enable it. This setting applies to your whole ChatGPT account.
Keep the pane open, open its link in your computer's browser,
sign in and enter the one-time code from the pane there. The code expires
in 15 minutes. If it expires, close the pane and choose **Sign in** again.
Never share the code. On **This PC**, Codex uses its usual browser sign-in.
Claude Code works the same on both targets. Paste the code from the browser
into the Claude Code pane when prompted.

## Account folders

An account is a folder under one root, by default `Documents/luna-accounts`,
split by vendor: `anthropic/<name>` for Claude Code, `openai/<name>` for Codex.
Accounts are grouped by CLI. Each card shows the account's plan or sign-in
state and a bar for each usage window, with the percentage and local reset
time. The bar turns yellow at 70% and red at 90%. Choose a CLI, enter a
name, and select **Add account** to make its folder and open sign-in.
**Delete...** asks first, naming the folder it deletes and the chats still
set to that account. The confirmation applies to the folder Luna identified
when it asked.

On **This PC**, **Accounts folder** shows where Luna looks for accounts. **Change...**
chooses another location and **Default** returns to the default location.
Move your account folders yourself. Running sessions keep their paths.

A Claude Code session starts with `CLAUDE_CONFIG_DIR=<account folder>`, a Codex
session with `CODEX_HOME=<account folder>`, so logins, settings and history are
per account. Nothing is written into a fresh account: what a CLI needs inside
Luna is passed at every start ([What Luna passes at every start](#what-luna-passes-at-every-start)).

- **Sign in** with the button on a fresh account's row: it opens the CLI's
  login, a bare `claude` or `codex login` run in the account's folder, in a
  terminal over the Accounts window. A new account opens it by itself, and only
  on the folder Luna just made: if the accounts folder was moved or the
  account's folder replaced meanwhile, it says so and starts nothing. It closes
  by itself when the CLI exits, and the account's row is read again; if the CLI
  exits with an error, the terminal stays so that what it said can be read,
  until you close it. Press **Shift+F6** to focus Close, then **Enter**, or
  click **×**. In the terminal, **Esc** goes to the CLI while it is running.
  If you reopen sign-in while the last session is ending, the new window
  opens with its frame focused while it waits.
  Closing the window ends the session. A Claude Code account whose login has run out
  (the server turned its refresh token down, and Luna or the CLI cleared its
  tokens) shows signed out with the same button, and helpers
  no longer go to it. Luna never renews a Codex login, and
  Codex leaves `auth.json` as it is when its own renewal is refused, so a
  Codex account shows signed out only once its tokens are gone or blank.
- **Rename** moves the account folder on the selected target. Its chats
  and Library copies follow. On This PC a settings parent also follows.
  Stop chats and helpers on that account first. Names cannot end in a dot
  or a space.
- When agent access or Library rules mention either name, review the
  matching targets and rules before renaming. Rules already on the new
  name apply to the renamed account. **Move rules** also transfers the
  old name's rules to every account with the new name, even on targets
  Luna couldn't check. **Keep old name** leaves those rules behind.
  The renamed account loses any agent block and Library choices tied
  to the old name. If only the new name has rules, choose **Rename**
  to accept them. No other folder moves.
- If the connection drops during a rename, check the account name on
  that target, its chats and the shared rules on This PC. A rename can
  finish before Luna receives confirmation.
- To block agents, choose **This PC** and clear **Agents may spawn sessions
  on this account**. This applies to every target with that provider and
  account name. Your own chats are unaffected. For a blocked name with
  no account on This PC, choose **Clear block** under **Agent blocks
  without a local account**. This allows agents to use the name on every
  target.
  The switch is read as the window opens and
  on Refresh, and is refused while an update is being installed, like any other
  change to an account.

## Provider blocks

When Claude Code reports that the account is on hold, requires verification,
or its organization is refused, the row shows **blocked** with the reason.
Luna refuses new chats and helpers on that account and skips it when choosing
by usage. Agents see the reason and when Luna last observed it in
`luna_account_list` and `luna_account_get`.
An already running helper can finish its current turn. A later turn that
needs to start a new CLI process is refused. If Luna restarts and tries to
resume a helper on the blocked account, that attempt fails and the pending
batch is reported as undelivered.

After resolving the refusal with the provider, send a prompt in an existing
Claude Code chat on the account. You can also use **Sign in** on the blocked
row and send a prompt in that terminal once signed in. Luna clears the block
when it sees a later reply from the model. Usage refreshes and successful
sign-ins alone do not show that the account can receive replies.

## Live limits

Limits cost no tokens.

- Each account shows the windows its provider reports, each with its reset (in
  so long, and the exact time in the Accounts window). A window the provider
  does not send is left out, not shown at 0%, and one Luna does not know yet is
  shown under the provider's own name for it.
- **Claude Code:** the 5-hour session window and the week across all models
  when the usage endpoint sends them, and every per-model weekly limit, from the
  OAuth usage endpoint `/usage` uses, the CLI's own cache answering most rounds.
- **Codex:** the ChatGPT plan's rate-limit windows, each named by its length
  ("5 hours", "week", "1 day"), plus per-model limits, from the endpoint Codex's
  `/status` reads, with the token in `auth.json`, asked at most every 10
  minutes; in between, and when unreachable, Luna's last answer or the last
  `token_count` of a rollout, whichever is newer.
- A 429 backs off longer each time; **Refresh** on the row asks again past the
  cache where a request can be made, and for Claude Code tries to renew an
  expired token (a Codex login's renewal is the CLI's; an expired one shows
  the last known limits). The limits are read as the window
  opens and on Refresh; what a Refresh or a sign-in reads shows in the status
  bar, and reaches agents' `luna_account_list`, at once.
- A Claude Code access token lasts about eight hours; for an account nobody has
  opened since, Luna renews it the way the CLI does, under the CLI's own lock, so
  a session running beside it picks up the new token.

## Trust

Luna writes the CLI's own trust bit for a folder before a session starts:
`hasTrustDialogAccepted` in `.claude.json`, or `[projects.'<path>'] trust_level
= "trusted"` in `config.toml`. Claude Code cannot show its trust prompt under
`--worktree`, and Codex follows its trust screen with a Windows sandbox
question. Codex can also be trusted for one run (`-c projects=…`), which writes
nothing: background Codex helpers are trusted that way wherever they are sent,
and so is any Codex session under a folder in Settings →
Trusted folders. Codex matches trust by the exact path, so a parent folder in its
config would not do.

## What Luna passes at every start

Luna writes no setting into an account for its own sake. What a CLI needs to
work well inside Luna goes with each start, on the command line and in the
environment, so the account's files stay yours and nothing has to be put right
afterwards. There are two exceptions, both Claude Code's, for what no start can
pass: copy-on-select, which you choose in Luna, and on Windows a theme file that
follows Luna's light and dark (both below).

- **Claude Code chats:** `tui: fullscreen`, in the settings file Luna passes with
  `--settings`, and `CLAUDE_CODE_NO_FLICKER=1`. The renderer draws on the
  alternate screen with its own scrollback, and the variable holds it even after
  the CLI gave up on it once (`fullscreenAutoDisabled` in `.claude.json`, which
  the variable outranks). `--system-prompt-snapshot off` renders the system
  prompt fresh so a resumed chat uses the instructions Luna passes at that start.
- **Copy on select**, in both CLIs: whether selecting text in a chat copies
  it at once. Settings → New chats → Copy text as you select it: **Off** (the
  default, as Luna's terminal has it), **On**, or **As set**, which leaves it to
  the account. A Codex chat
  is told at every start: `-c tui.copy_on_select="never"` for Off, `"always"`
  for On, and nothing for As set, so its `config.toml` (or
  Codex's own default, `auto`) decides; nothing is written into the account.
  Claude Code reads it from the account's `.claude.json` alone, so before each
  Claude Code chat starts, Luna sets `copyOnSelect` there when it differs from
  your choice, under Claude Code's own lock on that file. No other key's value
  changes, though the file is written out again (pretty-printed, keys in their
  order). It is set before the CLI starts, so a start that then fails may
  still leave it changed. As the account has it
  leaves the file alone, and `/config` in Claude Code sets it. An account with
  no `.claude.json` yet gets none from Luna: Claude Code makes it as it first
  starts, and the next chat sets the key. If the file cannot be written (Claude
  Code is rewriting it, or it does not read as JSON), the chat starts all the
  same and Luna's log says why; it notes each write too. A `.claude.json`
  that is a link when Luna looks, just before the write, is not written
  through. Sign-ins and helpers
  are left alone.
- **Light and dark**, Claude Code chats on This PC under Windows only. There,
  Claude Code cannot ask the terminal for its colors, and `auto` alone is always
  dark. So where the account's theme is `auto`, or Luna's own (`custom:luna`),
  Luna keeps one file of its own in the account's folder, `themes/luna.json`, which says only "light" or "dark",
  and starts the chat with that theme (`custom:luna` in `--settings`). It is
  written before a chat starts and when Luna changes between light and dark, and
  running chats change with it.
  - Claude Code's `/theme` list shows Luna's theme as **Luna**, and opens on it
    in such a chat. Enter on it keeps the account following Luna: Claude Code
    then writes `custom:luna` as the account's theme.
  - Any other theme you pick with `/theme` wins, in that chat at once and in the
    account's later chats: Luna gives them no theme and stops updating the file.
    To follow Luna again, pick **Luna** or the auto one and start the chats
    again.
  - Luna never deletes the file, not when you pick another theme (a running chat
    may still be drawn by it) and not when Luna is uninstalled. With another
    theme, or with `auto`, nothing uses it then, and you can delete it; while
    the account follows Luna, the next chat makes it again. If you picked
    **Luna**, the account still names the file after an uninstall: Claude Code
    keeps the light or dark it last had, until you pick another theme.
  - If the file cannot be written as Luna changes, or the account's settings
    cannot be read just then, Luna tries again for about 15 seconds.
  - A `themes/luna.json` you made or changed yourself is left alone, and
    nothing is written through a link. The chat then starts without Luna's theme,
    as it does when the file cannot be written, the account's settings cannot be
    read, or its folder does not answer within 2 seconds. Luna's log says why.
  - Sign-ins and helpers without a terminal are left alone.
- **Codex chats:** `-c check_for_update_on_startup=false` (Luna updates the CLI
  itself) and `-c tui.notifications=false` (Luna says when a chat is waiting),
  plus `--no-daemon` to run the chat in its own process and
  `-c tui.terminal_title=["thread-id"]` so Luna can pick up the thread ID.
  When the local listener and curl 8.3 or later are available, Luna passes `-c hooks.<event>`
  for its status hooks and `-c hooks.state` to trust those hooks for that run.
- **Codex on Windows:** chats and helpers in `read-only` or
  `workspace-write`, or with no sandbox picked, get `-c windows.sandbox="unelevated"`
  when their account config leaves `windows.sandbox` unset.
- **Helpers:** Codex's app-server gets the update-check override as well.
  Claude Code helpers have no fullscreen UI. Luna strips any inherited
  `CLAUDE_CODE_NO_FLICKER` from their environment.

Luna's earlier versions could write such settings into an account from a
Recommendations window. What they wrote stays where it is: delete a key from the
account's `settings.json`, `.claude.json` or `config.toml` yourself if you no
longer want it.

## Edit an account's settings

**Edit settings** opens Claude Code's `settings.json` or Codex's `config.toml` for
the selected account. **Check** shows syntax errors with a line and column.
**Format** keeps JSON keys and literals and preserves TOML comments. Format
refuses TOML with dotted keys because their order could change. **Save**
(Ctrl+S, or Cmd+S on macOS) asks for confirmation for invalid syntax.
When the file changes on disk, **Reload** reads the latest file and
**Overwrite** saves your text against the disk revision Luna reported.
The status line shows the line endings Luna will write (LF or CRLF).
When saving a file with mixed endings, Luna uses the more common ending
in the opened file and uses LF on a tie. Luna keeps one unsaved settings
draft privately, including after a restart. When another account's draft
occupies the slot, **Review kept draft** opens a read-only copy. You can
copy it and then choose **Discard draft** to keep your current edit.
This works even if the draft's account was moved or deleted. If the file
cannot be read, **Copy draft** recovers the draft text and saving requires
a readable disk revision. Renaming or deleting that account or changing
the accounts folder clears the draft.
A child account shows a warning that the next
settings sync can overwrite its edits, also while it is still the same as its
parent. Codex sync leaves an invalid child
config in place. Claude Code sync can replace an invalid child config.
Close any Luna session using the account before saving. For a linked
settings file, edit the file where the link points. The built-in editor
requires a local accounts volume on Windows and macOS. On Linux it
refuses known network and virtual filesystem types.

## See and change an account's hooks

**Hooks** on an account's card opens [Library](library.md#hooks-of-your-accounts)
on that account's hooks. The hooks of all your accounts are there, each account
with a copy of its own that you edit or remove by itself. The account's page
also lists the [shared hooks](library.md#shared-hooks) it gets, marked **From the
Library**. **Sync now** and **Paste from…** never copy those between accounts:
each account has the ones ticked for it.

## Shared settings

Each provider's **Shared settings** card follows its accounts. Choose a
parent for either provider with at least two accounts. **Sync now** copies
the parent's settings. **Copy on every start** applies to both providers
with a parent set. Sync replaces each child's settings with the parent's.
It preserves logins, Codex trusted projects, and each Codex account's hook
grants. An invalid Codex child config is left in place.

Parent sync applies within the selected target. Each environment and
This PC have their own parents and Copy on every start choice.

Docker settings sync needs a guest volume on ext4, XFS, Btrfs, overlayfs,
or tmpfs that reports file birth times. On an unsupported filesystem,
including network filesystems, FUSE, 9p, and virtiofs, guest sync never
writes settings.

## Paste settings from another account

Open **Accounts**, choose the destination target, then select **Paste from...**
on the account you want to update. Pick a source of the same CLI on
This PC or in a connected environment. Either can be the destination.
Unavailable targets appear disabled. Luna offers this once after the first environment
sign-in if the account still has no settings. Select **Dismiss** to skip it.

Choose the new or changed entries you want. **Check all safe** selects
eligible settings that need no warning or secret review. **Clear** unchecks
everything. Choose **Review checked settings** to see what the destination
will replace, then **Paste reviewed settings** to write those values. Other
entries in a table stay in place. A checked array replaces the whole array.

Environment variables and suspected secrets start unchecked. Luna hides
suspected secrets whole. When copying from an environment to This PC, only
a few exact credential fields such as `env.ANTHROPIC_API_KEY` can stay hidden
and still be pasted. For any other suspected secret in this direction,
copy the setting by hand. Review commands, permissions, routing and
unknown settings before accepting them. Sign-ins, Codex trusted projects,
hook trust, and MCP configuration stay local.

Paste shows up to 1,024 entries that fit its preview. A value larger than
8 KiB or an array with more than 256 items is unavailable for paste.
You can still select other entries. One selection can carry up to 128 KiB.
Luna names the setting if a paste would remove any TOML comment. Edit that
setting by hand. Commands with non-ASCII characters also show their escaped
ASCII form in the review.

Close active Codex sessions on the destination account before pasting to it.
If the destination changed during review, start a fresh preview.
Existing environment settings from earlier Luna versions stay in the
account.
