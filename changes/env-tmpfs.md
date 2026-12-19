### Added

- Containers started in a Docker environment can keep folders in memory with
  `--tmpfs`, Compose's `tmpfs:` or `--mount type=tmpfs`.
- `docker run -v <name>:/path` in a Docker environment creates the named
  volume if it does not exist, as Docker does elsewhere.

### Fixed

- The message about a container setting refused in a Docker environment no
  longer names `LogConfig` beside the real one.
