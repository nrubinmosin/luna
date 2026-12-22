### Changed

- Fresh Windows installs default to `%LOCALAPPDATA%\Luna`. Updates and
  reinstalls can recover the previous folder from the uninstall entry or
  the old default when the main record is missing or points to a deleted
  folder.
- Windows Setup checks for an occupied folder on the directory page so
  you can choose a different folder before installing. Silent Setup
  reports folder refusals to the caller's console when available.
