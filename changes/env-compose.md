### Fixed

- Docker Compose works in environments again. Containers on a project's own
  networks start, Compose's current version can create them, and a project
  with many volumes no longer fails with "proxy busy".
- In an environment, `docker run` with a network that does not exist says so.
  Docker used to report a missing image.
