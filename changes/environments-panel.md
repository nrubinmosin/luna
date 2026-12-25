### Added

- Docker environments have a panel of their own, under **Menu → Environments**:
  a list with a line on how each one stands, and a page that says in one
  sentence how it is, what it holds and what you can do.
- Settings shows each environment's Claude Code and Codex versions, and checks,
  updates and rolls them back there too.
- The sidebar and Accounts lead to the page of an environment in trouble, and
  Accounts and Library start a stopped one.

### Changed

- Environments moved out of **Settings → General**. Settings keeps the folders
  Codex trusts in each and its CLI versions.
- An environment has one **Update**. It takes the place of **Update** and
  **Refresh**; **Finish the update** is what **Recover** was, and **Connect
  again** what **Attach** was.
- **Open** in New chat leads to the environment's page. New chat waits as you
  left it and is back when you close the panel, also after a look at Accounts.
- The folders and Docker networks an environment may use can be taken back
  however it stands, also after a removal broke off.
- Making an environment that failed can be tried again or taken off the list.
