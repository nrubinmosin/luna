# ADR-0046: Compare authority by one bit, and let the operator give more

- **Status:** Accepted, amended by
  [ADR-0048](0048-chats-run-on-the-clis-own-settings.md): a new chat gets no
  mode of Luna's, and `auto-review` is no longer a value of Luna's
- **Date:** 2026-12-22

## Context

[ADR-0007](0007-least-privilege-for-agent-tools.md) held a helper to its
parent's mode by a ladder of the CLIs' modes. The 2026-11-20 amendment of
[ADR-0030](0030-scope-of-0-20.md) removed it: a helper ran in any mode its
parent named, a parent answered any prompt of its helpers, and the CLIs'
modes were none of Luna's business. [ADR-0034](0034-luna-default-permission-mode.md)
then had Luna pass a mode of its own where no config set one, Auto-review for
Codex.

That left a session a way past its own limits. One that has to ask before a
command could start a helper that asks nobody, or start one that asks and
allow what it asked. The second is the real hole: whatever a helper's mode is
called, the session above it said yes to its prompts, so a session that could
not run a command itself could have it run a level down. The person who chose
the mode of the chat at the top was never asked.

A council of models weighed how to close it. A ladder was rejected again. A
mode's name is not its effective authority: what `auto`, `acceptEdits`,
`dontAsk`, `on-request` or `workspace-write` let through depends on the
account's rules, the sandbox of the platform, the project and the CLI's
version, and across two CLIs the names share no order. Any ranking claims
more than Luna knows. One difference does hold whatever the settings say: a
session that asks nobody and is contained by nothing, and every other one.

## Decision

**One bit.** A session is *unrestricted* in Claude Code's `bypassPermissions`,
or in Codex's sandbox `danger-full-access`, whatever its approval policy.
Every other mode is *held*, and held modes are not ranked or compared. Codex
goes by its sandbox alone because the approval policy adds little without
one: under `on-request` with no sandbox, Codex 0.171 runs any command it does
not hold for dangerous without asking (`core/src/exec_policy.rs`).
Auto-review is held, as Luna passes it with `workspace-write`.

What Luna cannot tell counts against the one asking. A setting it cannot read
is unrestricted for a helper to be started, so that needs leave, and held for
whoever would give leave.

**Starting.** A helper runs unrestricted only under a parent that does. A
spawn that names no mode takes the one the CLI's config sets, passed as
nothing, or else the CLI's own Auto, passed explicitly: `auto` for Claude
Code; `on-request`, `workspace-write` and the reviewer `user` for Codex. It
never inherits its parent's. Luna lowers no mode silently: where the helper
would be unrestricted under a held parent, the operator is asked.

**Answering.** `allow` on a helper's permission counts from the person, or
from a session above it that runs unrestricted itself. `allow: false` is free
to every session above. Where none above may allow, the ask goes to the
operator by itself, as soon as the helper's CLI holds it, and their time
starts then. One that may allow holds the operator off only once it has been
told of the ask: for 30 seconds while idle, for two minutes at most while at
work, and not at all once it is gone. Being there is not enough. An
unrestricted chat whose held lead runs the helper hears nothing of the
helper's prompts, and would leave them to run into the CLI's own time limit.

**The operator.** Both go through one request (`agents/operator.rs`), shown
in the window and as a desktop notification, with Allow, Deny and the time
left: `OPERATOR_WAIT`, two minutes. No answer is a no. The request shows all
that a yes covers, as the CLI's own request gives it: every argument, the
directory, the patch. It stands above the lines on who asks and where, and
Allow opens only once the whole of it has been in view, and a moment after the
dialog came up. What is too long to send whole, or what the CLI does not say,
is refused unseen. The wait holds no lock and no power admission.

**How far a yes goes.** The dialog and its button say it, as the CLI takes the
answer Luna gives, not as one would like it:

- a permission covers the one call it was asked for;
- Codex's request for extra permissions covers the rest of the turn: Luna
  answers it with the scope `turn`, the shortest there is;
- leaving Claude Code's plan mode lasts;
- a spawn covers that helper for as long as it stays under the session that
  asked.

A Codex file change that names a `grantRoot` is refused unseen. Codex
describes the field as leave to write under that folder for the rest of the
session, "unclear if this is honored today", so no words for its reach would
be true.

**Seeing it.** A request comes up over a popover or a notice, which is back
after it. Over a dialog with something begun in it, a banner says that one
waits and how long, with a button that brings it up. A dialog opened in its
place does not answer it: it waits again with the time it had left.

**Holding it.** The bit belongs to a running process, not to a name in a
record (`agents/authority.rs`).

- A helper may allow only after its CLI has reported, in the turn running
  now, that it runs unrestricted, and only if it was let to: Claude Code's
  `init` event, Codex's answer to the opening of its thread. A turn that
  reports so without leave is ended. A start whose mode Luna could not read
  needs leave to happen and gives none until that report.
- The say and the token end with the process: an exit, a new turn or a
  hand-over revokes both, and the say is read again as an answer lands.
- One that loses its bit takes the say of all that run under it on its leave
  with it, at once: a helper in the middle of a turn finishes it, and allows
  nothing more.
- Leave is asked for again at each turn, after a restart or a hand-over as
  well: the parent the helper has now must run unrestricted and still be let
  to, or the operator's yes must have been given under that parent. If
  neither holds, the turn starts in the CLI's own Auto and the parent is
  told.
- *No* and *not known yet* are told apart. A parent that is known to be held,
  or is gone for good, is a no: the helper is held from then on. After a
  restart of the core a chat may not have started again or said its mode. Until
  every session above has, a helper's turns run held one by one, its own mode
  stays saved, and each turn is judged again. An automatic resume waits 60 s
  for it before it runs held. The parent is told which of the two it is.
- A person's chat counts by its launch, until Claude Code reports another
  mode in a hook. That only takes the bit away, for the rest of the launch.
  What was saved of a chat is how it once started, so after a restart of the
  core it counts for nothing until the chat is started again. A mode Luna
  passes at that start settles it. So do Claude Code's own settings, as they
  are then, where the mode is left to them, but only for a new conversation or
  one that comes back in the mode they name: `--resume` restores any other than
  bypass and Manual. The last `permission-mode` entry of the transcript says
  which it is. Where that names another mode, or does not read, or the last
  hook heard from the chat named another, a hook has to say first that the
  chat runs unrestricted; until then its spawns and answers that need it go to
  the operator. Without the transcript, chats that take their mode from the
  settings would count for nothing after each restart until someone typed into
  them, and their helpers often work with nobody there. Codex restores the
  sandbox saved with a thread where Luna passes none: a narrower one counts,
  and one Luna cannot tell leaves the config's word, as no hook of Codex's
  names the sandbox and the doubt would never clear.

Parent and helper stay in one core, as before.

This supersedes the parts of ADR-0030's 2026-11-20 amendment that let a
helper run in any mode its parent names and let a parent answer any prompt of
its helpers, and ADR-0034's Auto-review default for helpers. The rest of both
stands: there is no ladder, the modes and sandboxes are the CLIs' own, and a
new chat still defaults to Auto-review.

## Consequences

- A chat left in its default mode can no longer approve its helpers' prompts
  by itself. The operator is asked instead, which is the point and also the
  cost: more questions for a person with held leads. A mode that asks less,
  or a chat started unrestricted, is their way out.
- A Codex helper in the default mode puts its approvals to the session above
  it, where a reviewer model used to answer them.
- With nobody at the PC, a held helper's ask ends in a no after two minutes,
  and the helper goes on without what it asked for. So does one that finds the
  operator's requests full for two minutes.
- A yes to Codex's extra permissions is wider than one call, and there is no
  narrower one to give. The dialog can only say so.
- `workspace-write` keeps `.git` read-only, so a Codex helper of a held
  parent cannot commit without the operator's yes. It leaves its edits
  uncommitted for its parent, or a Claude Code helper does the work.
- An operator's yes to an unrestricted helper is a yes to what that helper
  does next, its own helpers and answers included, on the word of the held
  session above it.
- A helper started before this record has no leave noted. It keeps the mode
  its spawn named until it is deleted.
- A Codex chat narrowed with `/permissions` keeps its bit until it is started
  again: Codex's hooks name its approval, not its sandbox.
  Claude Code says its mode as the turn begins, so a first model call may
  have started by the time Luna ends a turn that has no leave.
- New modes of either CLI must be placed on one side of the bit at each
  version upgrade.
