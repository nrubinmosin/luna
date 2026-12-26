### Fixed

- **Stop**, **Update** and **Remove** of a Docker environment work while an
  `ssh-agent` is left running in it. It ends with the container, and so do the
  keys loaded in it. An environment made or last updated with 0.32.0 or earlier
  needs one more update without the agent: end it there with
  `pkill -x ssh-agent`, or stop the container in Docker Desktop first, which
  ends everything that runs in it.
- A program that holds a Docker environment and that Luna cannot look into is
  named in the refusal, instead of the advice to close chats that are not open.
  The environment's own log says why each stop was refused.
- A program in a Docker environment whose first thread has ended while others
  still work is no longer taken for ended, and holds **Stop** and **Update**
  like any other.
