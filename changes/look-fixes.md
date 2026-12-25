### Changed

- **Copy now** in Accounts asks first: it names the accounts that lose their
  settings and the one whose settings they get, what goes with them and what
  each account keeps, and says that it cannot be undone. The page said that a
  Codex account keeps its own hooks; those in `config.toml` are replaced.
- **Remove** of a project folder in Library asks when the folder has choices,
  and says how many skills lose theirs.
- **Start with the defaults**, offered when Luna's settings file is gone, asks
  first and says that every account is open to agents then. It stands beside
  **Try again**.
- **Delete** of a chat is red, as the other deletions are.
- When the Library waits for a yes before it takes copies out or replaces them,
  it says which skills and instructions, and in which accounts.
- Library Review shows the change itself first: the files an edit touches, then
  each change of a file by itself, with the lines around it. Sizes and SHA-256 appear only for a file with no
  text to show, or not in UTF-8. Review says in plain words where an edit was
  made, who made it and who asks for what, and why **Accept** or **Reject** is
  dim.
- Accounts and Library say "copy" where they still said "sync", and every hook
  event of both CLIs has plain words beside its name.
- Where Luna says that a file of This PC has to be corrected, a button opens
  that file.

### Fixed

- The page of a hook said "Runs nowhere now" of one whose earlier version still
  ran somewhere. It now says first what still runs, and where, also in an account
  that is not here now or by an entry changed by hand.
- **Copy now** in an environment took the Library's hooks out of the accounts
  that got the settings, and copied those of the source. Each account keeps its
  own there too, as on This PC.
- In Library Review a file's name with a long gap in it could look like a line of
  Luna's.
- When an environment waits for a yes before it takes copies out, Review names
  the account of each and leaves out copies that stay.
- The status bar counts every question, as the list of chats does. It left out
  the questions of chats counted as waiting.
- Examples in empty fields looked like typed values; they are dim now. The tick
  in Accounts' paste review is a checkbox like the others.
