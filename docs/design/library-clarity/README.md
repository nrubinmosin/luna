# The Library, as approved

The design the new Library is built from ([#254](https://github.com/nrubinmosin/luna/issues/254)),
as clickable static HTML: open `library.html` in a browser. The operator approved
it on 2026-12-23 over a second structure, one table of items and accounts.

A list of instructions, skills, hooks and Luna's texts. The page of an item opens
with one sentence saying who gets it; the ticks under it change that. **Check a
session** answers the opposite question: what does this session get, and why.

Decided with it:

- Equal hooks on several accounts are one entry. Each account has its own copy
  and is edited by itself. Equal means the same event, matcher and command.
- **Luna's texts** (the system texts) stay in Library as a group of their own.
- **New accounts**, one tick per CLI, stays in view. It is the only difference
  between "all" and "each one I have now".

The controls are those of [ui-polish](../ui-polish/README.md); `library.css` is
layout only. `library.js` holds the example data, the rules, the words and the
screens. The page links `kit.css` and the window's font inside the repository, so
keep the folders where they are. The bar above the window picks a scene, a window
size and the theme, and is not part of the design.

## What a tick says

| Box | Meaning |
| --- | --- |
| Tick | The account gets it |
| Dash | Chosen, but it does not get it now. The line under the ticks says why |
| Empty | Not chosen |

The sentence, the line in the list, the ticks and **Check a session** go by what
arrives, never by what is chosen alone (`real` and `gets` in `library.js`). Three
things stand between the two:

- **The account has a file of its own.** Luna leaves it alone. The sentence reads
  "Everyone except claude/lab gets this file, on This PC only. claude/lab reads
  its own CLAUDE.md instead." **Check a session** lists that file under **Gets**.
- **A main file for one place goes before one for both.** The sentence names it.
- **A skill has no SKILL.md.** "Nobody gets this skill", every chosen box a dash.

A hook says it the same way: "Should run on claude/home when a turn ends, but its
script is missing."

## Words

| Today | Here |
| --- | --- |
| Reach, scope, placement | Accounts: who **gets** it |
| Written for | Sessions: chats, leads, helpers |
| Runs on | Places: This PC, environments |
| Where, Everywhere | Folders; "The same in every folder" |
| Inherits, Scope has no tick, No reach | A tick or none; "Nobody gets this skill yet" |
| Except… | An empty box; "Everyone except claude/home" |
| All accounts, All Claude Code, All Codex | Every box ticked, **new accounts** too |
| Use inherited reach | Same as elsewhere, or Same as and the outer folder |
| Session preview, Overview | Check a session |
| System texts | Luna's texts |

## Where each rule is set

| Rule | Where |
| --- | --- |
| Every account, one CLI's, by name, or all but some | Item, **Accounts** |
| One main file per account and place, or none | Item, **Accounts**. A box says which file the account reads now |
| Which sessions, which places | Item, **Sessions** and **Places** |
| A skill in one folder: give, keep out, back to the outer choice | Item, **Folders** |
| Folders: add, remove, use for all of the parent | **Library folder**, **Project folders…** |
| Library folder: open, change, default | **Library folder** |
| Confirm a removal or a replaced library | A line on top; a question when choosing |
| Create; rename, copy name, delete | **New**; **More** on the item |
| Text: edit, split, preview, reload, save | Item, under the ticks |
| Luna's texts: change, compare, go back | **Luna's texts** |
| Edits from sessions: accept, reject, accept all, saved versions | **Review** |
| Hooks: add, edit, remove, per account; Codex's review | **Hooks**; **New**, **Hook…** |
| Shared hooks (#244) | Later: marked on a hook's page and in **New** |

### Accounts in an environment

- An account that exists only in an environment is one more box, with its name:
  "box in dev-box". Two environments with it: "box in dev-box, ci".
- A box is shown only where it can matter. An item for This PC only has no box for
  `box`; one for environments only has none for an account of This PC alone. A
  choice saved for a box that is not shown stays saved.
- Its hooks are in the same list: "Runs on claude/work and claude/box in dev-box".
  An account of one name here and there has two copies, so two rows.
- While the environment is stopped, the list says that its hooks are not shown,
  with **Start** beside it. The boxes stay as last known.

### A folder inside another

The closest folder with a choice decides. **Folders** draws the listed folders as
a tree and says for each where its answer comes from: "In shop\legacy: the same
as shop", with **Set apart**, or its own choice with **Same as shop** to give it
up. **Check a session** names the folder too: "Given in the shop folder, which
holds shop\legacy", and **Change** opens that folder's choice.

### What a click writes

Only the box that was clicked may change, for every account Luna knows, shown or
not. The code never writes the row back from what the screen shows.

- **An account.** Its name is added, or its exclusion taken out. Clearing it takes
  its name out, and adds the exclusion if a wider choice still covers it. A main
  file has no exclusions: there the account's choice becomes **None**.
- **New accounts.** This changes the choice for the whole CLI. Each known account
  that would change with it is written by name first, so that it does not.
- **Tick all** and **Clear all** replace the whole choice. They are the only ones.

So a named choice that repeats a wider one, such as `["all", "claude/work"]`,
looks like any other tick, and nothing on the screen needs to say more. It stays
in the settings until its own box, **Tick all** or **Clear all** is clicked.

## Links and contrast

The kit's accent on a card or a region is 4.8:1 to 5.8:1, and
[ADR-0036](../../adr/0036-gruvbox-aqua-look.md) asks 7:1 of body text. No blue of
the palette reaches it in either theme. Where a link is the only way to act, as
**Change** and **Set apart** are, the words take the text color and only the
underline takes the accent, 2 px thick: the words pass, and the underline, which
is no text, needs 3:1. The mockup draws every link of the Library so. A link that
only repeats a control beside it may keep the accent. Red words have the same
trouble (3.8:1 on a dark card): a red dot carries the color, the words stay in
the text color.

## No good place yet

- A choice broken by a hand edit, such as an exclusion in a main file's accounts:
  only a line under **N to fix**.
- **Move rules** or **Keep old name** when an account is renamed stays in Accounts.

Today's checks stay as they are and are not drawn: overwriting after a change on
disk, unsaved text after a restart, a write that was cut short, a Codex config
with no room for a file, hooks that Codex turned off or that change place on a
removal, and the line that says a CLI runs no hooks at all.
