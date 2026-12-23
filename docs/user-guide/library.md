# Library

Luna keeps a library of your own: instructions files, each with a name, and any
number of skills, in a folder of its own (`library` in Luna's data folder) or
one you choose, such as a repository of your dotfiles. Open **Menu → Library** in the title bar. **Placement** controls where each entry goes, **Files**
creates and edits instructions and skills, and **System texts** edits Luna's
own role and note texts.

## Edits from Docker environments

This PC owns the Library. Every environment gets an editable copy in
`/home/agent/library`, beside the separately mounted `~/projects`.
A helper can work in a skill's folder there. An edit or
[MCP proposal](#proposals-from-sessions) takes effect in its originating
environment, even offline.
Luna checks for edits when turns and sessions end, on connection, before
layout and about once a minute. Changes on This PC reach clean items in
connected environments automatically. Refresh older guest builds first.

Open **Library → Review** on This PC to see incoming edits. The **Review**
button at the end of the Library folder's row shows how many wait, and
Review takes the place of the tabs until you **Close** it or pick a tab. It
lists the pending items on the left; pick one to read it on the right. With
nothing pending it reads "No edits awaiting review." Check the
target, the item and the diff. Guest text may include instructions
you did not write. The unit of review is the whole skill folder, one
instructions file or one system text. Luna lists every changed path, size and
SHA-256 before the text. Select **More** to see the rest. Accept stays
disabled until you reach the last page and check each binary file.
Luna shows both versions of changed text, including UTF-16 with a byte
order mark. It escapes invisible formatting characters.
If the edit is replaced while you are reading it, open the new version
and read through its last page before deciding. New requests are marked in
the list without moving the open edit.

- **Accept** replaces that item on This PC, lays it out here and sends it
  to other environments. A conflict means This PC changed since the guest
  received its copy. Accepting still takes the guest version.
- **Reject** keeps This PC's version. A later guest edit needs its own
  review.
- A session on This PC with Luna tools can ask for a decision. Review
  shows the session and its request. After two minutes the request
  expires. The edit stays pending until you click **Accept** or **Reject**.
- **Confirm layout** names the environment and items involved in removing
  the last copies or using a replacement Library folder.

**Accept all…** accepts every edit that a single **Accept** could take
without a look of its own, after one confirmation. "Accept all eligible
edits?" gives the totals (edits, files added, updated and deleted), then
under **Will accept** each item with its source (an environment or This PC)
and each file marked **Add**, **Update** or **Delete**. Under **Stays in
Review** it names the items it leaves for you to review one by one, and why:

- "A newer version is on This PC." The item changed here since the edit
  was made (a conflict). Accept it on its own if the edit should win.
- "Excluded on This PC." with the reason the item is excluded.
- "This item runs only on This PC." with what the environment cannot do to
  it. Review offers only **Reject** for these
  ([Where things run](#where-things-run)).
- "This item now runs only on This PC." An environment edited the version you
  have here. Accept it on its own if you want the edit.
- "Contains a binary file." Single review asks you to check each one.
- "Several edits target this item." Two edits of one item are never
  accepted together.
- "Two names differ only in case. Review them separately." Two items, both
  waiting or one of them on This PC, whose names a disk may take for one.
- "Accepting this with the others goes over the Library limits. Review it
  separately." While the library is already over its limits, every edit
  waits with this reason, because any change could leave out an item your
  sessions have now.
- "One batch takes up to 200 edits. Accept these first, then the rest."
- "A session asked for a decision on this edit. Decide it separately."
- "This layout would remove the last skill copies. Confirm it separately."
  An environment's layout confirmation, or edits after which no skill (or
  no instructions) would be laid out where accounts still have copies, as
  the next layout would see it with the current reach. Blank instructions
  count as none.

The button is unavailable when every item needs separate review ("These
items need separate review."), or when Luna cannot put the batch together,
with the reason under the heading. **Accept N edits** applies exactly the
versions listed. If anything changed meanwhile (a new or withdrawn edit, a
file on This PC, the layout), Luna accepts nothing and shows "Review
changed. Refresh the list before accepting."; a reach changed in
Placement counts too. **Refresh list** shows the batch as it stands now.
An item with many files lists the first 100; **Show more files** lists the
next. The confirmation shows files, not their text: open an edit in Review
to read it first. Before
writing anything, Luna saves the previous versions in a folder of their
own under `library-conflicts`, named `Review batch` with the date and
time. It then accepts the edits one at a time. If one fails, it stops
there: the edits accepted so far stay accepted, the rest stay in Review,
and Review says how many were accepted, which, and why it stopped, with
**Open saved versions** as after a full batch. **Cancel** and Esc wait until
the batch is done. Nothing is put back on its own; the saved
folder has what was replaced. If Luna exits partway through, it finishes
the last write when it starts and takes the accepted edits out of Review.

If a write to the library is cut short, Luna finishes it before the next
layout, or puts the previous version back and leaves the edit in Review. If
it can do neither, it lays nothing out and the copies in your accounts stay
as they are. Library then names the item, the reason, what to do and where
the previous version is: for example, a folder of yours without SKILL.md
that now has the item's name has to be moved or repaired, and a full disk
needs room. Then choose **Try again** beside the message. Renaming the
previous version back to the item's name also ends the pause. If you choose
another library folder while a write is unfinished, Review can decide nothing
until you choose the first folder again and the write there is done.

After the batch, Review says "Accepted N edits. M still in Review."
**Open saved versions** shows that folder and what it holds: each item's
previous files at their Library paths, and `Added files.txt` listing the
files the batch added, which the window marks **Added** (up to 100 an
item). To reverse the batch, copy the saved items back
into the Library and remove the listed files. There is no bulk Reject and
no automatic restore.

While edits wait, the main window's status bar shows **Review N** beside
the activity counts, whichever pane has focus; one click opens This PC's
Review. The count stays the same until edits are decided, and the button
goes at zero. If edits have waited 30 seconds while Luna is in the
background and Review has not been up, Luna shows one desktop
notification, "Library review: N items waiting in Luna.". Clicking it, or
its **Open Review** button on Windows and macOS, opens Review; a panel in
the way closes only as Esc would close it, so a sign-in in progress stays. There is one notification until nothing waits again: agents save
often, and closing Review does not bring it back.

Luna keeps replaced, rejected and superseded versions in `library-conflicts`
in its data folder. It never cleans out these archives automatically.
If an item on This PC is excluded, Review explains why Accept is
unavailable. You can still review the other edits.

Check the environment row in **Settings** for Library progress and
skipped items. Further exclusions appear in luna.log. Luna ignores Git metadata and temporary files. An
unfinished skill without SKILL.md, a link, a name that cannot travel
or an oversized file excludes the affected item from exchange. Other
items still travel. Limits are 1 MiB per file, 2 MiB per item and 4 MiB,
512 items and 4,096 files per snapshot. If a previously used inventory
folder disappears, delivery pauses until you restore it.

**Remove** saves pending edits from the stopped volume for review on
This PC. If Luna cannot read or save them, it keeps the volume. Repair
the problem and retry. Choosing **Discard unsaved Library edits** skips
this protection and deletes the volume. Deleting a volume in Docker
Desktop also bypasses this protection.

## Proposals from sessions

A chat with **Luna tools** or a lead can list its target's Library with
`luna_library_list`, including roles, the current versions and any pending
edits. Excluded items show a reason. `luna_library_get` gives the file names
and sizes and reads one file at a time. It starts with `SKILL.md`, the named
instructions file, or the system override's `TEXT.md`. The output gives
only the name and size for binary files or files larger than 60,000 bytes.
An excluded item has no version. System texts bundled in Luna have no
Library file until you add an override.

With `luna_library_propose`, a session sends the version it read and only
the files it wants to change. A new item has no base version. An edit that
has fallen behind must be made again against the current version. A
session can have up to eight proposals awaiting review per target.

On This PC, a proposal goes straight to **Library → Review**. In an
environment, it changes that environment's working copy at once and goes
through the same exchange as a direct file edit. An environment proposal
writes only its changed files. Deleting an item there removes its Library
files and preserves local metadata such as `.git`. Deliveries and Reject
also preserve that metadata in the environment. The inbox holds up to
16 MiB of staged file content per target.
Review shows the target, up to eight contributing sessions, the count of
further authors, and any direct file edits. It labels names reported by an
environment. **Show reasons** expands the sessions' untrusted explanations.
Returning an item to its base withdraws the pending row.
Proposals survive the session and a Luna restart. Accept or reject them using the same Review
controls as edits from an environment. Only **Accept** applies a proposal
to This PC and lets it reach other environments.

## Where things go

- Each skill and instructions file goes into the accounts you pick: every
  account, every account of one CLI, or accounts by name. A name applies to every
  target with that provider and account name. When you rename an account,
  choose **Move rules** to transfer those choices or **Keep old name**
  to leave them in place.
- In **Placement**, skills and instructions for some roles can exclude an
  account or provider. Use **Except…** at a broader scope, or clear the check
  at the scope you want to keep out. **Use inherited** clears the scope's
  choice. In `settings.json`, exclusions start with `!`.
  For example, `["all", "!claude/home"]` includes every account except
  `claude/home`, including accounts added later. A named account takes
  priority over its provider, and a provider takes priority over `all`.
  At the same level an exclusion wins, so `["all", "!claude", "claude/work"]`
  includes Codex accounts and `claude/work`. Named exclusions follow
  the same rename choice. Deleting the account on This PC removes its
  named selections and exclusions.
- **Instructions** go in as `CLAUDE.md` in a Claude Code account, `AGENTS.md` in
  a Codex one: the files each CLI reads at the start of every session in every
  project. One file serves both CLIs, and an account gets one at most.
  Where several take an account in, the one naming
  it wins over one for its CLI, and that over one for every account, so `main`
  for everyone and `work` for the work account just works.
  At each scope choose **Inherit**, a file, or **None**. The account file's
  choices use positive selectors.
  If a hand edit or downgrade leaves an exclusion in an account instructions
  reach, Luna reports it in the library and preserves affected account files
  and their ownership records until the reach is repaired. You can repair
  one reach at a time.
- An account that already has its own file keeps it: Luna never writes over a
  file it did not write. The single `instructions.md` of earlier versions
  becomes `instructions/main.md`. If Luna reports a missing
  `instructions/` folder during that upgrade, create it in the library
  so the next layout pass can move the old file into it.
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

## Where things run

Under **Runs on** on **Files**, or when you make a new file, choose **This PC**,
**Environments**, or both. Environments means every Docker environment, those
you add later too. Everything starts in both, and at least one place stays on.
A file that runs in one place says **This PC only** or **Environments only** in
the list.

The place comes before accounts, folders and roles. A skill for environments
only is on no account of This PC, whatever its reach or a folder's setting
says, and its saved reach counts again when you turn This PC back on. So with
two instructions files, one only for This PC and one only for Environments, you
can choose both for **All accounts** in Placement: each account gets the one
for where its session runs. If a scope's choice runs in one place only,
Placement shows what the scope inherits for the other.

You can split one instructions file in two without a gap. Say `main` runs in
both places and is the choice for **All accounts**. Make `pc-rules`, turn off
**Environments** for it and choose it for **All accounts** too: sessions on
This PC get `pc-rules` at once, and `main` goes on in environments. Placement
then shows `main` as **used in Environments**. In the same scope a file for
one place always goes before one for both, and before **None**. A closer scope
still decides first. Select `main` again to use it in both places. A choice
changes only the scope you make it in. If you then
choose an Environments file as well, `main` has no place left in that scope
and is no longer chosen there.

A change takes effect at once: Luna lays out copies where the file runs now
and takes out those where it no longer does. If those are the last copies of
their kind, layout waits for **Confirm removal** first
([When it is laid out](#when-it-is-laid-out)). Until you confirm, sessions have
the skills hidden, but still read the instructions file that is in their
account. Two copies can outlast that:

- If you edited `CLAUDE.md` or `AGENTS.md` in the account by hand and no other
  file goes there, Luna leaves it, and sessions on that account keep reading
  it. Delete it yourself if you don't want it.
- Codex accepts only a limited list of hidden skills. With very many copies
  waiting, a Codex chat can still see the last of them until you confirm.

Luna refuses a change that would give one scope two instructions files that run
in the same places, or that would leave any file with no account, and says
which. Change the accounts of one of them first.

If you delete a file for one place from the library folder yourself, it keeps
its scopes there: **Session preview** says that it is missing, and sessions in
that place get no file from that scope. Choose another file for the scope, or
select the one for both places again.

Environments receive only the files that run there. For a file that runs only
on This PC, an environment's deletion or rename, a file it made under the same
name, or an edit of any version but the one you have now cannot be accepted in
Review; reject it. Nothing an environment sends changes where a file runs.
Environments can see the names of the files that run only on This PC, not
their text.

An environment that is not connected gets the change when it is connected
again. Until then its sessions use the copy they have and can edit it, and
you can still accept such an edit if your version hasn't changed.

An environment with an older build does not receive files for This PC only
either, but until you **Refresh** it, its sessions can still get one it already
has: while removing its last copies waits for you to confirm, or while it has
an edit of that file that you have not decided on and a folder there gives the
file. If you go back to an older Luna, it runs everything in both places and
drops these choices when it next saves settings, so set them again afterwards.

The `environment` [system text](#system-texts) runs in environments only.

## Whose sessions: chats, leads, helpers

Luna starts sessions in three roles: your own **chats**; **leads**, the
helpers another session starts with Luna's tools, which may start helpers of
their own; and **helpers**, started without them. A lead or a helper is
briefed by an agent rather than by you, so what you wrote for your own chat
(the language you want answers in, how replies to you look, agreeing a plan
with you first) and a skill only your chat uses cost it context and mislead
it, and a lead needs rules a helper does not.

Each skill and instructions file has a **Written for** row on **Files**,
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
  has a checkbox at each scope. More than one file can reach the same account.
  Turning all three roles back on is refused, naming the other
  file, while other files for every session (or **None**) hold
  every account one of its choices takes in, as closely or more (an account
  by name beats a provider, a provider beats **all**, and Claude Code and
  Codex together hold all): only one could go into the account's file, and
  this one would reach nobody there. A file that runs in both places is refused
  only if that holds in both. Change either one's accounts first.
  Remove any exclusions from the file's reach before turning all three roles
  back on.
- **Instructions for your chats only** go per session like any other file
  for some roles, on Claude Code and Codex alike. An earlier Luna put them
  into the accounts with a line before them ("For chats with a person
  only: …"), which Codex leads and helpers read all the same, since Codex
  reads its account's `AGENTS.md` in every session. The first library pass
  of this Luna removes an unwanted copy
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

1. In a Docker environment, the [environment system text](#system-texts)
   and the facts Luna supplies about that environment.
2. what Luna says of its role, a [system text](#system-texts) you may change,
   for a lead or a helper only: that its task comes from another agent, to answer it in the language and
   form the task asks for, to stop background work nothing needs, to keep
   caveats beside their claims, to send nothing outward and to change nothing
   machine-wide unless the task says so; a lead also that it owns what its
   helpers report;
3. the library's instructions for its role, in name order;
4. its **constraints**: what the agents above it asked of every session under
   them when they spawned it, word for word ([agents](agents-and-tools.md#spawning-options)).

Role defaults and constraints apply to leads and helpers. A chat on
**This PC** starts without session layers when it has no additional
instructions for chats.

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
says so. Codex leads and helpers receive the full text in the thread request.
The Library window marks each
instructions file that could not be given to some Codex account for that
reason. The same goes for a Claude Code session whose file Luna
cannot write (a locked file, a full disk): a chat starts without its layers and
says so, a lead's or helper's turn is not started.

A lead's or helper's task also carries a one-line note after it: that it comes
from another agent, not a person, and that rules written for a chat with a
person do not apply. The note is a system text too.

## Folders

A folder you add (a repository, say) is for what belongs to one project but not
to everyone who works on it. On **Placement**, open **Where** and choose
**Add folder…** to select a folder. Folder settings apply to skills only.
Instructions follow the account and session role. Skill settings apply to
everything inside, including repositories added later. Worktrees follow
their original project's folder even when checked out elsewhere, and so do
submodules and other repositories inside a worktree.
When a listed folder inside sets a skill for itself, its setting decides
there. Placement names those folders and previews repositories directly
inside the selected folder. **Where** indents listed folders under their
listed parents.

With Docker environments, **Where** groups folders under **This PC** and
each environment's name. **Add folder…** in an environment opens its own
folder browser, with paths under its home displayed as `~`. Choose an
existing folder under `~/projects` to edit its skill settings. Rules are
ignored if the folder later resolves outside `~/projects`. Its accounts
appear in **Scopes**, **Overview**, and **Session preview**. A stopped
or connecting environment shows its state. An older build needs
**Refresh** before you can edit its folder settings. If a folder read fails
while connected, the group shows the reason and lets you retry.

Choose **Everywhere** for shared reach. Skill files, instructions, and
roles are edited on This PC and delivered to environments.
If a skill rename cannot reach an environment, Luna names it in the result.
Its folder settings can still use the old skill name. A This PC account
rename names environments whose independent folder rules may need review.

When a listed repository shares a parent with other repositories, choose
**Use for all of <parent>** to move its skill settings to the parent in one
step. If both folders set the same skill, each keeps its setting and
Placement names the skills that stay on the repository. Luna removes the
repository from the list once all of its settings have moved. Skills that
move use the parent's plugin name when delivered from that folder. Luna
keeps the child listed and its Codex plugin available until the moved
skills and their manifest are ready. If preparation fails, Placement shows
the layout error and you can retry the widen. A parent folder that does
not answer in time is reported as one Luna could not check.

If a listed folder does not answer when a session starts (a network drive
that is away, say), Luna goes by its path alone: the skills it keeps out
stay out, and the skills it gives are left out of that session. Luna's log
names the folder.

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
- Select a folder in **Where**, then choose **Set for this folder** on a
  skill to start with the accounts that currently inherit it. Tick the
  scopes that should get it. An inherited tick shows which scope supplies it.
  **Use inherited reach** restores the closest outer folder's reach or the
  **Everywhere** reach when no outer folder has its own setting.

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

## When it is laid out

Before every session Luna starts (a chat, a resume, each turn of a helper;
not a sign-in terminal), on every change made in the window that touches
copies (saving a system text only reads the library again). Opening Library
checks the source and runs layout if there are missing or outdated copies, or copies to remove,
and no pending confirmation. External edits reach the accounts by the next
session start or an applicable layout pass.

A skill folder with no `SKILL.md`, or one that will not read, is laid out
nowhere until it does, and its copies stay as they were. The same applies
to an instructions file held open mid-save. Paths compare as the system compares them (on Windows regardless of
case), so an account renamed in case only keeps its copies.

If the library folder is missing or cannot be read, the window shows the
problem and Luna pauses layout for every account. Use **Change…** to select
another folder or **Default** to return to the default folder. This also happens
if `skills/` or `instructions/` disappears while Luna still tracks copies
of that kind. A missing subfolder with no tracked copies of that kind is
normal. Save and New are unavailable while the window shows a source
problem. On first run, opening the default library folder or creating
its first entry can make the folder.

Luna remembers which directory you selected or last laid out from. If that
directory is replaced, such as by retargeting a junction to a backup, or the
configured path changes outside the window, Luna keeps existing copies and
asks you to choose **Confirm replacement**. Folder skills and role-specific instructions
from the new source wait for confirmation too. Sessions use Luna's bundled
role texts and note while waiting, and keep hiding installed skills according
to their role. **Change…** requires a folder Luna can open and identify. It
accepts that identity even if the inventories need repair. The
first layout with a new or older ledger remembers the directory without asking.

To clear the library on purpose, empty `skills/` and `instructions/` and
leave both subfolders and the root in place. If there are tracked copies
of a kind and no readable entries to lay out for that kind, the confirmation
names the affected kinds of copies. Choose **Confirm removal** to proceed. All layout waits,
including layout from other edits. Sessions still start with the copies
already in their accounts. To delete the last skill in the window, use
**Delete**, then choose **Confirm removal** when it appears. An ordinary
removal can still happen during a file-by-file move if a pass reads the
library after some entries have already gone.

If `library-state.json` is damaged, Luna goes on from the copy it keeps
beside it, `library-state.json.kept`. Where that copy is missing or older
than the damaged file, Luna sets the damaged file aside as
`library-state.json.unreadable`, and layout waits: restore a readable ledger
at the original path to resume it. You can also move the `.unreadable` file away to
let Luna start a new ledger. The old ledger records which copies Luna
owned. With a new ledger, Luna can adopt copies that match the library.

## System texts

Some texts in the library are no entries of yours to lay out but Luna's own,
which you may override, each with one file for every session it is served to:

- **`environment`** is for Docker environments only. Luna adds it to chats
  (including quick chats), leads, and helpers on either provider. To replace the
  built-in text, save plain Markdown up to 8 KB in
  `system/environment/TEXT.md`. Luna adds the environment name and the
  **Host-read folders** list from **Settings → Environments** separately.
  An empty override leaves those facts in place. Luna keeps the last list
  it received while This PC is disconnected or cannot read the grants.
  If there is no known list,
  the session starts with a note to check Settings. Long lists show how many
  paths were omitted. The paths supplied to a CLI can become part of its
  conversation context.
- **`role-lead`**, **`role-helper`**: what a lead and a helper are told of
  their role ([above](#what-a-session-is-told-of-its-role)). Your override is
  `system/<name>/TEXT.md`, plain Markdown with no front matter, at most 8 KB;
  an empty one says nothing. A chat has no role text: to tell your chats
  something, give them instructions written for chats.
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

After a Host-read edit reaches the guest over its regular control connection,
Claude Code chats get the new list on their next Luna start or resume, and
leads and helpers get it on their next turn. Luna passes the new list to
Codex on each chat launch and in each lead or helper thread request. A fresh
Codex thread uses it immediately. On resume, Codex can retain the previous
developer message from the conversation until it rebuilds context after
compaction. Docker checks the current authorization on This PC independently.

The **System texts** tab lists each text and shows which version serves now.
The tab
offers **Compare with Luna's** and **Back to Luna's...** for overrides, and
the editor checks each text against the rules for its kind.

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
  and the tab names where, for you to move or delete.

## The window

The header shows the library folder, **Open**, **Change…**, **Default** and
layout status. Open the problem count for details about files, settings or
copies that need attention.

- **Placement:** select **Everywhere** or a project folder in **Where**,
  then choose **All accounts**, a provider, or an account in **Scopes**.
  Set a folder skill's reach to replace the outside reach, or choose
  **Use inherited reach** to go by the closest outer folder with a setting
  for that skill. A folder reach with no accounts keeps the skill out of
  every session there. Folder pages hold skills for Claude Code and Codex.
  A skill that does not run where the folder is says so in place of its reach,
  with a link to its **Runs on** choice.
  **Overview** shows the scope decisions for the selected location.
- **Session preview:** choose a place, a role and an account. **Place** is
  This PC or one of your environments, with its own accounts; a project folder
  in **Where** fixes it. Each line says what the
  session gets, where it comes from, or why it was left out: "Left out · This
  PC only" and "Left out · Environments only" come before any reach or role.
  Select **Show scope** to see the deciding placement, **File** to view the
  roles and places of that entry, or **System text** for the `environment`
  text. An environment that is stopped or not connected has no preview, and
  the line says which. In a short window, choose **Show** to
  expand the preview. Codex project configuration can affect delivery of
  additional instructions.
- **Files:** edit skills and instructions, and choose the roles they are
  written for and [where they run](#where-things-run). **Source**, **Split**, and **Preview** switch between editing
  and rendered Markdown. **Reload** reads the latest file from disk.
  **Open Placement** opens the scope where the file is configured.
  **Copy name** copies a name you can use in a chat. **Rename**
  changes the file's name and follows its placement. A skill's folder and
  its SKILL.md name go with it. **Delete…** moves the file into backups.
- **System texts:** see which text is served, compare an override with Luna's
  built-in text, or restore Luna's own text.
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
