### Fixed

- A chat no longer stays blank after you switch back to its board or its pane
  is attached again, in a Docker environment above all, and on macOS and
  Linux too. Luna now waits until the CLI has seen the new size before it
  sets the old one back, also for a pane that was attached before it was
  first drawn. If no full repaint comes, `luna.log` says so.
