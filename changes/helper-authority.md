### Security

- A session that does not run unrestricted can no longer give a helper more
  than it has. Starting a helper in `bypassPermissions`, or in the Codex
  sandbox `danger-full-access`, and allowing a helper's permission prompt now
  need a session that runs that way itself, or your yes. This holds at every
  level, and also when the mode comes from the account's or project's
  settings, or when Luna cannot read them. Denying a prompt needs nobody.
- An unrestricted helper is checked again at each turn. If the session above
  it no longer runs unrestricted, it goes on in its CLI's Auto. After a
  restart of Luna's core it does so only until its chat has come back
  unrestricted, and then has its own mode again. If its CLI says it runs
  unrestricted without that leave, its turn is ended with the reason.

### Added

- Luna asks you about such a request by itself, as soon as no session above
  the helper can answer it. A dialog shows all that your yes covers and how
  long it holds, who asks and for which helper, with **Deny**, a button to
  allow and the time left. It comes up over a popover; over a dialog you are
  working in, a line says that it waits. A desktop notification comes with it,
  for This PC also while Luna's window is closed. After two minutes without an answer the request is denied, and the
  session that asked is told why.

### Changed

- Codex helpers started without a mode, where no setting names one, run in
  `on-request` with `workspace-write`, and their approvals go to the session
  above them. They used to run in Auto-review. New chats still do.
- Buttons that cannot be pressed are gray in both themes, whatever they are
  for, with a label that can be read. The main ones used to stay blue.
