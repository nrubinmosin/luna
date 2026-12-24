# Luna

[![CI](https://github.com/nrubinmosin/luna/actions/workflows/ci.yml/badge.svg)](https://github.com/nrubinmosin/luna/actions/workflows/ci.yml)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/nrubinmosin/luna/badge)](https://scorecard.dev/viewer/?uri=github.com/nrubinmosin/luna)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Luna is a desktop app built with Rust and GPUI that runs Claude Code and Codex CLI
sessions side by side in panes, each on an account with its own isolated config,
so an Anthropic subscription and a ChatGPT one share one window. Sessions can
orchestrate other sessions through Luna's MCP tools, and Luna keeps its own
copies of both CLIs current.

![Four chats in one window](docs/screenshots/panes.png)

## Features

- **Panes and boards:** five boards with 1–4 panes each. Open a chat full size
  over its board and use **To board** to seat it in a pane.
- **Two CLIs, each in its own words:** Claude Code's model, effort and
  permission mode; Codex's model catalog, reasoning effort, approval and sandbox.
- **Accounts as folders:** per-account logins, settings and history
  (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`), with live usage limits that cost no
  tokens.
- **Status from the CLI itself:** working / waiting / background / resting, titles and
  context use read from the CLIs' own registries and transcripts.
- **Git worktrees:** a chat's box passes each CLI's own `--worktree`, for a folder
  in a git repository. Luna creates and removes no worktree.
- **Agents:** sessions spawn helpers on any account or CLI, send them work,
  answer their prompts and get notified when they finish; each reaches only
  the sessions under it.
- **Background helpers** that need no window and survive a restart of Luna's core.
- **Skills and instructions library:** your own skills and `CLAUDE.md` /
  `AGENTS.md`, laid out into accounts and per-project folders without touching
  the repository.
- **Power:** keeps the PC awake while sessions work; shut down, restart or sleep
  when everything is done.
- **Separate core:** sessions run in a core process that outlives the window.
  Updates can keep that core running when the core build fingerprint matches.
- **No writes into your accounts for Luna's sake:** what a CLI needs inside
  Luna (its renderer, its notifications) goes with each start.

![The dark theme, two panes](docs/screenshots/dark.png)

## What Luna adds to a model's context

Luna spends a model's context only where you turned it on, and says where.
With default settings:

- **A chat without Luna tools:** nothing.
- **A chat with Luna tools:** about 2,400 tokens with every request (the
  instructions and 16 tools), plus a notice of ~50 to 135 tokens each time a
  helper it started has news.
- **A helper Luna starts:** about 210 tokens of what it is told of its role,
  and 65 after its task; a lead, which starts helpers of its own, about 2,800.

A role text of yours goes with every request of its sessions.

What a session is told of its role and the note after its task are yours
to change in the library, under **Luna's texts**. The
whole list, channel by channel, with what each costs and how to turn it off:
[What Luna adds to a model's context](docs/user-guide/context.md).

## Install

Download the setup (`rm-luna_<version>_x64-setup.exe`) from
[GitHub Releases](https://github.com/nrubinmosin/luna/releases/latest) and install
it into any folder, on any drive: Luna keeps its data there and updates itself.
Coming from 0.20, 0.21 does not update it in place: see
[Switching from 0.20](docs/user-guide/updates.md#switching-from-020).

**Supported OS:** Windows 11 x64. The macOS build is experimental and tested
on GitHub's Apple silicon runners. Linux is not supported; the crate is built
and tested on Linux in Docker only for development.

## Requirements

- An Anthropic account for Claude Code and/or a ChatGPT account for Codex.
- Git, for the worktree box.
- No global `claude` or `codex` install is needed: Luna downloads its own.

## Quick start

1. Open **Accounts** from the status bar, **Add account**, choose Claude Code or
   Codex and a name, then **Create**: the account's sign-in opens by itself.
2. **New chat** (Ctrl+N): pick a project folder and the account; in a folder in
   git, keep **Git worktree** ticked to have the CLI work in a worktree of its own.
3. Add more chats. With **Auto-tile** on, the board grows as needed up to four panes.
4. Tick **Luna tools** on a chat to let it spawn and drive helper sessions.

![The new-chat dialog](docs/screenshots/new-chat.png)

The [user guide](docs/README.md#user-guide) covers each part in detail.

## Development

The PowerShell scripts need Docker and PowerShell 7.4+. The Windows exe is
built in Docker with `cargo xwin build` on pinned Rust. The setup is built
with makensis from `src-tauri/windows/installer.nsi`.

```powershell
git config core.hooksPath .githooks
./scripts/build-windows.ps1 -Installer     # Windows exe and unsigned NSIS setup
./scripts/gate.ps1                         # script checks, formatting, lints, Linux tests
./scripts/test-build.ps1 -Run -Background   # the isolated test build
```

See [docs/development.md](docs/development.md) and
[CONTRIBUTING.md](CONTRIBUTING.md).

## Documentation

- [Documentation index](docs/README.md)
- [Architecture overview](docs/architecture/overview.md) and
  [decision records](docs/README.md#decisions-adrs)
- [CLI compatibility notes](docs/cli-compatibility.md)
- [Security policy](SECURITY.md) and [threat model](docs/security/threat-model.md)
- [Changelog](CHANGELOG.md)

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option. Unless you explicitly state
otherwise, any contribution intentionally submitted for inclusion in Luna by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.
