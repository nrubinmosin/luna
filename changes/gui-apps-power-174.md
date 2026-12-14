### Fixed

- On Windows, desktop apps started by a chat or helper and their child
  processes no longer keep the PC awake or delay shutdown once work ends.
  Arming `luna_power_set` reports current blockers, including the caller's
  background work.
