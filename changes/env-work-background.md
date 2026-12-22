### Changed

- Settings stays usable during Docker environment work. Reopen the window to
  see a create or update that the core still owns.
- First-time environment downloads show their phase, allow cancellation, and
  have up to an hour to finish.

### Fixed

- Environments show progress during checks and a short startup grace.
  Persistent Docker startup failures show the probe error or recovery guidance.
- Successful host-read folder changes and network revocations no longer
  show an error in Settings.
- Host-read grants explain what containers can mount and why protected
  Windows folders are refused.
