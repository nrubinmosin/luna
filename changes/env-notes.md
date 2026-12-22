### Fixed

- Environment chats, quick chats, helpers, and terminals expose the
  environment ID through `LUNA_DOCKER_ENVIRONMENT_ID`.
- Docker bind refusals identify the requested source and explain how to put
  temporary bind sources under projects.
- Docker chats paste short, readable paths for files and images copied into
  their environment.
- Short attachment paths use the original upload directory and file identities
  for publication, and cleanup survives guest device renumbering.
- Environment attachment copies expire after five days in both storage layouts.
- Interrupted attachment removal resumes on sweep, and damaged records no longer block pastes.
