# Testing Luna

Luna drives two third-party CLIs (Claude Code and Codex) that change on their
own release schedule, through a model whose words are never the same twice. So
the tests come in three levels, each answering a different question at a
different cost. CI runs the first two; the third is run by hand.

| Level | What it answers | Runs where | Costs |
|---|---|---|---|
| 1. Deterministic | Is Luna's own logic right? | `gate.ps1`, CI | seconds, nothing external |
| 2. Integration | Do Luna's parts fit, and does it start the CLIs exactly as intended? | `gate.ps1`, `windows-tests.ps1`, CI; the test build by hand | minutes, no accounts |
| 3. Live | Do today's real CLIs, signed in, still do what Luna counts on? | `live-tests.ps1`, by hand only | quota on test accounts, network |

Pick the lowest level that can catch the bug. A wrong state transition, a parse
of a CLI event, an admission rule: level 1. A flag the CLI is launched with, the
hub's HTTP framing, a window that will not open: level 2. A CLI release that
renamed a stream event or stopped honoring a flag: only level 3 sees it, and
what it finds becomes a fixture at level 1 or a golden at level 2.

## 1. Deterministic: unit and component tests

- **Rust** unit tests sit beside the code (`#[cfg(test)] mod tests`). They feed
  Luna recorded CLI events (`background/events.rs`; Claude Code's stream and
  control requests and Codex's app-server turns, approvals, questions,
  interrupts and resumes in `background/testdata/`, the CLIs' help output for
  the offline probe in `cli/testdata/`), saved state across a
  simulated core restart (`background/testkit.rs`), and helpers with no process
  behind them (`agents/test_support.rs`). No network, no CLI binary, no account.
  They are often run by an agent inside a CLI session, which has that CLI's
  variables set, so a test reads none of them: it passes the values it means, or
  clears or sets them in a process of its own.
- **Scripts**: `gate.ps1 -Group scripts` runs the PowerShell checks and
  the shell checks' tests (`scripts/check-commit-msg.test.sh`,
  `scripts/check-private.test.sh`, `.agents/hooks/*.test.sh`); alone, it does
  not wait for the build lock. The test files run side by side, so one must
  write only into a folder of its own (`test-build/<name>/<guid>`, or
  `mktemp`). Run `./scripts/test-accounts.ps1 self-test` for the test-account
  checks.

Run them:

```powershell
./scripts/gate.ps1                         # PowerShell checks on the host and Rust checks in Docker
./scripts/gate.ps1 -Group rust             # the Rust half only (Linux)
./scripts/gate.ps1 -Windows                # and CI's Windows lints and release-flavor check
./scripts/windows-tests.ps1 -Build -Run    # the Rust tests as Windows executables, run here
./scripts/windows-tests.ps1 -Check          # only type-check them, debug_assertions off as CI builds them
```

## 2. Integration

- **Golden launch tests** pin the exact command line and environment Luna
  starts each CLI with, for a chat in a pane (`pty/start.rs`) and for a
  background helper (`background/command.rs`), with run-specific values (ports,
  tokens, data-dir paths) redacted by `golden.rs`. A change to a flag shows as a
  diff to review, not as a surprise in production.
- **Hub and listener tests** (`hub.rs`) run the real loopback listener:
  framing, size and time limits, a trickling or silent client, saturation, a
  posted hook reaching the activity tracker. MCP requests and who may make
  them are tested through the request handler (`mcp/mod.rs`).
- **Test-build smoke**: `./scripts/test-build.ps1 -Run -Background` builds and
  starts the test flavor (`test-build/rm-luna-test.exe`), which keeps its log,
  settings and downloaded CLIs in `test-build/` and runs beside the Luna in use
  without touching it. On a PC it is built without the release's link-time
  optimization: to measure speed or load, build it with `-Full`
  ([development](development.md#toolchains)). `-DevCaller` also registers a
  scripted MCP caller, so Luna's tools can be exercised over HTTP
  (`agents/registry.rs` `register_dev_caller`). `./scripts/gpui-shots.ps1`
  renders the native window's demo scenes off screen.
- **Fit on small screens**: the window crate's `fit_tests.rs` opens every demo
  scene and popup at small screen sizes and fails on a control off the window,
  squeezed to nothing, or cut off inside a frame with no scrolling to it, and on
  a line of explanation that loses its end
  ([development](development.md#fit-on-small-screens)).

The golden, hub and fit tests run in the gate and in CI with the rest of the
unit tests (the fit test in the debug-built Linux and macOS jobs only). The
test-build smoke is by hand.

The notifier's seeded test runs 512 histories through notice rendering and
delivery, with fixture transcripts and a stub terminal. Its expected wakes
come from the inputs. Set `LUNA_DEBT_SEQUENCES=50000` in the Linux test
container for a longer run of `seeded_debt_interleavings`. Failures print
the sequence index, seed, and provider.

### The owner's desktop is off limits

The test build runs on a desktop someone is using. With `-Background` its
window stays off screen, unfocused and off the taskbar, and keeps working.
Use the test build's [`LUNA_TEST_DRIVE` file](development.md#native-window-shots)
or messages to its own window handles. Never use global input (`SendInput`,
`keybd_event`, `mouse_event`, `SendKeys`, cursor moves), `SetForegroundWindow`,
or target any other window.

`LUNA_TEST_CLIPBOARD` stands in for the clipboard for Luna's own reads and
writes only: a CLI on Windows or macOS writes the real one itself, so never
drag in its screen or press its copy key there, in the test build or in a
PTY of your own; test a CLI's copy in a Linux container.

### Fake provider smoke

Run `./scripts/fake-cli-tests.ps1 -Platform Windows` on Windows for ConPTY, or
`./scripts/fake-cli-tests.ps1 -Platform Linux` to run a non-root Linux process
in the test container. Both stage a fresh data folder and fake accounts without
credentials. Neither opens a window, calls a model, or runs a Docker workload
from a fake session. The smoke checks the actual resize seen by the child, both
composers, the hub's hook and MCP routes, transcript IDs and resume, and one
background-helper turn per provider. The script also compares the test and
non-test executables for the fake command and selection keys.
On Windows the test executable uses the console subsystem so it can also
act as a ConPTY client. `test-build.ps1 -Run` starts the window without a
console. The release executable still uses the Windows subsystem.

To select a fake in a test build, make an `accounts` directory beside the
test executable and provision its data folder with a regular file named
`luna-test-fake-root` containing the line `luna disposable fake accounts v1`
ending in LF or CRLF. Run the test executable with
`fake-cli-provision claude <new-account-name>` or
`fake-cli-provision codex <new-account-name>` to create a fresh account.
The command refuses existing accounts and records the new directory's
identity outside the accounts tree. The smoke runners do this themselves.
On Windows the fake recognizes the running core copy under the same
`core/<copy key>` directory the launcher chooses. A different copy
directory cannot select the original provisioned root.
A copied `luna-test-fake-cli.json` marker never qualifies an account, and
neither provider's credential file may be present.

The fake runs the test executable itself with the original provider
arguments, working directory and environment. Set `LUNA_FAKE_CLI=1` to
disable managed CLI downloads and allow launches only on valid
harness-provisioned accounts. If the data folder or its provision is invalid,
launches fail with an explanation and downloads stay disabled. Keep the
variable unset for the existing live suite and arbitrary soak stand-in.

Type `size` to report the dimensions observed at the PTY, `mcp` to list the
current session through the hub, `compose-fixture` to post a fixed prompt
through Luna's configured status hook, or `exit` to close normally. The fakes
model the recorded input and output shapes, not sign-in, model behavior,
permission semantics, worktree creation, or Docker operations.
The smoke checks the list's authenticated caller, rejects swapped live
tokens, and observes accepted and rejected hook deliveries at the hub.
Continuing in the fake after a status hook does not prove delivery.

The Linux gate also runs the smoke as a core in an environment does, with the
driver's identity, volume and proxy markers set. After the checks above, each
provider's chat, a helper without Luna's tools over three turns, each in a
process of its own, and Claude Code's sign-in pane say whether any of those
markers reached them. To run it alone, use
`./scripts/linux-check.ps1 -Filter both_fake_providers_run`.
This is not a real-provider Linux capability test.

### Docker environment acceptance

CI does not run this: it needs Windows with Docker Desktop. Whoever changes the
Docker environments, the proxy or these scripts runs it on their own machine
before the pull request merges, and says in its description how it ended.

From an ordinary Windows x64 PowerShell 7.4+ terminal with Docker Desktop
using Linux containers, run:

```powershell
./scripts/environment-tests.ps1 -Case EndToEnd -Build
```

Stage `alpine:3` locally. The run exercises layout 3. Compose uses a
relative and an absolute projects bind in one workload. The proxy also
creates a missing projects subdirectory for a bind. Attached Compose must
print the probe's marker and return exit code 23 with the requested
service's exit code. A project with two networks, a published port, a
healthcheck and ten volumes (`scripts/env-compose.test.sh`) is brought up,
recreated, stopped, started and removed. The run checks private home paths and link handling.
BuildKit builds a scratch image, and Ryuk 0.12.0 removes a disposable target
through the filtered socket. Ryuk is pulled by digest when absent and removed
afterward. The registry and lifecycle unit tests cover legacy removal and
refused startup. `Update` and `EndToEnd` also leave a program that cannot be
read in the environment, which has to refuse the update by name, and then an
`ssh-agent`, which has to let it through.
The default run interrupts Update after installer and proxy creation,
verifies rollback and checks the CLI, raw socket, a hidden foreign
container and a bind outside projects answered through `held-answer no`, `held-answer yes`
and a real ten-minute timeout. Docker CLI stays connected across one
minute before approval. It checks confinement, replacement, restart and resource removal.
Use `-SkipApprovalTiming` for layout checks that still confirm approval
and denial without waiting for the two timing assertions. Add
`-ProxyAnswers` to use the verified fixture proxy's control connection
for the two requests, which then ask for an added capability, since only the
window's core can check a Windows folder. That combination exercises the proxy's
decision path without driving the window's approval dialog.
Both Update cases also replace the executable on the same signed image,
check that projects and private data survive, and confirm Remove.

The checkout has to be outside the user profile, whose folders Luna refuses
to mount. Each run builds `docker/env-luna` from an empty cache and gives that
build 20 minutes. Every other Docker command keeps a limit of 6 minutes or less.

Run on the Docker Desktop backend already in use. The evidence records
whether it was Docker VMM or WSL 2. Omit `-Build` to reuse a matching pair
staged under `test-build/` and use `-LinuxCore` for an alternate staged
Linux artifact. The script refuses mismatched fingerprints.

The run uses a unique background test window, signed test fixtures on a
local loopback registry and disposable fake accounts on both targets. The
signed-image builds share a run-owned four-CPU Buildx builder. The driver
renames and restores a guest account, then applies **Copy from another account** each way
using different settings and checks the files on both targets.
The test chooses the stopped environment in New chat, checks that it
stays stopped until **Start**, picks
`/home/agent/projects` and opens Claude Code there. It sets `sandbox_mode =
"danger-full-access"` in the fake Codex account, since Docker blocks Codex's
sandboxes, makes a subfolder with **Browse → New folder** and opens Codex
there. The fake Codex checks its individual project-hook grant in both the
chat and its helper.
The providers exercise regular and login shells for the image toolchain.
The driver pastes a PNG and a file through `LUNA_TEST_CLIPBOARD`. The fake
opens each path it receives and checks the content. A guest chat uses MCP
to propose a Library edit. The driver checks the original item in a second
environment, accepts the edit in Review, verifies delivery to the second
environment and removes it.

The checks cover creation in the Environments panel and mounts, distinct guest PIDs and
conversation IDs from Luna's readers, recognized composers, unique input,
observed PTY sizes, chats without the core's startup markers, and
authenticated MCP receipts. Helpers run
before the first scripted prompt so prior turn completion cannot interrupt
the fixture's wait. The test
drops the guest UI relay, checks both CLI screens after reconnecting and
opens a third pane on This PC beside both guest chats. After the native
fake exits the guests must keep their identities, accept further input
and retain their seeded markers in scrollback outside the viewport. The
independent guest control relay keeps its PID throughout.
A disposable MCP dev caller must get a dry-run acknowledgment from
the test build before it can request a six-hour rule. The test checks a
busy guest session in the reply and disarms in the cleanup block. The test
build never sends a power action to the OS.
Both headless helpers finish once. Active work prevents an image update.
After clean exits, update preserves the volume, both account
sentinels, the repository and bind result. The test checks guest settings
before restoration and a live revision change through guest control.
It checks automatic startup of the replacement, asks the idle guest
to wind down and verifies that retries leave it down. It then inspects
and stops the coreless replacement before starting it and attaching again.
With This PC focused, the Environments panel stops and starts the guest. The test checks
that the visible Codex pane resumes, exits it, stops the guest again and
starts it once more. With fake
sessions on both targets, tray Quit must leave the container running
and both sessions gone. A fresh coordinator must honor the guest's
orderly Quit. The same-image Refresh checks both named volumes, the project
commit, both fake account sentinels, trusted folders, and the hashes of both
attachments. The final Stop checks a running login shell process marked as
an environment terminal. The test closes the panel after confirming Stop
and Remove and checks Docker state, including removal of the registry
entry, host chat list, management container and volumes.

Each result is printed as it is checked, and the last lines name the Docker
backend and kernel. The run's `acceptance.json` holds the same with the daemon
identity and fixture resource IDs, and stays with a run that failed. A run with the fakes proves Luna and the Docker integration,
not real provider permissions or login. Signing uses fixtures only, not the
production key or a GHCR publication.

#### What a run leaves

A run of any case takes away what it made, whether it passed or failed: its
window and Windows core (by pid, when they do not end by themselves), its
Buildx builder, containers, networks, volumes and images. A script that is
killed cleans up nothing, so each run first writes `run-ledger.json` in its
`test-build/provision-*` folder, and drops it once nothing is left. The next
run in the same checkout clears what a dead run's ledger leads to.

The folder itself goes with a run that passed. One that failed or was killed
keeps its `*.log`, `*.json` and `*.txt` files alone, without the copies of Luna
and the CLIs: Luna's log, `acceptance.json`, and for a failed run the end of
each guest's own log and of what its containers printed (`guest-*.log`), saved
before the volumes go. `ProviderProbe` saves no guest log. `clean.ps1` takes
such a folder after 14 days ([what is kept where](development.md#what-is-kept-where)).

To clear what dead runs left without a run:

```powershell
./scripts/environment-tests.ps1 -Clean          # lists it
./scripts/environment-tests.ps1 -Clean -Apply   # removes it
```

Things are found by the labels that carry the run's random ID, by the registry
in its folder and by the environment IDs in its ledger, and looked at again
right before each removal (`scripts/environment-leftovers.ps1`). What proves
each kind to be the run's is in the
[threat model](security/threat-model.md), at the end of B8. Whatever fails a
check stays, and is printed with the reason and the command that removes it:
a volume whose run was killed before its receipt was written, one Compose made
inside the guest, a container you started from the run's image, and that
image with it. A run that is still going is skipped, and said to be. The test
does not prune.

`EndToEnd` pulls the Ryuk image when this PC has none, and removes it at its
end; a run killed in between leaves that image, which nothing marks as its own.

#### Operator probe with real providers

After the fake case, an operator can run the separate procedure:

```powershell
./scripts/environment-tests.ps1 -Case ProviderProbe -Build
```

Run this case yourself. It opens a disposable visible Luna Test window for
the sign-in. In **Menu → Accounts**, add the two accounts
with the names the script gives. Paste Claude Code's browser code into its
pane as usual. For Codex, first enable device code login in ChatGPT security
settings or ask your workspace admin to enable it. Leave the Codex sign-in
pane open when the link and one-time code appear. Type `installed` in the
script so it can check the fresh guest account and verify that the pane
is running `codex login --device-auth` before authorization. Then
open the link in your host browser and enter the code there within 15 minutes.
Check that the pane closes on success. Never share the code.
Do not copy tokens or use a real account folder, settings
parent, or sync source. No source account is accessed, so there is no
source credential fingerprint to compare. The guest accounts will use real
quota.

Start one chat per account in the work folder printed by the script with
Luna tools enabled. Once both show a signed-in prompt, enter `ready` in the
script. In each chat, ask for `luna_session_list`.
The script requires a successful authenticated MCP receipt tied to that chat
and the CLI version. The operator observes the login. Do not substitute tool
output that merely claims a call.

End both chats and delete the two throwaway accounts using **Menu →
Accounts** before confirming cleanup. The script checks that their guest
directories are gone. Its volumes are retained, even on failure, and
nothing else of it is removed unless its guest was stopped idle: neither the
next run nor `-Clean` takes it, both print it. If interrupted before deletion, treat the volume as holding live credentials
and revoke those sessions before reusing or disposing of it. Do not share the raw
logs, credential files, device codes, or tokens. The existing native
[live suite](#3-live) is independent of this procedure.

##### Background probe on Windows

For an offscreen run, use
`./scripts/environment-tests.ps1 -Case ProviderProbe -Build -BackgroundProbe`.
This mode uses the same fresh guest, real quota and receipt checks. The
test window drives Accounts, New chat and both chats. No interactive console
answers are needed.

The test window reads the named login PTY before rendering. For Claude
it requires an OSC 8 destination on `https://claude.ai/oauth/authorize`
and preserves the opaque query verbatim. It ignores plain text links.
For Codex it checks the OpenAI device page and code. The window uses the
current screen for onboarding and keeps the latest challenge while the
operator signs in. If the first 128 KiB of output contain no challenge,
the probe reports overflow. A dropped reply also fails the probe.

The operator still signs in personally. Use only the private folder
`test-build/probe-signin/` in this checkout. Keep its contents out of chat,
screenshots, shell history, clipboard managers and reports.

1. When Claude is ready, open `out.txt` locally. Check the provider's
   domain and sign in in your browser. Save the browser reply as one UTF-8
   line in `in.txt` there within 20 minutes. After the file size and write
   time stabilize, the test window consumes the reply only for the same
   challenge and deletes the file.
2. After the probe verifies device login, open the new `out.txt`. Check the
   OpenAI domain and enter the displayed code there within 15 minutes.
   Only authorize the disposable guest you just started.

Close the files after use. The probe removes the whole private directory
on normal exit and handled failures. After a failure it also attempts to
exit each verified work chat and remove the disposable accounts, even if
only one chat started. If interrupted, check for leftovers
and follow the retained-volume guidance above. An unexpected CLI prompt
can time out the run. The acceptance evidence records the authenticated MCP
receipt of each provider, never the sign-in text.

## Fuzzing

Luna reads both CLIs' transcripts, and a prompt-injected agent decides much of
what lands in them, so the readers take untrusted input. Each provider's are
pure functions of a file's bytes, `claude::session::read_transcript` and
`codex::session::read_rollout`: every part of a transcript the rest of Luna
reads (the conversation, opening prompt, titles, context, model, last words,
API error, pending tool, due time, the Codex turn scan), by the same functions
the file-based readers call, with no file, lock or cache between. The fixture
tests (`claude/session/fixtures.rs`, `codex/session/fixtures.rs`) hold both
ways of reading to one golden per file in `src-tauri/fixtures/transcripts/`
(`LUNA_BLESS=1` rewrites the goldens, in a container that can write the
checkout; review the diff).

`src-tauri/fuzz` is a cargo-fuzz crate, a workspace of its own on a nightly
pinned for it alone. It links the whole app library, the native window and GPUI
with it, so its profile gives proc macros the debug assertions the targets are
built with (`build-override` in `fuzz/Cargo.toml`): GPUI does not compile where
the two differ. It has one target per provider, `claude_transcript` and
`codex_rollout`: each corpus is seeded from its provider's fixtures, and each
has a dictionary of the keys and values its readers match on
(`src-tauri/fuzz/*.dict`). Beyond not panicking, with overflow checks on, a
target checks that:

- the reading stops where the complete lines do, and a reader that goes on
  from its cursor, after the file grew, gets the conversation a read from the
  top does, `after_cli` included (Claude Code);
- every message, title, model, question, failure and timestamp it hands over
  is part of a string in the input (or a line the reader writes itself, such
  as `[tool: Name]`), and messages are trimmed and never empty;
- what a CLI writes in the person's place does not show as theirs: Claude
  Code's records of its own commands, a context block Codex injects;
- the moment a process was spawned bears on which Codex turn ends count, and
  on nothing else;
- a line's length and depth cost no more than its bytes: the input is also read
  as one line, and as that line nested 4096 arrays deep (serde_json stops at
  128), each read in the time and memory a unit gets.

libFuzzer gives each input 10 s and 2 GB (`-timeout`, `-rss_limit_mb`) and up
to 256 KiB. A cost quadratic in the number of lines (a list of open calls
searched per line) is too small at that size to time out; the readers bound
it by reading a tail of a fixed size (4 MiB for a due time, at most 8 MiB
for Claude Code's transcript rebuild and last message).

```powershell
./scripts/fuzz.ps1                                   # each target for 60 s
./scripts/fuzz.ps1 -Target codex_rollout -Seconds 600
./scripts/fuzz.ps1 -Target claude_transcript -Reproduce test-build/fuzz/claude_transcript/artifacts/crash-<sha1>
./scripts/fuzz.ps1 -Minimize                         # shrink each corpus
```

What a run keeps is in `test-build/fuzz/<target>/`: `corpus/`, the inputs that
add coverage, which the next run starts from; `artifacts/`, an input that
crashed (`crash-*`), ran out of time (`timeout-*`) or memory (`oom-*`); and
`run.log`. A run that finds one fails and names the file. `-Reproduce` runs
the target on that one input, with its panic and stack.

`.github/workflows/fuzz.yml` runs each target for five minutes on Mondays and
by hand (`seconds` sets the time), and for one minute on a push that changes
`src-tauri/Cargo.lock`, where a moved crate would break the fuzz build. It
starts from the seeds alone and uploads only what it finds, as
`fuzz-<target>-findings`; download it and reproduce from there.

A finding becomes a regression test before it is fixed: the input, cut to what
still fails, goes into a unit test beside the reader it broke, as a literal fed
to the function (`due_in`, `read_transcript`, ...) with what it should read, so
`cargo test` holds it without the fuzzer. When it is a whole transcript worth
keeping, it goes into `fixtures/transcripts/` with its golden too, and so seeds
the corpus as well.

## 3. Live

`src-tauri/src/live.rs` drives background helpers on the real CLIs through the
same path a `luna_session_spawn` takes: `agents::spawn`,
`background::start_on` and `command_and_open`, the CLI's headless mode
(`claude -p`, `codex app-server`), Luna's MCP
server on the hub, and `agents::wait` for the answer. For each provider it
checks that:

- a turn completes with the answer asked for, and on the way the CLI's stream
  gives Luna what it reads off it (the conversation id, the model, the turn
  busy and then over, the transcript on disk);
- a helper with tools calls Luna's MCP server and is authenticated by the
  token in its environment;
- in a folder with no git anywhere up its tree (`Live::plain_folder`, in the
  system's temp folder, as the checkout's `test-build/` is itself inside a
  repository; the test fails if that folder is in one): a helper answers
  (`*_a_helper_answers_in_a_folder_without_git`); a lead, a helper with Luna's
  tools, spawns a helper of its own through the MCP server, waits for its
  reply and reports it (`*_a_lead_gets_its_helpers_answer_in_a_folder_without_git`);
  and a chat, started as the window starts one (`ensure_*_session`, the CLI's
  terminal UI in a pseudo-console, no window) with the folder trusted first,
  answers a prompt typed into it (`*_a_chat_runs_in_a_folder_without_git`).
  Nothing may make a repository of the folder.

The chat test asks each CLI to join two random fragments so the typed prompt
cannot put the full answer on screen. It checks the hooks and transcript for
submission and turn completion. It reports an unsubmitted prompt after 15
seconds. For a submitted prompt it waits up to `LUNA_LIVE_TIMEOUT_S` (capped
at 120 seconds from Enter) before reporting no reply. The overall timeout
still applies.

The test quotes a wrong final answer immediately. It ignores surrounding
quotes, backticks and a trailing period when comparing the reply. A correct
reply must also appear on screen. Once the turn ends, the test allows five
seconds for the transcript and screen to catch up. Only then does it use
the last assistant text if no message was marked final, since Codex can
write commentary first. Claude Code's `StopFailure` reports a failed turn
with the error text when available.

For Codex alone, on `codex app-server` (experimental, so every new Codex
version runs these, beside the folder-without-git tests above): text sent
mid-turn steers it; `luna_session_stop` interrupts it and the next send resumes the
same thread, and what the stopped command ran is gone; a saved thread
Codex never wrote is started afresh with the text; an approval in
`on-request` is held for the caller and its answer lets the command run.

For Claude Code alone, a chat's status hooks are heard by the hub for each
of its states: a prompt in, a Bash command's permission asked
(`PermissionRequest` and the `permission_prompt` notification), the turn
over, the session ended; none is refused, and its transcript shows no hook
error (`claude_a_chats_hooks_say_its_states`). Run it once more with
`HTTP_PROXY` and `HTTPS_PROXY` set to a proxy that logs what it carries and
`NO_PROXY` unset: no hook may go through it.

For Claude Code alone, the model ask (`claude/models.rs` `from_cli`) is run
on the account with its token's `expiresAt` set two minutes ahead: the CLI
renews it as it starts, and the renewed tokens must be on disk once the ask
has let it go, the account still signed in (issue #75). It rotates the test
account's refresh token, as any session near expiry would, so it runs only
when asked for: `./scripts/live-tests.ps1 -ClaudeAccount live -Renew`
(`LUNA_LIVE_RENEW=1`); without it the script leaves it out and names it as
not run. Run it on a throwaway account with its own fresh sign-in.

### Accounts

The live tests run only on throwaway accounts in `test-build/accounts`, which
the test build also uses by default. Most need one that is signed in; the
project-hook tests of Codex and the peer checks need no sign-in, and each test
says which it is in its ignore reason (`#[ignore = "live: signed in"]` or
`"live: no sign-in; ..."`, the one place for it; a test of the suite fails
where a reason says neither):

```powershell
./scripts/test-accounts.ps1 clone -Source <account folder> -Provider anthropic -Name live
./scripts/test-accounts.ps1 clone -Source <account folder> -Provider openai -Name live
./scripts/test-accounts.ps1 list
./scripts/test-accounts.ps1 clean -Provider anthropic -Name live
./scripts/test-accounts.ps1 clean -Provider openai -Name live
```

`clean` without `-Name` deletes every test account of the providers named
(all of them with no `-Provider`), and refuses a name both providers have
unless `-Provider` says which.

A clone copies the account's settings, skills and plugins and leaves its
conversations, logs, prompt history and login behind. A source or destination
with a junction or symlink in it is refused, and so is `clean` through one.
A link there once let test helpers write into a real account.

A person signs in to the throwaway account using the step `clone` prints.
This gives the clone a fresh login so its OAuth token refreshes cannot sign the
source account out. Both sign-in commands use the clone's folder under
`test-build/accounts`.

- For Claude Code, set `CLAUDE_CONFIG_DIR` to the clone, run `claude`, then
  enter `/login`.
- For Codex, set `CODEX_HOME` to the clone and run `codex login`.

For a run of the test build on such a copy, `LUNA_TEST_NO_TOKEN_USE=1` in its
environment keeps Luna itself off the accounts' tokens (`token_use.rs`): no
usage-limit request, no model list asked of a CLI or the API, no token
renewal, each skip logged under `no-token`. Only the sessions started on the
copy use its login then. A release has no such switch.

For a pane that has to keep printing for hours (a soak), a throwaway account
of the test build's with a `luna-test-command.json` in it
(`{"program": "pwsh", "args": ["-NoProfile", "-Command", "..."]}`) has its
sessions run that command in their pty instead of the CLI (`pty/stand_in.rs`);
the account needs no login. A release has none of it either.

### Running

```powershell
./scripts/live-tests.ps1 -ClaudeAccount live -CodexAccount live   # the full run
./scripts/live-tests.ps1                                          # what needs no sign-in
./scripts/live-tests.ps1 -ClaudeAccount live -NoBuild             # one provider, last build
```

The script checks each account named is there and reached through no link;
builds the Windows test executables (`windows-tests.ps1 -Build`) into
`test-build/live-tests`; reads from them which tests there are and what each
needs; and runs those it can, one at a time, with `LUNA_LIVE=1` and
`LUNA_LIVE_CLAUDE_ACCOUNT` / `LUNA_LIVE_CODEX_ACCOUNT` set. A test that needs a
sign-in runs only where the provider's account is named and signed in. One that
needs none runs either way: in the signed-in account, or, for a provider with
none named and signed in, in one the script makes,
`test-build/accounts/<provider>/live-signed-out`, and removes after. It holds no
login. Codex's names a model provider of its own, so that no sign-in screen
opens, at a loopback endpoint the script serves that refuses every request: a
turn starts, fails and is over, and nothing is spent. For a provider that is not
signed in, the variables that would sign its CLI in or send it elsewhere anyway
(`ANTHROPIC_API_KEY`, `CLAUDE_CODE_USE_BEDROCK`, `OPENAI_API_KEY` and the like)
are unset for the run.

The script's own account carries the marker `.live-tests-account`. A folder of
that name without it, or one that has been signed into (a login file that cannot
be read counts), is neither emptied nor removed: at the start the run stops and
says so, at the end a warning names it. `test-accounts.ps1` clones no account
under that name. Two runs in one checkout would share the build and the
accounts, so a run holds `test-build/live-tests.lock` and a second one stops and
says so.

The summary names every test that was not run and why, and the exit code says
whether the run was a full one:

| Exit | Means |
| --- | --- |
| 0 | every live test ran and passed; without `-Renew`, all but the token renewal, which is named |
| 2 | what ran passed, and tests were left out for want of a signed-in account or a CLI: not a full run |
| 1 | a test failed, or the script could not run |

The CLI is the test build's managed copy when it has one, else the one on PATH,
resolved by the script and passed by its full path in `LUNA_LIVE_CLAUDE_CLI` /
`LUNA_LIVE_CODEX_CLI`: only test executables read those, as Luna itself starts
nothing but its managed copy.
Run from `test-build/live-tests`, the executable keeps its own data folder, so
its hub, settings and log (`test-build/live-tests/luna.log`) never mix with a
test build running beside it. From a terminal run as administrator the script
stops at once, and the tests would refuse each start anyway: they check the
token as Luna does (`elevation.rs`), and no test can lift that.

The tests are `#[ignore]`d, so `cargo test` and the gate list them as ignored
and never run them. Even with `--ignored` they do nothing unless `LUNA_LIVE=1`;
with it, an account outside `test-build/accounts/<provider>/`, or reached
through a link, fails the test instead of being used. Each wait for a turn is
time-boxed (`-TimeoutS`, passed as `LUNA_LIVE_TIMEOUT_S`, 240 s by default;
some steps have deadlines of their own) and deletes its helper and work folder when it
ends, passed or not. `LUNA_LIVE_CLAUDE_MODEL` / `LUNA_LIVE_CODEX_MODEL` pick a
model; the account's default is used otherwise, at low effort.

The peer checks need only the Codex CLI and `LUNA_LIVE=1`, no account:
`live::the_core_endpoint_refuses_a_sandboxed_codex_and_welcomes_a_plain_process`
on Windows (the sandboxed client must be refused, at the pipe's open or by the
core's `serve`; the plain one welcomed), which `live-tests.ps1` runs, and
`live::the_core_socket_refuses_a_sandboxed_codex_and_lets_a_plain_process_in`
on Linux (needs user namespaces), which it cannot: run that one by name, with
`--ignored --exact`.

One more ignored test reaches the machine rather than a CLI:
`power::machine::tests::windows_takes_the_shutdown_request_and_its_abort` asks
Windows for a real shutdown a minute away, through the call shut-down-when-done
makes, and aborts it at once; Windows' own notice shows in between. Run it
alone, by name, from the Windows test executable
(`luna_lib-*.exe windows_takes_the_shutdown --ignored`), and should the abort
fail, `shutdown /a` takes the request back.

### Cost, and why not in CI

Every run spends real quota: a few short turns per provider, on the accounts
named. The answers are a model's, so a failure may be the model rather than
Luna; read the log before changing code, and rerun once. CI never runs this
level: it would need long-lived logins stored as secrets, whose refresh tokens
rotate under it and break the next run (or the account they were copied from);
it would spend quota on every push; and a model's variance has no place in a
gate that must be red only for a real fault.

Run it before a release, after a CLI update, and after a change to how Luna
launches or reads a CLI (`background/`, `pty/start.rs`, `claude/launch.rs`,
`codex/launch.rs`, `mcp.rs`, `hub.rs`).
