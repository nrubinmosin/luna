### Fixed

- Codex chats and helpers run project hooks from their first start under
  Luna's trusted roots. A new session can pick up hook edits. A helper's
  spawn result lists untrusted project hooks.
