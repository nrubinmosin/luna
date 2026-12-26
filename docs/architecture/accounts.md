# Accounts and account files

## Responsibility

- List, create, rename and delete account folders.
- Read live usage limits for free (no tokens spent).
- Keep Claude Code's OAuth token fresh the way the CLI does.
- Write trust bits, Claude Code's copy-on-select and synced settings into
  files the CLIs also rewrite, without racing them, and on Windows one theme
  file beside them. Nothing else of Luna's goes into an account's own files: what a CLI needs inside Luna is passed at every
  start.

## Key modules

| Path | What it holds |
| --- | --- |
| `accounts.rs` | folders under `<accounts root>/{anthropic,openai}/<name>`; nothing written into a new one |
| `account_blocks.rs` | provider refusal and recovery, shared by launch admission and account listings |
| `settings.rs` | `<data>/settings.json` (accounts root, defaults, library reaches, `codexTrustedRoots`, `copyOnSelect`, helpers' places) |
| `claude/limits.rs`, `codex/limits.rs`, `throttle.rs` | usage windows, the shared 429 cool-off and the hold after a 403 |
| `claude/oauth.rs` | access-token refresh |
| `claude/trust.rs`, `codex/trust.rs` | trust before the spawn |
| `claude/config.rs` | an account's `.claude.json`: read, and `edit`, the one way Luna writes it (trust bit, copy-on-select) |
| `claude/theme.rs` | `themes/luna.json`, Luna's light or dark for Claude Code on Windows |
| `account_settings/` | sync from a parent (`sync.rs`), the file found, checked and written (`files.rs`); `mod.rs` the lock every change goes under |
| `account_use.rs` | which accounts have a CLI of Luna's on them until it exits, and the holds that keep new ones off |
| `src-tauri/crates/window/src/accounts/` | Accounts panel, shared settings and sign-in terminal |

## An account is a folder

Guest enumeration inspects candidate names under a held provider directory,
skips unrelated or vanished entries, and records account identities without
keeping their descriptors. Guest parent sync reopens one destination
at a time under the usage hold and settings edit lock.
It checks the device, inode and birth time and drains a provider-directory
watch after reopening. Any removal, move-out, or move-in invalidates the
snapshot, regardless of the reported spelling. Luna's account mutations
invalidate earlier snapshots under the edit lock. A copy whose destination
continuity cannot be proven through admission fails with a redacted status.
File reads and replacement use the held account directories without
following links. An external rename after admission can change the name
of the directory the copy writes to. The native sync path retains its
existing link behavior.

`<accounts root>/anthropic/<name>` (Claude Code, `CLAUDE_CONFIG_DIR`) or
`<accounts root>/openai/<name>` (Codex, `CODEX_HOME`); default root
`Documents/luna-accounts`, kept in Rust settings. A deletion holds the
folder to `boundary::account_in` first (neither the provider's folder nor
the account's a link or junction, and inside the root once resolved), and
the native window's is bound to the folder its question named, by path and
identity on the drive (`account_identity`, `delete_account_checked`).

The Accounts panel reads every core that is up, and opens on the focused pane's,
defaulting to This PC. A core that goes away ends its pending sign-in.
Each core lists, validates and changes its own accounts.
Sign-in cleanup is keyed by target and login
session ID, so another target can sign in to a same-named account while
the first one closes. A Docker
core uses `/home/agent/.luna/accounts` regardless of any saved native override.
Direct absolute paths for an account still have to name an account listed
under that core's root. The settings editor checks and formats text on that
core, and sign-in is an ordinary PTY start on the same core. The two
providers keep their account layouts, login commands and identity checks.

Create makes the account's folder through the provider's, opened as itself,
and answers its identity with it (`CreatedAccount`): the first sign-in that
follows is started only while the folder at that path, under the root in use,
is still that one (`still_the_account`, the login's `accountId`), so a root
retargeted or another folder put at the name meanwhile gets no login. A name
ending in a dot or a space is refused on every OS: Windows would make another
folder of it. A live session is attached to only on the account folder the
start asks for (`pty::spawn` `same_account`): a login's id names the
account, not its folder. Each session keeps the identity its account folder
had as it started (`accounts::folder_identity`); a start that names one
(the first sign-in's `accountId`) attaches only to a session whose own is
that one, whatever the paths say, and one that names none attaches on the
same path, or on another path to a folder of the same identity (a root
changed to another link to it). Without an identity the path alone decides,
as before: a volume that makes ids up or moves them cannot refuse a
reattach. The live session is looked up first, and a folder read only where
the answer needs it (an identity named, or another path), outside the
session map; a session whose folder could not be read as it started is read
again, once, by a start that names an identity.

**Residual, accepted:** the check is made before the CLI starts, and the CLI
then opens its account folder by path (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`).
In that window a same-user process can retarget the accounts root, a link,
so that the path leads to another folder. Such a process already has full
reach over every account folder (threat model R3, R10): the window adds none.

Delete opens the provider's folder and the account's as
themselves (no link, junction or other reparse point; on Unix on the
accounts root's device), holds the account's to the identity asked about
where there is one, and removes it through that handle
(`held::Dir::remove_tree`): a link inside goes as itself, a mount inside
refuses the removal before anything goes. List is a readdir of the two
subfolders. A fresh account gets no file. A rename carries local chats, the
settings parent of its place and the Library ledger along; a deletion clears that
parent (`SettingsParents::follow`), or a new account of the name would be copied
over the others. Luna refuses it while a chat or
helper runs on it, an idle or restored helper included
(`background::uses_account`) and a start waiting for its library pass
(`library::lay_out_for`), asked again under the library's lock. A rename and a
delete hold that lock throughout, and are refused without it.

## Provider refusals

Luna reads account evidence from Claude Code transcripts and helper
assistant streams. A root `StopFailure` prompts an immediate transcript
check. A fresh terminal launch supplies a conversation UUID so the exit
reader can find the bound transcript after the live registry is gone.
An OAuth refresh can also report a hold. Luna records it only while the
folder and the credentials used for that exchange still match. It uses the
request's start time so a reply during the exchange takes precedence.
The health reader keeps its last complete line's offset. It reads only
appended bytes when possible, with a bounded tail read on a cache miss.

Luna records `verification_required`, `account_on_hold` and
`oauth_org_not_allowed` against the account folder's identity, which
survives a rename. A restored or moved folder with a different identity,
or one whose identity cannot be read, has no matching health record at
lookup. A complete account listing prunes missing identities recorded
under that root's filesystem identity. Switching roots keeps the other
roots' records. A scan with an unreadable folder keeps the records for retry.
Luna keeps only the reason code and observation time in its private
settings. Healthy observations also keep their time so late older
refusals stay older after the session exits or Luna restarts.

The MCP account rows expose `blocked: { reason, lastSeenAtMs }` while the
account is blocked. The Accounts panel reloads on `accounts://health`.
A later real assistant response on the same account clears the block.
The sign-in terminal remains available to confirm recovery. Terminal
chats recheck admission at process creation. A helper's later turn or a
turn taken up after a restart also needs a fresh process. Refused
resumed batches are reported as undelivered.

A structured refusal stays on the version's canary watch as evidence.
The canary returns the watch if the refusal explains the exit. A later,
distinct crash can still count against that CLI version.
A silent crash after a refusal is attributed to the refusal. For helpers,
stderr received before the structured refusal is kept in the helper's record and
excluded from that exit decision.

## Limits

- **Claude Code:** the OAuth token from `<account>/.credentials.json`, then
  `api.anthropic.com/api/oauth/usage` (the endpoint `/usage` uses). The newer
  of the CLI's cache in `.claude.json` and Luna's own last answer answers while
  fresh (5 and 10 minutes), never the older: it could bring back a window the
  newer one lacks. Luna's own last answer is kept for the login it was taken
  for (`oauthAccount`'s `accountUuid`, else its email): a folder deleted and
  made again, signed in as someone else, gets none of it, and a login not known
  on either side matches none. A folder not signed in gets no numbers at all,
  not the CLI's cache left in it: that is looked at before anything else, and
  a reply that says signed out (a refresh the server turned down) carries
  none either, only its identity and why. Its `limits` rows by `kind`: `session` → 5 hours,
  `weekly_all` → week, each `weekly_scoped` → its model's week. A row of
  another kind is kept (`other`) under the server's own name for it (the
  scope's `display_name`, the `group`, or both) with its kind beside it,
  "monthly (monthly_all)", else the kind alone; its kind is logged once a run.
  The label is made of the row alone and is never a known window's: the quota
  notices know a window by its label, so it may not change with the rows
  around it.
- **Codex:** `tokens.access_token` / `account_id` from `<account>/auth.json`
  (email and plan from the `id_token` claims), then
  `chatgpt.com/backend-api/wham/usage` (what `/status` reads): `primary`,
  `secondary` and `additional_rate_limits`, labeled by length (300 min →
  "5 hours", 10080 → "week", any other spelled out, "1 day", logged once a
  run). An answer with usage data keeps the endpoint unasked for 10 minutes per
  account and login (`NETWORK_EVERY_MS`, as for Claude), a refresh aside; an
  answer without it, or a failed request, starts no such wait, and a 429 has a
  cool-off of its own: the window's
  one-minute polls in between, and a fetch offline, throttled or with an
  expired token, get the newer of Luna's own last answer and the last
  `token_count.rate_limits` of a rollout, never the older, for the same
  reason. Luna's last answer, and the ten minutes it stands for, are the
  login's it was taken for (`account_id`, else the email); a login not known
  on either side matches none.
- **A window the provider did not send is absent, never 0%.** Claude's `h5`
  and `week` are `null` without their row, and each answer replaces the last
  whole, so a window the CLI's cache had and a newer answer lacks is gone; a
  Codex window that is `null` is left out, and an answer whose `rate_limit`
  holds no window at all is usage known (none), not a round that brought
  nothing, through which the UI keeps its last numbers. A row without its
  percent is no window either. The window's usage model builds its rows from what is
  there, and agents get those rows as they are (`luna_account_list`, the quota
  notices, the account choice of a spawn given a list), so a missing window is
  no row anywhere. Seen 2026-11-09: Claude's endpoint sent no `session` row,
  and Codex's only the week.
- The status bar asks again 60 s after a healthy round; after one that went
  wrong it waits 30, 60, 120, 300, 600 and then 900 s, at least 180 s while an
  account is throttled, and longer where a provider asked for longer
  (`status/usage.rs`). The Accounts window reads on opening, and its
  **Refresh** asks at once, past the cache and the cool-off; what either reads
  reaches the status bar. A 429 backs off longer each time (`throttle.rs`,
  shared).
- **A 403** says the login may not have the usage it asked for. Neither
  Anthropic nor OpenAI documents these endpoints, so Luna does not guess why.
  The account is not asked about for 30 minutes (`REFUSED_FOR`, on the
  monotonic clock, kept in memory: a core started anew asks once more); a
  Refresh asks at once. The hold is for the credentials refused, told by a
  hash of the access token, so a new sign-in ends it, the same user's too, as
  a renewed token does; an answer to a request made with credentials since
  replaced changes nothing. The log gets one warning per token until an answer
  comes, with the status and the error's code where it is one Luna knows
  (`Response::error_code`; nothing else of the reply). Until then every reading
  says `usageRefused`, unless the CLI's own cache or rollout has since written
  one that is current, and the status bar, New chat and Accounts say that
  usage was refused and the figures are old, whatever came of the polls after
  (a 429, a failure). Agents see it too, as `old` on the account's usage.
- **Codex with no network** (no route, the name not found, the connection
  refused or timed out: `http::Failure::offline`) is not logged or an error:
  the last figures answer, as for a request it did not send. Any other failure
  without an answer (TLS, a cut connection) warns, and is an error where there
  are no figures. Claude Code's side logs none of them.

## Claude Code token refresh

An access token lives about 8 h; an account unopened for a while would hang on
"waiting for token refresh". `claude/oauth.rs` exchanges the refresh token
itself (`POST platform.claude.com/v1/oauth/token`, the CLI's client id and
scopes), by the CLI's rules, since refresh tokens rotate: both its mkdir locks
(`<config>/.oauth_refresh.lock` and `<config>.lock`, stale after 60 s), re-read
under the lock, write only if the refresh token on disk is still the one sent.
A CLI refreshing after Luna sees a new access token and takes it.
The answer is judged as the CLI judges it (`refusal`): a 400 or 401 saying
`invalid_grant` (a string `error`, or an object's `type`) means a new login;
one marked `account_on_hold` is not, since a login does not lift a hold, and
every other answer is a failed refresh, tried again after 5 minutes. The CLI
reads the hold only from the top-level `error_description`; Luna also from an
object `error`'s `message`, since a sign-out cannot be taken back. The temp
file is created 0600. The locks get no heartbeat from Luna, so the exchange
has a deadline of 20 s, and a refusal counts only if it came back within 30 s
of reaching for the locks, half their stale window: later, a CLI may have
taken them as stale and rotated the token, and the refusal is a failed
refresh, tried again.

On `invalid_grant` Luna signs the account out the way the CLI does
(`sign_out`): still under both locks it re-reads the file and, only if it
still holds the refresh token that was refused, blanks the tokens
(`refreshToken: ""`, `accessToken: ""`, `expiresAt: 0`; `loginEnded:
"time_limit"` when the top-level `error_description` says the token expired,
else no `loginEnded`), keeping every other field. It goes through the private
temp file and a rename only: where a renewal would fall back to writing in
place, a sign-out fails and leaves the file as it was. The file is then the
only record of the refusal: the panel (window process), the core's choice of
an account for a helper, and any later start all read it as signed out. The
process that got the refusal shows "sign-in expired — log in again"; after a
restart the row says "No usable credentials — sign in", like any blank file
(`loginEnded` is not read). A file holding another token by then was written
by a login since, and is left alone. A file that cannot be replaced keeps
saying signed in: the process that got the refusal remembers the token in
memory, posts it no more, and its row says the sign-in expired and
`.credentials.json` could not be updated. Only then does the core not know,
and may still send a helper to the account, until a restart
posts the token once more.

Signed in means a refresh token that is not blank, not past its
`refreshTokenExpiresAt` (`oauth::signed_in`): the panel's row and the choice of
an account for a helper (`agents/spawn/account.rs`
`signed_in`) both go by it, and `scripts/lib.ps1` `Test-AccountSignedIn` by
the same rule. On `invalid_grant` the CLI blanks its tokens, and Luna its
own refused ones (above), so that file reads as signed out, offers Sign in,
and no refresh is posted with it. A Codex
`auth.json` is signed in by the same measure: both of its ChatGPT tokens there
and not blank (`codex::limits::chatgpt_login`). The exception is
`auth_mode: "chatgptAuthTokens"`, tokens a host application gives Codex, with
an empty refresh token Codex never uses: there a non-blank access token is the
login. Codex 0.169.0 keeps such tokens in memory and writes no `auth.json` for
them, but its loader would take one, so Luna reads one the same way.

Codex is left alone: its token lives 10 days, it refreshes itself, and the
server rejects a reused refresh token, so a refresh beside a live Codex would
sign it out.

## Trust

A ticked Claude Code trust box writes `hasTrustDialogAccepted` to the
account's `.claude.json` before spawn, under the name the CLI looks for: a
link's target, the drive letter as the chat's folder has it. Claude Code requires this consent in
advance when starting with `--worktree`.

`claude_trusted_folders` lists the folders an account has marked, read as a
write reads the file: one that will not read is an error, not an empty list.
Beside each it says what an interactive Claude Code does there without that mark
(`without`): trusts the folder `through` another one, `asks`, or `unknown`; or
that it goes by no mark under that name (`unused`). `claude_folder_trusted`
answers the same for the folder of a new chat. Both follow
[the CLI's own rule](../cli-compatibility.md#when-claude-code-asks-about-trust)
in `claude/trust/rule.rs`, which is not Codex's. `unknown` stands wherever Luna
is not sure, since a person told that Claude Code will ask relies on it: another
spelling of a marked folder, a worktree git has not registered as Luna reads it
or whose repository was made with `--separate-git-dir`, a mark on a link to a
repository that may have worktrees, a short name of Windows's (`PROGRA~1`), a
folder that is gone, a network share or drive, every folder where the account
has a `.config.json` or Luna's environment `CLAUDE_CODE_SANDBOXED`
(`beyond_marks`), and what 3 seconds did not suffice for (`in_time`; a look that hangs goes on in its own thread, at most 16
of them).

A chat on This PC that asks for one account by name gets the marked names alone
(`trusted_names`, `mcp/settings.rs`), with nothing on them looked at, and none
of an account that is closed to agents.

`claude_untrust_folder` takes the mark off one of those names, matched word for
word, under the locks of every other write there (`claude/config.rs` `edit`),
leaves the rest of the entry, and answers whether there was a mark.

Luna supplies Codex trust for one run via
`-c projects={"<project>"={trust_level="trusted"}}` (`trust_override`).
Background helpers use the Git checkout root or, for verified linked
worktrees, the main repository. Outside Git the helper uses its own
folder. The same override applies under `codexTrustedRoots` (Settings →
Trusted folders) or for a chat whose approved directory
still matches at launch. Luna saves the chat's grant with the chat and
leaves `config.toml` to Codex and the account owner.

A Codex chat stopped on "Hooks need review" is an `ask` (`agents/ask.rs`
`codex_list_on`), the person's to answer: Luna never passes
`--dangerously-bypass-hook-trust`.

## What a start passes instead of writing

What a CLI needs inside Luna never goes into an account's files. Each start
passes it, and `Item`s in `applied.rs` name it for the goldens (`golden.rs`
`assert_shown`):

- Claude Code chat or login: `tui: "fullscreen"` in the `--settings` file or inline
  JSON (`claude_settings`), and `CLAUDE_CODE_NO_FLICKER=1`
  (`claude/launch.rs` `FULLSCREEN`, `NO_FLICKER_ENV`). A chat also gets
  `--system-prompt-snapshot off` (`FRESH_PROMPT`) so resumed chats use the
  launch's current instructions. Its copy-on-select is read
  from the global config (`.claude.json`) only, which no start can reach: written
  there, as the person chose (below). On Windows a chat is also given Luna's
  theme, from a file Luna keeps in the account (below).
- Codex chat: `-c check_for_update_on_startup=false`, `-c tui.notifications=false`
  (`codex/launch.rs` `NO_UPDATE_CHECK`, `TUI_NOTIFICATIONS`), and its
  copy-on-select as Settings has it: `-c tui.copy_on_select="never"` for off,
  `"always"` for on, nothing for "as the account has it"
  (`copy_on_select_override`). `--no-daemon` keeps the chat in its own
  process, and `-c tui.terminal_title=["thread-id"]` lets the core track the
  active thread through the terminal title. With the listener and curl
  8.3 or later available, `codex/hooks.rs` `start_args` adds Luna's status hooks and
  their trust hashes through `-c hooks.<event>` and `-c hooks.state`.
  The URL goes in `LUNA_HOOK_URL`.
- Codex helper: `background/command.rs` passes
  `-c check_for_update_on_startup=false` to `codex app-server`.
- Codex on Windows: chats and helpers in `read-only` or `workspace-write`,
  or with no sandbox passed, get `windows.sandbox="unelevated"`
  when their account config leaves `windows.sandbox` unset
  (`codex/launch.rs` `codex_windows_sandbox`). Chats use the file mirror
  (`codex/config.rs` `windows_sandbox_set`). Helpers take the user layer
  from the app-server (`codex/snapshot.rs` `own_windows_sandbox`).

### Copy-on-select, the one setting written

One Settings choice, `copyOnSelect` (`off`, the default, `on`, or `account`,
left as the account has it), covers both CLIs. Codex takes it at every start
(above). Claude Code reads `copyOnSelect` only as
`getGlobalConfig().copyOnSelect ?? true` (`docs/cli-compatibility.md`), so for
it the choice is written into `.claude.json` by
`claude/config.rs` `copy_on_select_before_chat`, called by
`pty::ensure_claude_session` once nothing of Luna's can refuse the start, and
only when a new process is built (attaching to a running chat writes nothing).
That is before the CLI's binary is found and its process made, so a start that
fails after it may leave the key changed:

- Written only where it differs: `off` over anything but `false`, absent
  included; `on` over anything but `true` or absent, which the CLI reads as on.
  A file already right is not touched. A write changes no other key's value,
  but serializes the whole file again: pretty-printed with two-space indents,
  as the CLI writes it, its keys in their order (`preserve_order`).
- Through `edit`, which the trust mark takes too, within 5 seconds all told
  (rather than a model ask's whole `ASK_WAIT`): the account's
  `rewriting_claude_config` lock, `editing_within`, and Claude Code's own
  `.claude.json.lock` (`oauth::take_within`), the read inside all three. A
  CLI's lock is taken over by proper-lockfile's own rule: a lock folder whose
  time is more than 10 s old (the CLI's holder renews it every 5 s) is
  removed and made again, with the race that rule has between the look and
  the removal. Luna holds it for one read, write and rename only, and does
  not renew it. The read takes a plain file up to 32 MiB
  (`boundary::read_settings_file`, never a FIFO waited on). Whether
  `.claude.json` is a link or junction is looked at before the read, and one
  is not written through; a link put there after that look is not caught, a
  race only someone who can already write the account folder can run (the
  threat model's precondition). The new file is a temp file of a new name
  beside it (`create_new`, which follows no link; on Unix made 0600 and given
  the old file's mode before anything is written), renamed over it, and
  removed on any failure. A malformed file, a link, a lock not had in time, a
  Luna settings.json that does not read or a refused rename write nothing;
  the chat starts all the same and the log says why.
- No `.claude.json` (an account the CLI has not started on yet): nothing made;
  the CLI makes it with its own defaults, and the next chat's start writes the
  key. A trust mark, which the person asked for in the dialog, does create one.
- Chats only: a sign-in is left alone (no chat, and as a rule before the file
  exists), and helpers and model asks have no screen.
- The start's `copy-on-select` item (`UserAction`, applied.rs) says what
  was done: written, as it was already, no file, or not written and why (a
  Codex chat's says its `-c`). The log (`claude-config`) has each write and
  each failure.

### `themes/luna.json`, Luna's light or dark on Windows

A ConPTY keeps Claude Code's question about the background to itself, so `auto`
is dark on This PC under Windows. The CLI does follow a custom theme's file while it
runs (`docs/cli-compatibility.md`), so `claude/theme.rs` keeps one:
`{"name":"Luna","base":"light"|"dark","overrides":{}}`.

- The window says what it shows (`follow_theme`, `{ dark }`, on the Send lane)
  as a core comes up and at each change of light and dark. The files are written
  on threads of their own, one an account, not on the keystrokes'. A window
  hidden in the tray hears the system's change as an open one does.
- `before_chat`, before the chat's settings file is written: where the
  account's own `theme` is `auto` or exactly `custom:luna` (`settings.json`, else
  `.claude.json`) and no project's or managed file says another, the file is
  made right and `--settings` names `custom:luna`. Enter in the CLI's `/theme`
  list, which opens on Luna's theme in a chat given it, writes that name into
  the account (2.1.358). Any other theme: nothing written, nothing named. The same
  holds off Windows, in an environment, for a sign-in and for a helper without a
  terminal.
- A change rewrites the files of the accounts whose chats were given the
  theme, while one of their CLIs runs and the theme is still one of the two.
  Whoever writes looks again at what the window shows afterwards, so a start and
  a change at once end right.
- A write Windows refuses (another program holds the file) is tried again after
  50 ms, and is done where another writer has made the file right meanwhile. A
  change still refused, or one that finds the account's settings unreadable,
  is tried again after 0.25, 1, 3 and 10 s, then given up with a line in the
  log.
- Written through held folders (`held.rs`): `themes` and the file are opened as
  themselves, a link or junction refused, and a temp file is renamed over
  the old one. A file that is not one of Luna's two contents is the person's:
  left alone, and nothing is named.
- A failure holds nothing up: the chat starts without the theme, and its
  `claude.theme` item and the log (`claude-theme`) say why. So it does where the
  account's folder has not answered within 2 s, or a settings file it goes by
  cannot be read. A core not yet told names the theme and writes the file once it
  is told, which the CLI takes up.
- The file is never removed, by a change of the account's theme or by the
  uninstaller: a chat still running may be drawn by it, and it says nothing
  to a chat that does not name it. An account left at `custom:luna` keeps the
  light or dark the file last had.

Luna 0.19 wrote such keys into accounts from its Recommendations window and
noted trust writes in `<data>/applied-ledger.json`. 0.20 removes the ledger
file at the window's start (`applied::drop_0_19_ledger`) and leaves what was
written into accounts where it is: an account's files are not Luna's to clean.
The settings keys `codexHooksUnasked`, `codexHooksUnaskedIn` and
`recommendationsDismissed` are passed over when `settings.json` is read and gone
at its next write.

## Shared settings (`account_settings/sync.rs`)

A parent account per CLI; its settings file is copied onto the others (now,
or once at each core start). Claude Code's `settings.json` goes as it is written.
Codex's `config.toml` keeps the receiving account's own `projects` (its
trusted folders) and `hooks.state` (the hooks it trusted), and the merged
file is parsed before it is written. Its other hooks in that file give way to
the parent's; `hooks.json` is not touched. The Library's hooks stay out of the
copy and in the receiving account (`hook_files::without` and `with_kept`), in
an environment as on This PC. Logins stay each account's own. What the
question says of this is the window's `account_copy.rs`, which the copy's tests
hold to what a copy does. A blank Codex parent is valid. A sync waits for
processes only, not retained helpers.

## Account settings editor (`account_settings/editor.rs`)

The native window commands identify an account by provider, name, and the
folder identity from `account_identity`. Reads and writes go through a held
account directory. A missing file opens as an empty JSON object or TOML
document with a null revision. An existing file's revision covers its bytes,
filesystem identity, and access metadata. Check reports syntax problems by
line and column. Format changes JSON layout while retaining its tokens
and adjusts TOML spacing with comments intact. Format refuses dotted TOML
keys because rendering could change their order. The format writer enforces
the 4 MiB output cap as it writes.

Save checks the revision before preparing the replacement and again just
before the atomic rename. A conflict returns the observed revision for
Overwrite. The force flag permits invalid syntax with the same revision
checks. Read and successful Save report whether the account is the child of a
readable parent, whose file the next sync puts in its place, even when both
are the same now or sync on start is off. The
preview requires an ordinary parent settings file. Codex sync refuses
an invalid child because it cannot recover the trust tables. Claude Code
sync copies the parent over an invalid child.

The window handles Read, Check, and Format. Save passes a bounded draft to
the core, which takes the account-use hold before the settings lock for
both providers. A running CLI keeps its account. New starts wait out the
save. On Unix the replacement keeps owner, group, and ordinary permission
bits. The editor refuses an extended ACL or other access attributes it
cannot preserve. It stages the replacement in a held private directory,
syncs both directories after the rename, and reports a durability warning
separately from a failed replacement. On Windows inherited-only DACLs
continue to inherit. A later save sweeps this editor's five-minute-old
temporary files.

### An account's hooks (`account_settings/editor/hooks.rs`)

The window shows and changes them in [Library](library.md#the-window).

`account_hooks` lists the hooks in the account's own files, read through the
same held folder: `settings.json`, or `config.toml` and `hooks.json`. It is
bounded (`MAX_HOOKS`, `MAX_TEXT`, and a total), says when it was cut, and
reports each file that cannot be read apart from the other. A `config.toml`
that is not TOML is marked besides (`stops_cli`), since Codex exits on it and so
runs none of the hooks in `hooks.json` either. A file with more
than 100,000 brackets and separators is refused before it is parsed, for a
listing and a change alike, since its tree would take many times its size. The
sync warning, in Edit settings too, does not parse such a file of the account
or its parent either, and says that a sync can replace it. A
row is built only while there is room for it, and what its group gives it is
formatted once. A field that is a list is told by its values, not as the file
lays it out. What a listing does not say whole, such as a field that is a table
or a value it cuts, is told apart by a digest (`Hook::others`), so that the
window never takes two different hooks for one. The hooks Luna
adds to a session travel in the launch and are in none of these files.

`change_account_hook` adds, edits or removes one hook under the writer path of
Save: the account idle, the settings lock, the revision the person saw, the
atomic replacement. The changed text is made by `hooks/text.rs`, which reads
JSON and TOML with the position of every part and replaces only the bytes of
the hook. A TOML hook is a run of tables with headers or an inline value, and
new ones follow the form that is there. The result is parsed again and
compared with the same change made on the content alone. If anything else
differs, or the file repeats a key around the hook, nothing is written. TOML
comments are compared too: a removal may take those within the hook, an edit
none. An event's list with other comments in it stays as an empty list.
Rendering the file from a parsed tree would not do: it loses JSON's layout,
number spelling and repeated keys, and toml_edit normalizes CRLF.

`hooks/script.rs` reads the script a command names, without a shell. A path
counts only as the program itself or as the file handed to a known
interpreter after options that take no value. Anything a shell might expand,
or take for an escape or a doubled quote, ends the reading with no verdict. A
share is never looked at, nor on Windows a path through a link or on anything
but a local fixed disk (`desktop::volume::local_drive`), since each could
connect to a host with the user's credentials. On Unix nothing tells a network
mount from the path, so the time limit alone covers it. Lookups run on threads of their own, 16 at once at most, and the
listing waits one second for all of them.

For Codex the list compares each hook with the account's `hooks.state` using
the hash of `codex/project_hooks.rs`, by file, event label and place. A hook
that Luna's own grants leave to the person always needs a review (`is_unsure`,
the question `for_roots` asks too). That is one with a field Luna does not know,
on the handler or its group: Codex leaves such a field out of the hash, so an
approval that fits says nothing of it. It is also one whose tool `input` has a
number with a fraction, an exponent or more than 64 bits, or a negative zero.
Codex hashes the digits as `hooks.json` spells them and Luna does not see them,
so the approval of `1.5` would pass for one of `1.50`. A group or handler
written as a list needs a review as well (`review_unread`), since Codex runs it
and Luna does not read it. The hooks of a file that Codex drops
whole (`not_loaded`, by the same types that read project hooks) get no verdict,
and neither do any while the feature is off. Nothing here writes `hooks.state`.

Since that state goes by place, a removal or a move hands it to other hooks.
A command too long to be told whole keeps its start, its end and its script's
name (`account_hooks.rs` `shortened`, which the window uses too).
`account_hook_effects` makes the change in memory, pairs each hook's old place
with its new one, and reports those whose "off" or approval changes, "off"
first, and the changed hook itself where Codex already trusts it. The window
names all of them in a list that scrolls, and asks before it saves. A change
with an effect on more than `MAX_EFFECTS` hooks is refused. A hook whose
matcher is past what is hashed is still reported by its "off". `change_account_hook` works them out
again under the lock and answers as with a changed file if they are not the
ones the person was told.

## Writing CLI files

- Every change goes under `editing()`, a file lock shared by window and core,
  taken before the first file is read; it fails closed (no lock, no write).
  Settings editor saves, `sync`, trust writes and copy-on-select take it.
- `.claude.json` is rewritten by the CLI. Luna's writes into it (the trust
  mark and copy-on-select: `claude/trust.rs`, `claude/config.rs`) take Claude
  Code's own lock on it, `.claude.json.lock` (2.1.330 saves its config under
  that lock, reading the file afresh inside it), so a CLI saving through that
  path keeps Luna's change; and the account's `rewriting_claude_config`, which
  a model ask holds while its CLI runs (`claude/models.rs`). Nothing holds back
  a CLI that writes the file another way.
- A Codex `config.toml` is rewritten by the CLI, so sync and trust writes take
  the account's hold (`account_use::hold`), which new starts wait out and
  which refuses an account a process runs on: a sync reports such an account
  as failed, and a trust mark falls back to the override above. An account
  counts as `Running` until its process has exited, not until it leaves the
  session map. The editor also takes the account-use hold for both
  providers because their running CLIs can update their own settings.
- `settings.json` and `.claude.json` caught half-written or held open are read
  again; one that still will not parse is an error, never an empty object
  written back. `config.rs` does the same for TOML.
- An atomic rename keeps a file whole; it does not serialize concurrent updates,
  and a CLI running outside Luna is not excluded, which the UI says.

## Failure modes

| Failure | Behavior |
| --- | --- |
| Usage endpoint 429 | growing cool-off, shared by both providers |
| Usage endpoint 403 | the credentials are held 30 minutes and the figures shown as old; one warning |
| Refresh token rejected (400/401 `invalid_grant`) | account shown signed out |
| Refresh token blanked by the CLI | account shown signed out; no refresh sent |
| Token endpoint answers anything else | "token refresh failed"; retried after 5 minutes |
| File unparseable | error shown; the editor requires explicit force to save invalid text |
| CLI outside Luna writes concurrently | can race; documented in the row |

## Luna settings in Docker

The [guest launch transaction](docker-environments.md#discovery-and-seeded-starts)
and later control updates share an allowlist. This PC supplies the blocked
agent accounts, helper limit, delegate compaction setting, copy-on-select
preference, the waiting texts and library reach and audience choices. A guest
refuses the whole document over a member it does not know, its start included,
so the waiting texts go only to a core installed by a Luna that has them
([capabilities](docker-environments.md#session-environment-facts)), as must
any member added later. Claude Code and Codex
continue to consume these through their existing launch paths.

Account roots, Codex trust, account health, library source and per-folder
paths remain local. The delivery report counts skipped host paths without
naming them. The guest resolves its own volume paths and disables
keep-awake. Parent selection and Copy at every start are local to each
core. A missing Luna settings file uses defaults. A malformed or
unreadable file fails the transaction.

Accounts on any connected target can paste from another account of the
same provider. This PC and an environment can each be the source or
destination. The window captures both attachments and account folder
identities. The Call-lane paste command first returns a bounded key inventory
and an opaque revision. The window classifies the preview locally. The source
reads only the selected values for transfer and checks its revision again.

The window parses the fetched payload locally and holds the exact text
while it shows the final review. It asks the destination only for the checked
keys at the preview revision, and displays the current values under the same
policy as the new ones. The destination receives the selected bytes
only with the confirmed write. It independently checks the selected
paths, inbound secret policy, platform and destination revision, then
uses the checked editor under the settings lock. Codex also takes the
usage hold. Both providers refuse writes when a guest helper exit remains
unconfirmed. Guest startup parent sync takes maintenance admission.

The preview includes unknown keys, omits empty source tables and lists
nested entries by path. Arrays are replaced as a unit. Paste keeps
destination-only entries and refuses changes that would drop table entries
or remove any destination TOML comment. The writer compares the parsed
comment multiset before and after the merge and identifies a responsible key
if it would lose a comment. The inventory is capped and marks oversized values
unavailable by row.

The window shows a whole value or hides it. Credential-like key names are
hidden and unavailable in every direction. Environment variables start hidden.
For a guest copy onto This PC, the exact reviewed key and value are shown before
writing. The exception is a fixed list of scalar environment credentials that
stay hidden. Other suspected secrets must be copied by hand. The review escapes
invisible Unicode and shows an ASCII spelling for values that may run code and
contain non-ASCII characters. In other directions, a suspected secret value
starts unchecked, stays hidden after
selection, and retains its risk warning. Sign-ins, Codex trusted projects,
hook trust and MCP definitions stay on their accounts. Payloads stay out of
logs and editor drafts.

On the first successful environment sign-in, Luna offers to paste if the
account still has no settings. A private marker lives beside the account
files and follows the account if renamed. Old template bookkeeping has
no reader or writer. Existing account settings from earlier deliveries
are ordinary local settings.

Shared blocked-account
and library reach keys select the same provider and name everywhere.
Guest deletion leaves these selectors unchanged. A rename checks
`account_selectors` on This PC. If agent blocks or named Library rules
include or exclude either key, Accounts lists both sets of rules and
matching targets. It includes busy and archived registrations in the
unchecked list. A destination-only rule requires consent to rename.
Only rules on the old key can move. The revision covers the two provider-qualified names, agent
blocks and Library settings. The native settings writer rechecks it
under the write lock. Neither choice moves an account folder on any
other target.

On This PC the selector decision belongs to the existing rollback
transaction in `rename_account_held`. Before a guest rename the window
reads the revision again over the original native link, including the
case where neither name had rules. A change refuses the rename. The
guest answers an explicit refusal only if the original folder still
has the checked identity. A lost or ambiguous reply leaves a dismissible
workspace warning even if the panel is gone. Only after a successful reply does
a confirmed move call `move_account_selectors` on the captured native
link. This second write cannot change any account path, parent or
ledger. If it fails, local chats still follow the completed rename
and a notice asks the user to check the shared settings.
