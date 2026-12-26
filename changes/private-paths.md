### Fixed

- A line of a proposed Library change, a name or a reason in Review, and a
  request to change settings no longer hide characters that look like empty
  space: they are spelled out, as in the approval dialogs, which now catch a
  few more characters that draw nothing.
- Hebrew, Arabic and other right-to-left letters are spelled out in what you
  allow, such as a command, a path or a hook's script, so that they stand in
  the order they have there. A line break there shows as `\u{a}`, and text that
  only spells a hidden character can no longer pass for one. In a hook's script
  a tab after a line's first word shows as `\u{9}` rather than as spaces.

### Security

- What you or a session wrote stays out of `luna.log` in more places: the
  constraints a helper you took over was given, the prompt of a helper that
  could not be started, what a background subagent was for, what a session
  searched its runs for, and the command or the question a refused answer was
  about. The log gives a number or the name of a private file instead. A chat or
  helper whose name was made from a prompt or a chat's first words is there by
  its id alone, and a call with arguments that do not fit without their values.
- When a helper's turn fails, `luna.log` says what kind of failure it was, the
  exit code and Luna's own words. The CLI's own text is no longer in the log but
  in the helper's record, which the chat above it can read. The line for a
  session that waited on that helper says as little.
- `luna.log` files from before this update keep what they had. Read them before
  you share them, or delete them; Luna starts new ones.
- Making the data folder private on Windows works on each file and folder
  itself, follows no link and stays in that folder. The check at each start also
  finds files whose inherited permissions let others in, and sets them right:
  the first start after the update can take a little longer. The test whether
  Luna can write beside its exe uses a new file every time. A second Luna core
  that finds one running no longer looks through the folder first, where it
  could get in the way of a CLI update.
