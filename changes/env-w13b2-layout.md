### Security

- Docker environments keep project files on a separate volume so work
  binds cannot reach Luna's account data. Recreate an older environment
  in Settings to keep projects, home and signed-in accounts. The old
  volume and chat list remain archived until you remove them.

### Changed

- Attached Compose can stream service output and return the selected
  service's exit code through the filtered Docker socket.
- Resume Recreate from a verified archive after removing a failed
  replacement, even after a build change. Check volume users and verify
  the copy, including folder modification times, before releasing the
  archive. Changes to temporary sockets no longer repeat the question.
- Review Docker requests in Luna for up to ten minutes, even if a command
  exits. Late approval allows one identical retry even if the client
  reorders JSON keys or query parameters. Docker reports the
  reason for refusals. Layout 2 installs no Docker guard hooks in either
  CLI. Classic builds and validated image uploads skip approval.
