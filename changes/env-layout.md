### Changed

- New Docker environments start in /home/agent/projects. Luna keeps
  sign-ins, settings, and projects across image updates and core refreshes.
- Older Docker environments stay in Settings for removal. Create a new
  environment to use the current layout.
- Forget leaves Docker resources in place and requires confirmation that
  the affected guest has stopped.
