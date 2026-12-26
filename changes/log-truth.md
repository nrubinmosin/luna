### Fixed

- An account whose usage Anthropic or OpenAI refuses to report (a 403) is no
  longer asked again and again, and its last figures are no longer shown as
  current: the status bar, New chat and Accounts say they are old and that the
  request was refused, and agents are told so too. **Refresh** still asks at
  once, and so does Luna after a new sign-in.
- The log's warnings and errors are kept for what needs a look: refusals you
  were already shown, an agent's own mistakes and expected events are
  information or gone, and several lines that only repeated are no longer
  written.
