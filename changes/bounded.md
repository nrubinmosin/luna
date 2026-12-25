### Changed

- Luna removes the replaced, rejected and superseded Library versions it keeps in
  `library-conflicts`, `Review batch` folders among them, 30 days after the edit was
  decided, and names each in luna.log. Those already there have 30 days from the
  update. Days without Luna running may not count. An edit still waiting in Review keeps what it needs.
- Updating a Docker environment removes the image it was made of before, unless
  another environment or container may still need it. Luna looks at a kept one again
  every few hours.

### Fixed

- What Luna remembers of a chat, helper, environment or window that is gone goes
  with it, so a core left running for weeks does not grow. Removing or forgetting
  an environment also deletes the unsaved Library and account settings text kept
  for it.
- A helper stopped mid-turn is deleted after 72 hours idle, across restarts of
  Luna, where it used to stay until someone deleted it. A send goes on with it as
  before, and one spawned with `autoDelete: false` still stays.
- Of the Linux cores downloaded for Docker environments, only the current version's
  stays on disk. Instruction folders a crash left behind are removed.
