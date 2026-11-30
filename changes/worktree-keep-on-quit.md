### Fixed

- Quitting Luna, updating it or restarting its core no longer removes a Claude
  Code chat's worktree and the worktrees nested in it: Luna ends Claude Code
  with a signal that runs its exit hooks and keeps the worktree, and the chat
  resumes in it at the next start. This holds from the next update on: the
  update from 0.23.0 or earlier is run by the old Luna, which quits Claude
  Code the old way. Before it, give each worktree chat's worktree a change
  git sees (a new file at its root that git does not ignore, a changed file or
  a commit): Claude Code then asks, and the old Luna keeps the worktree.
- Deleting a running Claude Code chat whose worktree is clean lets Claude Code
  finish removing it instead of killing it halfway after 10 seconds. The
  dialog closes at once, a notice says whose worktree is being removed, and
  Luna waits for it before quitting; an update waits until it is done. A chat
  deleted while not running keeps its worktree.
