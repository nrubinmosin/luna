### Fixed

- New isolated Codex chats use the main checkout's hook approvals when
  launched from a trusted root and recheck them when the chat resumes
  in that worktree. Hooks can run in the new worktree even
  when Codex places it outside that root.
- Codex helpers explain why they skipped each project hook, including when
  a worktree is outside the trusted roots.
