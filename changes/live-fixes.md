### Added

- When a helper needs your approval, or a chat asks to change Luna's settings,
  you can answer by the keyboard: the arrows, Page Up, Page Down, Home and End
  scroll the request, Tab goes round the buttons, and Enter or Space presses the
  one with the ring. These keys work once you have pressed none for half a second,
  so what you were typing for a chat when the request came up allows nothing.

### Fixed

- The log no longer reports a slow key when a dialog lay over the chat or
  Luna's window was not in front.
- On Windows, a slow key's record in the log says how long Enter, an arrow or a
  shortcut waited for a busy window (`window_queue_ms`), which it left out.

### Security

- In a folder that others on the PC can write to, the folders Luna makes for its
  Library, the CLIs it downloads and its notes for sessions are private from the
  moment they are made. They were so only from the next start of Luna's core.
