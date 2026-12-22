### Added

- Ctrl+G in a chat on This PC opens the prompt in the editor from Settings,
  or in Notepad on Windows if none is set. Codex could not do this before.
  An editor that does not wait by itself needs its flag for it, as in
  `code --wait`.

### Changed

- New chat shows model, effort and modes as the CLI's own settings files have
  them, under the CLI's names (`permissions.defaultMode`, `approval_policy`,
  `approvals_reviewer`, `sandbox_mode`), with the file or **not set**. Luna
  passes only what you pick. A new chat where no file sets a mode now runs in
  the CLI's own default instead of one Luna passes.
- A model you pick is passed by its full id, so the chat stays on that version.
  To follow a family, set its alias in Claude Code's settings.
- Codex's approvals reviewer and its sandbox are picked separately.
  `auto-review` and `read-only-net`, which were Luna's words, are gone. Chats
  saved with them run as before. An agent that passes them is told what to
  pass instead: `approvalsReviewer` and `networkEnabled` are new in
  `luna_session_spawn`.
- A Codex helper that names a model and no effort keeps the effort its config
  sets, instead of the model's own default.
- **Retry with danger-full-access** says which approval goes with it.
- Luna no longer checks a helper's model against a list before it starts: its
  CLI answers for it.
- `luna_account_get` lists models by full id, and gives null for a setting no
  file sets.

### Fixed

- One model in a form Luna does not know no longer hides the CLI's whole
  model list.
- Claude Code ignores `auto` and `bypassPermissions` in a project's own
  settings. New chat, `luna_account_get` and helpers now do too.
- The model and effort of managed settings are shown, for Claude Code its
  drop-ins included.
