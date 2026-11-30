### Fixed

- A lead hears of a helper's answer while its own background subagent runs
  shells or monitors of its own. Before, the end of one of those kept the
  lead from its notices until its next turn ended, which could be hours.
- A notice that says a helper's job is running names only the processes still
  running as it goes in, not ones that exited moments before.
