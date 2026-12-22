### Changed

- Luna passes an effort only when you chose one, or when a settings file or the
  catalog names one for the model. For a Claude model named by an alias such as
  `opus` it passes none unless you chose one. Otherwise Claude Code and Codex
  pick their own. Before, chats and helpers got `high`.
- An effort you or a helper's spawn chose is passed as given, and the CLI says
  whether it takes it. Before, Luna refused or changed one its list did not have.

### Fixed

- After a Claude Code update, Luna asks again which models an account has, and
  a chat or a helper on a name such as `opus` no longer runs at the effort saved
  for the model the name stood for before the update.
