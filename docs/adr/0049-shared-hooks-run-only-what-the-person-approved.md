# ADR-0049: A shared hook runs only what the person approved in the window

- **Status:** Accepted
- **Date:** 2026-12-23, amended 2026-12-24 ([below](#amendments))

## Context

A hook is a command that a CLI runs on every matching event without asking.
Each account has its own, edited one at a time in **Accounts → Hooks**. A guard
shared by three accounts is wired three times, nothing keeps its script, and an
environment, where paths differ, cannot use the same wiring
([#244](https://github.com/nrubinmosin/luna/issues/244)).

Settled before this: the Library's hooks tab shows those of every account,
equal hooks are one entry edited per account, and an item has ticks for
accounts and places. The Library's rules for text do not carry over: a pass
lays out whatever the Library folder holds, and any session of this user can
write there. A hook would then run a command nobody agreed to.

What the CLIs do, seen by running Claude Code 2.1.356 and Codex 0.179.0 on
Windows with throwaway accounts and a mock model:

| | Claude Code | Codex |
| --- | --- | --- |
| The account's hooks | `settings.json` | `config.toml` and `hooks.json` |
| How a command runs | with `args`, without a shell | as one line in the session's shell; in PowerShell a quoted program needs `&` before it |
| The script ends with exit code 2 | blocks (2.1.325 too) | blocks; before 0.179.0 PowerShell may turn 2 into 1, and the action goes on (0.169.0), unless the line ends in `; exit $LASTEXITCODE` |
| A change under a running session | taken up by the next turn | taken up at the next start, or when an approval in `/hooks` reloads the config (source) |
| The CLI saves its own setting after someone else edited the file | reads the file again: the edit stays | the same |
| The interpreter is missing | the action goes on, with a notice | the action goes on; `codex exec` says nothing |

In both, all matching hooks start together, so their order decides nothing.

Codex runs a hook only once the person has approved it. It keeps the approval,
and whether the hook is switched off, under the file, the event and the hook's
**place**: the number of its group and its number in the group. The approval is
a hash of the event, the matcher and the handler's fields. So:

- Other bytes in the script leave it `trusted`; another path asks again.
- Taking out the first of two hooks in a group, or of two groups, makes Codex
  ask again about the next. An empty group left behind prevents that for
  groups.
- A hook put where a switched-off one stood is off from the start.
- A `-c hooks.state` entry with the hash of a hook in the account's file makes
  Codex run that hook in that process, and no other. It adds to the account's
  own entry field by field: `enabled = false` there still keeps the hook off.
  The file is named by its resolved path, however `CODEX_HOME` is spelled, and
  nothing is written to the account. Seen on 0.169.0, 0.179.0 and 0.180.0, in
  both files.

Both have the events `PreToolUse`, `PostToolUse`, `PermissionRequest`,
`UserPromptSubmit`, `SessionStart`, `SessionEnd`, `SubagentStart`,
`SubagentStop`, `PreCompact`, `PostCompact`, `Stop` and `Interrupt`, and the
handler fields `command`, `timeout` (seconds), `statusMessage`, `async` and
`onFailure`. Codex holds `SessionEnd` and `Interrupt` to 3 s, and ignores the
matcher of `UserPromptSubmit`, `Stop` and `Interrupt` (source).

## Decision

A Library hook is an event, a matcher, a timeout, an interpreter and one
script. **What runs is a version the person approved in the window, never what
the Library folder happens to hold.** Luna keeps each approved version in a
folder named by its digest, and writes one entry naming that path into each
chosen account.

### 1. Only the person adds or changes one, in the window

*Options: the person; sessions through Review; environments too.* The person
fills in a form and pastes the script or picks its file; an agent leaves a
script in its project and says so. Review, with its **Accept all**, is made for
text that is skimmed, and could take hooks later. `luna_library_propose`
refuses them.

**Nothing comes from an environment**: a hook accepted from there would run on
This PC, outside the container that holds its author. A return that names
`hooks/…` is refused, as unknown kinds are now (`exchange.rs` `item`), so
**Accept all** never sees one. **Share…** (6) reads only hooks and scripts of
This PC.

### 2. What the person sees, and what the yes covers

In this order: one sentence (which accounts, what event, the matcher as it is
written, which places, "without asking", and for each place whether Codex asks
in sessions Luna starts there), saying where Codex ignores the matcher; the
exact command for each CLI; the whole script. For each fact that differs from
the approved version (the event, the matcher, the timeout, the interpreter with
its path, each command) the old one stands beside the new, and in the script
the lines that went and came are marked. What no line shows, other line endings
or a final line break, is said in words. In all three, lines wrap, invisible
characters are escaped and long runs of spaces, tabs and blank lines are
counted, applied to a script line by line. The lines of a script have numbers,
and what a long one goes on with has none. **Let it run** opens at the script's
end, which the keyboard reaches too, by the rule of
[ADR-0050](0050-a-chat-gives-nothing-without-a-click.md). The script is UTF-8 text of at most
64 KiB.

Every account that gets the hook by the yes is named, one that is away
included, as the core gives them with the view. The window sends back what it
showed, and **the core refuses the yes where it would now do something else**
in any of them. A deletion is asked and held to the same way.

The core reads the script once, and shows, hashes and saves those bytes. **The
yes names all that decides the command**, and Luna writes no command that the
view did not show:

- the version's digest: SHA-256 over a canonical JSON record with a format
  version, the event, matcher, timeout, interpreter, Luna's flags, script name
  and script bytes;
- on This PC, the interpreter's full path.

Accounts and places are not in it: each tick is a click of its own. **New
accounts** and environments start unticked.

| What changes | What happens |
| --- | --- |
| Any of these in the window, or Luna's flags in a later release | the same view again, then every ticked account; until then the approved version goes on |
| `<library>/hooks/<name>/`, by an editor, a session or a `git pull` | the approved version goes on; the page says "Changed in the library folder", with **Look** and **Put back** |
| That folder is deleted | the same, with **Put back** and **Delete** |
| A new folder there | listed as not approved; it runs nowhere |

The yes covers this one file. The interpreter's own bytes, what the script
calls or loads, and variables that steer an interpreter (`BASH_ENV`,
`NODE_OPTIONS`) are outside it. The view says so above the script.

### 3. Where the script lies

`<data>/library-hooks/<digest>/` holds the script and its `hook.json`;
`<data>/library-hooks/index.json` holds the approvals, the ticks and what was
written into each account. *From the Library folder an unread edit would run.
In the account folder every account needs a copy. At one fixed path an approval
in Codex would carry over to new bytes.*

- The folder is private to this user. A pass checks each version in use. An
  extra file is taken away, and one that does not go leaves the entry, while
  Codex gets no grant; other bytes are written again from the Library
  folder if that still holds the approved version. If not, the entries come out
  and the page asks for a new yes.
- **An entry comes out only on proof**: its files are read and are not those
  approved, or the Claude Code on record is too old for it. A read that fails,
  or a program not found just now, leaves it. *A scanner that holds a file for a
  moment must not take a guard out.* The log names each one that comes out, the
  account and why.
- **A version goes 90 days after it was last in an account's file**, unless a
  hook has it approved, an account's record or its hook files name it, whoever
  wrote that, or a session that Luna runs has been on one of its accounts since
  before then. The files are those of every account under the accounts' folder
  and under each such folder before it where Luna wrote; if one cannot be read,
  the version stays. *At once would break a session started outside Luna, which
  may still hold the path; never would let them pile up.*

**The command.** Luna builds it from an interpreter (`bash`, `sh`, `pwsh`,
`powershell`, `python`, `node`), its own flags and the script's path. Only
PowerShell gets flags: `-NoProfile -NonInteractive -ExecutionPolicy Bypass
-File`.

- **Claude Code** gets `command` and `args`. `args` came with 2.1.139 and was
  seen to work on 2.1.325, the oldest that Luna starts (`cli.rs` `launch_in`).
  Without such a version on record Luna writes no entry: one that ignored
  `args` would start the interpreter alone, with the event as its program.
- **Codex** gets one line, both paths in double quotes with forward slashes.
  For PowerShell it starts with `&` and ends with `; exit $LASTEXITCODE`, so
  that exit code 2 blocks in every version. Luna looks for the shell as Codex
  does. Where Codex would find no PowerShell on Windows and take `cmd`, which
  cannot read that line, Luna writes no entry and the row says "Does not run in
  Codex: no PowerShell found".
- **Script names** are up to 64 of `A-Z a-z 0-9 . _ -`, start with a letter or
  digit, do not end in a dot, and are neither `hook.json` nor a Windows device
  name, in any case. For PowerShell they end in `.ps1`: any other makes it end
  with an error of its own, which refuses nothing.
- **Full paths** of both are refused, for both CLIs, if they have `"`, a
  control character or anything that `plain` in `hooks/script.rs` refuses (`$`,
  `%`, `` ` ``, `!`, curly quotes and others), which itself lets `"` through.

**The interpreter.** On This PC Luna looks for it in the absolute folders of
`PATH`, those under `WindowsApps` last, since Windows keeps a `python` there
that only opens the Store. On Windows `bash` is Git's, found from `git.exe` as
Claude Code finds it: Git does not put it on `PATH`, and `System32\bash.exe` is
WSL's. With none found, no entry is written and the page says so.

The path in the yes is used while its file is there, links left as they are.
*Following a moved interpreter unasked would run a program nobody saw.* Once it
is gone, the page says under **N to fix** "node is no longer at …, found at ….
This hook runs nothing until you approve", with the same view one click away.
The entry stays: it runs nothing either way. An update in place or behind a
link, as most installers and Homebrew make, asks nothing. One that puts the
version in the path and deletes the old one asks after each update, once for
all accounts.

### 4. The entry in the account's file

*Options: start arguments of each session; a plugin; the account's file.* The
file, as #244 asks. With the others, less work as they are, a guard would be
missing without a word from every session started outside Luna.

**A group of its own.** Luna's handler is alone in its group, added after the
event's last one and changed in place. In Codex it goes to the file the editor
would pick. Taking it out removes the group, or in a Codex file with groups
behind it leaves the group empty. An empty group is not used again: the next
hook would inherit its switch, and the editor's `effects` expects additions
last.

**Known by what was written.** The index has, per account, the file, event,
matcher and handler last written, and before a write also the next one, so a
crash between the two leaves no doubt. An entry is Luna's only if it is found
once with just those values; the layout may differ, since Claude Code lays the
whole file out anew when it saves. *The path alone is not enough: a copy under
another matcher names it too. A marker field risks the file, which Claude Code
can leave out whole for a value its schema rejects.* Anything else is a
conflict: Luna leaves the file alone and shows it under **N to fix**, with

- **Put back**, which adds Luna's entry and lists any handler that still names
  the script, with **Remove**, since both would run;
- **Keep as its own**, which clears the tick.

A deleted entry is a conflict too; a session that makes one could switch all
hooks off as well. If the person added a handler to Luna's group, taking Luna's
out first says what Codex will do to the other, as the editor does. So does
putting another approved version in its place: it waits, and the person applies
it from the row with the effects named. **Until then the version before runs
on**, and Luna goes on granting it in Codex. *It had its yes too, and granting
only the newest would leave the session without either.*

**Copies between accounts.** Shared settings and **Paste from…** leave out
Luna's entries and keep the target's own. **Accounts → Hooks** marks an entry
**From the Library** and leads to its page.

**Codex's trust.** *Options: the person reviews each version again in Codex;
Luna writes the approval into the account; Luna grants it per run.* **Per
run**, as `trustCodexHooks` does for project hooks (`codex/project_hooks.rs`):
the yes in Luna serves for each Codex process Luna starts, chat or helper. Luna
writes no `hooks.state` in the account.

After the Library's pass (chats plan their grants before it today,
`pty/start.rs`) Luna reads the account's file anew and adds a hook to the
process's one `-c hooks.state` table only if

- it is still ticked for this account, and its entry is found once, just as
  written, and is what the yes covers, the interpreter's path included, or what
  the yes before it covered while the newer version waits to be written;
- the script it names, read without following links, still gives its digest;
- Codex loads the file, by both `read_events` and `not_loaded`, since one
  malformed hook drops them all;
- hooks are on in the account, this one is not switched off, and
  `trustCodexHooks` is on.

The grant is the entry's key and the hash of its declaration. A neighbor has
another key, and an entry changed after the check another hash, so it covers
neither. A script changed after the check is left to R3. An interpreter that a
confined session can write, such as a project's venv, would run what it put
there outside the sandbox, without Codex's first review; the view shows the
path.

**Nothing is pinned.** Each start, resume and helper turn grants what is ticked
and written now, or nothing. The project pin is made as if there were no
Library hooks, and only project grants fix the resume folder
(`tui.resume_cwd`).

- **Room.** Library hooks go first into the 8192 bytes that project grants have
  now, about 50 hooks, since the person chose them for every session of the
  account. Luna's status hooks stay outside that limit. A Library hook that
  does not fit says so in its row. A project hook that no longer fits is
  reported as it is today.
- **The switch**, one per place. Off, Codex asks about Library hooks there too,
  under Settings roots as well. Its label and description name Library hooks,
  which do not change without review; turning it on covers those approved
  before.
- **Not granted** means that a chat shows Codex's review and a helper runs
  without the hook and names it in its result, as with `skippedProjectHooks`.
- **Outside Luna**, a `codex` that a session starts itself included, Codex asks
  once per version, account and place.

Issue #244 has a laid-out hook wait for the person's review in Codex; by the
operator's decision it does not in sessions Luna starts. It is not silent: the
view and the tick of a Codex account say it, and "What Luna applied" lists the
hooks of each start. The row of a Codex account says one of "Runs in sessions
Luna starts; elsewhere Codex asks (type `/hooks`)", "Off in Codex", "Codex does
not load this file" or "Codex asks", with the reason.

### 5. When it is written

*Options: wait until no CLI runs on the account, as
[ADR-0038](0038-edit-cli-account-settings-in-luna.md) has it; at once.*

**What the person clicks is written at once; this amends ADR-0038's Save rule
for Library hooks.** A hook that blocks every command must stop now, and an
account with chats all day may never be free to receive a guard. A wait
protects against little: both CLIs read the file again before they save, so a
change is lost only if both save within the same moment. If the CLI's is lost,
a setting is made again; if Luna's is, the next pass shows a conflict.

What Luna adds or changes without a click (for an account or environment that
is back) is what was approved and ticked, and waits for a free account. Taking
out never waits.

The dialog names the accounts where sessions run: Claude Code's follow at their next turn,
Codex's keep the old version until they start again. One that reloads its
config before that asks about the new version, which its grant does not cover.

### 6. Beside the hooks an account has itself

**Share…** on an own hook opens the form filled in from it, with the script
read from its path and the accounts with an equal hook ticked. After the yes
Luna's entry takes the old one's place **in one write per account**; where the
old one shares a group, it goes and Luna's group is added at the end. What is
replaced is the hook as it was when the person shared it, by its event, matcher
and content, whatever they then change in the form. If it changed since, the yes
is refused. Another hook of the account with that script stays, and the view
says that both run. That is
refused where Codex would change its mind about another hook. Share is offered
for a command that is one interpreter from the list and one script by its full
path. **It is refused, naming the field, for any field of the handler or its
group that the form does not hold**: `onFailure`, `commandWindows`, other flags
or arguments, or one Luna does not know. Another account whose equal hook has
such a field or another timeout stays unticked and keeps its own, and the form
says why. Ticking it later replaces the hook under the same rules. The path may
have come from an environment through Paste, so it follows the rules of the
missing-script check (no share, device or link), must be a regular file, and is
read once, up to 64 KiB. The old script file stays.

The first release has no **Stop sharing**: clear the tick and add the hook
under **Accounts → Hooks**.

### 7. Environments

This PC sends each environment, beside the shared settings
(`environments/seed.rs`), a list of the approved hooks ticked for it, at most
64, and then each script it lacks in a transfer of its own. The list goes first
and takes out what it no longer names, so no script can hold back a removal,
and each transfer stays below the 512 KiB limit there. A hook that the list
names in another version keeps its old entry until the new script has arrived
and been checked, so an update leaves no gap. Each hook has an id that it keeps
under every name and version, and the environment files its entries by that. By
name, one hook deleted and another renamed to its name between two lists would
lose or double an entry. An entry whose version another hook of the list has
now goes to that one. Of several copies of one entry all but the first come
out, since nobody there can be asked. Digests and names are checked
again on arrival. An older core is sent neither, by a capability tied to its
build, and the page says "Update dev-box first"; a tick there can be cleared all
the same. Back comes one code from a
fixed list for each hook and account, never text, and the page says that a hook
runs there only while the newest answer has such a code. This PC notes what it
is about to send before it does, so an entry that a lost answer leaves open
stays on the page and in what a deletion names. A core in an environment refuses the
commands that approve or tick a hook, as it does `library_set_runs_on`
(`shared_account_command`).

The agent's user owns everything there. It can read the script, change it and
replace the interpreter, so each environment finds its own interpreter, outside
the yes; the view says "python, as found in dev-box". Its core grants Codex's
trust by the same checks, with the interpreter path it found and wrote, and by
its own switch. That holds against a session that
Codex confines, not against the agent's user, who can change what is checked. A
hook there guards against mistakes, not against the agent, and the place's tick
says so.

The ticks are This PC's, by the environment's id and the account's name there.
The page settles nothing inside an environment beyond the tick: an entry changed
by hand there, or an equal hook of the account's own, is left as it is and shown
with the file it is in and what to do. An account renamed inside starts unticked
under its new name, and the entry it brought along is taken out, or shown where
it cannot be.

### 8. Taking away

- **A tick cleared or a hook deleted:** the entries go at once, in a stopped
  environment before its first session. A deleted hook's folder goes to
  `library-backups`.
- **An account off the list** keeps its entries and they go on running; Luna
  tidies up once it is back. The hook's page and a deletion name it until then.
  For one that never comes back, **Forget it** drops Luna's record of it. **A renamed one** keeps them too, and its ticks
  and index record move with it; outside Luna Codex asks again, since its key
  has the file's path in it.
- **An older Luna** ignores `hooks/` and `library-hooks`. Entries go on as the
  account's own; what it changed is a conflict after the upgrade. The state is
  not in `settings.json`, from which it would drop what it does not know.

## Consequences

- One change reaches every account with one yes. Only Codex outside Luna asks
  again.
- **One yes counts for more**: Codex's review is no second look at a script in
  sessions Luna starts.
- **A guard can be absent**: no interpreter or a broken one (Luna does not run
  it to see), before Codex's review where Codex asks, with all hooks off, or
  for one Codex start if the file changes between Luna's check and Codex's
  reading, which no helper's result names. The action then goes on. The page
  says what it can see; the session does not.
- **Uninstalled**, Luna leaves the entries and `library-hooks`, whatever the
  uninstaller's box says, so the hooks go on running and nothing of
  Luna's is left to change them. The uninstaller asks before it removes
  anything, for entries kept as an account's own too, since those run the same
  scripts. **Cancel** is its default.
- **The yes is Luna's rule, not the system's.** An unconfined process of this
  user can write `settings.json`, the index, or act as the window (R3 in the
  [threat model](../security/threat-model.md)). A confined session can do
  neither, but see 4 on the interpreter.
- **A Claude Code older than 2.1.139, started outside Luna,** would feed the
  event to the bare interpreter, and `bash` runs a `$(…)` in it. The user guide
  warns of it.
- One script serves both CLIs only if it reads both: Codex says `apply_patch`
  where Claude Code says `Edit` or `Write`.

**Left out on purpose:** hooks per role or project folder; `onFailure`, which
needs an answer for a missing interpreter first; `statusMessage`, `async`,
arguments, a second file; handlers that are not commands; a check of the script
at each run.

**Owed with the code:**

- **Tests:** each refusal and each conflict above; a grant for the entry alone,
  and none for an unticked hook, a changed entry or script, another interpreter
  path, a file Codex drops, a switched-off hook or with the switch off; the
  order at the limit; a pin and a resume folder that Library hooks leave alone;
  both formats on both systems' paths; exit code 2 in PowerShell; a moved
  interpreter; removal with a hook behind it; a sync that carries no entry; an
  older core.
- **Threat model:** assets (§2: index and versions); B2, the approval; B3 and
  the `luna_library_propose` row of §5; B5, new rows, and its "only metadata"
  sentence, as Share reads the file; B4, "A project obtains Codex hook trust",
  the end of "A Codex trust grant reaches another project" and the residual
  risk; B5, the guest's switch; B10, list, scripts and refused commands; F4,
  the new private folder; §7.1, uninstalling; R3, confined sessions.
- `library-hooks` in `paths.rs`; a pointer in ADR-0038; the switch's label and
  description; the user guide, where `accounts.md` and `chats.md` say that Luna
  leaves an account's hooks to Codex, `library.md` and `cli-compatibility.md`.

**Not checked:** Claude Code in a terminal (live reload and its own save were
seen in a `stream-json` session, the save as an "always allow" rule); Linux,
macOS and environments; a Codex chat taking up a change after `/hooks`, and the
grant in a chat's terminal (seen in `app-server` and `exec`); live reload on
the oldest versions Luna runs (2.1.325, 0.169.0).

## Amendments

**2026-12-24, what a skill's folder can run.** Section 1 holds for a skill too:
it can carry hooks of its own, or a plugin that has some
([what the CLIs do with them](../cli-compatibility.md#what-a-skills-folder-can-run)).

- **No session adds or changes them**, in `luna_library_propose` or from an
  environment: `hooks` in the front matter of any `SKILL.md` in the folder, and
  the files of a Claude Code plugin (`.claude-plugin` at the folder's top, and
  every JSON file beside it), whatever the case or escapes they are spelled
  with. The session is told to leave them out and tell the operator. In Review
  such an edit can only be rejected.
- **Front matter that cannot be read is refused to a session**, where the edit
  adds or changes it, with a sentence saying how to write it plainly. For the
  person, whose own front matter it may be, Review only warns.
- **What only needs a look is named** above the diff, and **Accept all** leaves
  it for a single **Accept**: `allowed-tools`, `context: fork`, commands that the
  text runs as it loads, tools that Codex may add as an MCP server, a changed
  file that any of these can run, and front matter that cannot be read. Where
  the names do not fit in the window, **Accept** waits until their end has been
  in view.
- **Nothing of it is left out unsaid.** Each is named by itself, the changed
  files past six by their number. An edit with more than 64 others is refused.
  Luna's words, the file's path in quotes and the skill's own words stand apart,
  and a value too long to show says how much more there is. A value of several
  lines stays so, and what would not show in it is spelled out. Where a value is
  cut or spelled out, the diff shows every line of that file. Of a file's commands
  only those count that the edit brings or changes.
- **Only what an edit adds or changes counts.** The text of a skill with hooks
  can still be edited by a session.
- **The person's own hand is free.** What they put into the Library folder or
  write in the window is laid out as before, and the skill's page names it. So
  is what a session with write access to that folder puts there: that is R3 in
  the threat model, as for all of the Library's text.
- **Front matter is read as YAML, and only where it can be read one way.**
  *Options: matching text; a YAML parser's result taken as it is; a parser, and
  a refusal of what two readers may take differently.* The third. Matching text
  took harmless descriptions for hooks and missed an escaped key. A parser alone
  would differ from the CLI's in some corner. So these count as "cannot be read":
  anchors, aliases, tags and `<<`, the same key twice, a line at the margin that
  starts no key, line breaks only some readers know, more than 64 KB or 32
  levels. So does a comment after the value of `hooks`, `allowed-tools`,
  `context` or `dependencies`, though what the value says is named as well. An
  anchor or a tag before the text of any other key is passed over: a description
  may open with `&` or `!`. Text that is no YAML, such as
  `description: Git hooks: a && b` or `description: **Bold** text`, is read
  with its values in quotes, as Claude Code does on its second try; a value there
  that opens with a quote and does not end with it cannot be read. The parser,
  `granit-parser`, was already in the tree and has no unsafe code.
- **A changed file is named only if something can run it.** Not for
  `allowed-tools` with commands such as `git` or `ls`, which start a file of the
  skill only by unusual options. A Markdown file or a picture counts where a
  command names it. So with `Bash(sh *)` a change to `steps.md` is not named,
  though `sh` could be given it.

**2026-12-24, with the core on This PC.** The operator decided that nothing Luna
keeps may pile up without end while what is in use stays: versions are swept
(3). The 90 days count from when a version was last *in* an account, so it is
noted both when it is written in and when it comes out. Counted from the
writing alone, a hook approved four months ago and replaced today would lose
its script under a Codex session that still has it.

Settled while it was built:

- **Share (6)** also takes `python3`, an interpreter by its full path, and any
  of Luna's own flags for PowerShell. The view shows the command that comes
  instead.
- **Luna runs a copy**, with nothing beside it. The view warns of a script that
  names its own folder (`$0`, `BASH_SOURCE`, `__file__` and the like).
- **Which `bash`:** the view shows its full path, and says that it is Git's
  and not WSL's.
- **Events of one CLI** are allowed. The other CLI's accounts get no entry, and
  the row says why.
- **Tool names in Codex** (0.180.0, source): a matcher of names joined by `|`
  is compared name by name. Its shell tool goes by `Bash`, so
  `Bash|PowerShell|Monitor` reaches it by the first. `Edit` and `Write` reach
  `apply_patch`, and the script is told that name. The view says both.
- **An older Claude Code on record** takes the entries out; none on record only
  keeps new ones from being written, so that a gap in Luna's notes removes no
  guard.
- **An entry kept as the account's own** still names Luna's script. Ticking the
  account again asks about it first, since both would run.
- **New accounts:** one made or renamed to a name that has ticks from an
  account deleted outside Luna starts without them.
- **A version is one hook's alone.** A hook whose form and script equal those of
  another is refused, naming that one; so is one that a deleted hook still has
  in an account. *Two hooks would have the same entry there: neither could take
  it out without the other's, and each would keep the other's in place.*
- **A rename moves only the name.** The digest does not hold it, so no yes is
  asked for and nothing changes in the accounts.
- **Whatever names a path under `library-hooks`** counts as such an entry, in
  another version or another data folder too, and with no index to tell of it.
  Copies between accounts leave it out by the path alone, and put the target's
  own back with every field of the hook and its group. Where that cannot be
  done, the copy is refused and names the hook.
- **Moved by hand** between `config.toml` and `hooks.json`, unchanged, an entry
  is still Luna's.
- **A program that is missing today** (PowerShell for Codex, a version on record
  for Claude Code) is said beside the command that comes once it is there. The
  entry is then written without another yes, since the view showed it.
- **Ticks** are sent as those set and those cleared, and a yes only adds to
  them: a window that shows an older state unticks nothing.
- **An index that does not read** stops every change of a hook, and with it
  making, renaming and deleting accounts, whose ticks could not follow. The
  message names the file and says what to do. Copies between accounts go on.
- **A clock set far ahead** once ends the 90 days early. What an account's file
  or a session of Luna's has stays all the same; only a session started outside
  Luna can lose the script of a version replaced since.

**Decided by the operator on 2026-12-23:** sessions on This PC may not propose
a hook, for now; an entry changed or deleted by hand is left and asked about;
what the person clicks is written at once; and, after pointing to the project
grants, Codex no longer asks in sessions Luna starts, which departs from #244.
