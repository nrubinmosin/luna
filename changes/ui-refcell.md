### Fixed

- Showing a desktop notification no longer lets the window's own paints,
  hover checks and input run in the middle of it. They hit the window busy
  and were dropped (a missed frame, a hit test that fell back, a lost
  click or key), which the log showed as "RefCell already borrowed" errors.
