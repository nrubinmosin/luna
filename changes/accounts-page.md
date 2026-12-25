### Added

- An account's page in Accounts lists the folders where a Claude Code account
  works without asking, and takes one back with **Remove**. It says where Claude
  Code still trusts a folder through another one.
- An account's page lists its hooks, and **Add…** opens the form of a new one.
- Accounts shows the accounts of This PC and of every Docker environment at
  once, each with a line on how it stands.

### Changed

- Accounts is a list and a page for each account, in place of one long page of
  cards. The page starts with a sentence on how the account stands and the
  button that state calls for.
- **Add account…** asks for the CLI, the place and the name in a window of its
  own and shows which folder Luna makes.
- Where things went: **Agents may spawn sessions on this account** is **Helpers
  and leads may use it**, and **Clear block** is **Let them use the name**, under
  **Names without an account**. **Edit settings** is **Edit…**, **Paste from...**
  is **Copy from another account**, **Sync now** is **Copy now** and **Copy on
  every start** is **Copy at every start**. **Change...** and **Default** of the
  accounts folder are in **Accounts folder** in the title bar, and both ask
  first.
- When a rename concerns Library rules or the switch for helpers, the answers
  are **Give them to the new name** and **Leave them with the old one**.

### Fixed

- Deleting the account whose settings the others copy clears that choice: a new
  account of the same name would have been copied over them. In a Docker
  environment the choice now follows a rename, as on This PC.
- When the accounts folder cannot be opened, Accounts says so, with **Try
  again**, where it kept reading.
- While Luna's settings cannot be read, Accounts and a chat waiting to start
  give that as the reason, where they waited for the list of accounts.
