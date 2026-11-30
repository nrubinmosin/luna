### Fixed

- Quitting Luna, updating it or restarting its core no longer removes a Claude
  Code chat's worktree and the worktrees nested in it: Luna ends Claude Code
  with a signal that runs its exit hooks and keeps the worktree, and the chat
  resumes in it at the next start.
- Deleting a Claude Code chat that runs in a clean worktree lets Claude Code
  finish removing it instead of killing it halfway after 10 seconds.
