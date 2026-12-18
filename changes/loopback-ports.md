### Changed

- Docker workloads in an environment publish to host loopback by default.
  Luna asks before publishing on another host address. Reach published
  services from the environment at `host.docker.internal:<port>`.
