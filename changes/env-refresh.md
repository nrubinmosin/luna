### Fixed

- After Luna updates, a Docker environment whose core needs a Refresh now shows
  the Refresh or Update button by itself, without reopening Settings.
- Update, Refresh and Recover on a Docker environment wait up to 30 seconds
  for another operation on it instead of failing at once.
- Update, Refresh and Recover no longer show red errors for the connection
  they break on purpose. The environment says Updating, Refreshing or
  Recovering, then Connecting for up to a minute, and shows a real problem
  after that or when the operation fails.
