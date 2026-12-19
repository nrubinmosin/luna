### Changed

- Only what a chat's CLI itself reports keeps the PC awake and an armed
  shutdown waiting: a turn, a background command, a subagent or a scheduled
  `/loop`. A process a command detached, such as `nohup npm run dev &`, no
  longer does, and neither does what a background helper's turns left behind.

### Fixed

- An armed shutdown no longer waits forever on a process Claude Code starts
  for its own use, such as its search server.
