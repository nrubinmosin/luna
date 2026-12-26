# Accounts

Open **Menu → Accounts**. On the left are all your accounts, those on
**This PC** first, then those of each Docker environment. Each has a line on how
it stands: its plan and how much of its fullest limit is used, "not signed in",
or "refused". A red **!** marks one that needs you. Choose an account for its
page. In a narrow window the list and the page take turns, with **‹ List** to go
back.

An account's page starts with a sentence on how it stands, and the button that
state calls for, such as **Sign in**. Under it are its limits, whether helpers
may use it, its settings, its hooks and the folders it trusts. **More** has
**Rename…** and **Delete…**.

Accounts opens on the place of the focused chat, or on This PC if no chat has
focus. An environment that is not running shows its state in the list, with
**Start**, and one in trouble has **Open**, which leads to its page in
[Environments](environments.md). Each environment keeps its own sign-ins, usage
limits and account files, even for an identical account name. Losing the
connection closes a pending sign-in, and the environment ends the sign-in
process as the link drops. Start sign-in again after reconnecting.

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
**Add account…** asks for the CLI, the place where you have more than one, and a
name, makes the account's folder and opens its sign-in.
**Delete…** asks first, naming the folder it deletes and the chats that run on
that account. The confirmation applies to the folder Luna identified when it
asked. The account at Anthropic or OpenAI stays.

On **This PC**, **Accounts folder** in the title bar shows where Luna looks for
accounts. **Choose another…** takes another folder and **Use Luna's own** goes
back to the default. Both ask first: Luna moves nothing, so move your account
folders yourself before. Running sessions stay where they are. If the folder
cannot be opened, the panel says so, with **Try again** and **Choose another…**.

A Claude Code session starts with `CLAUDE_CONFIG_DIR=<account folder>`, a Codex
session with `CODEX_HOME=<account folder>`, so logins, settings and history are
per account. Nothing is written into a fresh account: what a CLI needs inside
Luna is passed at every start ([What Luna passes at every start](#what-luna-passes-at-every-start)).

- **Sign in** with the button on a fresh account's page: it opens the CLI's
  login, a bare `claude` or `codex login` run in the account's folder, in a
  terminal over the Accounts window. A new account opens it by itself, and only
  on the folder Luna just made: if the accounts folder was moved or the
  account's folder replaced meanwhile, it says so and starts nothing. It closes
  by itself when the CLI exits, and the account is read again; if the CLI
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
- **Rename…** renames the account folder, where the account is. Its chats
  and Library copies follow, and so does the choice of the account whose
  settings the others copy.
  Stop chats and helpers on that account first. Names cannot end in a dot
  or a space.
- When Library rules or the switch for helpers name the account, Luna shows them
  before it renames. They go by the name alone, for every place. **Give them to
  the new name** hands them to every account of the new name, also in places
  Luna could not check. **Leave them with the old one** keeps them there: the
  renamed account no longer gets them. If only the new name has some, the
  renamed account gets those. No other folder moves.
- If the connection drops during a rename, check the account name on
  that target, its chats and the shared rules on This PC. A rename can
  finish before Luna receives confirmation.
- **Helpers and leads may use it**, on an account's page, lets sessions that
  Luna starts for another session run on the account. Your own chats always
  can. It goes by the CLI and the name, so it holds in every place. A name kept
  from helpers that no account here has is listed at the end of the list, under
  **Names without an account**, with **Let them use the name**. The switch is
  read as the window opens and on Refresh, and is refused while an update is
  being installed, like any other change to an account.

## Provider blocks

When Claude Code reports that the account is on hold, requires verification,
or its organization is refused, the account's page says so with the reason and
when Luna last saw it.
Luna refuses new chats and helpers on that account and skips it when choosing
by usage. Agents see the reason and when Luna last observed it in
`luna_account_list` and `luna_account_get`.
An already running helper can finish its current turn. A later turn that
needs to start a new CLI process is refused. If Luna restarts and tries to
resume a helper on the blocked account, that attempt fails and the pending
batch is reported as undelivered.

After resolving the refusal with the provider, send a prompt in an existing
Claude Code chat on the account. You can also use **Sign in again** on its
page and send a prompt in that terminal once signed in. Luna clears the block
when it sees a later reply from the model. Usage refreshes and successful
sign-ins alone do not show that the account can receive replies.

## Live limits

Limits cost no tokens.

- Each account shows the windows its provider reports, each with its reset (in
  so long, and the clock time on the account's page). A bar turns yellow at 70%
  and red at 90%. A window the provider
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
- A 429 backs off longer each time; **Refresh** beside them asks again past the
  cache where a request can be made, and for Claude Code tries to renew an
  expired token (a Codex login's renewal is the CLI's; an expired one shows
  the last known limits). The limits are read as the window
  opens and on Refresh, and one whose reset has passed since says "started over"
  in place of its share; what a Refresh or a sign-in reads shows in the status
  bar, and reaches agents' `luna_account_list`, at once.
- When Anthropic or OpenAI refuses to report an account's usage (a 403), the
  status bar, New chat and the account's page say so, and any figures still
  shown are marked old, for agents too. Luna asks again after 30 minutes,
  after a new sign-in, or at once on **Refresh**. If a Refresh is refused too, sign in to the account again, or
  check the account on the provider's website.
- A Claude Code access token lasts about eight hours; for an account nobody has
  opened since, Luna renews it the way the CLI does, under the CLI's own lock, so
  a session running beside it picks up the new token.

## Trusted folders

Before a CLI works in a folder it has not seen, it asks whether you trust it.
**Trusted folders** on an account's page lists the folders where a Claude Code
account works without asking. **Remove** takes one back, and Claude Code asks
there again the next time. A session already running there goes on.

A trusted folder covers the folders in it, so taking one back does not always
bring the question back. The list says so:

- "Also trusted through …" names the folder above, or the main checkout of a
  worktree, that Claude Code still trusts it through.
- "Claude Code may still trust it without this." Luna could not tell, such as
  for a folder that is gone, on a network share or named through a link.
- "Claude Code does not use this one." The folder is written in a way Claude
  Code does not look for, so it asks there already.

In two cases Luna can tell for no folder, and the list may be short, since
Claude Code then trusts others too: the account's folder holds a `.config.json`,
an older settings file that Claude Code reads and Luna does not, or Luna was
started with `CLAUDE_CODE_SANDBOXED` set, with which Claude Code trusts every
folder.

Taking a folder back still has an effect where another covers it: `claude -p`
and a project's own MCP servers go by the folder's own mark.

Codex accounts of a place share one list, in **Settings → Trusted folders**,
where their page leads.

Luna writes the CLI's own mark for a folder when you tick it in New chat:
`hasTrustDialogAccepted` in Claude Code's `.claude.json`. Codex is trusted for
one run (`-c projects=…`), which writes nothing: background Codex helpers are
trusted that way wherever they are sent, and so is any Codex session under a
folder in Settings → Trusted folders.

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

**Edit…**, under **Settings** on an account's page, opens Claude Code's
`settings.json` or Codex's `config.toml` for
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
An account that copies its settings from another shows a warning that the next
copy replaces its edits, also while the two are still the same. A copy leaves an
invalid Codex config in place. It can replace an invalid Claude Code one.
Close any Luna session using the account before saving. For a linked
settings file, edit the file where the link points. The built-in editor
requires a local accounts volume on Windows and macOS. On Linux it
refuses known network and virtual filesystem types.

## See and change an account's hooks

**Hooks** on an account's page lists what the account runs by itself, and when.
**Open in Library** leads to [Library](library.md#hooks-of-your-accounts) on that
account's hooks, and **Add…** opens the form of a new one there. Library has the
hooks of all your accounts, each account with a copy of its own that you edit or
remove by itself. The [shared hooks](library.md#shared-hooks) an account gets are
in the list too, marked **From the Library**. **Copy now** and **Copy from another
account** never copy those between accounts: each account has the ones ticked for
it.

## Shared settings

Where a place has two or more accounts of a CLI, the list has **Shared settings**
for that CLI. Choose the account the others copy, or **No account: each keeps its
own**. **Copy now…** copies its settings to them, once you confirm: the question
names the accounts that lose theirs. A copy replaces all of an account's
settings, also those only it has, and Luna keeps no copy of them. **Copy at every
start** does so each time Luna's core starts, without asking again, one choice for
Claude Code and Codex; turning it on copies nothing yet. Once the account they copy is
deleted, the others keep what they have and nothing more is copied until you
choose another.

An account's own hooks go with its other settings: those in Claude Code's
`settings.json`, with its permission rules, and those in Codex's `config.toml`.
Each account keeps its sign-in and the hooks it has from the Library, and a Codex
account also its trusted projects, the hooks it approved in Codex and its
`hooks.json`. An invalid Codex config is left in place.

Accounts copy only within their place. Each environment and This PC have their
own choices.

In a Docker environment, copying needs a volume on ext4, XFS, Btrfs, overlayfs,
or tmpfs that reports file birth times. On an unsupported filesystem,
including network filesystems, FUSE, 9p, and virtiofs, no settings are copied.

## Copy settings from another account

Open the page of the account you want to change, then **Copy from another
account** → **Choose…**. Pick a source of the same CLI on
This PC or in a connected environment. Either can be the destination.
Places that are not connected appear disabled. Luna offers this once after the first environment
sign-in if the account still has no settings. **Not now** skips it.

Choose the new or changed entries you want. **Check all safe** selects
eligible settings that need no warning or secret review. **Clear** unchecks
everything. **Look them over** shows what the destination will replace, then
**Copy** writes those values. Other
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
