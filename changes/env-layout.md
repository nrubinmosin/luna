### Changed

- New Docker environments start in /home/agent/projects. Luna keeps
  sign-ins, settings, and projects across image updates and core refreshes.
- Older Docker environments stay in Settings for removal. Create a new
  environment to use the current layout.
- Forget leaves Docker resources in place. On the original engine, Luna
  confirms the guest is stopped or absent before clearing its registration.
