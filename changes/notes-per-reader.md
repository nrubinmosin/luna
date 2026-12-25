### Changed

- What Luna writes to a file for a session (a long message, a helper's answer,
  what a tool's answer has no room for) is in a folder of that session's own.
  Luna lets a Claude Code session read that folder without a prompt; any other
  file is up to the session's permission mode. A conversation begun before this
  change can also still open the files written until then, whoever they were
  for, until each is removed a week after it was written.
- Reading another session's messages gives the words of a long message it was
  sent, not the path of the file they are in.

### Fixed

- The rules Luna gives Claude Code for its own folders also hold where the data
  folder is reached through a link or has `*`, `[` or `]` in its path.
