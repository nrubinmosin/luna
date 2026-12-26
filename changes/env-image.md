### Changed

- The next Docker environment image carries newer tools: Node.js 26.15.1,
  pnpm 12.31.0, GitHub CLI 2.108.0, uv 0.14.0, mise 2026.12.18 and current
  Debian packages.
- In that image `gh auth login` creates a sign-in that expires, and `gh`
  renews it by itself. `gh auth login --no-expiring` keeps the old kind,
  and a sign-in you already have keeps working.
- In that image mise also asks for trust for a project that pins an `npm:`,
  `pypi:` or `pipx:` tool to a git commit, and under `CI=false`; review the
  file, then run `mise trust`. What you already trusted stays trusted.
- uv 0.14 rejects some things it used to accept, such as `uv venv --system`,
  `--native-tls` and wheels that list the same file twice. See the
  [uv 0.14.0 notes](https://github.com/astral-sh/uv/releases/tag/0.14.0).
