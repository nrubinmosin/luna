### Changed

- Library Placement shows which repositories it finds inside a folder, indents
  nested folders, and lets you move repository skill settings up to a shared
  project folder in one step.
- Library Placement lists each Docker environment's folders and lets you edit
  their skill settings using that environment's accounts and folder browser.
- Widening keeps a working Codex copy until its replacement is ready and
  keeps the original listing if preparation fails. Folder skills follow
  linked Git worktrees. Guest placement stays within `~/projects`, and
  skill renames carry folder rules to attached environments.
- A listed folder that does not answer when a session starts still keeps its
  excluded skills out, and gives none until it answers. Submodules and other
  repositories inside a linked worktree follow the project's folder too.
