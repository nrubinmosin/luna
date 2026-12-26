### Fixed

- A helper whose CLI keeps failing to start no longer piles up text without
  end. Once 16 MB wait for it, what never reached it included, a send is
  refused and says how to make room.
- Luna no longer saves a chat list too large for it to load again. The last
  good list stays, and the window says why the new one is not saved.
- Reading the conversation of a session that has run for months no longer takes
  memory by its length. A long answer still arrives whole, in a file. If one
  record of a conversation is too long to read (over 64 MB), the answer says so.
- A chat that has ended no longer keeps its process and job handles open for as
  long as its pane stays.
- Starts that fail, and account folders on a drive that has stopped answering,
  no longer leave something behind in the core each time.
- On Linux and macOS, a core that ends while the window stays open no longer
  leaves a dead process entry until the window closes.
- A Codex chat that moves between many conversations (`/new`, `/resume`) keeps
  only a count for each one it left.
- With several Codex chats open on one account, Luna looks through that account's
  recent conversations once for all of them, not once for each.
- The copies of answers Luna puts in files for its sessions no longer take more
  and more disk within a week. Past 1 GB together the oldest are emptied, with a
  line in each that says where to read the answer. Text that is nowhere else is
  never removed for room.
- If Claude Code sends a line too long to read, the turn still ends, but what
  was sent to the helper meanwhile goes back to its senders or on to its next
  turn.
- Text a deleted session sent to a helper is kept in a file also when it turns
  out later that the helper never got it.
- A lead whose queue is full still gets Luna's notices about its helpers.
- Reading a long Codex conversation in parts no longer shows an answer twice or
  loses its mark as the final one.
- One account folder on a drive that does not answer no longer keeps chats on
  other accounts waiting.
