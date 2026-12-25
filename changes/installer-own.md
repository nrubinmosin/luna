### Changed

- On Windows, a copy of Luna that is not the installed one no longer updates
  the installed one: it says which folder that is in, before it downloads or
  stops anything.
- On Windows the uninstaller refuses to run as administrator, unless the
  account has no other rights (UAC off) and installed that Luna itself, and
  names what it leaves in place. Its box now says what it deletes, old web view
  data, and that chats, settings and logs stay.
- An update on Windows whose setup stops part way starts Luna again.
- Where Luna's folder has become a link or junction, the uninstaller removes
  nothing and says in which folder to run it.

### Fixed

- Uninstalling Luna on Windows no longer touches another copy: its sessions,
  its data in `%LOCALAPPDATA%\rm-luna`, its entry in Installed apps and the
  folder its next update goes to all stay. Where the uninstaller cannot tell
  whose that data is, it leaves it and says so. A copy of 0.31 or earlier that
  shares that data folder is not recognized: update and start it first.
- Setup reinstalls over the data an earlier uninstall kept, where it was,
  rather than refuse the folder or start empty in another one, also with the
  uninstaller's box ticked and after Luna moved to another folder. It also
  repairs an install whose uninstaller is missing.
- Neither the setup nor the uninstaller follows a junction inside Luna's folder:
  deleting and setting permissions stay within it. A file Setup cannot make
  private is named, and nothing is installed over it.
