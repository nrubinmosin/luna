### Changed

- **Stop**, **Update** and **Remove** of a Docker environment say that an open
  chat keeps them from working even when it is idle, and how to end it.
- Where an environment runs another version of Luna, so that this window cannot
  open its chats to end them, Luna says to stop its container in Docker Desktop
  before the update.

### Fixed

- **Start** works on an environment that was stopped in Docker Desktop, instead
  of saying that the environment changed. This holds wherever Start is offered.
- An environment's update that is undone no longer ends half recorded because
  Luna or another program was reading the list of environments at that moment.
- **Finish the update** works on an environment that refused to stop for the
  update and still runs.
- The message of a failed environment update no longer has a doubled period.
