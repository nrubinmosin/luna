### Added

- Library Review has **Accept all…**: one confirmation accepts every edit
  that needs no look of its own, lists each item's files as Add, Update or
  Delete, and says which items stay in Review and why. Luna saves the
  previous versions in a folder of the batch's own under `library-conflicts`
  first, accepts nothing if Review or the reach changed since the list was
  shown, and on a failure stops and names the edits it accepted.
- A write to the library that was cut short no longer costs an item its
  copies in the accounts: Luna finishes it or puts the previous version back
  before it lays anything out. If it can do neither, layout pauses, and
  Library names the item, the reason and the way out, with **Try again**.
- The main window's status bar shows **Review N** while Library edits wait
  on This PC, and Luna sends one desktop notification when they have waited
  30 seconds with Luna in the background.

### Changed

- Library Review opens inside the Library window, in place of the tabs,
  with the pending items listed beside the one being read.
