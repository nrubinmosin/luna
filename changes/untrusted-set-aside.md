### Fixed

- Luna leaves quarantined lock files at their existing names and logs a
  link to a one-time repair when Windows denies a data folder ACL change.
- The Windows repair backs up exposed managed CLI folders intact so Luna
  can download fresh copies under a private data root.
- Windows Setup refuses an elevated launch before it writes install files.
- An elevated Luna refuses to begin a Windows update before stopping sessions.
