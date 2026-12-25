### Fixed

- An agent gets every answer of Luna's tools whole. Codex cut a long one in the
  middle, so a helper's report could lose a part of itself unnoticed. Now none
  is longer than both CLIs take, and one that would be says how much is left
  and how to read on, or names a file with all of it. That goes for a Library
  text over 60,000 bytes too, which an agent could not read before.
