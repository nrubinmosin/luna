### Added

- Each Docker environment has a host-read folder list in Settings. Read-only
  binds within granted Windows folders skip approval. You can remember
  eligible read-only requests directly in the approval dialog.

### Security

- Luna resolves Windows host bind paths before approval and blocks mounts
  that expose the user profile, Luna's data directory or CLI account folders.
