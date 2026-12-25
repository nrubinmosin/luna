---
name: live-test
description: Run Luna's live suite (scripts/live-tests.ps1, src-tauri/src/live.rs) against the real Claude Code and Codex CLIs on throwaway accounts cloned into test-build/accounts, or without any account for the tests that need no sign-in, and compare the source account's credential file before and after. Use it whenever someone asks to run the live tests or a live check, to test against the real CLIs or with a signed-in account, to confirm a CLI update or a launch/hub/MCP change works for real, before a release, or asks to clone a test account, even if they only say "check it live" or "smoke it on real Claude/Codex".
---

# Live test

The live suite spends real quota and runs real CLIs that write into their
account folder, so the work around it matters as much as the run: a throwaway
account, a before-and-after hash of the real account's credential file,
cleanup, and a report that separates Luna's failures from a model's. The
levels and the reasons are in `docs/testing.md` ("3. Live"); read it once if
it is new to you.

## 1. Accounts

The tests that need no sign-in run with no account at all, so for those alone
skip to step 3. For the rest, find what is there first: `./scripts/test-accounts.ps1 list` (names, providers,
signed in or not). Reuse a signed-in clone when one exists; it saves a login.

Otherwise clone, one per provider the run needs:

```powershell
./scripts/test-accounts.ps1 clone -Source <account folder> -Provider anthropic -Name live
./scripts/test-accounts.ps1 clone -Source <account folder> -Provider openai -Name live
```

- **A clone never carries the login.** Copying credentials is not offered:
  OAuth refresh tokens rotate, so a token refresh in a copy leaves the
  original with a dead token and signs it out (it happened to a
  real account). Do not copy a credential file by hand either, even if
  asked. The clone prints the one step that signs it in
  (`CLAUDE_CONFIG_DIR=... claude` then `/login`, or `CODEX_HOME=... codex
  login`). That fresh sign-in is a person's step: hand it to them and wait. Do
  not try to complete it yourself.
- The source must be a real account folder the person named. Never pick one
  yourself, and never point anything at Luna's own install (`E:\Programs\Luna`)
  or its data folder.

## 2. Fingerprint the source before

Hash the source account's credential file (`.credentials.json` for Claude
Code, `auth.json` for Codex) and record the hash and timestamp, not the
contents. Never print, copy into a report, or log a credential file's
contents.

```powershell
$cred = Join-Path <source> '.credentials.json'   # or auth.json
$before = if (Test-Path $cred) { (Get-FileHash $cred -Algorithm SHA256).Hash } else { 'absent' }
$beforeTime = if (Test-Path $cred) { (Get-Item $cred).LastWriteTimeUtc.ToString('o') } else { '' }
```

## 3. Run

```powershell
./scripts/live-tests.ps1 -ClaudeAccount live -CodexAccount live    # both
./scripts/live-tests.ps1 -ClaudeAccount live -NoBuild              # one provider, last build
./scripts/live-tests.ps1                                           # no account: no quota spent
```

Name only the providers the change touches; each extra one costs quota. The
script refuses an account that is missing or linked, builds the Windows test
executables (Docker) into `test-build/live-tests`, and runs one test at a time.
A provider with no account named, or one that is signed out (a warning says
so), gets only its tests that need no sign-in, in an account the script makes
and removes. The Windows peer check of the core's endpoint against the real
Codex (`the_core_endpoint_refuses_a_sandboxed_codex_...`) is one of them, so a
run without accounts is enough for a change there. Claude's
token-renewal test runs only with `-Renew`. It takes minutes; run it in the
background and wait for it rather than polling.

Read the exit code, not only the last line:

- **0**: a full run, everything passed (without `-Renew` its one test is named
  as not run, and the run still counts as full).
- **2**: what ran passed, but tests were left out: the summary says `PARTIAL`
  and lists them under `NOT RUN` with the reason. Every run with one account
  or none ends so. It is no failure and no full run: report the list.
- **1**: a test failed, or the script refused to start.

Docker mounts only folders inside the worktree: any other puts a question on
the screen of whoever is at the PC. And never send a CLI a mouse selection or
a copy key on Windows: it writes the person's real clipboard, which
`LUNA_TEST_CLIPBOARD` does not cover; use a Linux container for that.

## 4. Compare after

Hash the same file again. Same hash: the file held the same bytes at both
reads, no more; it does not prove nothing wrote into the source folder.
Different: say so first in the report, because it means the source's login may
have been rotated and the person should check that account still works. Since
a clone carries no credentials, any change points at something writing outside
`test-build/accounts` and is a finding in itself.

## 5. Read failures before blaming code

The answers are a model's. On a failure, read `test-build/live-tests/luna.log`
and the test's panic message: a refused flag, a missing stream event or an
auth error is Luna's (or the CLI's) problem; an off-topic answer is probably
the model. Rerun a model-shaped failure once; do not change code on one red
run.

## 6. Clean up

A signed-in clone is worth keeping for the next run, since signing in again
costs the person a step; delete it with `./scripts/test-accounts.ps1 clean
-Name live` when they asked for it gone, or at once if a login was copied into
it (a second live copy of a login keeps the rotation risk alive). Say which you
kept.
The tests delete their own helpers and work folders; stop anything else of
yours you started.

## Report

- Full or partial (the exit code), and what `NOT RUN` listed.
- Per provider: passed / failed, the test names, CLI version used (the script
  prints which CLI it took).
- Evidence: the script's summary line, and for a failure the relevant log
  lines and your reading of them (Luna, CLI or model).
- Credential hash: unchanged / changed, per source account.
- What was left behind (kept clones) and what was cleaned.
