# ADR-0047: This PC decides where a library entry runs, and every core holds to it

- **Status:** Accepted
- **Date:** 2026-12-22

## Context

One library serves This PC and every Docker environment
([ADR-0040](0040-one-window-for-all-targets.md)). Rules about Windows, its
shell and its drives mislead a session in a container, and rules about a
container mislead one on This PC. Reach cannot tell them apart: it names
accounts, and an account of one name can exist in both.
[ADR-0045](0045-environment-facts-and-library-rules.md) announced a separate
**Runs on** placement for that.

An account has one instructions file, so the place has to be settled before
the closest reach wins, or a file for the other place would take the slot
from the one meant for here. Cores of different builds share the settings:
an environment keeps its core until **Refresh**, and Luna itself can be
rolled back. An environment also writes to its own Library copy and proposes
the result, so what it lacks or changes must not decide for This PC.

Three storage forms were on the table: front matter in the file, which Codex
and Claude Code would read as text and an environment could edit; selectors in
the reach (`env:claude/work`), which an older Luna would take for an invalid
reach and which make every closeness rule two rules; and a map of its own.

## Decision

`library.runsOn` in This PC's `settings.json` keeps the place by kind and
name: `{"instructions": {"pc-rules": "thisPc"}, "skills": {"deploy":
"environments"}}`. An entry that is not named runs in both places, which is
how every existing entry starts; both is never written, and a word Luna does
not know makes the settings unreadable instead of being guessed at.
**Environments** is every environment, present or future. System texts have no
such choice: `environment` runs in environments only, the others in both.

**The place comes first.** `LibrarySettings::at(place)` (`settings.rs`) gives
the settings without the entries that do not run there: out of the reaches,
the audiences and every folder's rules. A layout pass (`pass.rs` `units`), the
overview and a session's start (`folders.rs` `folder_args`) work on that, so
no folder rule, unresolved folder or choice of an account's instructions can
bring an entry back. The saved reach is kept.

**One place goes before both.** Account instructions compete only where they
run. The closest selector decides first. At the same selector a file for one
place wins there over a file for both and over **None**, which keep their
saved reach and go on in the other place. `at` takes the selector from them,
so the pass, the overview and an environment's settings all follow one rule.
Splitting one file in two therefore leaves no gap: with `main` in both places
for all accounts, choosing `pc-rules`, for This PC only, gives `pc-rules` here
and leaves `main` to environments. Choosing a file for both, or **None**, takes
the selector from every other file. Choosing a file for the last place that a
file for both had left takes the selector from it as well (`reach.rs`
`choose_instructions`). The command for a choice names the one selector the
person clicked, never a whole reach, so a choice in one scope changes no
other. Two files that run in the same places, or a file for both and **None**,
cannot share a selector. A change of place is refused, with the names, only if
it would make such a pair or leave any file, the changed one or another, with
no account at all. A file for both beside one for a single place is neither,
so every step of splitting a file in two can be taken back.

**Who decides, who enforces.** Only This PC sets a place
(`library_set_runs_on` is refused in a guest core). Each core applies it to
its own copy: `runs_on::here` is Environments in a core that lives on an
environment's volume and This PC in any other. An environment is told with the
shared settings (`environments/seed.rs`) the whole `runsOn` map, which its own
folder rules need, and no reach or audience of what runs only on This PC.

**What an environment receives.** Only its own entries. The exchange's
manifest for environments (`exchange.rs` `Manifest::for_environments`) leaves
out what runs only on This PC, so nothing depends on the environment's core
knowing the setting. An item that becomes This PC's alone is archived in the
environment and removed there like any item This PC no longer offers.

**What an environment can propose.** Its submissions carry no place. An
item's absence there is not a deletion: only a journaled operation is one, and
a delivery that removes an item journals none. For an item that runs only on
This PC, an environment's delete, rename, rename onto its name, and new item
of its name cannot be accepted, one by one or in Accept all; Review gives the
reason and offers **Reject** (`exchange/host.rs` `Row::refused`). An edit of
the content can be accepted only if it names the version This PC has now as
its base, which takes having had that text: a conflict or an unknown base is
refused like the rest. Accept all leaves even a good one to be reviewed by
itself, with the reason that the item now runs only on This PC. Accepting it
leaves the place alone. An accepted rename carries the place to the new name
before the files move. An accepted deletion clears the item's place, reach,
roles and folder rules, as deleting it here does.

## Consequences

- **An environment with an older core** ignores `runsOn`. It receives no file
  and no reach of an entry that runs only on This PC, but until its
  **Refresh** its sessions can still get one it already has:
  - while removing the last copies of a kind waits for confirmation, since it
    does not hide copies left behind;
  - while the item has an edit there that was not sent or decided, since the
    file then stays in its Library, and a folder rule made in that environment
    still gives it.
- **An older Luna on This PC** ignores `runsOn` and runs everything in both
  places again. Its next save of the settings drops the key, so the places
  have to be set again after going back up. Two files that were each the choice
  of all accounts compete there, and the first by name wins.
- A change lays out and removes copies at once. The last copies of a kind wait
  for the confirmation any such removal needs, and all layout waits with them.
  Until then sessions have the skills hidden: every copy the ledger says Luna
  laid out whose skill does not run here now, or is no longer in the library
  under that name (`runs_on.rs` `left_behind`), so a rename or a deletion in
  between does not show it again. A CLI reads an account's instructions file by
  itself: the old file is read until the removal is confirmed.
- **An account's instructions file edited by hand** is the person's. When
  nothing else is to go in its place, Luna leaves it there, and sessions on
  the account go on reading it after the change and after any confirmation.
- **Codex takes a limited list of hidden skills** on its command line
  (`CODEX_HIDE_MAX`, 3 KB of paths). Copies past it stay visible to a Codex
  chat until they are removed; the session's applied list names them.
- **An environment that is running but not connected** keeps what it had until
  it is connected again, and can go on editing it. An edit made there after
  the change is offered like one made before it, and can be accepted by itself
  if This PC's version has not changed.
- **A file for one place that is deleted from the library by hand** keeps its
  scopes in the settings. Until another choice is made there, a file for both
  places does not come back in that place, and nothing is laid out for the
  scope: `at` works on the settings alone, also for an environment's, and does
  not know what the library holds. Session preview says that the file is
  missing (`missingInstructions` in the overview).
- **None** in Placement covers both places, except where a file for one place
  is chosen beside it.
- Environments learn the names of This PC's own entries from the map, never
  their text. A skill's name is not a place for a secret.
- The place is one more thing an entry's rename, deletion and creation carry
  or clear. Tests: `library/runs_on.rs`, `library/exchange/tests.rs`,
  `environments/seed.rs`, and the window's `library_runs_on.rs`.
