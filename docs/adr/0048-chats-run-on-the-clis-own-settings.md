# ADR-0048: Start a chat with the settings a person picked, and nothing else

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Luna filled in what nobody had chosen. Where no settings file named a mode,
[ADR-0034](0034-luna-default-permission-mode.md) had it pass one of its own
to a chat. A model and an effort it read from the CLI's files went back to
the CLI as flags, so a chat no longer followed the file it came from. The
New chat dialog showed the CLIs' modes under labels of Luna's (`Ask`,
`Plan only`) and offered two values Codex does not have: `auto-review`, for
the three settings Codex's `--approve-for-me` stands for, and
`read-only-net`, for a permission profile Luna defines. A person who knows
their CLI had to learn Luna's words for it, and a new mode or model of the
CLI waited for a Luna release.

Luna is a runtime for the CLIs ([ADR-0016](0016-luna-is-a-runtime.md)). It
does not improve them.

## Decision

A chat is started with the settings the person picked for it, each under the
CLI's own key and in its own word. For all else no flag goes, at a start and
at a resume alike, and the CLI goes by what it has: its files, and for a
resumed conversation the modes it saved with it.

- The dialog shows what the files say for the account and folder, with the
  file. Where no file names a model, it names the CLI's own default, as the
  CLI says it, with the effort that model starts on. A value Luna has no
  control for is shown as the file spells it. Nothing shown is passed.
- Models come from the CLI's catalog and are passed by full id. A row in a
  form Luna does not know is left out by itself.
- Codex's `approval_policy`, `approvals_reviewer` and `sandbox_mode` are
  three settings, picked one by one. `network.enabled` goes with
  `read-only` only, by the profile Luna defines for the run, as Codex has no
  `sandbox_mode` for the pair.
- A file Luna cannot read is said to be unread. Luna passes nothing for it:
  the CLI reads that file or refuses to start on it.
- Quick chat picks nothing.

`luna_session_spawn` takes the same keys and passes on the model it is given
without checking it against a list. Luna's own words are refused with what to
pass instead.

Helpers keep one default of Luna's. A spawn that names no mode, where no file
does, gets the CLI's Auto, and a Codex config that will not read gives
`on-request` with `read-only`: [ADR-0046](0046-authority-is-one-bit.md) needs
to know which side of its bit a helper is on, and nobody is at its terminal.

This supersedes ADR-0034 for chats, and with ADR-0046 all of it.

## Consequences

- A saved chat keeps what it ran with. Its settings are carried over once, as
  the list is read (`carry_settings` in the window's `state.rs`):
  `auto-review` becomes the three settings it stood for, `read-only-net`
  becomes `read-only` with the network on, and a mode left to the CLI becomes
  none picked. A word that is no setting becomes the most guarded one. A
  chat that had Luna's default because no file named a mode keeps that
  default as a pick.
- A new chat where nothing is set runs in the CLI's own default mode instead
  of one Luna passes. For Claude Code 2.1.354 that is auto mode still, by its
  own choice. For Codex the approvals come to the person instead of a reviewer
  model.
- A new chat follows its files as they are when it starts. A resumed one with
  no mode picked comes back in the mode its CLI saved with the conversation,
  as in a terminal (`docs/cli-compatibility.md`). Luna's closed fallback no longer
  covers a chat whose Codex config does not read. Codex 0.179.0 refuses to
  start on a file that does not parse and on a value it does not know. The
  exception is a project's `.codex/config.toml` in a folder that is untrusted
  or not decided on: Codex skips it, broken or not, and runs by the account's
  config. That is Codex's behavior, and Luna accepts it.
- The bit of ADR-0046 is read from the files for a chat with no mode picked,
  as it was.
- A new value of a CLI's key is shown at once. To offer it, Luna needs a
  release. A new mode of Claude Code needs one to be shown as well: Claude
  Code drops a word that is no mode, so New chat shows the file below it.
