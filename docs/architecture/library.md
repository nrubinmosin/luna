# Library: skills and instructions

The user's own instructions files and skills, which belong to them rather than
to any repository, laid out into the accounts and folders each is meant for.
User-facing behavior: [user guide](../user-guide/library.md).

The window opens the Library on This PC from every board. Each core
owns its Library ledger and copies. An environment gets an editable
`/home/agent/library` working copy and shared reaches and audiences from
This PC, as specified by [ADR-0040](../adr/0040-one-window-for-all-targets.md).
Overview, editing, sync, and session launch use the same effective source,
ignoring any saved source override on a guest. Account and Library drafts
are private window files scoped to the target, separate from the source files.

## Responsibility

- Keep the library (`<data>/library` or a folder the user picks) as the source
  of truth: `instructions/<name>.md` and `skills/<name>/SKILL.md`.
- Lay copies out into accounts (`CLAUDE.md` / `AGENTS.md`, `skills/<name>`).
- Give folders' sessions extra skills, hidden skills or other instructions at
  every start, writing nothing into the folder: a Claude Code session's folder
  skills are a plugin made for that session alone.
- Restore or replace managed copies the library still wants. Remove unwanted
  copies under the pass's cleanup rules. An edited account instructions file
  no longer wanted becomes the person's file and stays in place.

## Key modules

| Path | What it holds |
| --- | --- |
| `library/mod.rs` | the library's folders, the ledger, the pass lock |
| `library/reach.rs` | whom a skill or instructions file is for |
| `library/runs_on.rs` | where an entry runs: the place this core is, its change, what a rename or an accepted return carries |
| `library/audience.rs` | which roles each entry reaches and how it is delivered; recognition of old chats-only copies at paths wanted by every-session entries |
| `library/role.rs` | what a session is told of its role: its role's system texts, the layers composed, Codex's `developer_instructions`, the notes served |
| `library/skills.rs` | the library's own files, read and checked fit to copy |
| `library/skill_runs.rs` | what a skill's folder runs or allows without asking, and what one version adds to another |
| `library/files.rs` | copies on disk, backups |
| `library/folders.rs` | what waits for a named folder's sessions; `session_args` |
| `library/folder_scope.rs` | the listed folders as a pass or a start compares them (`ScopeIndex`), bounded repository discovery and widening eligibility |
| `library/session_plugin.rs` | a Claude Code session's folder skills as a plugin of its own under `<data>/session-skills/<session>/`: made at a start, passed as `--plugin-dir`, taken away with the session |
| `library/pass.rs` | one pass over every copy |
| `library/overview.rs` | what the window is shown |
| `library/commands.rs` | the window's commands |
| `library/hooks/` | the hooks a person approved, in the accounts' own settings ([below](#hooks)) |
| `account_settings/editor/hooks/own.rs` | the entries of those hooks in an account's files: found, written, taken out, left out of copies |
| `library/system.rs` | the system texts (the roles' defaults and the note): each resolved, Luna's own or the override in `system/`; the override read, written, compared and sent to the backups; 0.21's overrides of `note-lead` and `note-helper` made `note`'s as a core starts (`merge_old_notes`) |
| `src-tauri/crates/window/src/library/` | the Library panel ([below](#the-window)) |

## Reaches

Each skill and instructions file has a **reach** in `settings.json`: `all`,
`claude` / `codex` (a provider's every account), or `provider/name` (the key
`agents/` uses too). In a skill's or a role-specific file's reach, a leading
`!` excludes a provider or named account.
`closeness` evaluates the most specific match, with exclusions winning ties.
For example, `["all", "!claude/home"]` applies to future accounts too, and
`["all", "!claude", "claude/work"]` includes a specific Claude Code account
alongside all Codex accounts. Named includes and exclusions follow
renames only when the user chooses **Give them to the new name** in Accounts. Deleting
a native account drops its named reaches. Deleting a guest account leaves
them alone. When an account falls outside an entry's reach, Luna removes
the copy it manages for that account.

`rename_account_held` holds the pass lock from before the folder move
through the settings write. It updates the path prefix of the ledger's
`written` entries even for a change of case. Codex's folder plugins move
with the account. If the settings write fails, Luna restores the folder
and ledger. If rollback cannot move the folder back, the ledger follows
its actual location and the error identifies what stayed where.

Deletion takes the same lock, removes named reaches for a native account
and clears the local ledger entries under the folder. Retrying completes
these steps even when the folder is already gone. The next pass removes
unwanted copies in project folders.

A session's start (a chat's, a helper's turn) counts its account as in use
from before its pass waits for the lock until its process is counted itself
(`lay_out_for`), and a rename asks again under the lock: a rename waiting
behind a start refuses, and a start waiting behind a rename that moved its
account is refused rather than made on the old path.

An account has one instructions file, so the closest reach decides (`chosen`):
named beats a provider beats `all`; `library.noInstructions` names accounts
that get none. These account-level reaches accept positive selectors.
An invalid exclusion freezes destinations covered by the reach's positive
selectors, or all account instructions if it has no positive scope. The
overview reports the problem, and layout leaves their copies and ledger
records in place until the reach is repaired. Edits validate the reach
they change, preserving other reaches for separate repair.
A choice names one selector and takes that one alone from other account
instructions (`choose_instructions`). If settings contain competing files at the same
closeness, the first by name wins and the no-instructions choice takes
priority. An account's own file where no
instructions go can be taken in as new instructions named after it. The old
single `instructions.md` moves to `instructions/main.md` at the first pass; with
both present neither is touched and every instructions unit is `failed` until
resolved.

## Places

`library.runsOn` in the settings says where an entry runs
([ADR-0047](../adr/0047-where-library-entries-run.md)): `thisPc` or
`environments` by kind and name, absent for both. It comes before reaches,
folders and audiences. `LibrarySettings::at(place)` is the settings without
what does not run at `place`, out of every map and every folder's skills, and
everything that lays out, shows or launches works on `at(here())`:
`pass.rs` `units`, `overview.rs` (the instructions each account gets, the
removal confirmation, Codex's overflows, `LayoutCheck`), `folders.rs`
`folder_args`. `runs_on::here` is Environments for a guest core
(`core_volume::root`) and This PC otherwise. The entries themselves are listed
with their saved reach and their place (`runsOn` in the overview).

- **Account instructions.** At one selector a file for a single place goes
  before a file for both and before **no instructions**, which is for both:
  `at` takes the selector out of theirs. Their saved reach stays, for the
  other place. `choose_instructions` therefore takes a selector for good only
  from files of the same place, from everyone when the chosen file is for
  both, and from a file for both once each place has a file of its own.
  `library_set_runs_on` refuses a place only where the file would share a
  selector with another that runs in the same places, or with **None** when it
  runs in both (`runs_on.rs` `tie`), or where any file would be left with no
  account (`left_with_nobody`). `library_set_audience` refuses to make a file
  every session's if some selector of it would win no account in any place it
  runs, or if another file would be left with none.
- **A file missing from the library** that ran in one place still takes its
  selectors there in `at`, which reads settings only (an environment is sent
  its result). The overview lists it in `missing_instructions`; the window
  counts it as its scope's choice, says in **Check a session** that it is
  missing, and lets the file for both places take the accounts back.
- **A change** saves the setting and runs a pass at once under the usual
  confirmation of the last copies. While that waits, `left_behind` goes
  through the skills Luna's ledger notes in the account, and a session has
  hidden each that does not run here or that the library no longer has under
  that name, as after a rename or a deletion. A library that will not read
  hides nothing for the second reason, nor does one where a write has set a
  skill aside (`exchange::set_aside`) and is not finished. An unreadable ledger hides every skill
  that does not run here. `hidden_here` hides the rest the ledger notes there
  (`laid_here`) that the session's reach, role or folder does not give it,
  whatever holds the pass up: the confirmation, a removal that failed, a
  library that is not there. Settings that were never read hide nothing. An account's instructions file cannot be hidden from
  its CLI, so it is read until the pass removes it. One edited by hand is left
  there (`pass.rs`).
- **New, renamed, deleted.** A rename carries the place, a deletion clears it
  (an accepted deletion from Review too, `forget_entry`),
  and a new entry drops one left by an entry of its name deleted by hand. The
  window sets a new entry's place right after making it and before its roles
  and reach, which give it to accounts.
- **Environments.** `environments/seed.rs` sends the whole map, since an
  environment's folder rules are its own, and the rest as `at(Environments)`
  has it: no reach or audience of what runs only on This PC, and each selector
  of a file for environments only taken from those for both, which an older
  core would pick between by name. The items themselves stay out of
  the exchange ([below](#environment-working-copies)).
- **The window** takes places from This PC's overview. An environment's
  overview lacks what it is not sent, so `Overview::placed_by` adds those
  entries from This PC's and puts This PC's place on the rest. **Check
  a session** keeps the environment it asks about, reads its
  folder overview again when picked and after each delivery
  (`environment://delivery`, which the monitor sends for every settings
  revision an environment applied), and stays on it when the link goes.
- **Copies on their way.** A pass comes to an environment on a timer, at a save
  point (`exchange::save_point`) and right after an account is made there. Until
  it does, a look finds the new account's copies missing. `exchange/guest.rs`
  keeps what the last pass could not write (`Left`), so
  `library_folder_overview` can say which missing copy the next one brings
  (`Place::due`) and which one failed, and why. A pass that fails as a whole
  (no lock, settings that do not read, a ledger that is not saved) counts as
  every missing copy's failure, until one comes through. When a pass ends with
  something else to show, the environment's core sends `library://laid-out`, and
  the window reads that overview again. The event carries nothing, and an
  environment with an older core neither sends it nor says what is due.

## Audiences

Luna starts sessions in three roles (`settings::Role`): `chat` (the person's,
run in a pane: `pty/start.rs`), `lead` (a background helper spawned with
`tools`, which may spawn its own: `background/command.rs` `role_of`) and
`helper` (spawned without them). Each instructions file and skill has an
**audience** in `settings.json`, by name (absent is every session), written
so that Luna 0.17 rolled back to still reads the file (`Audiences`'
Serialize): `library.audience.roles.instructions` / `.skills` hold every
audience as a list of roles, which 0.17 ignores as it ignores any key it does
not know; `library.audience.instructions` / `.skills` hold 0.17's word where
it has one (`chats` for `["chat"]`, `helpers` for `["lead", "helper"]`), the
other sets left out, every session's to it. A file with `roles` is read from
there; one without is an earlier Luna's, or one 0.17 saved, and its words read
as roles: `both` is every session (`AudienceField`). Renaming or deleting an
entry carries its audience along. `session_args` takes the start's `Role` and,
in `folder_args`, keeps from it what is not for its role and gives it what is:

- **Where instructions go** (`audience.rs` `laid_into_accounts`): an entry for
  every session is laid into accounts, one per account (`reach.rs` `chosen`,
  which considers only these). An entry for some roles is never laid into an
  account: it reaches each session of its roles as one of its role layers
  (`SessionSkills::role_entries`, every such entry whose reach takes the
  account, in name order; `no_instructions` is about an account's own file and
  does not hold them back), so `choose_instructions` makes reaches exclusive only
  among entries laid into accounts. Made every session's, such an entry would
  join that competition with a reach it was never given against them:
  `library_set_audience` refuses it while another laid entry, or
  `no_instructions`, holds the accounts it would reach, or while it has
  exclusions (`every_session_refused`). The person's
  chats' entries are no exception (`laid_into_accounts` is `is_every` alone),
  on either CLI.
- **The chats' copies of before.** Up to 0.21 Luna kept laying the person's
  chats' entries into accounts, with a line before them saying whose they
  were (its `laidOut`, now passed over when the settings are read). A Codex
  lead or helper read them all the same. Nothing lays them out now, and the
  copies are Luna's in the ledger like any other. Wanted nowhere, they go
  through the pass's own step for copies no longer wanted (pass.rs `pass`,
  the `gone` loop): one still byte for byte what the ledger says Luna wrote
  is taken out, with that step's residual (a save between its look and the
  delete, R6). A hash mismatch ends Luna's ownership. The pass leaves the
  file in place, replaces its ownership note with a `disowned` entry, and
  logs the change once. Every session on the account reads it until the
  person removes it.
  Where an every-session entry wants the same path, the pass checks for
  either old opening line (with either line ending and an optional byte
  order mark) or the saved hash of either line before the current text
  of a library entry (`audience.rs` `edited_chats_copy`). A recognized edit
  becomes `disowned` and shows as `taken`. With the line removed,
  recognition can fail if the matching text changed, was deleted, cannot
  be read, or the instructions folder cannot be listed. A pass with a usable
  replacement backs up and replaces the edited copy if recognition fails.
  A copy that cannot go (a delete Windows refuses,
  a link on the way) or lies in an account not listed now keeps its note and
  is tried at a later pass. A session running on the account holds nothing
  back: a pass writes and takes out instructions files under running
  sessions as ever (it runs before every start, `lay_out_for`, and a CLI
  never writes the file back), so there is no `account_use` hold here.
- **Claude Code:** a skill outside the role's audience is kept from it
  wherever it would come from: the account's copy hidden in `skillOverrides`
  (`hidden_here`), a folder's left out of the session's plugin (`folder_args`
  puts in it only what the session is to have, as `skillOverrides` does not
  reach a plugin's skills).
- **Codex:** skills as above, in `skills.config`, each by the path of its
  `SKILL.md`. Its account's
  `AGENTS.md` cannot be left out of one session (0.167.2: the app-server
  installs `CodexHomeUserInstructionsProvider` unconditionally, which reads
  `AGENTS.override.md` or `AGENTS.md` from `CODEX_HOME`, an empty override
  skipped; `model_instructions_file` replaces the base prompt). So only every
  session's instructions go there; an entry for some roles reaches a Codex
  chat in its `developer_instructions` and a Codex helper in its thread's.
- What the audience decided goes in `SessionSkills::audience` and is applied
  as `library.audience` (a UserAction, ADR-0016) beside the mechanism's own
  items (`library.hidden-skills`).
- Nothing is written into an account per launch.

## Role layers

What a session is told of its role (ADR-0026, `library/role.rs`), after its
account's file, goes under these headings in order.

1. In a Docker guest, the `environment` system text and the
   [environment facts](docker-environments.md#session-environment-facts).
   Even an empty override leaves the facts in place.
2. The system text `role-lead` or `role-helper`, when the role has one.
3. The library's entries for its role (`role_entries`).
4. Its constraints (agents/spawn `Constraint`).

A chat on This PC with no entries for chats needs no session layers. All
Docker chats use the same path for the environment layer, including quick
chats and resumed conversations.

- **Claude Code:** written at every start and every helper turn to
  `hooks/<id>/CLAUDE.md` (owner-only, `secret::write_private`,
  `pty::claude_instructions_dir`). A helper is given the folder as `--add-dir`
  with `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD`, the other added
  folders' memory left out (`claude_memory_off`): memory is read again on
  resume and every turn. A chat with layers gets the file alone as
  `--append-system-prompt-file` and passes `--system-prompt-snapshot off` so
  a resume picks up current layers. Since 2.1.326 an interactive session
  asks at every start whether to trust each `--add-dir` folder and keeps no
  answer, and a `-p` helper is not asked. The CLI reads the file once at
  startup, so a chat sees an edit at its next start or resume. It reads the
  file as text, so an `@` import
  in it is not expanded for a chat as memory would expand it. Where the file will
  not write (a locked file, a full disk), a lead's or helper's turn is refused
  rather than run without its role and constraints; a chat starts without its
  layers and says so (`role.layers-off`).
- **Codex:** `-c developer_instructions=<value>` (`pty::codex_role_args`), the
  value being what the config stack sets (`codex/config.rs`
  `developer_instructions_in`: `/etc/codex/config.toml` on Unix, the account's
  `config.toml`, a trusted project's layers) and then the layers. A `-c`
  replaces the stack's string, so Luna puts it first. No profile goes over it:
  0.167.2 refuses a legacy `profile = "<name>"` selector, and a `--profile`
  file is a layer below the `-c` (docs/cli-compatibility.md). A
  managed layer, which comes above the `-c`, that sets the key, or a layer Luna
  cannot read, is said as `role.layers-unsure`; the session starts all the
  same. The `developer_instructions=` argument is held to 24,576 UTF-16 units of
  the command line, measured as it goes there: TOML-escaped and quoted as
  Windows quotes it (`CODEX_ROLE_MAX`, `command_line_units`), the rest of the
  32,767 left to the executable and the other arguments. That is Luna's limit,
  not Codex's: Codex's own `project_doc_max_bytes` (32 KiB) cuts only the
  project's `AGENTS.md` files (0.169.0, `core/src/agents_md.rs`), never
  `developer_instructions` or the account's own `AGENTS.md`. Layers over it are
  written whole to a file of Luna's (`<data>/role-layers/<hash>.md`, named by
  their text's hash; `Spill`, `write_spill`), and the value says where it is
  and to read it in full first and again after a compaction; the stack's own
  value stays, and the constraints too where they fit beside the pointer.
  Nothing is cut; the log says it (`library`, warn) and the applied list names
  the file. The folder and its files are owner-only like the rest of the data
  folder (`paths.rs` `OWN_NAMES`, `secret::private_dir`, `write_private`):
  another user of a shared data folder could otherwise change what a session
  reads as its instructions after it launched. A link where the folder or the
  file goes is refused and logged, never followed. Codex's unelevated Windows
  sandbox reads such a file all the same (0.169.0, seen). Every launch and
  every helper turn of a session writes or renews its file, so a file in use
  is never a month old; the sweep takes only files no live session was
  launched with (`spill_holds`) that nobody has used for 30 days. A chat starts
  without its layers (`role.layers-off`) only where the account's own `developer_instructions` leave no room even
  for the pointer, or the file will not write. The overview marks every entry given
  per session that could not be given at all, for some role on some Codex
  account (`codex_overflows`, shown as the entry's problem). Codex sends
  the value at a thread's start and after a compaction. `codex resume` and
  a helper's `thread/resume` rebuild context from the rollout and can retain
  its previous developer message until compaction. A helper's `codex app-server`
  gets the full layers in its thread request, outside the command-line budget.
- The system texts are read before the background lock (`background/run.rs`
  `spawn_turn`, `role_texts`): reading an override reads a file of the
  person's, which nothing under that lock should wait on.
- What was given is applied as `role.layers` (whose texts, the entries) and
  `constraints` (their words).
## Folders

A folder the user names gets nothing written into it: a copy there would reach
no worktree (a worktree has what git tracks) and is one `git add` from
the team's repository. Instead, at every start, `session_args`
(`pty/start.rs`, `background/command.rs`) maps the session's folder (through
the verified Git worktree registration: `<worktree>/src` is `<project>/src`) onto the named folders
it lies in, even if the checkout is elsewhere. A repository inside the
worktree (a submodule, a clone) maps with the worktree around it
(`checkout::project_work_folder`). The closest real directory
that sets a skill decides, and an exclusion wins when two aliases of one
directory both set it. Windows compares directory identity.

A folder's own choice for a skill that does not run where the folder is can
only be given up, with the reason beside it.

Each connected guest is asked
for `library_folder_overview` through its UI attachment, and the window keeps
that answer with that attachment. It reads again when the panel opens and
before it seeds a folder's first explicit skill rule from inherited reach.
A target that is stopped, connecting, on an older core without the command or
that did not answer is named with that reason wherever its folders matter
(`view/places.rs` `standing`). Only what a click can bring back has a link: a
start, or another read.
Guest folder mutations use `library_set_folder`, `library_set_folder_skill`,
and `library_widen_folder` on that same attachment. They change only the
guest's own `library.folders`, which shared settings delivery preserves.
Guest placements must resolve inside `~/projects` both when saved and when
matched for a session. The window says of a rule whose path now escapes that it
is not used. File editing, accounts, audiences and places use This PC.
A guest account's rename moves its own folder selectors in its account
transaction. A This PC account rename leaves guest account rules alone and
names environments whose selectors may need review. After a successful
skill rename, the window calls `library_move_folder_rules` on each attached
guest for local skill names and names guests that did not confirm.
Folder rules affect skills alone. Guest refresh and native saves log removed
legacy instruction choices before they can replace the settings document.

The window's list of project folders gets repository hints from the core that owns the overview.
`folder_scope` checks up to 256 direct entries and looks for a plain `.git`
file or directory. It skips links and junctions and returns up to two
sorted names and the count of other repositories it found. The window
reply waits up to 75 ms for discovery after the pass lock is released.
At most six overview workers per core share the budget, so a stalled first
folder can leave others time to finish. The reply omits unconfirmed hints
and distinguishes missing folders from unchecked ones. Older cores can
omit those fields. An unchecked outer folder stays in the chain, and the
window waits for checked parent scopes before seeding inherited reach.

Layout and launch look each folder up once (`ScopeIndex`) and wait 500 ms
for all of them, so a listed folder on a share that is gone costs each
no more than that. A start waits up to two seconds for the session's own
folder, which every rule depends on. A folder that has not answered by
then, or that cannot be read, is compared by its spelling: its exclusions
hold and it gives nothing (`ScopeIndex::gives`). The same goes for every
folder while the session's own, or a guest's `~/projects`, is unchecked.
An alias or a linked worktree is not recognized by spelling, so a rule
that reaches the session only through one is missed in that case. The log
names an unchecked folder once until it answers again, and the session's
Properties say so beside a skill kept out this way. A pass reports a copy
for an unchecked folder as failed and keeps the copy that is there.
Each lookup has a thread of its own, and a path whose lookup has hung
for longer than the usual wait gets no further ones until it returns, so
hung folders take no worker from the others. Nothing about a scan is saved.

`library_widen_folder` checks for an eligible parent with another direct
repository before taking the pass lock. A drive or share root, a home
folder, and locations overlapping Luna's data or account folders are
ineligible. Luna prepares the moved skills at the parent before it changes
the listing. One settings write moves skill reaches to the parent where
their names are free. Shared names stay at both levels, with the inner
reach taking precedence for that repository. A newly listed parent gets
its own unused slug. A remaining child keeps its slug. A failure to prepare
that folder's replacement, including its manifest, leaves the child's
listing and launch behavior in place. Retry the widen after correcting it.
A parent that does not answer in time is reported as one that could not be
checked, apart from one that is not there.
An unrelated folder's failed copy cannot retain a removed copy. Codex is
given a folder plugin only where it has a permitted skill, with excluded
copies hidden by path. If those hides cannot fit, that plugin stays off.
Manifest cleanup removes only bytes matching the ledger. A changed tracked
manifest is backed up and kept. Untracked manifests and old path-only notes
cannot authorize a deletion. A settings write failure leaves the old
listing in place, and a subsequent layout failure is returned as `layoutError`.

- **Claude Code:** a plugin of the session's own, made at every start and every
  helper turn (`library/session_plugin.rs`, `give_plugins`): under
  `<data>/session-skills/<session>/` one plugin per library folder the session
  lies in, `<slug>/.claude-plugin/plugin.json` and `<slug>/skills/<name>/`, the
  library's files as they are now, and `--plugin-dir <session folder>` on the
  command line (2.1.325 loads each child of a folder of plugins). The manifest's
  `name` is `luna-<slug>` (`plugin_name`), stable for the folder, so its skills
  are listed as `luna-<slug>:<name>`: no name the repository, the account or its
  synced skills have is ever taken, no copy is renamed, and a plugin the account
  has enabled under the folder's own name (`github`) is neither shadowed by it
  nor shadows it (Claude Code's plugin name precedence). The folder is Luna's,
  private (`paths.rs` `OWN_NAMES`) and made afresh each time, nothing an earlier
  start left kept or followed. Only `session-skills` and what is below it get
  Luna's private access (`boundary::private_chain` from `session-skills` down:
  a folder, no link or junction, this user's); the data folder itself is never
  made private here, as where it is shared (`paths.rs` `scope`) its access is
  the person's and only Luna's own folders in it are Luna's to lock. Every way
  the folder is made or taken away (a start, a start with none, a chat's or a
  helper's delete, the sweep) first looks at `session-skills` and the session's
  folder, and where either is a link or junction does nothing, said in the log:
  no write and no removal goes through one (`plain_chain`, `remove_dir_all`
  follows none below). The folder goes with the session (`drop_plugins`, from a
  chat's or a helper's delete), a start with no folder skills takes away what an
  earlier one made, and a write that fails takes away what it wrote. It is
  written once nothing that can refuse the start is left (the settings file, the
  token), so a refused start leaves none; the sweep of `pty/probe.rs` takes the
  folders of sessions that are neither a chat running nor a helper (between
  turns too) and were not made within ten minutes. Nothing is
  written into an account or a project, and no ledger note or backup is kept:
  the library is read at the start. A plugin that will not write (a locked file,
  a full disk) leaves the session to start without its folder skills, said as
  `library.skills-off`. For a delegate, the top chat also hears once per cause,
  until it changes or clears (`agents::turn_folder_skills`). The pass lays out no Claude Code folder
  copy. The copies 0.19 kept, and 0.20 with its `claudeFolderCopies` setting
  (gone since; a settings file that still has it reads as one without it), in
  `<data>/library-folders/<slug>/<account>/.claude/skills/<name>` and passed as
  `--add-dir`, it takes out as copies no longer wanted, whichever account they
  were for, listed or not: each noted copy, one changed there since to the
  backups first (a listed folder around Luna's data folder makes it no
  folder's own), then the folders of that layout it leaves empty, up to
  `library-folders` (`prune_folder_dirs`); what Luna did not write there, and
  any other folder there, empty or not, stays. Only a note of that layout, each
  part a plain name, is taken out (`folder_copy_place`): one that would lead
  elsewhere by a `..` or its depth is kept and logged. No session can still
  be reading one: a core stops its sessions as it leaves, a window replaces no
  core of another build that has any, and a session started again gets its
  plugin. Nothing is taken out or pruned through a link at `library-folders`
  or below it. A skill saved
  by name as `/luna-<name>` (the copies' rename of a name the repository or the
  account had) is `/luna-<slug>:<name>` now.
- **Codex:** a plugin in the account's `plugins/cache/rm-luna/<slug>/local/`
  (manifest written by Luna, kept in the ledger apart from the skill copies:
  [the pass](#the-pass)), off until
  `-c plugins.<slug>@rm-luna.enabled=true`; listed as `<slug>:<name>`. The slug is
  `[a-z0-9-]`, no dots: Codex splits a `-c` key at each.
- A folder's own reach per skill (`LibraryFolder::skills`) decides for its
  sessions; the deepest folder with one decides (`gets_in`). A copy
  goes to an account its reach takes in that does not have the skill as a whole
  nor a copy from an outer folder (`folder_copy_for`); a Claude Code plugin
  holds the same skills, less those not for the session's role
  (`plugin_skills` in `folder_args`) or kept from it by the deepest folder.
- **Hiding** a skill an account has: Claude Code `skillOverrides: {name: "off"}`
  in the session's single `--settings` file (`claude_settings_file`), by name:
  Claude Code's setting has no other key, and does not reach a plugin's skills
  (2.1.325, seen), which is why the plugin is made without what is hidden.
  Codex `skills.config=[{path=…, enabled=false}]`, by the path of the skill's
  `SKILL.md` (`skill_path`: the account's `skills/<name>/SKILL.md`, a folder's
  plugin `plugins/cache/rm-luna/<slug>/local/skills/<name>/SKILL.md`, written with
  slashes), as 0.169.0 takes it: not the folder's path, which hides nothing, and
  not the name, which a skill whose front matter names it otherwise than its
  folder, and a repository's skill of the same name, would both get wrong. Codex
  matches a path as it does a file's (either slash, any case on Windows, a
  junction in the account's path followed); a path with no file there is harmless.
  Codex helpers send the whole list under the dotted key `skills.config` in
  the `config` object of `thread/start` and `thread/resume`. A replacement
  thread keeps that config if resume fails. The effect of the per-thread
  list on skill visibility remains unverified, so helpers also keep the
  capped command-line override.
  Both use one `-c` held to `CODEX_HIDE_MAX` (3,072 UTF-16 units of a Windows
  command line, counted as `command_line_units` counts, beside the role layers'
  `CODEX_ROLE_MAX` of 24,576, so the executable and the other arguments keep
  some 5,000 of the 32,767): as many selectors go in as fit, and the rest stay
  visible in chats. Those a role or a folder's rule keeps out go first, then
  the copies that only wait to be taken out, each in path order. The launch records what did not fit as
  `library.hidden-trimmed` (`SessionSkills::unhidden`). A chat's change to who
  gets a skill (`luna_setting_set`) is refused where it would leave a skill that
  a rule keeps out without room (`no_room_to_hide`: every Codex account and
  role, outside the listed folders and in each); the window makes it. The pane shows the
  count from the PTY's attach response, including when reopening a running chat.
  The skill's page names the closest folder that decides for each other one.
  A folder's own reach starts with the accounts that currently inherit it.
- Settings from before reaches (`folders_only`, a folder's ticked `skills` and
  `off`) read as reaches: a tick is `all`, or the skill's reach for one that was
  folders only (and then none as a whole); off is none.
- Listed folders contain only skill reaches. The settings reader accepts
  legacy folder instructions for migration and logs each folder, selector,
  and choice once per process. A save retries any failed log append and
  keeps the settings file intact if it still cannot record the choice.
  See [ADR-0037](../adr/0037-library-folders-are-for-skills.md).

## The pass

The library is the source of truth (ADR-0030); each destination holds a copy.
A pass compares three things per destination: the library's files, what is
there, and the ledger's hashes of what Luna wrote last
(`<data>/library-state.json`). The ledger alone makes a destination Luna's: a
copy Luna wrote or adopted (byte for byte the library's when first seen).

In a skill's folder only Luna's part is looked at (`luna_part`): the files at
the paths the ledger notes for it and those the library has for it, matched
without case on Windows. Anything else in the folder (a `__pycache__/`, a
`node_modules/`, a `.DS_Store`, a `*.luna-tmp` someone named so) is never
compared, backed up, written over or removed: `write_over` writes and removes
only within that part, and `take_out` removes Luna's files, the folders that
leaves empty, and the skill's folder only if nothing is left in it. A link or
junction inside the folder is read past (`read_dir_files`, said in the log
once a run): never followed, written over or removed, so it holds up neither
the copy's updates nor its removal. Adoption alone looks at the whole folder:
only one holding the library's files and nothing else becomes Luna's.

| Luna's part on disk vs. library and ledger | Status looking | Acting |
| --- | --- | --- |
| equal to the library | `current` | adopted where the ledger has no note (the whole folder equal) |
| missing (deleted there, or not yet written) | `missing` | written |
| equal to the ledger, behind the library | `behind` | written |
| different from the ledger (changed there) | `behind` | backed up, then written over |
| no ledger entry and different | `taken` | nothing: someone else's |
| a place marked as the person's (`disowned`) holding anything | `taken` | nothing, even equal to the library |
| no longer wanted, equal to the ledger | not shown | taken out |
| account instructions no longer wanted, different from the ledger | not shown | file stays, ownership note becomes `disowned` |
| skill no longer wanted, different from the ledger | not shown | backed up, then taken out |
| no longer wanted, changed, in a listed folder | not shown | its note goes, the file stays |
| in an account not listed now, or a folder no longer listed | not shown | nothing; the note stays |

Removing a foreign file frees its path for the next pass to lay out a
library copy. A `disowned` entry also clears when an acting pass finds the
wanted path empty. Some editors briefly leave the path empty during an
atomic save. If a pass sees that gap and lays down the library copy, Luna
records ownership again. If the editor then saves its version, the next
pass backs it up and replaces it with the library copy.

What a change there had made goes to `<data>/library-backups/` (swept after
30 days) before the library's goes over it or it is taken out, each backup in
a folder of its own: `backup_slot` makes it exclusively, with a count after a
name taken, so two accounts' `skills/review` backed up in one millisecond do
not share one. A backup that will not write leaves the copy as it is, `failed`
for the pass with why, and the next pass tries again. `library-backups` that
is a link or junction, or no folder, takes no backup (`backups_are_lunas`),
and the sweep then takes nothing out; otherwise it takes out only folders of
`backup_slot`'s naming (`YYYYmmdd-HHMMSS-mmm-<tail>`), never one that is a
link, and `remove_dir_all` follows no link below. Each write over a changed
copy, each copy put back where it was deleted and each changed copy taken out
is logged with its path and its backup. Nothing is backed up of a copy still
as Luna wrote it.

After the backup, the pass writes or takes out a copy file by file, and looks
at each file again right before its own write, rename or removal
(`write_over`, `take_out`, `file_still`): one no longer as read and backed up
(a CLI or an editor saving it meanwhile, or a file made where there was none)
stops the copy, every file already done is put back as it was, and the copy
is left for the next pass, logged, its note as it was. A step that fails (a
rename Windows refuses while the file is held open without sharing) is
undone the same way: the place is `failed` for that pass, logged, never left
half the library's. Only where the undoing fails too does the ledger note
what is now exactly the library's, the rest keeping the note it had
(`noted_after_failure`). A start's pass has no window to show a `failed`
place, so `lay_out` logs each one with its reason, once a run while the reason
stays the same.

A copy no longer wanted, changed since an earlier Luna laid it into a listed
folder itself, is that folder's own wherever the folder lies, inside an
account or Luna's data folder too: its note goes, the file stays, said in the
log. A note of a place in no account `list_accounts` gives now, nor a listed
folder, nor Luna's `library-folders/` (an account taken off Luna's list with
its folder left, or one not there for the moment, or a folder no longer
listed) is kept as it is, logged once a run, and the copy is Luna's again
once the account is back. One in `library-folders/` is taken out whatever
account it was for (Folders).

Residuals, accepted:
- Ownership goes by the path: an account registered at a path is the one Luna
  manages there, so a different account later put at the same path takes over
  its notes.
- A file a person adds to a skill's folder byte for byte what the library
  later adds to that skill is taken for Luna's (it is the library's already),
  and goes without a backup once the skill is no longer wanted there.
- A `plugin.json` someone else put in Luna's own `rm-luna` marketplace folder,
  for a slug of a folder the library lists and gives skills, is written over
  and noted as Luna's.
- Inside Luna's own data folder, foreign content under `library-blobs/`, or
  a folder in `library-backups/` named as Luna names its backups, is taken
  for Luna's and goes with them.
- A crash between the ledger's first save and the removal of
  `library-blobs/` leaves the blobs there for good: a leftover, read by
  nothing.
- The look again before each file narrows a save racing the pass to the
  instant between that look and the rename, not to none.

The Codex plugin manifest of a listed folder (`codex_manifests`) is written
while the plugin holds a copy and noted in the ledger's `manifests`; one is
taken out only where noted, so a plugin someone else put in Luna's
marketplace folder keeps its manifest. Neither is done where a folder on the
way down from the account's folder (`plugins`, `plugins/cache`, the
marketplace, the plugin, `.codex-plugin`) or the manifest itself is a link or
junction (`no_link_between`); the note stays for a later pass. 0.20 kept
these plugins under the marketplace `luna`. With 0.20's ledger, the first pass
takes out the skill copies it notes under `plugins/cache/luna/` as copies no
longer wanted (one changed there to the backups first); everything else there
stays: the manifests, the folders, the ledger's notes of those manifests
(never looked at again) and whatever else is in it. It is inert, since
nothing turns an `@luna` plugin on any more, and the switch to 0.21 removes
`plugins/cache/luna/` by hand.

Deleting a skill from the library (`library_delete_skill`) backs up all of
its folder, temp-named files included, and is refused, nothing touched, where
the library's `skills` or the skill's folder is a link or junction, so a
library linked to an account's skills never deletes the account's own.

Luna 0.19 kept the bytes of every copy in `library-blobs/` for its window's
differences, and kept a copy no longer wanted but changed there in the
ledger's `kept` until the window settled it. A ledger read with no `format`
is 0.19's (`Ledger::older`), and its first save takes `library-blobs/` out
(`drop_old_blobs`: a link there goes as itself), once; a data folder with no
such ledger keeps any `library-blobs` it has. `kept` is moved into
`disowned` at the load and named in the log at that save: those copies stay
where they are, the person's own, never adopted, until nothing is there.
0.19's `worded`, the line it wrote into each chats' copy for taking one back
into the library, is not read.

Passes run before every session start (a chat, a resume, each helper turn;
not a sign-in terminal), after every change in the window that touches copies,
and on opening Library with pending copy changes, one at a time under a lock file beside the
ledger shared by window and core. Whatever writes takes it or is refused
(`lock`, `Nothing laid out: no lock on ...`), a settings change before it writes
the settings; only the overview reads without it (`lock_to_read`, said once a
run), the ledger being written whole. At core startup, the old note migration
also holds `<library>/.luna-note-merge.lock` from recovery through backup.
Cores with different data folders take that same source lock when they use
one library. If the lock cannot be taken, the old notes stay for the next
start.

The overview a pass answers says what it did (`Pass` in pass.rs): the copies
it wrote, those it took out, and those it
could not take out with why (`written`, `removed`, `notRemoved`; empty on a
look), which the Library header reports. Where `lay_out` runs in a
start:

- **A chat** (`pty/start.rs`): inside the launch closure, so under that chat's
  own spawn gate (one chat's starts wait on its pass; other chats and their
  input do not). Claude Code: first `session_args`,
  then the settings file and `register`. Codex: after `register`, then
  `session_args`. A login session gets no pass.
- **A background helper's turn** (`background/run.rs`): before the background
  registry is locked for the command line, since every helper's events wait on
  that lock and a pass reads and writes every account's copies. The native host runs library calls on a `luna-window-call` thread, off the
window's (`native.rs`). Opening Library reads the overview, then schedules a
tokenless pass for missing or outdated copies or pending removals when no
confirmation or source problem is present. The window takes the overview
each command returns.

## Hooks

A hook of the Library runs a command without asking, so nothing the Library's
folder holds is laid out as skills are. What runs is a version that the person
approved ([ADR-0049](../adr/0049-shared-hooks-run-only-what-the-person-approved.md)).
A core in an environment refuses the commands (`corecmd.rs`
`shared_account_command`) and gets its hooks from This PC
([below](#hooks-in-environments)).

| Where | What |
| --- | --- |
| `<library>/hooks/<name>/` | `hook.json` and the script, for reading and for a repository. Compared, never run |
| `<data>/library-hooks/<digest>/` | an approved version: the script that runs, and a `hook.json` with Luna's flags |
| `<data>/library-hooks/environments/<id>.json` | what that environment told last, and of which list |
| `<data>/library-hooks/index.json` | per hook the approved digest, the interpreter's path, the ticks, those in environments by the environment's id, and the account's own hook it was shared from (`replaces`); per account what Luna wrote (`Laid`); per version when it was last in an account; the accounts folders that Luna wrote under |

- **Locks:** an account's hold (`account_use::hold`), then
  `account_settings::editing`, then the Library's. The second alone guards the
  index. A session's start therefore runs its hooks pass after `lay_out_for`
  has let the Library's lock go, and waits 2 s at most.
- **One write** (`settle.rs` `write`): the index notes the entry as `next`,
  then the file, then the index has it as `now`. After a crash whichever of the
  two is in the file is Luna's.
- **An entry is Luna's** if it is found once with just the values written, in a
  group of its own, in whichever of the account's files. Anything else is
  `Standing::Changed`, and only `library_hook_settle` goes on from there. So is
  anything that names a path under `library-hooks` when an entry is to be added
  (`settle.rs` `strays`), unless it is another hook's.
- **What a yes comes to** (`commands.rs` `offer`, `settle.rs` `covers`) is
  worked out by the code that writes, on an index that has the version as if it
  were approved (`Desk::offered`). `library_hook_view` answers it for each
  account, `library_hook_reach` the same for a deletion. The yes and the
  deletion send it back, and are refused where it no longer agrees (`same`).
  Whether a session runs on the account is told, not compared.
- **Share's old hook** is known by `replaces`: event, matcher, timeout,
  interpreter and the script's path as they were when shared. `settle.rs`
  `gives_way` finds it in an account. The form may say something else by then.
- **An account that is not there** and has a tick or a record is
  `Standing::Away` in the listing. `Choice::Keep` on it drops both.
- **A version is one hook's alone** (`store.rs` `free`): two would have the same
  entry in an account. `library_hook_rename` moves the Library folder, the
  approval and the records to the new name, and writes into no account.
- **Out only on proof** (`Bad::Wrong`, `Machine::too_old`). What cannot be read
  (`Bad::Unread`) or found (`Machine::missing`) now changes nothing, nor does a
  file beside an intact script that cannot be removed. Each
  removal is logged with its reason.
- **An update that moves the account's other hooks** in Codex is
  `Standing::Moves` until `Choice::Update` names those effects. The version
  before runs on, granted by its own record (`start.rs` `runs`). `Now` says of
  every entry that is to change or go whether it is in the file and whether it
  runs, so the page never calls one gone that is there.
- **Copies between accounts** (`own.rs` `without`, `with_kept`) go by the path
  under `library-hooks` alone, so they need no index and know kept entries too.
  The target's go back in with all their fields (`text.rs` `carry`), or the copy
  is refused.
- **Who writes when:** a command settles every account of the hook at once. A
  start settles its own account, `library_sync` all of them. Those two add and
  change entries only on an account with no other CLI on it, and take out
  always.
- **At a start** (`start.rs` `hooks_before_start`) the files are read again
  after the pass. For Codex each hook that is ticked, approved, unchanged and
  loaded gets its key and hash in the process's one `hooks.state` table, before
  the project's (`project_hooks.rs` `launch_state`), at most 8192 bytes. Claude
  Code needs no grant. Ticked hooks that do not run are
  `skippedLibraryHooks` in the session's settings and a spawn's result, for
  both CLIs, each with a fixed `reason`. Paths are only in the log and in the
  page's listing. "What Luna applied" has them as `library.hooks`.
- **Sweep:** each pass takes out versions by the rule in the ADR
  (`store.rs` `sweep`). Once one's time is up, the hook files of all accounts
  are read for it (`start.rs` `digests_in`).

### Hooks in environments

An environment has versions, an index and entries of its own and settles them
with the same code (`Desk::settle`). This PC only tells it which hooks are ticked
there and sends the scripts.

- **The messages** (`wire.rs`): `Offer::List` has at most 64 hooks, each with its
  id (`Item::id`, the same under every name and version), name, digest and
  accounts; `Offer::Script` has one version. The answer to
  either is a `Report`: the accounts there, the digests still missing and a
  `Code` for each hook, by its id, and account. They go as control v6's
  `Action::Hooks`, at most 512 KiB each, and the list alone also in the start's
  envelope, where it has a share of its own (`HOOKS_SHARE`) that the longest
  list fits into. Both only to a core with the capability `library_hooks_core`
  (`seed.rs` `takes_hooks`).
- **Time**: This PC cuts the connection 12 s after a message (`HOOKS_ANSWER`).
  All that the environment waits for in one message, taken together, ends after
  6 s (`guest.rs` `WAITS`): another message, the lock on the accounts' settings,
  each account's hold. At a start it ends 10 s after the envelope was read, and
  the start's receipt is due after 16 s (`seed.rs`). What is left by then comes
  with the next message.
- **This PC** (`places.rs`): `HookLink` lives as long as a control connection,
  which is [the Library's own](docker-environments.md#the-librarys-own-link).
  Its `turn` runs in the observer's poll. It sends the list when it is another
  or 20 s old, then the missing scripts for 5 s at most, the rest on the next
  poll. A change of the index wakes the observers (`monitor.rs`
  `hooks_changed`).
- **What the page may say** (`places.rs` `Had::stands`): "Runs" takes a code from
  the newest answer, of a connection that still stands, for the digest and tick
  that stand now. All else is `Sending`, `Unsent` (the script did not get there)
  or `Asleep` (not connected, or the newest message was not answered), each with
  the last code and whether it was of this digest and tick (`Last`).
  `shared/away.rs` says of it only what still holds: a code that takes a person
  to settle is kept as it is, and no removal is promised for it.
  `library://hooks` tells the window of a new answer.
- **What may be there** (`Had::open`): the accounts of a list that is another than
  the last answered, and of each script, are noted on disk before it is sent and
  until an answer comes. With them, and with what the last list ticked but had not
  written yet, a hook stays on the page and in a deletion's list. A deleted hook
  whose name another has now is told of on that one's page.
- **In the environment** (`guest.rs`): one value, `Guest`, takes every message and
  the start's list, and the tests drive the same one. Its index has the hooks by
  id. `followed` puts each entry under the hook whose version it is, else the
  one it was written for, for all at once; what is of neither comes out.
  `found_again` first notes each entry that is Luna's to the letter and has no
  record, as after a rename without Luna. `listed`
  makes the rest say what the list does. A version that is not there yet leaves
  the one before to the accounts that had it. `Desk::down_to_one` takes out each
  copy of an entry but one. A box that was just clicked is written at once, and
  stays noted as clicked until its account was gone through; anything else
  waits until no CLI is on the account, as on This PC. An account that a sync
  must leave alone (`blocks_guest_account`, as `Desk::blocked`) is left alone
  here too: what it is owed is told as `Code::Failed`, never as something that
  is about to happen, and is done once the block has ended. A script is kept
  only if the list waits for its digest and the bytes have it.
- **The interpreter** is the first found there, and its path stays while it is
  there.
- **Not settled from the page**: `Code::Changed`, `Code::Twin` (the account's own
  hook with the same script) and `Code::Moves` name the file they are about. An
  entry removed by hand is written again while ticked.
- **Renamed or deleted**: an account renamed inside takes its record along, has
  no tick under the new name and so loses the entry; the tick for the old name
  reads `Code::NoAccount`. Removing an environment drops its ticks and its answer
  (`hooks_environment_gone`).

What the two CLIs get:

| | Claude Code | Codex |
| --- | --- | --- |
| Entry | `command` and `args`, no shell | one line, for PowerShell with `&` and `; exit $LASTEXITCODE` |
| Taken up by a running session | at its next turn | when it starts again |
| Taking out | the group goes | the group stays, empty, where others follow |
| Trust | none needed | per process, by Luna |

## Invariants

- A pass goes only by settings as the file has them now
  (`settings::get_checked`): on defaults it would take every copy out.
- A skill's folder that will not read or holds no `SKILL.md` is `failed`; its
  copies stay. What `SKILL.md` says is never checked (front matter, `name`,
  description length): the CLI judges the skill, and both get the same files.
  Only the folder's name is (`check_skill_name`: not empty, no separator or
  character a Windows name cannot hold, no reserved Windows name, no leading or
  trailing dot). The description the window shows is read from the front
  matter best effort (`skills::description`), never as a gate. An
  instructions file that will not read also leaves its copies in place.
- The overview holds the root directory open. The inventories and their
  files are read through that handle and its child handles. The pass rechecks
  the configured path after reading, and a temporary retarget cannot switch
  the tree that supplies the inventory.
  If the root or either inventory cannot be listed, the pass leaves all
  copies, manifests, and ledger records in place and reports a source
  problem. A missing `skills/` or `instructions/` means an empty inventory
  only if the ledger tracks no copies of that kind. The ledger records
  destinations across all library sources. Saves and new entries use
  held folders and cannot recreate a missing tracked subfolder. Legacy
  instructions migration creates its subfolder relative to the held root
  only if there are no tracked instructions copies, and propagates a
  failed move as a source problem.
- The ledger records the configured path and directory identity on selection
  or first layout. Source selection opens and identifies the root before it
  changes settings. Layout and session content wait when the configured
  path or its identity disagrees with that binding. Launches read role and
  note overrides through the confirmed root handle and use the bundled
  texts while waiting. The account's installed skills still get session
  hiding rules. **Replace them…** accepts the new
  path and identity with a token tied to the old binding. Choosing the source
  explicitly binds its opened directory even if an inventory fails. A
  separate confirmation for removing all copies of a kind still applies.
  A ledger without an identity accepts the root on its first layout.
- When a kind has tracked copies in scope and no readable entry is
  planned for layout, layout pauses until the user chooses **Take them out…**.
  Planned copies at new destinations count, including after a rename.
  An entry that failed to read or a skill with no SKILL.md does not count. The
  confirmation's token is over the observed source path, its directory identity,
  the set of old destinations and the message shown. The message is all the
  window has: its first line stands alone, for the page, the log and a
  tool's answer, and a line follows for each skill and for the instructions,
  with the accounts whose copies would go (`overview.rs` `copies_said`, up to
  20 skills and 6 accounts by name). A copy whose own file in the library does
  not read stays, and is not named. Each confirmed pass still checks the
  source and the ledger again. An ordinary pass can remove entries
  already moved one by one while other entries remain.
- On first run, a missing default root with no ledger skips layout without
  an error. Only then may Open or an entry write create that root. If
  the ledger is manually deleted, existing account entries carry no
  ownership marker, so Luna cannot distinguish them from foreign files
  and applies the same first-run rule.
- Every save of the ledger is flushed to disk before it is in place, then
  written again as `library-state.json.kept` (`Ledger::store`). A ledger
  that is there and will not parse is taken from that copy, which the next
  save writes over it, but only if the copy was written no earlier than the
  ledger (by the files' times). An older one is of a ledger an earlier Luna
  or a person has changed since, and could claim a file that is the person's
  by now. A ledger that cannot be opened may be whole, and a missing one is
  none: the copy stands for neither.
- When the ledger cannot be read or parsed and no kept copy stands for it,
  layout pauses. An acting pass
  tries to rename a bad plain ledger to `library-state.json.unreadable`,
  retaining its permissions and any earlier quarantine. Layout stays
  paused until a readable ledger is restored or the quarantine is moved
  away by hand. A read-only overview leaves the file at its original path.
- An account's rename or deletion holds the pass lock throughout: no pass sees
  the folder moved with the ledger still on the old path.
- Paths compare as the file system does (`ident`: on Windows either slash, any
  case).
- A destination inside the library's `skills/`, or one holding the library, is
  `failed`: never written, adopted or removed.
- Writes go through `<file>.<pid>-<n>.luna-tmp`; links are never followed or
  written over.
- No link or junction stands between a copy and the folder it lies in
  (`Unit::top`, `top_of`: the deepest account folder holding it, else Luna's
  data folder, so the `library-folders/` of the Claude Code folder copies an
  earlier Luna left is looked at too, being Luna's own; a Codex folder copy
  lies in its account's plugin cache, every folder of which is below the
  account's; a copy an earlier Luna
laid into a folder the library lists outside every account's and Luna's
data folder, that folder, whether or not it is given anything now: a listed
folder inside one of those is never the top, or its own link would go
unlooked at; one in a folder no longer listed has none and stays). The pass's writes and
  its removals (a copy no longer wanted, as Luna wrote it or changed there:
  the ledger names the place, not where a link on the way leads) look at
  every folder below that one on the way down (`no_link_between`, on
  `boundary::walk_down`) and refuse, naming the link, before anything is
  read, backed up, written or removed (a link to nothing, a share out of
  reach, is refused too, not read as the copy gone); a path with anything but
  plain names below that folder (a `..`) is refused the same way; the account
  folder itself may be the person's link. A removal refused keeps its ledger
  note for a later pass, and is logged once a run. Between that look and the
  removal a folder on the way could still be swapped for a link: Luna's data
  folder and an account's are this user's alone (threat model), and the copy
  itself is looked at again as it goes.
- Only a destination the ledger names is written over or taken out; one
  holding anything else is `taken` and left as it is.
- The library's own files are walked down from its folder before they are
  read, saved, made or renamed (`inside`): no link, junction or file in a
  folder's place below the library's folder on the way to a skill's SKILL.md
  or an instructions file, and what is there inside the library once
  resolved; the file is opened as itself without waiting on a FIFO
  (`held::Dir::open_file`, to 1 MB for the editor) and written over nothing
  but a plain file. The library's folder itself may be the person's
  link.
- Unsaved editor text is kept as one private draft, `<data>/library-draft.json`,
  with its entry and the source's folder and revision (`native/panels.rs`);
  opening the window offers it back, a restored draft keeps the checks of a
  save, and saving or throwing it away clears only the draft it names.
- A save from the native window is bound to what it was read from
  (`library_write_checked`): the library's folder by its path and by its
  identity on its drive (`held::Dir::id`, taken before and after the read),
  and the file's sha256 as read. Under the lock the save opens the
  library's folder and holds it to that identity (a link there retargeted,
  or a folder made again at the path, is another folder), opens or makes
  the folders down to the file relative to that handle without following a
  link (`src/held.rs`), checks the file's revision through the handle,
  writes a new temp file beside it, checks the revision again and renames
  the temp onto the name relative to the same handle: over the file where
  one was read, and only where none is where none was. A file changed,
  made or deleted since, or another library folder, writes nothing and
  answers `conflict`. Overwrite lets a changed file go, never another
  library. A program that writes the file without Luna's lock can still
  change it between the last check and the rename, and lose that change.
  Once a skill or instructions file is saved, the library is laid out; a
  system text's override is saved with the overview read again and no layout.
  A layout that fails is answered apart (`layoutError`), the save standing.
  The endpoint does not expose an unchecked write.
- A skill's rename (`library_rename_skill`, the native window's) refuses,
  with nothing changed, a link, a junction or anything but plain files and
  folders in the skill, a new name taken, and a SKILL.md that names the skill
  but whose whole `name` (quoted, folded or literal) cannot be rewritten to
  read as the new one. The folder moves without replacing
  (`rename_no_replace`: `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`,
  `renameat2(RENAME_NOREPLACE)`, `renamex_np(RENAME_EXCL)`), then SKILL.md is
  rewritten, then the settings (reach, audience, and folders); each step that fails undoes
  those before it, and the answer says `committed`, `rolledBack` or
  `rollbackFailed`, with what is left where. It is not all or none: an undo
  can fail too, and says so. Its copies go by the pass after.
- `system/` is read only for what Luna serves (`library/system.rs`): no pass
  lays anything of it out, and a skill under `skills/` of a system text's
  name is no override of it.
- The page of one of Luna's texts reaches only `system/<name>` for a name
  `luna_text` knows, and Luna's backups: the editor through `library_read` and
  `library_write_checked` with `{"system": name}` (Luna's own text where there is no
  override; a save over the text's cap refused, a draft that will not do saved
  and served as broken), `library_check_system`, `library_system_compare` and
  `library_system_reset`. The override's TEXT.md is opened as `read_override`
  opens it (as itself, to a cap: 1 MB for the editor).
  - **Where:** every path is `inside` the library: no link, junction or file
    in a folder's place anywhere below its folder (`system/`, the override's
    folder), and what is there resolves inside the library's folder as
    resolved (`inside`, on `boundary::walk_down`). The library's folder itself
    is where the person put it, a link of theirs if they chose one, and
    theirs, so only looked at. `library-backups/`, Luna's own, is checked from
    Luna's folder down (`boundary::private_chain`: no link, this user's,
    private) before anything moves. Anything but plain files
    and folders in a folder to be moved
    (`plain_tree`) is refused too: a FIFO would hold a copy, and the library's
    lock, for good.
  - **Back to Luna's** moves the override's folder whole into
    `library-backups/<stamp>-system-<name>/` (`move_to_backups`, `from.txt`
    beside it): a rename, so its temp files and a save made meanwhile go with
    it. Across volumes the folder is first renamed aside in `system/`
    (`.<name>.leaving-…`, read by nothing, so a save by its name lands where
    it lay), copied from there, and taken out only once the copy holds the
    same files with the same SHA-256 (`tree`); otherwise the copy goes and the
    folder stays aside (`Moved::Aside`). The overview names every such folder
    (`set_aside`, `systemAside`), for the person to move or delete.

## Failure modes

| Failure | Behavior |
| --- | --- |
| A file held open mid-save | that unit is `failed` for the pass; copies stay |
| Library root missing or unreadable, or a required inventory cannot be listed | the whole layout pauses, all copies stay, and Library shows the source path and problem |
| Library root changes identity while reading, every copy of a kind would be removed, or the ledger cannot be read and no copy kept at its own save stands for it | layout pauses. Library reports the problem or offers **Take them out…** when all copies of a kind would go |
| A copy of Luna's edited in place (by hand or a model) | backed up, then the library's written over it at the next acting pass, logged; the edit is in `library-backups/` for 30 days |
| Account instructions edited in place, then no longer wanted there | kept as the person's, ownership note dropped, logged once |
| A skill copy edited in place, then no longer wanted there | backed up, then taken out, logged |
| A file Luna did not write where a copy goes | `taken`, left alone; the library's copy goes there once it is gone |
| The backups will not write | the changed copy is neither written over nor taken out: `failed` for the pass, tried again at the next |
| A copy saved again while the pass is at it | left for the next pass, logged; nothing of it lost |
| `library-backups` is a link or junction | no backup written, so no changed copy written over or taken out; the sweep takes nothing |
| Files added inside a skill's folder of Luna's | not part of the copy: never compared, backed up or removed |
| Settings unreadable | no pass, whatever is confirmed (`get_checked`), and no change. A look goes by what this core read last, with `settingsUnread` set, the reason in `sourceProblem` and no removal to confirm. A core that has read none answers an error: the defaults would say that nobody gets anything (`get_to_show`) |
| The lock file cannot be opened or locked (tried three times, 50 ms apart; a disk that cannot lock files) | changes and layout passes are refused with `Nothing laid out: no lock on ...`. A session or a helper's turn starts without its pass and Luna logs it. The overview still reads |
| A listed folder, or the session's own, does not answer at a start | its rules go by the path's spelling: exclusions hold, nothing is given; logged once until it answers |
| Sessions started outside Luna | see the account's copies only, not folder skills |
| A Claude Code session's plugin will not write, or a link stands in its place | the session starts without its folder skills, said as `library.skills-off`; a link at `session-skills` or the session's folder is left alone, logged, never written or removed through; a leftover of a core that died or a refused launch is swept ten minutes after it was made, once its session is neither running nor a helper |

| The index of the Library's hooks cannot be read | no hook is written, changed or taken out, and the file stays as it is; accounts cannot be made, renamed or deleted, since their ticks could not follow, and the message names the file and what to do. Shared settings and Paste go on. A session starts, and says that the hooks could not be checked |
| An approved version's files were changed | written again from the Library's folder where that still has the approved bytes; else the entries come out and the hook is listed as `broken` |
| An approved version's files cannot be read now | the entries stay as they are, the row says why, and a Codex session that starts then gets no grant |

## The window

The panel (`src-tauri/crates/window/src/library/`) shows one page for each
item. What it says and what it writes are worked out apart from what is drawn:

| Path | What it does |
| --- | --- |
| `gets.rs` | `World`: This PC's overview, those of the environments that answered and the names of those that did not. Who gets an item, as ticks, as a sentence and for one session, always from the same functions |
| `change.rs` | the commands behind a click on a box |
| `hooks.rs` | the accounts' hooks read from every attached core, equal ones as one entry, the form and its questions |
| `shared.rs`, `view/shared.rs` | the library's own hooks: their list from This PC's core, one command at a time, how each stands in words, the form, the approval |
| `placement.rs` | which selector decides (`reach_from`, `file_from`) |
| `view.rs`, `view/` | the list, a page, folders, **Check a session**, **New**, **Review** |

- **A tick is what arrives.** `World::tick` answers on, off or dash: chosen,
  with a reason why the account does not get it (a file of its own, another
  file for that place, a copy that failed, an item that cannot be read). The
  sentence, the list's line and **Check a session** use the same answer, so
  they cannot disagree.
- **A click changes one box.** The new choice is not written back from what the
  screen shows. For a skill it is the saved reach with one selector turned. For
  a main file each command is first tried on a copy of the overview
  (`change.rs` `Trial`), and every other account that would change gets a choice
  of its own that keeps it (`Trial::settle`): by name, or any other the core can
  write. Two states have none: a file for both places read in only one, which a
  missing file brings about, and a file for both beside one for each place,
  whose dash goes. `beside` compares every account before and after, and the row
  says it before the click (`lib-beside-note`), as **New** does. Tests click at
  random and compare every box before and after: one that changed must have been
  told, and no choice may have kept it.
  **Tick all** and **Clear all** replace the whole choice.
- **New accounts** are the CLI's own selector. Turning it names the accounts
  there are first, so theirs stay as they were. Accounts of an environment that
  was not read cannot be named, and the row says so (`World::new_note`).
- **A box ticked again follows the wider choice.** Where giving up an account's
  own choice brings the file back, `Trial::take` writes that instead of its
  name, so the account goes along when the wider choice changes.
- **A chosen file the library no longer has** keeps its place from another file
  of the same scope and then gives nothing, so the next wider choice is read, as
  in the core (`LibrarySettings::at`, `chosen`).
- **A folder's choice is told only where it differs** from what holds without it,
  or where an outer folder's does (`World::told_rules`).
- **A session that does not start gets nothing.** Where Codex exits on the
  account's `config.toml` (`Source::stopped_by`), its hooks are in no better
  standing (`Standing::NoStart`), and **Check a session** answers no to all it
  would have said yes to.
- **What is not known is said.** An environment that did not answer is never
  counted as one with no rule: it is named with the reason
  (`World::unread_said`).
- **Hooks** are read and changed only through `account_hooks`,
  `account_hook_effects` and `change_account_hook` of the core the account is
  on, each change bound to the account's identity as it was when the form or the
  question opened, and to the file's revision. An account that went and came
  back is read again before a form on it can be saved.
  Entries are equal when everything a hook does is (`key_of`): what the
  listing leaves out counts by its digest (`Hook::others`). A page follows the
  hook it changed. A form, a question and an answer on its way hold the account
  itself (`Owner`), never its place in the list, which changes with the
  accounts.
- **Shared hooks** ([Hooks](#hooks)) are `SharedHooks`. The core marks its own
  entries in what `account_hooks` answers (`Hook.library`, `mark_entries`), and
  the window leaves those out of the accounts' own list. An environment's mark
  counts only where the hook's page has a line for that account
  (`SharedHooks::told_of`): it can hide any number of the account's hooks behind
  that line, but none of an account without one. What the page says of
  environments is in `shared/away.rs`. Every command that changes a hook answers with the whole listing. A
  look asked before it is dropped when it comes later (`shown`), and all
  but what is typed goes with the core it came from (`connect`).
- **A refusal** is kept with the place of the click (`At`) and drawn there: by
  the account's box, by **Share…**, over a dialog's buttons, or at the head of
  the page.
- **The approval** (`Approval`) holds the form, digest, program and accounts
  that `library_hook_view` answered, and sends just those. Its keyboard is the
  one of every question whose yes gives something (`dialogs/keys.rs`,
  [Native window](native-window.md#dialogs)): **Back** is its no. One that a
  dialog lay over is up anew from when that is gone (`SharedHooks::cover`). The script is drawn in blocks with the line
  numbers in a column of their own (`blocks`). **Let it run** opens after
  the dialog has been up for half a second and the script's end has been in view.
  All text of a script or a command goes through `kit::text::show`, which spells
  out what would be invisible or turn the text around, right-to-left letters
  included.
- The world is worked out once for each change of the overviews or the hooks
  (`Shown`), not for each frame: a key typed in the editor draws the panel too.

## Environment working copies

`library/exchange` treats an item as a complete skill directory, one
instructions file or one system override. A manifest hashes a canonical
map of item names and bytes with the source incarnation (path and held
directory identity). The empty digest represents absence. The native
core scans before connected layouts, on connection, after an accepted
return and every minute per connected target. The guest coalesces turn
and pane exits on a worker, also scanning before layout and on a timer.
No tracker or pane lock waits for disk or the control pipe.

The guest migrates an existing `luna/library` to `library` beside the
private data directory before the first seed. This puts the editable
copy within helper admission. An existing item that differs is a return.
All subsequent offers update only clean items or those still matching a
decision by operation ID and submitted hash. Guest-local work can
therefore coexist with a verified host revision. Guest layout uses the
existing reach settings, account ledger and inventory confirmations.
Only the originating environment receives its inventory token back,
after the window confirms that inventory.

Environments are offered This PC's manifest without the items that run only
there (`Manifest::for_environments`, from the settings file as it is at that
moment; if it will not read, nothing is offered). Such an item is in neither
the hashes, the items nor the exclusions, so an environment that had it
archives and removes it as one This PC no longer has, and journals no
operation: its absence there never comes back as a deletion. A return that
would touch one is held to `Row::refused`: a delete, a rename from or onto its
name, and an item whose base is empty or is not This PC's current version can
be rejected but not accepted, singly or in a batch, and the row carries the
reason (`refused`). Names compare case-folded. An edit whose base is the
current version is still the person's to judge, one at a time: Accept all
holds it (`Row::elsewhere`). `replace` changes files alone. `install` does the
rest: an accepted rename has the place written under the new name before the
files move and the old one dropped after, and an accepted deletion clears all
the settings say of the item (`forget_deleted`), also where recovery finished
the write.

What a skill runs or allows without asking is found by `skill_runs.rs` from the
folder's files alone. `Runs::of` takes one version: each `SKILL.md` at any
depth, `.claude-plugin` at the top and, beside it, every JSON and Markdown file,
and `agents/openai.yaml`, with names folded as a disk may fold them. `Runs::since`
leaves what the version before had not, compared by path and digest, so an edit
of the text around the person's own hooks brings nothing. `tools::Change::edit`
refuses the session added hooks, plugin files and front matter that cannot be
read (`refused_to_session`). `Queue::show` puts hooks and plugin files in
`refused` and the rest in `runs`, `Queue::decide` checks again before the
write, and the batch plan holds both, with any other reason beside. An edit with
more than `NAMED` things to name is refused as well, so nothing is cut from the
list; changed files past `FILES` are one line with their number. A file of which
the list says less than there is (a value past `SHOWN` or with something spelled
out, front matter that cannot be read, servers) has no lines counted instead of
shown in the diff (`Added::says_less_than`): one the edit left alone can be part
of what now runs. Commands are compared one by one (`commands_since`), however many the file has. `SkillInfo::runs`
has the list for the skill's page. Each line is a `SkillRun`: Luna's words and
the quoted path in `says`, the skill's own words in `value`, which the window
draws in a box of its own. A value keeps its line breaks, as they and what stands
before them (a comment, a `\`, a space after one) decide what a shell runs. The
window numbers its lines. Where a value has something that would not show,
`said` spells that out and doubles each `\`.
Review's window takes no Accept until the end of that list has been in view.
`Inbox::judge` decides that at the end of each frame's layout, so a click always
meets the layout it falls on. A list that fits is good for as long as it does. One
scrolled to its end by hand is read, which is kept for the id and view of the
edit, through its pages and a refresh. One jump past the end does not count, nor
does a frame from before the plan of Accept all, whose line over the list moves
what is below it. The core cannot tell what was read, so the plan of Accept all has no edit with such a list at all.

Front matter is parsed as YAML (`keys`, on `granit-parser`'s events) and
compared by value: the kind of line end does not count, nor does a comment but
one after what `ACTS` hold, and a blank line in a block of text does. Both places where a CLI may end it are read (`fronts`).
What is no YAML is read again with its values in quotes. `Unread` is whatever
two readers could take differently; the list is at `node`, `mapping`, `quoted`
and `keys`. What such a front says is named beside it where it can be parsed at
all.
An `Unread` front, hooks, a plugin, or a tool or command that can start a file
sets `starts`, and then a changed file of the skill is named too. A new version
of a CLI may bring something to add here.

Both sides keep `library-conflicts` in Luna data outside the source.
`guest.json` journals bases and pending operations. Each operation has a
random ID and binds the source, item, base hash and submitted hash.
`incoming.json` indexes host submissions by target ID and operation ID.
A decision stays queued for its target until a matching receipt comes
back from that target. Only then can it enter the 512-entry replay
history. Superseded guest returns use acknowledgments without taking
space in that history. Each target can stage up to 1,024 pending items and
2,048 pending and unconfirmed items combined, within its encoded byte share
of a 5 MiB guest budget. This PC has a separate 768 KiB share. The host
enforces each session's pending limit too. When full, the host defers new
submissions and keeps existing decisions.
The host binds a view token to the row, requester, source, old and
new names, current hashes and exclusions. The window pages the file
inventory and, of every changed text, each change by itself (`changed_lines`
over the window crate's `line_diff.rs`, which the page of a shared hook's
script uses too). A comparison past its bound of steps shows what is left as
one change, so more and never less, and what is shown makes the new text of the
old one. A line of a file stands behind a mark, one of Luna's does not; a page
that begins within a line says which it is. Accept requires the
last page and per-file binary confirmation. Unopened rows omit proposal
reasons. Refresh keeps the order of surviving rows and clears the
selection when the selected operation or view changes.
The native core rechecks the view under the Library lock. Only the
matching window's coordinator operation can accept or reject for MCP
callers and environments. An unconfined same-user process can claim
the window role at the native endpoint, as described in the threat model.
A tool request expires after 120 seconds without deciding the edit. Listing
opens existing data read-only and inspects just the requested items.
This PC's coordinator serves Library Review even when Docker
environments are unavailable.
An excluded item gets its own diagnostic and cannot be accepted.
Other items stay reviewable.

Accept all (`exchange/batch.rs`) builds a plan under the Library lock from
the inbox and a full scan of This PC's source: each pending row either
qualifies or stays with a reason. A row stays when single Accept would want
more than a click: an exclusion on This PC (with the scan's reason), a change to
what runs only on This PC, a second row for the same item by either name (case folded; "Two names
differ only in case." where the names differ), a pending session request,
a conflict (the `conflict` test of the row view), something new that runs or
is allowed without asking (`Runs::since`), a binary file among the changed
ones, or an unreadable submission. Unapproved environment layouts
always stay. A new name differing only in case from an item on This PC
stays too. The plan reads each staged version once, by digest, and keeps
what it needs of it (`Facts`: file names, digests, sizes, which are text, what
runs), never the content. The qualifying rows are then checked together, again
after each hold until none is held: `in_order` puts them in an order that
keeps the Library within the limits its scan goes by after every single
write (those that take no room first), holds the ones with no room, and
takes 200 a batch; and
`LayoutCheck` (`overview.rs`) runs the pass's own `units` and
`removal_kinds` over the Library as the batch would leave it, so edits that
would make layout stop to confirm removal where it would not stop now are
held, removals first. Reach, blank instructions and the ledger's copies
count as a pass counts them. The plan's token hashes the source revision,
`LayoutCheck::fingerprint` (settings, accounts, ledger) and every row's
view and reason, so any change to the inbox, This PC's copies, the reach
or the layout gives another token. Each unit lists its first 100 files, all
units together at most 1 MiB of paths, and counts the rest by what is done
to them; the window asks for the next ones by the unit's view
(`batch::files`, the `from` form of `library_batch`). The plan names at
most 500 held rows and counts the others (`heldMore`). Accepting takes the token and the shown ids, recomputes
the plan and refuses with "Review changed. Refresh the list before
accepting." on any difference. It then writes the previous versions into
`library-conflicts/Review batch <local time>/` at their Library paths,
with `Added files.txt` listing additions (never a path a saved file has,
case folded, so a case-only rename's restore keeps its file), and a
journal (`batch.json`: each row's id, item, the name it moves from and new
digest) before any
Library write. A batch goes forward only. Each row goes through the same
`replace` as single Accept and is resolved and committed to the inbox
before the next is written; a write that stopped partway is finished by
`recover` and counts as written. A failure stops the batch: the rows
written stay accepted and are named in the error, the rest stay pending,
and nothing is undone. Where the stop could not be recorded (recovery
failed, the inbox write failed, the core exited), the journal stays;
`batch::settle`, run by every inbox update and before every layout whether
or not an environment is connected, finishes the interrupted write and
resolves each journaled row whose item is `installed`: its new digest, under
the exact spelling its folder lists, with the old name gone. A disk that
folds case opens an unrenamed folder under the new name, so content alone
does not tell. The answer to an accepted batch always carries the count, the
archive and what reversing each written edit takes (the same additions
`Added files.txt` lists); a stop, a failed inbox save or a failed layout
adds its `error` to them (`batch::outcome`), and only a batch that wrote
nothing is an error alone. A batch lays out once.

A write to this Library that was cut short is settled before anything
judges the source (`exchange/recovery.rs`): `recovered_root` checks that
the root is the one the ledger is bound to, runs `recover`, and only then
checks the inventory, which may lack just the item the write set aside.
`recover` finishes the write or, where that fails, puts the previous
version back under its name while that is free. A write with nothing set
aside, such as a new item's, is dropped, and its edit stays in Review.
Recovery never makes a missing `skills` or `instructions` folder: its
absence stays the inventory's to report, and the write waits for it.

Only a write that can neither finish nor go back, with its previous version
still set aside, pauses layout. `overview_for` then lays nothing out and
reports it as its `source_problem`, ahead of what the inventory lacks and
with `unfinishedWrite` set, on a look as on a pass; a source replacement
can still be confirmed, since recovery needs it. The message
(`recovery::unfinished`) names the item, the reason (what is in the way at
its name, or the last try's error), what to do and where the previous
version is. The window puts **Try again** beside it, which runs an ordinary
pass; so does each later pass. Put back by hand, moved out of the way or
repaired, it no longer pauses anything.

Known residual: the record of the write is bound to the source it was made
in. With another library folder selected it matches nothing, so layout goes
on there, but every inbox decision and exchange is refused ("The Library
changed.") until the first folder is selected again and the write settled.

`library_pending` reads the row count from the inbox alone, and the
`library://incoming` event carries it as `pending`.

Resolving or superseding a submission archives its bytes before the
host acknowledges it. Both sides retain archives by content hash, and the
`Review batch` folders by the names Luna gives them, for 30 days after they are
settled. `expire_archives`, run by the core with the sweep of session files (15
minutes after it starts, then every 6 hours) under the Library lock, counts
those days in `expiry.json` (`disk.rs` `Counts`), never by a file's age, which
says when the edit was made and not when it was settled. An entry's count
starts at the first look that finds it settled: no pending row, unanswered
guest operation or proposal names it, and `install.json`, `batch.json` and
`pending-bases.json` hold no unfinished work, during which nothing is counted
or removed. So a decision cut short and finished months later leaves its
versions the whole time. An archive written again begins again; an environment
writes an edit's base anew as the edit is settled (guest.rs `update`), as that
may have been kept for weeks before the edit and no look may have seen it wait.
A look adds the time since the one before, a day at most (`LOOK`), so a clock
put forward once, by however much, adds one day that never passed, which the
31 counted days (`KEPT`) an entry goes at allow for. It is no protection from a
clock that keeps swinging: each swing forward a look meets adds up to a day, and
the 30 days come out shorter by the rest of them. A core seldom run keeps things
longer. A damaged `expiry.json` starts every count over.
An entry that cannot be read or removed is named in luna.log and tried again,
and the others go on; each removal is logged as it is made.
The host sweeps temporary submissions and index rows once the
updated inbox is durable. Each replacement first archives both versions
and records `install.json`. A rename records both names in the same intent
and restores the source if the destination cannot be published.
Luna moves the old entry aside on the same filesystem and publishes a
staged replacement without clobbering a new entry. Scanning recovers an
interrupted move against the same source identity. The lock serializes
Luna, but cannot exclude a separate editor at the final filesystem
operation. Keep backups. Same-UID guest code controls its own copy.

The supported source has at most 512 items, 4,096 regular files and
4 MiB of content. An item can occupy 2 MiB and a file 1 MiB. The wire
limit is 7 MiB per Library document. Both ends validate names, types,
link counts, case collisions and sizes. Skill side files may be binary.
Excluded keys travel as exclusions so their absence cannot remove a
copy. A missing required inventory pauses delivery. A guest starting
during that pause keeps its copy until a verified manifest arrives.
Settings rows report delivery and exclusions. Case collisions are
checked inside each snapshot. Before the first delivery, a different
spelling of a host name proposes a move of that item. A move pairs old
and new names by spelling or content hash and travels as one edit.
The guest uses the journaled pair to recognize an accepted move even
if the content changed after the first scan. Clean removals run
before additions. Receipts, decisions and final exports drain in pages
of up to 128 edits. The final read-only export includes
all pages under a 14 MiB cap. A slow volume can still delay a start.

### MCP reads and proposals

The MCP dispatcher admits only chats and leads with Luna tools. It has no
argument for the target, source directory, submitting session or review
decision. List and get use the calling core's held exchange reader. The
version is the existing item digest. For an excluded item, the reader
reports the diagnostic and can enumerate safe file sizes without reading
content. A text too long for one answer is in a file the answer names
(`mcp/size.rs`). A system text the person changed comes with Luna's own beside it (`luna`), unless the two
say the same but for line ends (`says_lunas`).

Proposals apply the patch in memory against that item's current digest,
then validate the whole result with the exchange's portable path, content
and snapshot checks. The native core stages a return under its own inbox
source, **This PC**, without installing or creating a Library entry.
Competing sessions' proposals remain individually reviewable. A new
proposal for the same item from the same native session archives and
supersedes its previous version. Native resolutions consume no guest
replay history. Returning the item to its base withdraws the pending row.

The guest core uses the Library lock, rechecks the base, and publishes
each changed file through a temporary sibling and a held rename. Proposals,
deliveries, and reconciliation after Reject use the same in-place patch.
Once the operator accepts a proposal, the coordinator delivers the approved
version to other running environments and includes it in the seed for new
environments.
It preserves file modes and local metadata. It prunes only directories made
empty by the patch, deepest first. It refuses a spelling change that would
leave the old spelling on disk, and refuses file-and-folder swaps up front.
Deletion removes the known files
and records any remaining skill directory as absent from exchange while it
contains only local files or empty folders. A system text override is
absent when its `TEXT.md` is missing, so its directory can keep local
metadata too. A failed patch reports failure and the next scan reads the
resulting files. Proposed keys are excluded from rename pairing.

The guest journals contributors in `guest.json` before writing. Each
pending item can carry eight session labels and reasons, further session
IDs for quota accounting, and an indicator for direct file edits. The
return is still one operation per destination. The authenticated
connection determines the environment. The host treats the attribution as
untrusted metadata, binds it to the review token, and escapes invisible
characters before displaying it. The window names the environment as the
source of its labels and counts hidden contributors. The limit is eight
pending items per session and target, with an independent 16 MiB limit on
the encoded staged files per target. Decisions and withdrawals can release
space in a full inbox. A removed environment keeps its reviewable edits
and releases its acknowledgments and target share. The request mark can
appear or expire while the content and its view token stay the same.
