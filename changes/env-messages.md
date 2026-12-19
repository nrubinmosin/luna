### Fixed

- When an environment runs another version of Luna's core, its row in Settings
  names the button that replaces it, **Update** or **Refresh**. It used to
  ask for Refresh even when only Update was there.
- In an environment, `docker run` with a named volume that does not exist yet
  says so and how to create it. Docker used to report a missing image.
