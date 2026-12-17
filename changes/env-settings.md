### Added

- Settings shows Codex trusted folders for This PC and each Docker environment.
  New environments trust `~/projects` by default.
- Running environments can open a terminal as `agent` on Windows.

### Changed

- Stop and Remove continue after Settings closes. The row shows progress
  and any failure, which also sends a notice.
- The sidebar's working dot stays still.

### Fixed

- Settings retries a failed environment status check and shows why actions
  are unavailable.
