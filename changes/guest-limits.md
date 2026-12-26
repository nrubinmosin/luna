### Changed

- Docker environments: `docker load` sends the engine an archive that Luna
  writes from the entries it checked, with the same image IDs. Archives from
  buildx, Compose and `docker save` with Docker's containerd image store load.
  One with a legacy `repositories` file, which `docker save` writes with the
  older image store, is still refused.
- Docker environments: one environment can have up to 512 containers with
  Windows folder mounts, fewer if they have many mounts or long paths, and all
  environments together have room for three times that. Past either limit
  Docker says what to remove before Luna asks you anything. When the common
  room is used up, no environment can add such a container, while updates and
  removals go on working.

### Fixed

- Compose services built with a separate builder can load their images into a
  Docker environment at the same time.
- Updating or removing a Docker environment works when Luna's list of
  environments is full.
- Text copied from a chat in a Docker environment is refused when it contains
  the Arabic letter mark, as with the other invisible direction marks.
