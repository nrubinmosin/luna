# Skills and instructions

Luna keeps a library of your own: instructions files, each with a name, and any
number of skills, in a folder of its own (`library` in Luna's data folder) or
one you choose, such as a repository of your dotfiles. The **Skills &
instructions** window, from the title bar's Menu (Library) or the Accounts
window, makes, renames and edits them
and says where each goes. Instructions are told apart by their first heading;
each name has a copy button, to name a skill or instructions in a chat.

## Where things go

- Each skill and instructions file goes into the accounts you pick: every
  account, every account of one CLI, or accounts by name. A renamed account keeps
  what was picked for it.
- In `settings.json`, skills and instructions for some roles can exclude an
  account or provider with `!`.
  For example, `["all", "!claude/home"]` includes every account except
  `claude/home`, including accounts added later. A named account takes
  priority over its provider, and a provider takes priority over `all`.
  At the same level an exclusion wins, so `["all", "!claude", "claude/work"]`
  includes Codex accounts and `claude/work`. Named exclusions follow account
  renames and are removed when the account is deleted.
- **Instructions** go in as `CLAUDE.md` in a Claude Code account, `AGENTS.md` in
  a Codex one: the files each CLI reads at the start of every session in every
  project. One file serves both CLIs, and an account gets one at most (a radio
  per account in the window). Where several take an account in, the one naming
  it wins over one for its CLI, and that over one for every account, so `main`
  for everyone and `work` for the work account just works.
  To pick another file or no instructions for an account, use the account's
  instructions choices. These choices use positive selectors.
  If a hand edit or downgrade leaves an exclusion in an account instructions
  reach, Luna reports it in the library and preserves affected account files
  and their ownership records until the reach is repaired. You can repair
  one reach at a time.
- An account that already has its own file keeps it: Luna never writes over a
  file it did not write. The single `instructions.md` of earlier versions
  becomes `instructions/main.md`. If Luna reports a missing
  `instructions/` folder during that upgrade, create it in the library
  and press Sync to move the old file into it.
- A Codex account with an `AGENTS.override.md` reads that instead of
  `AGENTS.md`; the window says so.
- A **skill** is a folder with a `SKILL.md` and any files beside it. It goes
  into each picked account's `skills/`, for every session in every project.
  Luna lays it out as it is and does not judge what `SKILL.md` says (its front
  matter, its `name`, how long its description is): that is up to Claude Code
  and Codex, which take or leave the skill as they see fit. Luna asks only
  that the folder reads, holds a `SKILL.md`, and is named what a folder can be
  called on any system (no `/`, `\` or `:`, nothing Windows keeps for itself
  such as `con` or `nul`). The description the window shows under a skill's
  name is read from the front matter when there is one, and left empty when
  there is not.

## Whose sessions: chats, leads, helpers

Luna starts sessions in three roles: your own **chats**; **leads**, the
helpers another session starts with Luna's tools, which may start helpers of
their own; and **helpers**, started without them. A lead or a helper is
briefed by an agent rather than by you, so what you wrote for your own chat
(the language you want answers in, how replies to you look, agreeing a plan
with you first) and a skill only your chat uses cost it context and mislead
it, and a lead needs rules a helper does not.

Each skill and instructions file has a **For** column of three toggles,
**Chats**, **Leads** and **Helpers**, all on (every session) until you turn
one off. At least one stays on.

- **Skills** go into the accounts they are for as ever. Claude Code leaves one
  out of a session whose role is not ticked (`skillOverrides` in the settings
  Luna starts it with). Codex turns it off for that run through the command
  line. Luna also sends the complete list with each helper's thread request.
  If a Codex chat's hide list exceeds the command-line budget, its pane shows
  how many library skills are still visible. The same limit applies to skills
  excluded by the chat's folder.
- **Instructions for every session** go into the accounts as `CLAUDE.md` and
  `AGENTS.md`, one per account, as described above.
- **Instructions for some roles only** are never put into an account. Luna
  gives them to each session of those roles as it starts it, along with what
  it tells the session of its role ([below](#what-a-session-is-told-of-its-role)):
  every such file whose accounts take the session's account, in name order.
  They reach only sessions Luna starts, not one you start by hand. Their row
  has a box per account rather than a radio: they compete with no other file
  for an account. Turning all three roles back on is refused, naming the other
  file, while other files for every session (or **no instructions**) hold
  every account one of its choices takes in, as closely or more (an account
  by name beats a provider, a provider beats **all**, and Claude Code and
  Codex together hold all): only one could go into the account's file, and
  this one would reach nobody there. Change either one's accounts first.
  Remove any exclusions from the file's reach before turning all three roles
  back on.
- **Instructions for your chats only** go per session like any other file
  for some roles, on Claude Code and Codex alike. An earlier Luna put them
  into the accounts with a line before them ("For chats with a person
  only: …"), which Codex leads and helpers read all the same, since Codex
  reads its account's `AGENTS.md` in every session. The first library pass
  of this Luna (a Sync, or any session's start) removes an unwanted copy
  only while it is still exactly what Luna wrote. Once it is gone,
  the instructions no longer reach chats you start by hand outside Luna, nor
  Codex leads and helpers. A copy you edited in the account is yours from then
  on: Luna leaves it exactly as it is, says so once in its log, and no longer
  counts it as its own. Every session on that account reads it, chats, leads
  and helpers alike, on Claude Code and Codex, until you remove it by hand.
  If an every-session entry wants the same path, Luna recognizes the edited
  old copy from its opening line or from the saved hash of that line plus
  the library text. With the line removed, recognition can fail if the
  matching text changed, was deleted, cannot be read, or the instructions
  folder cannot be listed. If recognition fails and the pass has a usable
  every-session replacement, it backs up and replaces the edited copy.
  If you return to 0.21 before 0.22 saves your settings, 0.21 can read the
  old layout setting and lay the chats-only copies out again at empty paths.
- A chat already running keeps the instructions it started with: a change to
  one for your chats reaches it at its next start. Opening a chat that is
  still running attaches to its process as it is; a Codex chat resumed
  rebuilds its context from its own record and keeps what it was given, unless
  that record is gone.
- A session's start records what the audience gave it or kept from it
  (`library.audience`). Where it could not keep something out it says so: in
  the rare project whose folder name Claude Code's matcher would confuse with
  the account's, the account's `CLAUDE.md` is read after all.

## What a session is told of its role

Beside its account's instructions file, every session Luna starts is told of
its role in layers of its own, at the level of an instructions file, which
outweighs a note on a prompt and survives a compaction:

1. what Luna says of its role, a [system text](#system-texts) you may change,
   for a lead or a helper only: that its task comes from another agent, to answer it in the language and
   form the task asks for, to stop background work nothing needs, to keep
   caveats beside their claims, to send nothing outward and to change nothing
   machine-wide unless the task says so; a lead also that it owns what its
   helpers report;
2. the library's instructions for its role, in name order;
3. its **constraints**: what the agents above it asked of every session under
   them when they spawned it, word for word ([agents](agents.md#spawning-options)).

A chat of yours gets no role text and no constraints: what shapes it is your
library alone (the instructions and skills whose **For** column takes chats)
and the **Luna tools** box. A chat the library gives nothing per session is
started with no layers at all.

Claude Code reads them from a file of Luna's, written again at every start and
every turn of a helper: a lead or a helper as the `CLAUDE.md` of a folder of
Luna's, so a change reaches it at its next turn; a chat at the end of its
system prompt, read as it starts or resumes, so a change reaches it at its next
start or resume. Codex reads them in `developer_instructions`, after the value its
own config sets; Codex sends that when a conversation starts and after a
compaction, not on a resume, so a change reaches a running Codex session only
then. Layers too long for a command line (about 24,000 characters with the
config's own value; Codex's own limit on instructions is another and cuts
only a project's `AGENTS.md`) are not cut: Luna writes them whole to a file
in its data folder (`role-layers/`) and `developer_instructions` tells the
session to read it first and again after a compaction; the session's applied
list names the file. A Codex chat whose config's own `developer_instructions`
leave no room even for that pointer starts without the layers, and its panel
says so; a lead or helper is not started. The Library window marks each
instructions file that could not be given to some Codex account for that
reason. The same goes for a Claude Code session whose file Luna
cannot write (a locked file, a full disk): a chat starts without its layers and
says so, a lead's or helper's turn is not started.

A lead's or helper's task also carries a one-line note after it: that it comes
from another agent, not a person, and that rules written for a chat with a
person do not apply. The note is a system text too.
## Folders

A folder you add (a repository, say) is for what belongs to one project but not
to everyone who works on it. **Add folder...** lists the new-chat dialog's folders
and any other through the picker; one holding several repositories gives its
skills to each.

- **Skills per folder:** for each skill a folder can pick the accounts whose
  sessions there get it: every account, a CLI's, some by name, or none. The
  sessions Luna starts there (worktrees, helpers, resumes and the CLIs' own
  subagents included) get it at their start. Nothing is written into the folder,
  so nothing shows in `git status` and nothing is missing from a fresh worktree.
  Claude Code lists them as `luna-<folder>:<name>` (a plugin Luna makes for that
  session alone and takes away with it), Codex as `<folder>:<name>` (a plugin in
  its account). A skill never takes a name the repository or the account already
  has; a skill you invoked by `/luna-<name>` before 0.20 is `/luna-<folder>:<name>`
  now. Sessions started outside Luna do not see them.
- **Hiding:** a skill a folder keeps from an account that has it as a whole is
  hidden from the session at its start; the account's copy stays. Claude Code
  hides it by its name, Codex by where its file is, so a skill of the same name
  the repository has stays. Where one folder lies in another, the inner one
  decides. A Codex session has room on its command line for some thirty of these
  (more paths than fit stay visible to it; Luna's log and the session's applied
  list say which).
- **Copies from before (Claude Code):** the copies 0.19 kept under Luna's
  `library-folders/` for these sessions, and 0.20 with its `claudeFolderCopies`
  setting (gone since), are taken out at the library's next pass, one you
  changed there to the backups first.
- So every combination holds: a skill on one account everywhere and on another
  only in one repository; on every account but kept out of one folder; only in
  one folder and only on Claude Code there.
- A skill has **Open folder**, and a drop-down for each folder. While the folder picks nothing it
  reads "As outside: " and what the folder's sessions get anyway; once it
  picks, the accounts it picks. Its choices are **As outside this folder**
  (pick nothing again), **All accounts**, all of one CLI's, and each account.

Listed folders control skills on Claude Code and Codex. Both CLIs get library
instructions by account and role. Luna logs old folder choices on first
load in each process. The next settings save drops choices once they have
been logged.

## Copies and changes

The library is the source of truth and every place holds a copy. Luna remembers
what it wrote where, and only that makes a copy Luna's: anything else in a
place, a file of yours or of a CLI's that Luna did not write, stays as it is,
and the library's copy does not go there while it is. Such a place says so in
the window; it clears once the file is gone (the library's copy then goes
there) or once you leave the place out.

Luna lays out the library's current text before every session it starts.
It restores missing copies that are still wanted and replaces edited copies
that are still managed. When account instructions are no longer wanted,
Luna removes an unedited copy and leaves an edited copy where it is. This
also applies to copies of entries you delete. Luna drops its ownership note
and records the change once in its log. The file belongs to you until you
remove it. A skill no longer wanted is taken out even if edited. Before
replacing or removing an edited copy, Luna saves it for 30 days in
`library-backups` in its data folder and logs the backup's location.

**Make changes in the library to update every copy.** An edit made in an
account to a copy Luna still manages can be undone at the next session
start. This includes Claude Code's `/memory` edits to `CLAUDE.md` and edits
to a laid-out skill made with skill-creator.

In a skill's folder only the files Luna wrote are Luna's. Anything a person or
a tool adds beside them (a `__pycache__/`, a `node_modules/`, a `.DS_Store`, a
file of your own) is not looked at, backed up or removed; when the skill is no
longer meant for that place, Luna's files go and the folder stays with the
rest in it. A copy that changes while the library is being laid out (a CLI
saving it at that moment) is left until the next time.

A copy an earlier Luna laid into one of the library's folders itself, changed
there since, is that folder's own and stays. An account Luna does not list for
the moment keeps its copies as they are until it is back.

**From 0.19.** The first time 0.20 lays the library out, every copy that waited
under 0.19's Needs a look as changed there has the library's written over it
(the change in the backups), and every one deleted there comes back. Copies
0.19 kept in place as no longer wanted but changed there are yours from 0.20 on:
they stay where they are, Luna never takes them back even if they come to hold
just what the library has, and the log names them once.

**Sync**, at the top of the window, lays the library out at once. A copy
that cannot be laid out (a skill folder with no `SKILL.md`, or one that will
not read) stays as it is until it can.

## When it is laid out

Before every session Luna starts (a chat, a resume, each turn of a helper;
not a sign-in terminal), on every change made in the window that touches
copies (saving a system text only reads the library again) and on Sync, so
a file changed in the library by another program reaches the accounts by the
next session. It is read again whenever the library window opens.

A skill folder with no `SKILL.md`, or one that will not read, is laid out
nowhere until it does, and its copies stay as they were. The same applies
to an instructions file held open mid-save. Paths compare as the system compares them (on Windows regardless of
case), so an account renamed in case only keeps its copies.

If the library folder is missing or cannot be read, the window and Sync
show the problem and Luna pauses layout for every account. This also happens
if `skills/` or `instructions/` disappears while Luna still tracks copies
of that kind. A missing subfolder with no tracked copies of that kind is
normal. Save and New are unavailable while the window shows a source
problem. On first run, opening the default library folder or creating
its first entry can make the folder.

Luna remembers which directory you selected or last laid out from. If that
directory is replaced, such as by retargeting a junction to a backup, or the
configured path changes outside the window, Luna keeps existing copies and
asks you to confirm with **Sync**. Folder skills and role-specific instructions
from the new source wait for confirmation too. Sessions use Luna's bundled
role texts and note while waiting, and keep hiding installed skills according
to their role. **Change…** requires a folder Luna can open and identify. It
accepts that identity even if the inventories need repair. The
first layout with a new or older ledger remembers the directory without asking.

To clear the library on purpose, empty `skills/` and `instructions/` and
leave both subfolders and the root in place. If there are tracked copies
of a kind and no readable entries to lay out for that kind, the confirmation
names the affected kinds of copies. Press **Sync** to confirm. All layout waits,
including layout from other edits. Sessions still start with the copies
already in their accounts. To delete the last skill in the window, use
**Delete**, then press **Sync** after the confirmation appears. An ordinary
removal can still happen during a file-by-file move if a pass reads the
library after some entries have already gone.

If Luna sets aside an unreadable `library-state.json` as
`library-state.json.unreadable`, restore a readable ledger at the original
path to resume layout. You can also move the `.unreadable` file away to
let Luna start a new ledger. The old ledger records which copies Luna
owned. With a new ledger, Luna can adopt copies that match the library.

## System texts

Some texts in the library are no entries of yours to lay out but Luna's own,
which you may override, each with one file for every session it is served to:

- **`role-lead`**, **`role-helper`**: what a lead and a helper are told of
  their role ([above](#what-a-session-is-told-of-its-role)). Your override is
  `system/<name>/TEXT.md`, plain Markdown with no front matter, at most 8 KB;
  an empty one says nothing. A chat has no role text: to tell your chats
  something, give them instructions whose **For** column takes chats.
  `system/role-chat/TEXT.md`, which Luna up to 0.20.2 served to every chat,
  is no longer read or listed; Luna leaves the file where it is, for you to
  move into an instructions file for chats or delete. Luna stops giving it to
  chats, but a conversation keeps what it was already given: a Claude Code
  chat drops it at its next start or resume, while a Codex conversation begun
  with it keeps it on a resume, until a compaction or a new chat.
- **`note`**: the note after a task another agent gives a lead or a helper,
  one for both. Your override is `system/note/TEXT.md`: one line of plain
  text, at most 1,000 characters, with no brackets (the note goes inside
  brackets of its own). Luna remembers every note it has served, so none ever
  shows in what a session was asked, after an update or a change of yours.
  Up to 0.21 there were two, `note-lead` and `note-helper`. As a core starts,
  an override of `note` you already have stays, and your old ones go into
  Luna's backups; with none, your `note-helper` override becomes `note`'s,
  else your `note-lead` one, and the other goes into the backups. Only a
  folder with a `TEXT.md` counts as an override: one without is left as it is.

What stays Luna's own and is not a text you can change: its tools' schemas and
refusals, the facts of its guide, the tag a note opens on.

The window's **System texts** section, below your skills and set apart from
them, has each system text on a row of its own: what it is, whose text is
served now, and what can be done about it. None has accounts, a **For** column
or folders: there is one text for every session it is served to. The editor,
**Compare with Luna's** and **Back to Luna's...** below work the same for every
one of them, each checked as its kind is.

- **Luna's own** is built in, of its version: the row says which, and the
  first 12 characters of the text's SHA-256.
- Picking a system text puts your override, `system/<name>/TEXT.md` in the
  library, in the editor; where there is none yet it starts from Luna's text, and saving
  makes it yours. The editor checks it as you type, as Luna checks it before
  serving it. The row then says **Yours**, with its path and hash. Only that
  file is read and served.
- **Yours is broken** when it does not do (too large, not UTF-8 text, a note
  of more than one line or with a bracket, a link, a file not of your own
  making): it is saved all the same, but Luna's own is served in its place,
  and the row says why. A file over its cap is not saved from the editor at
  all.
- **Compare with Luna's** shows Luna's own text beside yours, which stays in
  the editor (no diff), to see after an update what Luna's own has that yours
  lacks; **Hide Luna's** puts it away.
- **Back to Luna's...** asks first, then moves your override's folder into Luna's
  backups, kept 30 days like any file the library replaces. Where the backups
  are on another drive than the library, it is copied there and checked; if a
  save changed it meanwhile, it is kept aside in `system/` instead, not served,
  and the section names where, for you to move or delete.
## The window

The library is a window over the main one, laid out as a list and the entry
picked:

- **Across the top:** the library's folder with Open, Change... and Default
  (with unsaved text in the editor, either asks first; the new folder opens
  with nothing picked), and Sync, which lays the library out now
  ([above](#copies-and-changes)): Luna's own copies are written
  over with the library's or put back, those no longer wanted taken out, a
  changed one backed up first, and a file Luna did not write is left alone.
  It says how many copies it wrote and took out, how many places it left
  alone as not Luna's, and each copy it could not write or take out, with
  why (Syncing..., Synced, or why it failed).
  **Change...** points Luna at the chosen folder. A bare empty folder
  pauses layout when either missing subfolder still has tracked copies.
  A folder with readable, empty subfolders shows the Sync confirmation
  when it would remove all copies of a kind.
- **On the left:** the instructions (and "(no instructions)", the accounts
  that get none), the skills, Luna's system texts and the folders, each with
  a field and New, or Add folder.... An entry that will not do is marked `!`, a
  system text of yours `yours`, a folder that is not there `gone`.
- **On the right, the entry picked:** its name with Copy name, to name it
  in a chat, then Rename and Delete... (a skill can be
  renamed too: its folder, its SKILL.md's `name` and everything the library
  says of it follow, and its copies under the old name go; a rename that
  fails partway is undone, and if even that fails the window says what is
  left where); whom it is meant
  for; whose sessions it is for (Chats, Leads,
  Helpers); for instructions, which instructions each account gets, one at
  most; for a skill, which accounts' sessions get it in each folder; for a
  folder, its path, **Stop giving skills here** (the folder leaves the
  list), and the instructions its sessions on each Claude Code account get in
  place of the account's, or "The folder is not there." when it is gone; for a
  system text, Compare with Luna's and Back to Luna's....
- **Under it, the editor:** the entry's file, Markdown highlighted, with Save
  (Ctrl+S, Cmd+S on macOS). A system text is checked a moment after you stop
  typing and saved even when it does not do yet; a SKILL.md is not checked. Anything that
  would replace or close the editor with unsaved text asks first: picking
  another entry, a rename, Delete..., Back to Luna's..., Add folder..., another
  library folder, closing the window. If the file was changed on disk since
  you opened it (by another editor, say), Save writes nothing and keeps your
  text: Reload takes the file as it is now, Overwrite saves yours over it.
  If the library's folder is no longer the one the file was read from (a
  link there now leads elsewhere, or the folder was made again), nothing is
  saved, Overwrite included: Reload reads the file from the folder there
  now. If the save went through but laying the library out after failed,
  the line under the editor says it was saved and why laying it out did not
  go.
  Unsaved text is kept as you type, so if Luna quits or the window restarts
  from the tray with it unsaved, the library offers it the next time it
  opens: Restore or Throw away. Throw away forgets only that text, never
  text you have typed since in another file.

Not in it any more, as [ADR-0030](../adr/0030-scope-of-0-20.md) has it:
"Needs a look" and its diffs, and choosing copy by copy what to put back, keep
or leave out. The library is the source of truth: what Luna manages in an
account is what the library says.

0.20 has no way to take an account's own instructions file into the library
either. Such a file is not Luna's: it stays as it is, and the library's
instructions do not go to that account while it is there.
