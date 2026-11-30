### Fixed

- A lead hears of a helper's answer while its own background subagent runs
  shells or monitors of its own. Before, the end of one of those kept the
  lead from its notices until its next turn ended, which could be hours.
- A notice that says a helper's job is running names what that job holds
  when the notice goes onto a lead's input or into a chat, including a notice
  that waited for its lead's turn to end, rather than what was read when the
  notice was put together. A job that cannot be listed then is said to run,
  with no names.
