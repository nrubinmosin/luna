### Added

- Skills and role-specific instructions support reaches such as
  `["all", "!claude/home"]` to cover every account except one.
- An older Luna treats selectors starting with `!` as matching nothing.

### Fixed

- Luna pauses library layout when the configured path points to a different
  folder and waits for confirmation before replacing or removing copies.
- While a replacement waits for confirmation, sessions use bundled role
  texts and keep hiding installed skills according to their role.
- Invalid account instructions reaches preserve the affected copies until
  repaired. Each reach can be repaired separately.

### Removed

- Listed library folders now control skills on both CLIs. Library instructions
  apply by account and role. Luna logs old folder choices on first load in each
  process and drops them on the next successful settings save.
