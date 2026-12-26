### Changed

- A container that a chat starts in a Docker environment keeps the last 3 files
  of 10 MB of its output. Older lines of `docker logs` are gone after about
  30 MB; before, a log could grow without a limit. A container or a Compose file
  can ask for less with `max-size` and `max-file` of the `json-file` driver. A
  larger limit is lowered to this one, and Docker prints a warning that says so.
  A refused log setting now names the ones that are allowed. Existing containers
  keep their settings until you create them again.
- `docker version` in a Docker environment shows the engine's version, API and
  platform, and no other details of the Docker on This PC.

### Fixed

- Docker environments forget networks, volumes and image tags that you removed
  outside them, for example in Docker Desktop. Before, tags removed that way
  counted toward an environment's limit of 4,096 for good, and at the limit it
  could make no new ones.
