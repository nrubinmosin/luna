### Changed

- Luna no longer waits for its log file: typing, the window and quitting go on
  while the drive or another Luna process holds the log up. While the log
  answers, lines written just before a crash or a quit still get there. Lines
  still waiting for a log that does not answer are lost if Luna is ended, and if
  there are more than Luna can hold, the log says how many are missing. A very
  long line is cut.

### Fixed

- The log's warning that the event loop has not answered is now only about the
  window, and only when the window really did not answer. A delay of Luna's own
  check gets a line of its own, and time the PC spent asleep is not counted.
- Quitting Luna waits about two seconds at most for a drive that does not answer
  to take its run record and the log's last lines.
- After a log line that was cut short, by a full disk for one, the next line
  starts on a line of its own.
- Typing into a chat no longer pauses while Luna reads the account folders to
  pass on their usage.
