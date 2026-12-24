### Fixed

- In a Codex chat in a Docker environment, Ctrl+C after selecting with the
  mouse copies the selection to your clipboard, as it does in Claude Code.
- In a Claude Code or Codex chat in a Docker environment, moving the pointer
  between selecting and Ctrl+C no longer stops the copy.
- Ctrl+Shift+C and Ctrl+Insert clear the selection they copied, as Ctrl+C
  does, so that the next Ctrl+C goes to the CLI.
- Session Properties shows the Copy on select a chat was started with.
