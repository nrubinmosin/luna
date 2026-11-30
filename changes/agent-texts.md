### Added

- A send to a Claude Code helper that is inside a tool call (a long command,
  a subagent) says so in its result, `behindTool`: which tool, since when it
  has run, and that a send with `interrupt: true` asks to stop the turn instead.
- The user guide says how to go on with a chat on another account by hand, and
  what stays behind: its helpers on the old account, its scratchpad where it was.

### Changed

- The spawn tool and the agents' guide say that `constraints` bind a helper and
  everything under it for good, so they are for invariants; a ban for one task
  goes in the prompt.
- The agents' guide names `LUNA_SESSION_ID` as the session id for a project's
  scripts on both CLIs; the CLIs' own session variables are not Luna's to promise.
