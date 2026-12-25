### Fixed

- After Library, Settings, Accounts or a chat's properties closes, the keyboard
  goes back to the terminal it was in: Ctrl+N, Ctrl+- and the other keys work at
  once, with no click on a pane first. A dialog closed over a panel gives the
  keyboard back to the panel.
- A chat's state has the same color in the chat list, the status bar, a pane's
  title bar and a chat's properties: green working, yellow waiting for you, aqua
  background, a hollow ring idle.
- The model, effort, account, context and helper counts in a pane's title bar are
  cut short only when the bar has no room for them.
- A chat whose CLI starts by asking you something, such as Codex's review of hooks,
  either CLI's folder trust, a sign-in or Claude Code's report of a broken settings
  file, is shown as waiting for you, not as working. A Codex chat ready for its
  first prompt is shown as idle.
- A message an agent sends to a chat whose CLI starts by asking you something is
  held until you have answered, and no longer typed into the question. The same
  goes for Luna's notices.
- A message to a Claude Code chat that had an editor open no longer waits for good
  when the chat's empty prompt shows a hint Luna did not know, such as "Once
  fixed, send a message".
