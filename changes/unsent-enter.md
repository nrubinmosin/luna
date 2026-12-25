### Fixed

- A message an agent sends to a chat whose CLI has only just come up, or a notice
  from Luna, no longer stays unsent in the prompt when the CLI misses the Enter
  after it: Luna presses it again, as it does for any idle chat.
- Luna presses Enter a second time only while its own message still stands in the
  prompt, never into a dialog or a draft that came up meanwhile.
- An agent whose message a chat took without a turn being seen to begin is told so
  (`taken`), and has no reason to send it twice.
