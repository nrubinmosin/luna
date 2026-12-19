# ADR-0044: Only what a session's CLI says it runs holds the PC, never its processes

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

[ADR-0031](0031-one-lifecycle-record-per-session.md) made one record per
session and, beside what the CLIs say, listed each session's job every 5 s.
Any process in it that was not there before the first turn counted as work for
as long as it existed. It had to: Claude Code before 2.1.327 said nothing of
its background shells. "Unknown is active" then covered every process Luna
could not place.

So each process that is not work needed a rule of its own: the MCP servers a
CLI starts with, Codex's code-mode host, GUI programs and their trees, hidden
windows, batch hosts. On 2026-12-19 an armed shutdown waited a night on two
processes Claude Code had started for itself, its resident search server
(`rg --ant-search-server`, 16 s of CPU in 30 h). It comes up after the first
prompt, so it read as a turn's work. The next CLI release can add another.

Both CLIs now say what they run in the background. Claude Code 2.1.353's `Stop`
lists `background_tasks`, and its registry's status is `shell`, not `idle`,
while a background shell runs between turns. Codex's rollout names the shells
its turns left and their ends. Neither names a process a command detached.

Options: one more exception; counting unnamed processes only while they use CPU
or disk; or the CLIs' word alone.

## Decision

A chat holds the PC, and a power-off back, only for what its CLI says: a turn
running or held on an answer, its background shells and tasks, subagents and
crons. Luna lists no chat's processes for liveness (`activity/`). A process a
command detached (`nohup … &`, `Start-Process`) is whoever detached it's to
look after, and holds nothing.

A helper holds the PC while its turn runs or asks (`SessionLife::of_helper`).
Its CLI is gone between turns, so anything left then is detached. Its leftovers
are still listed, shown as `leftRunning`, told to its parent, ended by Stop, and
still keep its core and its job from being cleaned up under them.

A turn no source has spoken of is still `unknown`, and active. So is a chat
whose registry says busy after its `Stop`, and a helper whose last turn an
earlier core left running with no tie, until its CLI is seen gone. This replaces
what ADR-0031 says of the job as evidence and of leftovers holding the PC; the
rest of it stands.

## Consequences

- A process a CLI starts for itself can no longer hold the PC, and needs no
  exception.
- A detached build or server does not keep the PC on. An agent that wants the
  PC to wait for one runs it in the background of its CLI. The user guide says
  so.
- A background wait its CLI does name, one that never ends included, holds the
  PC until it is stopped. The power panel names it.
- The record leans on two CLIs' words. A CLI that stops reporting its background
  shells would let the PC go under them: `docs/cli-compatibility.md` records
  both signals, and a CLI upgrade checks them.
- Claude Code's registry gives no count of shells, and may have no word for a
  monitor, an MCP task or a cloud session. Such a task stands from the `Stop`
  that named it to the next, so one ended by hand holds the PC until then.
- A chat stopped on a usage limit holds nothing, even with a build of its still
  running: the limit's dialog hides the registry's word, and keeping the old
  list would hold the PC all night for tasks long over.
- A command a Codex subagent leaves running past its own turn is not counted:
  only the chat's own rollout is read for shells. Whether one outlives that turn
  has not been seen live.
