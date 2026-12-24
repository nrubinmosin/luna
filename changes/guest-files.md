### Added

- File paths in Docker chats are links now, as in chats on This PC: hold
  **Ctrl** (**Cmd** on macOS) and click one to read the file in Luna, with
  line numbers, rendered Markdown, Find and Reload. The file is read inside
  the environment.

### Fixed

- A file open in the viewer can be reloaded after Luna's core restarts, and
  the viewer says that it no longer sees later changes. A reload that fails
  keeps the text and says why.
