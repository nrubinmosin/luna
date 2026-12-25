### Added

- A held Docker request can be answered by the keyboard, as a helper's request
  can: the arrows, Page Up, Page Down, Home and End scroll it, Tab goes round
  the buttons, and Enter or Space presses the one with the ring.

### Changed

- The buttons that allow a held Docker request become available half a second
  after it comes up, and for a long one only when you have scrolled to its end.

### Fixed

- A helper's request you allowed stays up until its answer is in, so an error is
  always told. It and a Docker request to remember say so when no answer comes
  within ten seconds.
- Ctrl+N no longer replaces a Docker request that is being saved.

### Security

- What you were typing when the approval of a shared hook came up in Library no
  longer scrolls its script or lets the hook run: the keyboard works there only
  once you have pressed no key for half a second.
