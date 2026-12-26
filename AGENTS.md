# Working in this repo

Rules for anyone (person or agent) changing Luna.

## Nothing private
- This repository and everything on its GitHub is public for good: files,
  pictures, commit messages, branch names, issues, pull requests, comments,
  release notes. Nothing real of a person goes there: no name of an account,
  project, chat, environment, computer or person, no email address or profile
  path, no transcript, log or screenshot of a Luna in use. The PC you run on is
  full of them: do not take an example from it.
- Examples, demo scenes, fixtures and mockups use invented names. A CLI is
  recorded on a throwaway account and folder, or the recording is cleaned
  before it is committed.
- Every review reads the diff and looks at its pictures for this.
- `scripts/check-private.sh` runs in the git hooks, before your `gh` commands
  and in CI. It finds only what it has a pattern for, and nothing in a picture.
  Refused for a name: use an invented one. Refused for text it cannot read:
  write the text to a file in one call, and post it in the next with
  `--body-file`. Never go around it.
- Found something already published? Tell the owner at once; do not quietly edit
  it away. Public on purpose: the owner's GitHub login, git's author field, the
  repository's address. The rest is in CONTRIBUTING.md, "Nothing private".

## Plan first
- An agent changes nothing before the plan is agreed. First it lays out what it
  found and what it would do — which files, what changes, what it leaves alone
  and why — and only once the operator has agreed does it make the changes. A
  finding met along the way that calls for more than the agreed plan goes back
  to the operator as a new plan, not straight into the code.
- What a script or a tool can do, the agent does; the operator is asked for
  decisions, not for hands.

## Where things go
- The repo holds only what is in use. No scratch files, experiments or one-off
  scripts get committed; delete what a change made obsolete (icons, CSS,
  commands, assets) in the same change.
- Never create folders next to the repo or elsewhere on disk for testing
  (no `E:\Projects\Personal\luna-test` and the like). Temporary files go in
  your scratchpad or in `test-build/`.

## Where Luna keeps things
- Luna is to live on one drive: whatever it keeps of its own — settings,
  state, logs, downloads, caches — goes in its data folder, `paths::data_dir`,
  which is the exe's folder wherever that is writable (never for a macOS
  release, where the exe sits in an app bundle an update replaces whole; the
  test build stays beside its exe everywhere). Nothing goes under the
  user's profile, `%LOCALAPPDATA%` or the system's temp unless the OS or a
  dependency leaves no clean way around it; say why in a comment where it
  happens. The CLIs' own account folders are theirs, not Luna's.

## Building and testing
- Rust builds run in Docker, on the version pinned in
  `src-tauri/rust-toolchain.toml`; the experimental macOS build runs on
  GitHub's macOS runner (`gpui.yml`) on the same pin.
  The scripts take PowerShell 7.4+ (pwsh).
- **The gate a change passes is `ci.yml` on GitHub.** It runs on each branch
  push (formatting, lints, the Linux and Windows builds and unit tests,
  the PowerShell checks and the commit-message check). An agent commits with a
  proper message, pushes its own `slice/*` and `iteration/*` branches
  (`git push -u origin <branch>`; never `--force` onto a shared branch), and
  reads the result with `./scripts/ci-wait.ps1` (or `gh run list` /
  `gh run view`); it never reruns or cancels a run. It never pushes to master,
  which changes only through a PR merged on the operator's yes.
- A single change goes as one slice, one PR, squash-merged: the PR's title
  and description become its one commit on master, so they follow the
  commit rules (CONTRIBUTING.md, "Pull requests"). A wave of several slices
  lands through an `iteration/<name>` branch instead: each slice is squashed
  into it, and it gets one PR into master, merged with a merge commit, as a
  `release/*` PR is (docs/development.md, "Waves of slices").
- The local scripts below are for the test build, the live tests and the
  narrowest check needed while editing (one test, one lint, one crate
  build), not a full local gate before every commit: every Docker build on
  this PC holds one machine-wide lock, so a full gate here makes every other
  agent's build wait, and CI does the same work in parallel.
- One exception: a change to Windows-specific code (paths and file identity,
  junctions and links, ACLs, file locking and renames, the installer) runs
  its touched tests on Windows (`./scripts/windows-tests.ps1 -Build -Run`,
  narrowed to them) before the commit is pushed. Linux CI does not run that
  code, and a Windows failure found only in CI costs a full extra round.
- The scripts' builds take half of Docker's processors on a PC, all on GitHub's
  runners; `LUNA_BUILD_CPUS` sets another number, or `none`.
- Run `docker` from pwsh, not from Git Bash (the shell of Claude Code's Bash
  tool on Windows). There MSYS rewrites a bind mount like
  `-v /e/Projects/x:/app` into `E:\Projects\x;C:\<Git's folder>\app`, and
  Docker makes an empty folder `E:\Projects\x;C` beside the project, which
  then turns up as a project folder. If it has to be Git Bash, put
  `MSYS_NO_PATHCONV=1` before the command and give the host path with its
  drive letter (`-v E:/Projects/x:/app`).
- The scripts:
  - `./scripts/ci-wait.ps1` — waits for CI on GitHub for a commit (HEAD of
    this branch by default) and prints how it ended: the failed jobs, their
    steps and the tail of their logs. It stops at the first failed job, with
    the jobs still running listed, without waiting out the run (`-WaitAll`
    waits for all of it; a job canceled while the run goes on counts as a
    failure once seen twice in a row). It polls every 60 s (`-PollSeconds`),
    gives up after 120 min (`-TimeoutMinutes`) and waits out a GitHub rate
    limit. Exits 0 on success, 1 on a failed run, 2 on timeout,
    3 when `gh` is missing or not logged in, the commit, branch or repository
    cannot be worked out, or `gh` fails five times in a row.
  - `./scripts/fmt.ps1` — rustfmt of the pinned toolchain over the workspace,
    writing to the tree, without the build lock (the gate only checks).
  - `./scripts/gate.ps1` — the steps CI runs, locally: formatting, lints,
    PowerShell checks and Linux unit tests (`-Windows`
    adds CI's Windows clippy and release-flavor check). `-Group` narrows it
    to one job's steps, or several (`-Group scripts,rust`).
  - `./scripts/windows-tests.ps1 -Build -Run` — the unit tests built as
    Windows executables and run on this machine, as CI's Windows job does.
    Before pushing a change to tests, run it with `-Check`: it type-checks
    them without what `debug_assertions` gates, as CI builds them.
  - `./scripts/build-windows.ps1` — builds the release exe with `cargo xwin build`.
    `-Installer` also builds the NSIS setup.
  - `./scripts/test-build.ps1` — builds `test-build/rm-luna-test.exe`. `-Run`
    starts it, and `-Test` builds and runs the Windows tests.
  - `./scripts/land-slice.ps1 <slice> <message-file>` — squashes a tested slice
    into the current iteration, pushes, then removes the landed branch.
  - `./scripts/clean.ps1` — lists landed slices and old build leftovers.
    `-Apply` removes the marked entries (docs/development.md, "What is kept where").
  - `./scripts/linux-check.ps1` — the crate built for Linux and all its unit tests run
    there, the Unix code included.
  - `./scripts/gpui-shots.ps1` — the native window's demo scenes shot off
    screen to PNGs (the `ui-check` skill says how to use it).
  - `./scripts/fuzz.ps1` — the fuzz targets over the transcript readers, on a
    nightly pinned for them alone (docs/testing.md, "Fuzzing").
- Test only on the test build, never on the Luna in use. It has its own
  identifier and keeps its log, window state, settings and downloaded CLIs
  beside its exe in `test-build/` (ignored by git), so it runs alongside the
  real one. `./scripts/test-build.ps1 -Run -DevCaller ...` also registers a scripted
  MCP caller for exercising Luna tools.
- An agent runs the test build with `-Background` (implied by `-DevCaller`
  unless `-Foreground` is given, which an agent never passes):
  its window stays off screen, unfocused and off the taskbar, and keeps
  working. Drive its UI only by targeted means aimed at the test build's own
  window, using the test build's `LUNA_TEST_DRIVE` file or messages to its own
  window handles. Never use anything that activates a window.
  The owner's desktop is off limits: no global input (SendInput, keybd_event,
  mouse_event, SendKeys, cursor moves), no SetForegroundWindow, nothing aimed
  at a window that is not the test build's.
- Anything that writes into account folders (settings, sync, helpers run end to
  end) is tried on throwaway accounts under `test-build/accounts`, not on real
  ones, and never through a junction or symlink to one: `scripts/test-build.ps1 -Run`
  refuses links there, and a `-DevAccount` outside it. The test build's
  default accounts root is that folder.
- Before stopping a Luna core or the PC (a restart test, a kill), check
  `luna_session_list` for work in progress. A stopped session loses its turn.

## Code
- Match the surrounding code: its comment density (comments say why), naming
  and idioms. Comments describe what is there now, not what used to be.
- Cross-platform: Windows is home, but nothing may assume it — gate
  Windows-only behavior and defaults (e.g. `defaultShell: powershell`).
- Everything in the repo is in US English: code, comments, UI strings, docs.
  Enforced by `pwsh -File scripts/check-text.ps1`.

## Docs
The docs live in `docs/` (index: `docs/README.md`) and are kept current with
the code, in the same change.
- Behavior a person sees goes in `docs/user-guide/`; how a part works (its
  modules, invariants, failure modes) in `docs/architecture/`; a decision that
  is costly to reverse in a new ADR in `docs/adr/`, from `0000-template.md`.
- What a CLI was seen to do (a flag, a hook, a file format, a quirk) goes in
  `docs/cli-compatibility.md`, with the version it was seen on.
- Toolchains, scripts and CI are in `docs/development.md`. Record notable
  changes in a [fragment under changes/](changes/README.md) and keep
  [Unreleased] in `CHANGELOG.md` empty.

## Both providers
Luna runs Claude Code and Codex side by side, and what one CLI does to a
session the other usually has its own way of doing.
- A problem found, or an improvement made, for one CLI is checked for the
  other: does it have the same behavior (an exit dialog, a prompt, a cleanup,
  a flag it refuses), and does Luna handle it there too? Look at the other
  CLI's actual binary or docs, not at what it is assumed to do.
- What the check finds goes into the plan (see "Plan first"): what each CLI
  does, what Luna does about it, what would change. Where the other CLI needs
  nothing, the plan says why.

## Agent setup
The repo works the same for every coding agent; nothing in it is written for
one CLI only.
- This file is the only instructions file. Codex reads `AGENTS.md`, and
  Claude Code does too when there is no `CLAUDE.md` (2.1.277 and later). Do
  not add a `CLAUDE.md` or `CLAUDE.local.md` anywhere in the tree: either one
  makes Claude Code read it instead of this file.
- Skills live once, in `.agents/skills/<name>/SKILL.md`, which Codex reads.
  Claude Code reads only `.claude/skills/`, so each skill also gets
  `.claude/skills/<name>` as a symlink to `../../.agents/skills/<name>`,
  committed with it. macOS and Linux check symlinks out as they are; on
  Windows it takes Developer Mode and `git config --global core.symlinks
  true`, or the link arrives as a text file Claude Code does not see.
- The skills there are the processes too long for a line here (live tests,
  releases, CLI upgrades, security review, UI checks, commit messages); each
  one's description says when it applies.
- Once per clone, `git config core.hooksPath .githooks`: its pre-commit hook
  refuses a commit on `master` and anything under `.claude/skills/` that is
  not a symlink.
- A commit message that reaches master as it is — on `master`, `iteration/*`
  or `release/*`, and a PR's title and description — is a sentence saying
  what the change does, 72 characters at most and no type prefix, then a
  blank line, then why (CONTRIBUTING.md, "Commits"). Commits on a branch that
  is squashed (`slice/*` and the rest) need only the next rule. The
  commit-msg hook and CI refuse what strays.
- No attribution trailers in commits (`Co-Authored-By:`, the robot emoji,
  "Generated with ..."): authorship is git's author field only. Enforced by
  the commit-msg hook and, over every pushed commit, by CI.
- A setting only one CLI understands goes in that CLI's project file:
  `.claude/settings.json` or `.codex/config.toml`. Claude Code's turns off
  its commit and PR attribution and refuses `docker` with a bind mount from
  Git Bash (`.agents/hooks/docker-msys.sh`); Codex needs neither, since it
  adds no trailer here and its shell on Windows is PowerShell. Both run
  `.agents/hooks/gh-private.sh` before a `gh` command.

## Issues
- Search open and closed issues before filing; a comment or a sub-issue on
  an existing one beats a new one.
- An issue starts from a form (`.github/ISSUE_TEMPLATE/`); work an agent
  files is a Task: one outcome, the evidence seen, "Done when" bullets someone
  else can check, what is out of scope, what each CLI does. Filed with
  `gh issue create`, the body carries the form's headings. The issue is the
  spec: whoever takes it works from its text alone.
- Labels are the ones in CONTRIBUTING.md ("Issues"), changed only through
  `scripts/labels.ps1`. A question that blocks the work is a comment on the
  issue; the answer is a comment opening with `Decision:`.
- A PR that finishes an issue says `Fixes #N.` in its description.
