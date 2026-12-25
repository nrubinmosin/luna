### Fixed

- New chat goes by Claude Code's own rule for whether a folder is trusted: it
  names the folder above, or the main checkout of a worktree, that Claude Code
  trusts it through, where it offered to trust the folder again. Where Luna
  cannot be sure, it says so rather than that Claude Code will ask.
- **Trust it on** an account works for a folder reached through a junction or a
  symlink, or on a drive written with a small letter: Claude Code asked all the
  same.
- Luna no longer changes the last digit of some numbers in `.claude.json` when
  it writes a setting there.
