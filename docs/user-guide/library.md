# Library

Luna keeps a library of your own: instructions files, each with a name, and any
number of skills, in a folder of its own (`library` in Luna's data folder) or
one you choose, such as a repository of your dotfiles. Open **Menu → Library**
in the title bar. It has three views:

- **Everything** lists your instructions, skills, hooks (the library's and
  those your accounts have themselves) and Luna's own texts. Pick one to see its page: a sentence that says
  who gets it, the boxes that change that, and its text.
- **Check a session** answers what a session gets and why.
- **Review** holds the edits sessions made, for you to accept or reject.

## Who gets an item

The page of a skill or an instructions file opens with one sentence, such as
"Only claude/work gets this skill. Not in the shop folder." It says what
sessions really get. Under it are the rows that decide it:

- **Accounts**: a box for each account, by CLI, and one for its **new
  accounts**, those you add to Luna later. A click changes that box and no
  other. **Tick all** and **Clear all** replace the whole choice. An account
  that only a stopped environment has is not shown: it goes by **new accounts**
  and changes with it, and the row says so.
- **Sessions**: **Chats** you start, **Leads** and **Helpers**
  ([below](#whose-sessions-chats-leads-helpers)).
- **Places**: **This PC** and **Environments** ([Where things run](#where-things-run)).
- **Folders**, for skills: project folders with a choice of their own
  ([Folders](#folders)).

A box has three states. Ticked: the account gets it. Empty: it was not
chosen. A dash: it was chosen, but the account does not get it, and the words
beside it or below say why, such as "reads its own file". A click on a dash
takes the choice back. For an account you have just added in an environment, a
dash can also mean that its copy is being laid out. The page changes by itself
once it is there.

An account that is only in an environment has the environment's name beside
it. An environment that is stopped or not connected is named with the reason
where that matters, since Luna cannot tell what its folders say. **Start**
starts a stopped one, **Try again** asks one that did not answer.

**Check a session** asks the other way round: pick a kind of session, an
account, a folder and a place, and read what it **Gets** and **Does not get**,
each with the reason and **Change**, which opens the page or the folder where
that is decided. Codex's settings in a project can still change how
instructions arrive.

## Edits from Docker environments

This PC owns the Library. Every environment gets an editable copy in
`/home/agent/library`, beside the separately mounted `~/projects`.
A helper can work in a skill's folder there. An edit or
[MCP proposal](#proposals-from-sessions) takes effect in its originating
environment, even offline.
Luna checks for edits when turns and sessions end, on connection, before
layout and about once a minute. Changes on This PC reach clean items in
connected environments automatically. Update an older environment first.

Open **Library → Review** on This PC to see incoming edits. The button shows
how many wait. Review lists the pending items on the left; pick one to read
it on the right. In a narrow window the list and the edit take turns, and
**‹ Edits** goes back to the list. With nothing pending it reads "Nothing to
review". Over the diff stands where the edit was made, by which sessions,
and which of them asks you to accept or reject it. The unit of review is the
whole skill folder, one instructions file or one system text. Luna first
lists every file the edit changes, adds, deletes or moves, then shows the
change in each, every change of a file by itself: lines that go behind `−`,
lines that come behind `+`, up to three lines around them, and how many more
are the same on both sides between one change and the next. Of two long texts
that have little in common, the whole of what differs is shown as one change. A
file's own lines are set in behind their mark; what begins at the edge is
Luna's. A name that wraps stays set in too, and a long gap in one is counted
(`[60 spaces]`). That text may include instructions you did not write. A file with no
text to show has its size and SHA-256 on both sides, and so has a text that is
not in UTF-8. Select **More** to see the rest. **Accept** and **Reject** stay
dim until you reach the last page and tick each file that has no text to
show, and a line over them says what is left to do. Luna escapes invisible
formatting characters.
If the edit is replaced while you are reading it, open the new version
and read through its last page before deciding. New requests are marked in
the list without moving the open edit.

A skill can do more than give text. Where an edit adds or changes something
that runs or is allowed without asking, Review names it above the diff:

- tools that the skill allows without asking (`allowed-tools`);
- a command that runs when the skill is used;
- a subagent that the skill starts (`context: fork`);
- tools that Codex may add to the account as an MCP server;
- a changed file that the skill can run by one of these;
- the top of a skill's file (its front matter) that Luna cannot read, which
  may have any of them.

What the skill itself says, such as a command, stands in a box under Luna's
line, each line of a longer command behind its number. A long one is cut, and
the line says how long it is. Tabs, carriage returns, invisible characters and
the spaces at a line's end are spelled out, and the line says that too. The diff
then has all of it, and shows that file's unchanged lines as well. Past six changed files Review gives their number.

Read those lines, then accept or reject the edit as any other. Where they do
not all fit in the window, **Accept** stays dim until you have scrolled to the
end of them, and the line over the buttons says so. **Reject** does not wait for
that. Hooks and the
files of a Claude Code plugin are different: no session can add or change them,
and Review offers only **Reject**. To have them in a skill, put them into its
folder yourself (**More → Open its folder**) or write them in the editor. The
same goes for an edit that brings more than 64 such things. The skill's page
names what it has of all these.

- **Accept** replaces that item on This PC, lays it out here and sends it
  to other environments. A conflict means This PC changed since the guest
  received its copy. Accepting still takes the guest version.
- **Reject** keeps This PC's version. A later guest edit needs its own
  review.
- A session on This PC with Luna tools can ask for a decision. Review
  shows the session and its request. After two minutes the request
  expires. The edit stays pending until you click **Accept** or **Reject**.
- **Confirm layout** names the environment and what it is about: the last
  copies of a kind that would be removed there, each with its account, or the
  items of a replacement Library folder.

**Accept N simple edits…** accepts every edit that a single **Accept** could take
without a look of its own, after one confirmation. "Accept N simple edits?"
gives the totals (edits, files added, updated and deleted), then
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
- "This edit adds or changes hooks in …" or a plugin file. Review offers only
  **Reject** for these.
- "It can run commands or allow tools without asking." Review names what the
  edit brings. Accept it on its own if you want it. Another reason, such as a
  binary file, is said after it.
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

The button is dim when no edit is simple ("None of these is a simple edit:
decide on each by itself."), or when Luna cannot put the batch together,
with the reason under the heading. **Accept N edits** applies exactly the
versions listed. If anything changed meanwhile (a new or withdrawn edit, a
file on This PC, the layout), Luna accepts nothing and shows "Review
changed. Refresh the list before accepting."; a changed choice of accounts
counts too. **Refresh list** shows the batch as it stands now.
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
in its data folder for 30 days after the edit was decided, `Review batch` folders
among them, then removes them and names each in luna.log. Days without Luna
running may not count, so they can stay longer. What an edit still waiting
in Review needs stays however long it waits. To keep a version longer, copy it to
another folder, or give its `Review batch` folder another name.
If an item on This PC is excluded, Review explains why Accept is
unavailable. You can still review the other edits.

The environment's page in [Environments](environments.md) shows the Library's
progress and skipped items. Further exclusions appear in luna.log. Luna ignores Git metadata and temporary files. An
unfinished skill without SKILL.md, a link, a name that cannot travel
or an oversized file excludes the affected item from exchange. Other
items still travel. Limits are 1 MiB per file, 2 MiB per item and 4 MiB,
512 items and 4,096 files per snapshot. If a previously used inventory
folder disappears, delivery pauses until you restore it.

**Remove** saves pending edits from the stopped volume for review on This PC.
If Luna cannot read or save them, it keeps the volume. Repair the problem and
try again. Ticking **Remove it without saving its Library edits** skips this
protection and deletes the volume. Deleting a volume in Docker Desktop also
bypasses this protection.

## Proposals from sessions

A chat with **Luna tools** or a lead can list its target's Library with
`luna_library_list`, including roles, the current versions and any pending
edits. Excluded items show a reason. `luna_library_get` gives the file names
and sizes and reads one file at a time. It starts with `SKILL.md`, the named
instructions file, or the system override's `TEXT.md`, which comes with Luna's
own text of the same name to compare. The output gives
only the name and size for binary files. A text too long for one answer is in a
file the answer names.
An excluded item has no version. System texts bundled in Luna have no
Library file until you add an override.

With `luna_library_propose`, a session sends the version it read and only
the files it wants to change. A new item has no base version. An edit that
has fallen behind must be made again against the current version. A
session can have up to eight proposals awaiting review per target.
It cannot add or change a skill's hooks or plugin files, and is told to leave
them to you. Front matter that Luna cannot read is refused too, with how to
write it.

On This PC, a proposal goes straight to **Library → Review**. In an
environment, it changes that environment's working copy at once and goes
through the same exchange as a direct file edit. An environment proposal
writes only its changed files. Deleting an item there removes its Library
files and preserves local metadata such as `.git`. Deliveries and Reject
also preserve that metadata in the environment. The inbox holds up to
16 MiB of staged file content per target.
Review shows the target, up to eight contributing sessions, the count of
further authors, and whether files were changed without Luna's tools. Names
an environment gave are marked "as dev-box says": Luna cannot check them.
**Show reasons** shows why each session made its change, in its own words
and in quotation marks.
Returning an item to its base withdraws the pending row.
Proposals survive the session and a Luna restart. Accept or reject them using the same Review
controls as edits from an environment. Only **Accept** applies a proposal
to This PC and lets it reach other environments.

## Where things go

- Each skill and instructions file goes into the accounts you pick: every
  account, every account of one CLI, or accounts by name. A name applies to every
  target with that provider and account name. When you rename an account,
  choose **Give them to the new name** or **Leave them with the old one**
  to leave them in place.
- Luna keeps the choice as short as it can. With everything ticked it is saved
  as every account, those you add later too; clear one box and that account
  is saved as an exclusion. In `settings.json`, exclusions start with `!`.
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
  Ticking an account on one file's page takes it from the file it read until
  then. Clearing it leaves the account with no file: no other file steps in
  unless it is ticked as well. A chosen file that is no longer in the library
  gives nothing, and the next wider choice is read in its place.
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

Under **Places** on its page, or when you make a new one, choose **This PC**,
**Environments**, or both. Environments means every Docker environment, those
you add later too. Everything starts in both, and at least one place stays on.
What runs in one place says so in the list.

The place comes before accounts, folders and roles. A skill for environments
only is on no account of This PC, whatever its reach or a folder's setting
says, and its saved reach counts again when you turn This PC back on. So with
two instructions files, one only for This PC and one only for Environments, you
can tick every account on both: each account gets the one for where its session
runs.

You can split one instructions file in two without a gap. Say `main` runs in
both places and every account reads it. Make `pc-rules`, turn off
**Environments** for it and choose **Tick all**: sessions on This PC get
`pc-rules` at once, and `main` goes on in environments. The page of `main` then
says that it is read in environments only. For the same accounts a file for
one place always goes before one for both. A choice for one account still
decides before one for all. Choose **Tick all** on `main` to use it in both
places again. If you then choose an Environments file as well, `main` has no
place left and nobody reads it.

A change takes effect at once: Luna lays out copies where the file runs now
and takes out those where it no longer does. If those are the last copies of
their kind, layout waits for **Take them out…** first
([When it is laid out](#when-it-is-laid-out)). Until you confirm, sessions have
the skills hidden, but still read the instructions file that is in their
account. Two copies can outlast that:

- If you edited `CLAUDE.md` or `AGENTS.md` in the account by hand and no other
  file goes there, Luna leaves it, and sessions on that account keep reading
  it. Delete it yourself if you don't want it.
- Codex accepts only a limited list of hidden skills. With very many copies
  waiting, a Codex chat can still see the last of them until you confirm. Skills
  you keep from it by role or folder go into the list first.

Luna refuses a change that would give one scope two instructions files that run
in the same places, or that would leave any file with no account, and says
which. Change the accounts of one of them first.

If you delete a file for one place from the library folder yourself, the
accounts it was chosen for keep that choice: **Check a session** says that the
file is missing, and their sessions in that place get none. Tick those accounts
on another file, or choose **Tick all** on the one for both places again.
While such a file is missing, a click on **new accounts** cannot always leave
the accounts you have as they are: Luna cannot save that an account reads a file
for both places in one of them only. The row then says before you click which
accounts would change and what they would read.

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
either, but until you **Update** it, its sessions can still get one it already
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

Each skill and instructions file has a **Sessions** row on its page:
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
  They reach only sessions Luna starts, not one you start by hand. More than
  one of them can reach the same account.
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
to everyone who works on it. On a skill's page, choose **Add a folder** in the
**Folders** row and pick a folder. Folder settings apply to skills only.
Instructions follow the account and session role. Skill settings apply to
everything inside, including repositories added later. Worktrees follow
their original project's folder even when checked out elsewhere, and so do
submodules and other repositories inside a worktree.
When a listed folder inside sets a skill for itself, its setting decides
there.

The **Folders** row names each folder where the skill is not the same as
elsewhere, and who gets it there. **Change** opens its boxes: only the accounts
on the side where the folder is. A folder inside another one that decides says
"the same as" that one, with **Set apart** to give it a choice of its own.
**Same as elsewhere** gives a folder's choice up.

**Library folder → Project folders…** lists all of them, This PC's and each
environment's, with what each one sets, the repositories found inside and
**Remove**. A folder with choices of its own goes only once you confirm: the
question says which skills lose theirs. **Add a folder…** there lists one before
you set anything for it.

In a Docker environment **Add a folder** opens the environment's own
folder browser, with paths under its home displayed as `~`. Choose an
existing folder under `~/projects`. Its choices are ignored if the folder later
resolves outside `~/projects`. A skill that only an environment's folder gives
says so in its sentence: "Only in the shop folder in dev-box". An environment
that is stopped, still connecting or on an older build is named with that
reason. One on an older build needs an **Update** before you can edit its
folders.

The accounts, sessions and places of a skill, and its files, are edited on
This PC and delivered to environments.
If a skill rename cannot reach an environment, Luna names it in the result.
Its folder settings can still use the old skill name. A This PC account
rename names environments whose independent folder rules may need review.

When a listed repository shares a parent with other repositories, choose
**Use for all of <parent>** to move its skill settings to the parent in one
step. The link is in **Library folder → Project folders…**. If both folders set the
same skill, each keeps its setting and the list names the skills that stay on
the repository. Luna removes the
repository from the list once all of its settings have moved. Skills that
move use the parent's plugin name when delivered from that folder. Luna
keeps the child listed and its Codex plugin available until the moved
skills and their manifest are ready. If preparation fails, Library shows
the layout error and you can try again. A parent folder that does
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
- A folder's own choice starts with the accounts whose sessions there get the
  skill now. With no account ticked, the folder keeps the skill out of every
  session there. Giving the choice up restores the closest outer folder's, or
  the skill's own accounts when no outer folder has one.

Listed folders control skills on Claude Code and Codex. Both CLIs get library
instructions by account and role. Luna logs old folder choices on first
load in each process. The next settings save drops choices once they have
been logged.

## Copies and changes

The library is the source of truth and every place holds a copy. Luna remembers
what it wrote where, and only that makes a copy Luna's: anything else in a
place, a file of yours or of a CLI's that Luna did not write, stays as it is,
and the library's copy does not go there while it is. The account then has a
dash and "reads its own file"; it clears once the file is gone (the library's
copy then goes there) or once you clear the box.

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
problem and Luna pauses layout for every account. Use **Choose another…** to
select another folder, **Use Luna's default** to return to the default folder or
**Try again** once you have put it back. This also happens
if `skills/` or `instructions/` disappears while Luna still tracks copies
of that kind. A missing subfolder with no tracked copies of that kind is
normal. Save and New are unavailable while the window shows a source
problem.

If Luna's own `settings.json` cannot be read, Luna does not know who gets what,
and Library says so with the file and the reason. No copy is written or taken
out, and nothing can be changed, folders on This PC included, until you correct
the file and choose **Try again**. Library shows no entries if the file was
already broken when Luna's core started. If it broke later, the choices shown
are the last ones Luna read.

On first run, opening the default library folder or creating
its first entry can make the folder.

Luna remembers which directory you selected or last laid out from. If that
directory is replaced, such as by retargeting a junction to a backup, or the
configured path changes outside the window, Luna keeps existing copies and
asks you to choose **Replace them…**. Folder skills and role-specific instructions
from the new source wait for confirmation too. Sessions use Luna's bundled
role texts and note while waiting, and keep hiding installed skills according
to their role. **Choose another…** requires a folder Luna can open and identify. It
accepts that identity even if the inventories need repair. The
first layout with a new or older ledger remembers the directory without asking.

To clear the library on purpose, empty `skills/` and `instructions/` and
leave both subfolders and the root in place. If there are tracked copies
of a kind and no readable entries to lay out for that kind, Library says how
many copies would go and from which accounts. **Take them out…** names each
skill, and the instructions, with their accounts, and asks once more. All layout waits,
including layout from other edits. Sessions still start with the copies
already in their accounts. To delete the last skill in the window, use
**More → Delete…**, then choose **Take them out…** when it appears. An ordinary
removal can still happen during a file-by-file move if a pass reads the
library after some entries have already gone.

If `library-state.json` is damaged, Luna goes on from the copy it keeps
beside it, `library-state.json.kept`. Where that copy is missing or older
than the damaged file, Luna sets the damaged file aside as
`library-state.json.unreadable`, and layout waits: restore a readable ledger
at the original path to resume it. You can also move the `.unreadable` file away to
let Luna start a new ledger. The old ledger records which copies Luna
owned. With a new ledger, Luna can adopt copies that match the library.

## Shared hooks

A hook is a script a CLI runs by itself on an event, such as before it uses a
tool, outside its sandbox and without asking. A shared hook is kept in the
library once, with its script, and you tick the accounts that get it, on This PC
and in your [environments](#shared-hooks-in-environments). One edit then reaches
them all.

**Nothing runs before you let it.** **New → Shared hook…** takes the event, a
matcher, the timeout, what runs the script (`bash`, `sh`, `pwsh`,
`powershell`, `python` or `node`) and the script itself, typed or from a file.
**Look at it…** then shows all that your yes covers: the accounts, the exact
command each CLI gets, with the full path of the program, and the script to
its end. **Let it run** opens once you have scrolled there, with the wheel or by
the [keyboard](agents-and-tools.md#by-the-keyboard), which works as it does for a
helper's request. No session can add, change or approve a hook.

An edit asks again. The version you approved before goes on until you let the
new one run. What differs is marked: the old event, matcher, timeout, program or
command beside the new one, and in the script the lines that went and came. If
only the line endings changed, a line says so.

The script's lines are numbered. Where a line has no number, the one above goes
on. Long gaps are counted instead of drawn, such as `[120 spaces]` or
`13 blank lines`, so that nothing can hide behind them. A tab that is not a
line's indentation shows as `\u{9}`: spaces there may mean something else.

If something changes in your accounts while you read, Luna refuses the yes and
asks you to look again.

What your yes does not cover is what the script calls or reads. Luna runs a
copy of the script, with nothing beside it, so a script that looks for files
in its own folder does not find them.

**The page** says first where the hook runs, also where only an older version
of it still does, an entry changed by hand, a hook of the account's own with the
same script, or an account that is not here now. "Runs nowhere" stands only where
Luna knows of no account that runs it. Below is a box for each account, and beside it how the hook stands
there. A click changes that account at once and no other. Accounts you add to
Luna later start without it.

- **Runs**: Claude Code has it from the next turn, in running sessions too.
- **Runs in sessions Luna starts**: Codex. Luna answers its review for the
  version you approved, each time it starts a session. A Codex you start
  yourself asks once: type `/hooks` there. Codex sessions that already run keep
  the version they started with.
- **Codex asks**, with the reason, such as the switch for hooks in **Settings →
  Trusted folders** being off.
- **Off in Codex**, **All hooks turned off**, **Codex does not load this
  file**: as for [an account's own hooks](#hooks-of-your-accounts).
- **Not there yet**, **Not updated yet**, **Runs the version before**: Luna
  writes the hook, or its new version, before the next session, once no other
  one runs on the account. The button does it now. Where something is missing
  for the new version, such as its program, the row says so, and the one before
  goes on.
- **Still there**, **Still runs there**: Luna takes it out before the next
  session. The button does it now.
- **Not here now**: the account's folder is not where your accounts are. A hook
  in it goes on running there. Luna writes or takes out what is due once the
  account is back. If it never comes back, **Forget it…** drops it from the page.
  Luna then no longer takes the hook out: should the account come back after all,
  the hook runs there as the account's own, and you remove it on the account's
  Hooks page. Its script stays for 90 days. After that the hook may fail.
- **Changed by hand**: the account's file no longer has the entry as Luna wrote
  it. Luna leaves the file alone until you choose. **Put back…** writes the
  entry again and lists what else runs the script there, for you to take out.
  **Keep as its own** leaves what is there and clears the tick.
- **Waits for you**: taking it out, or its new version, would change what Codex
  keeps for other hooks of the account. **Take it out…** and **Update…** name
  them first. Until then the entry stays and runs.
- **Keeps its own**: the account has a hook with this script that has more to
  it than a shared one can hold.

**Events only one CLI has** can be chosen too. The other CLI's boxes are then
off.

A box cleared for Codex takes the hook out of the account at once, but a Codex
session that already runs keeps it until it ends.

**If the program is gone**, such as after an update that moved it, the hook runs
nothing. The page says where Luna found it now and asks for your yes again.

### Share a hook an account has already

**Share…** on the hook's page fills in the form from it and ticks every account
with an equal hook. Once you let it run, Luna's entry takes the place of theirs,
also when you changed the event, the matcher or the script in the form. If an
account has the same script in another hook as well, that one stays, and the
approval says that both run.
From then on Luna's own copy of the script runs: later edits to the old file
change nothing, and Luna leaves that file where it is. Share takes a command that
is one of the programs above and one script by its full path. For anything else
it says what stands in the way.

### Shared hooks in environments

Under **Accounts** each environment has a block of its own, with a box for each
account it last told Luna of. All start unticked. Luna sends a ticked hook there
with its script, and the environment runs it with its own program: the page says
"python, as found in dev-box". Your yes covers the script, not that program.

**It guards against mistakes there, not against the agent.** The agent's user
owns every file in an environment, so it can change the script, the entry and the
program. Do not count on a shared hook to hold back an agent that wants past it.

The page says that a hook runs there only while the environment itself says so:

- **Being laid out**, **Being taken out**: sent, with no answer yet.
- **Runs**: the environment has this version in the account. For Codex, **Runs in
  sessions Luna starts**, and **Codex asks**, **Off in Codex** and the like, are
  as on This PC. The switch for Codex is the
  environment's own, under its **Trusted folders** in Settings.
- **Does not run there**, or **Runs the version before**: sending it failed. Luna
  tries again while the environment is connected.
- **Written when it starts**, **Still there until it starts**, **In place**: the
  environment is stopped. The boxes work all the same. A hook you cleared is
  taken out before the first session, except where the row says that it waits
  for you or was changed by hand: that one stays until you take it out there. A
  new hook, or a new version, comes in the first
  moments after the start: **a session opened right then may miss it.** Claude
  Code has it from its next turn, Codex from its next session.
- **Not known now**, **Not there yet**, **Still there**: the environment does not
  answer, or did not take Luna's last message.
- **May be there until it starts**, **May still be there**: Luna sent the hook and
  heard nothing back, so it may run there. The row stays until the environment
  says that it is gone.
- **Does not run**: something is missing there, such as the program. The row
  says what.
- **Not done**: the environment could not read or change the account's settings,
  or read the script. Its log says why, and Luna goes on trying. If the log says
  that a helper's exit is unconfirmed, that helper may still be at the account's
  files: a hook you cleared stays and runs meanwhile. Restarting the environment
  ends that.
- **Changed by hand**: the entry in the account's file is not as Luna wrote it.
  Luna leaves it. The row names the file: take the entry out there, and Luna
  writes its own again, or clear the tick.
- **Keeps its own**: the account there has a hook of its own with the same
  script, in the file the row names. Take that one out there, or clear the tick.
- **Not there**: the environment has no such account now, or had none when it
  last answered. An account renamed inside starts unticked under its new name,
  and Luna takes the hook out of it, unless someone changed the entry by hand:
  that one goes on and is listed under
  [Hooks of your accounts](#hooks-of-your-accounts) for you to take out.

What needs you there, such as **Changed by hand**, stays on the page while the
environment is stopped or silent, with a note that it is what was last said.

If an entry was removed by hand there, Luna writes it again while the box is
ticked. "Update dev-box first" means that its Luna is too old to take hooks: you
can clear a box there, and set none until you update it. A hook you cleared goes
once it is updated.

No session in an environment can add, change, tick or share a hook, and nothing
an environment sends back becomes one. An environment takes 64 hooks at most.

### Rename and delete

**More → Rename…** keeps the accounts and asks for no new yes. **Delete…** takes
the hook out of every account at once and keeps it in the backups for 30 days.
It first names each account and what happens there, one that is not here now
and those in environments included.
In a Codex account where that would change other hooks, the entry stays until you
confirm it on the page.

### The files

The library's folder has each hook in `hooks/<name>/`, as `hook.json` and the
script, for you to read or keep in a repository. It never runs from there. If
the files change, by an editor or a `git pull`, the approved version goes on and
the page says **Changed in the library folder**: **Look at it…** opens the
approval of what is there, **Put it back** writes the approved version again. A
hook that came with the folder is listed as **Not approved yet**.

Two hooks cannot be the same, script and all: tick more accounts for the one
you have.

- **A Claude Code older than 2.1.139**, started outside Luna on an account with
  a shared hook, runs the program without the script and hands it the event.
  Such a version has to be updated or kept off those accounts. Luna starts none
  that old.
- **Uninstalling Luna** leaves the hooks in your accounts, where they go on
  running. The uninstaller asks first, also for a hook you kept as an account's
  own. To stop them, take them out of your accounts before you uninstall.

## Hooks of your accounts

**Everything → Hooks** also lists the hooks your accounts have themselves, on
This PC and in each environment that answers. What Luna wrote for a shared hook
is on that hook's page instead. **Open in Library** on an account's page in
Accounts leads there: to the first hook the account has, or to a page of its own
where it has none. **New → Hook…** from there is for that account. Luna gives a
hook the name of the script it runs.

Hooks of several accounts are one entry only when everything they do is the
same: the event, matcher, command, timeout and every other setting in the file.
Each account still has its own copy: under **Accounts with this hook** every one
has its state, **Edit…** and **Remove…**, and a change to one leaves the others
as they are and makes it an entry of its own.

**Add to another account…** opens the form with the same hook, for the accounts
that can have it. It is there only where the new hook would do the same. The
button is off, with the reason beside it, for a hook with settings the form does
not have (such as `args`, `async` or `commandWindows`), for a command of more
than one line, for an event the other CLI does not know, and between This PC and
an environment where This PC is not Linux.

**Reload** on the page reads the files again.

A hook goes by the name of its script, or by its first word where it has none. A
file the command only writes to or reads from does not count.

The page shows each hook's event, matcher, command and timeout. Characters
you could not see otherwise, such as a zero-width space, are shown by their
code. Claude Code keeps hooks in `settings.json`. Codex reads both `config.toml`
and the `hooks.json` beside it. Hooks of a project or a plugin, and those Luna
gives a session for its status, are not in these files and are not listed.

**New → Hook…** and **Edit…** open a form for a command hook. **Remove…**
asks first. Each writes that one hook and leaves the rest of the file as it
is: the order of keys, comments, line endings and anything Luna does not know.
A comment goes only with the hook that it is in. Where a change to
`config.toml` cannot keep another one, Luna makes no change and points you to
**Edit…** on the account's page in Accounts.

- A matcher belongs to a group of hooks. Changing it for one hook of several
  moves that hook to a group of its own. Changing the event also moves the
  hook, to the end of that event's list.
- Other types of hook, and commands of more than one line, are listed with
  their fields and can be removed. Change them with **Edit…** there, or for
  `hooks.json` in another editor.
- A Codex hook on Windows runs its `commandWindows` where it has one. On
  Windows the page and the form then have that field, and
  show `command` as one more field that is kept. Elsewhere it is the other way
  round.
- A new Codex hook goes to `hooks.json` when only that file has hooks, and
  otherwise to `config.toml`.

**Script missing** marks a command that names a script by its full path when
no file is there. Luna looks only at a path it can read from the command
without a shell, on the computer or in the environment the account is in. It
gives no verdict on anything else: a variable, a relative path, a path with
an escape or a doubled quote in it, a network share, or a drive that does not
answer within a second. On Windows it also gives none on a mapped network
drive, a removable drive or a path behind a link. No mark therefore does not
mean that the script exists. Luna never runs the command.

Codex runs a hook only after you approve it there, with `/hooks`. The page
says **Needs review in Codex** for one that is new or was changed since, and
**Turned off in Codex** for one you turned off. Some hooks always say that they
need a review, even after you approved them, because Luna cannot tell what the
approval covers: one with a field that Luna does not know, one that calls an
MCP tool with a number such as `1.5` or `1e5` in its `input`, and one written as
a list. Where Luna cannot work out Codex's answer otherwise, it says nothing.
Luna does not approve hooks here.

Codex keeps what you approved or turned off by a hook's place in the file, not
by the hook. Take one out, and the next one of that event takes its place and
what was kept for it. If that changes anything, Luna asks before it saves and
names every hook with what happens to it. Those that will be turned off, or are
no longer turned off, come first, and then those that need your review again.
The same goes for a change of event or matcher that moves a hook, and for a new
hook that lands on a place still turned off. A new or changed hook that Codex
still trusts at its place runs at once, without a review, and Luna says that
too.

Some hooks never run, and the account's line says so:

- Codex does not start with a `config.toml` that does not parse. Then nothing
  runs on that account, hooks in `hooks.json` included, and **Check a session**
  has nothing under **Gets** for it.
- Codex does not run hooks of the types `prompt` and `agent`.
- `disableAllHooks` is on in Claude Code's `settings.json`, or `hooks` is off
  under `[features]` in Codex's `config.toml`. The second turns off the hooks in
  `hooks.json` too.
- Codex loads no hook at all from a file that has something in it that Codex
  does not know, such as another type of hook, or a key like `$schema` at the
  top of `hooks.json`. The line names it.

**N to fix** lists what you would not expect: a missing script, a hook that waits
for your review, one of a type Codex does not run, a file Codex loads no hook
from, and hooks in `hooks.json` that `config.toml` turns off. Hooks turned off in
their own file, or one by one in Codex, are not listed there, since you did
that.

A file that cannot be read, or that has more hooks than Luna lists, is named in
the list, on the account's hooks, in **Check a session** and in **N to fix**. An
account whose settings file cannot be read takes no new hook until you correct
the file: **Open the file** beside the message opens it in the editor set in
**Settings → Window**. For an environment's account, **Edit it in Accounts**
leads to that account's page, where its settings are edited. From the form of a
hook it first asks whether to throw away what you typed.

Close any Luna session using the account before you change its hooks. If the
file changes on disk while the form is open, Luna reads it again and keeps
what you typed. The form also stays when accounts come and go. If its own
account goes, such as when its environment stops, you cannot save, but your text
stays: wait for the account to come back, choose another one for a new hook, or
copy the text. An account that copies its settings from another always shows the
warning that the next copy replaces a change, or brings back a hook you removed.
`hooks.json` is never copied.

## System texts

Some texts in the library are no entries of yours to lay out but Luna's own,
which you may override, each with one file for every session it is served to:

- **`environment`** is for Docker environments only. Luna adds it to chats
  (including quick chats), leads, and helpers on either provider. To replace the
  built-in text, save plain Markdown up to 8 KB in
  `system/environment/TEXT.md`. Luna adds the environment name and the
  **Folders of This PC it may read** from
  [its page](environments.md#what-an-environment-holds) separately.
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

**Everything → Luna's texts** lists each text and shows which version serves
now. A text's page has **Show Luna's version** and, for overrides, **Go back to
Luna's version…**, and the editor checks each text against the rules for its
kind.

- **Luna's own** is built in, of its version: the page says which, and the
  first 12 characters of the text's SHA-256.
- Picking a system text puts your override, `system/<name>/TEXT.md` in the
  library, in the editor; where there is none yet it starts from Luna's text, and saving
  makes it yours. The editor checks it as you type, as Luna checks it before
  serving it. The page then says that it is your version. Only that
  file is read and served.
- **Yours is broken** when it does not do (too large, not UTF-8 text, a note
  of more than one line or with a bracket, a link, a file not of your own
  making): it is saved all the same, but Luna's own is served in its place,
  and the page says why. A file over its cap is not saved from the editor at
  all.
- **Show Luna's version** shows Luna's own text over yours, which stays in
  the editor (no diff), to see after an update what Luna's own has that yours
  lacks; **Hide Luna's version** puts it away.
- **Go back to Luna's version…** asks first, then moves your override's folder into Luna's
  backups, kept 30 days like any file the library replaces. Where the backups
  are on another drive than the library, it is copied there and checked; if a
  save changed it meanwhile, it is kept aside in `system/` instead, not served,
  and **N to fix** names where, for you to move or delete.

## The window

The title bar has the three views, **N to fix** and **Library folder**.

- **N to fix** is there when something does not work as you chose: an item no
  session gets because it cannot be read, an account that reads a file of its
  own, a hook whose script or program is missing, a shared hook that was changed
  in an account or waits for you, a file whose hooks cannot be read, a copy Luna
  could not write. Each has
  **Open**, which leads to where it is put right.
- **Library folder** (**Folder** in a narrow window) shows the library's folder and whether every copy is up to date.
  Under it: **Open it**, **Choose another…**, **Use Luna's default** and
  **Project folders…** ([Folders](#folders)).
- **The list** has one line under each name with who gets it. The row above it
  narrows the list to one kind, **Find** to a name. **New** makes a skill, an
  instructions file, a hook of one account or a [shared hook](#shared-hooks). A new skill starts with every account ticked, a
  new instructions file with none, and you can change that before **Create**.
  The sentence in the form says what the choice will do.
- **More** on a page has **Rename…**, **Copy name** (a name you can use in a
  chat), **Open its folder** for a skill and **Delete…**, which moves the item
  into backups. A rename keeps the choices made for the item. A skill's folder
  and the name in its SKILL.md go with it.
- **In a narrow window** the list and the page take turns: pick a line to open
  its page, and **‹ List** goes back.
- **At the end of the page, the editor:** the item's text, Markdown highlighted,
  with Save (Ctrl+S, Cmd+S on macOS). **Source**, **Split** and **Preview**
  switch between editing and rendered Markdown. **Reload** reads the latest
  file from disk. A system text is checked a moment after you stop
  typing and saved even when it does not do yet; a SKILL.md is not checked.
  Anything that would replace or close the editor with unsaved text asks first,
  with **Save**, **Throw away** and **Cancel**: picking another item, Rename…,
  Delete…, going back to Luna's version, another library folder, closing the
  window. Switching to another view keeps the text. If the file was changed on
  disk since you opened it (by another editor, say), Save writes nothing and
  keeps your text: Reload takes the file as it is now, Overwrite saves yours
  over it.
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
