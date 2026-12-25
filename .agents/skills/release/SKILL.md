---
name: release
description: Release Luna end to end - app releases (version bump, CHANGELOG, the v tag from scripts/release.ps1, release.yml and its sign approval, verifying the draft's installer, Linux core, latest.json, checksums, SBOMs and attestations, publishing) and Docker environment image releases (env-v<N> tags, env-image.yml, the env-release approval, image key and GHCR setup, verifying a published image, the image baseline that turns Environments on). Use it whenever someone asks to release, ship, tag or publish Luna or its environment image (env-luna), bump the version, check or publish a draft, verify assets, a digest, descriptor or attestations, enable Docker environments in a release, or asks why a release or image run is waiting or failed, even if they only say "let's do 1.2.3", "ship a new env image" or "is the draft good?".
---

# Release

`docs/releasing.md` is the source of truth for how a release flows and for the
one-time GitHub setup; read it before the first step. This skill is the order
of work and where to stop for the person.

The Docker environment image is released separately, as `env-v<N>`. For an
image release, its one-time setup, checking a published image, or the app
release that turns Environments on, read
[references/environments.md](references/environments.md) first. The steps below
are the app release.

Three steps leave the machine and cannot be taken back: getting the bump onto
`master`, pushing the tag (that starts the workflow), and publishing the draft
(that reaches every installed Luna through `latest.json`). Do each only when
the person asked for exactly that. "Release 1.2.3" asks for the bump and the
tag. "Prepare" or "get ready" a release asks for the local work only: the bump
commit, the gate, the release notes drafted, and the exact commands that
remain, printed for them. `release.ps1` tags only a HEAD that is already on
`origin/master`, and the workflow only a commit CI has passed, so the tag
itself waits until the bump has landed and CI is green on it. Publishing
always needs their word after they have seen your check of the draft. When in
doubt, prepare and ask.

## 1. Before anything

- On `master`, clean tree, up to date with `origin/master`.
- CI green on that commit (`gh run list --workflow ci.yml --branch master
  -L 3`): the workflow refuses a tag whose commit CI has not passed as a
  push. CI is the gate; no full local gate is needed.
- The live suite is recommended before a release (`docs/testing.md`; the
  `live-test` skill). Only exit 0 is a full run; 2 left tests out, which it
  names. Say if it was not run, or what was left out.
- Read `src-tauri/src/environments/image-baseline.json`. `null` means this
  release ships with Environments hidden; otherwise they are on. Say which, and
  before enabling them for the first time follow the reference above: that
  release has its own gate and changelog note.
- Where they are on, run the environment tests on the code being released
  (`docs/testing.md`): `./scripts/environment-tests.ps1 -Case Switch`, then
  `Update` and `EndToEnd`, one at a time. CI has no Docker environment to try,
  so a break in the update of an environment, which holds the person's chats
  and projects, shows only here. They use fake CLIs in a background window, take
  about an hour together and clean up after themselves. Say which passed; a
  failure is a finding to bring, not a reason to retry until it passes.
- Whatever in this release hangs on the exe's name or path is proven under the
  release flavor's real names, not the test build's: NVIDIA driver profiles
  (the driver matches programs by exe name, and ships a "Luna" profile of its
  own for any `luna.exe`, which is why the release's exe is `rm-luna.exe`), the
  installer and uninstaller, Start-menu shortcuts and their app id, registry
  keys, file associations, firewall rules. The test build is `rm-luna-test.exe`
  with an identifier of its own, so it passes where the release fails: 0.20.1's
  G-SYNC fix was proven only as `luna-test.exe`, and on the first real machine
  the driver refused every entry for `luna.exe`, the release's exe then. Which
  proof holds depends on what the change hangs on:
  - the exe's file name or path (a driver profile, a firewall rule, anything
    that matches `rm-luna.exe`): a copy of the test build named
    `rm-luna.exe` in a folder of its own under `test-build/`, which then
    keeps its data there;
  - the release's identity (its identifier and app id, product name,
    registry and uninstall keys, the shortcut, data paths): compiled in from
    `LUNA_FLAVOR` (`identity.rs`), so a renamed test build still carries the
    test ones. Only the release flavor's installer proves these, installed on
    a throwaway Windows, never this PC (`docs/development.md`, "Installer"),
    and over the last release too, as an update finds it.

  Say for each such change which names it was proven under. Where there is
  no proof, get it, or say so before the tag.
- Pick the version with the person if they did not name one: what changed since
  the last tag (`git log --oneline $(git describe --tags --abbrev=0 --match
  'v*')..`; without `--match`, an `env-v` image tag can answer). A
  named version that skips or reuses a number against the last tag is worth one
  line of question before the bump.

## 2. Bump

```powershell
./scripts/release.ps1 -Bump 1.2.3
```

Writes the version into `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock`, the
only files that carry it, and collects the changelog fragments (`changes/*.md`,
one per change) into the version's section of `CHANGELOG.md`, deleting them; it
refuses, writing nothing, on a malformed fragment or a broken compare link.
That section is the release notes (`release.ps1` refuses a missing or empty
one). Write its opening paragraph by hand: it is what the update chip shows,
user-facing and short. Read the collected entries through once as a user would
and tighten them. Commit as `Luna 1.2.3` (the repo's convention) and get it
onto `master` the way `master` takes changes: a pull request when it is
protected (`docs/releasing.md`, "One-time setup"), else a push. Wait for CI on
that commit before tagging.

While the release is being cut, other sessions hold their merges into
`master`: a merge between the bump PR and the tag moves the commit the tag
must sit on, and leaves its fragment in `changes/`, which makes `release.ps1`
refuse to tag until the bump is run again to collect it.

## 3. Tag

```powershell
./scripts/release.ps1 -DryRun                   # all checks, no tag
./scripts/release.ps1                           # annotated tag v1.2.3
git push origin v1.2.3                          # starts release.yml
```

The tag is made from `master` as merged. In a worktree that is a detached
checkout, `git switch --detach origin/master`, and `./scripts/ci-wait.ps1`
then needs `-Branch master` (on a detached HEAD it exits 3: "pass -Branch").

The notes come from the CHANGELOG section, not the tag. Fix whatever
`-DryRun` refuses rather than working around it.

## 4. Watch the workflow

```powershell
gh run list --workflow release.yml -L 3
gh run watch <run-id> --exit-status
```

The jobs run `verify`, then `build` and `sbom` side by side, then `sign`, then
`attest` and `publish` (`docs/releasing.md`, "How a release flows"). The one
that waits is **sign**: it alone binds the `release` environment and gets the
signing key, so a reviewer's approval of that environment is the release's
one approval. `build` holds no secret and needs none, so by the time the run
waits, the installer, the Linux x86-64 environment core
(`rm-luna-1.2.3-linux-x86_64`, built and loaded on Debian 13 with the same core
fingerprint) and an unsigned `latest.json` are already built.

A run can also look stuck in `verify`: its log repeating `CI on <sha> is
in_progress; checking again in 30 s` is `release-verify.ps1` waiting for CI on
the tagged commit (up to 45 minutes, 5 when CI never ran on it). There is
nothing to approve yet.

The approval is the person's click in GitHub (Review deployments on the run),
or `gh` run by them; tell them it is waiting rather than approving it
yourself, and that it should not wait for days: the `unsigned` artifact `sign`
downloads is kept for 7 days, after which an approved `sign` has nothing to
download and the tag needs a fresh run.

What `sign` runs once approved, so the approver knows what the key meets: a
sparse checkout of four files only (`scripts/lib.ps1`, `release-lib.ps1`,
`release-sign.ps1`, `src-tauri/updater.json`); the `unsigned` artifact, checked
file for file against the SHA-256 sums `build` handed over as a job output;
then `release-sign.ps1`, which signs the installer and the Linux core with the
runner image's own OpenSSL 3 (`/usr/bin/openssl`) and the release scripts'
PowerShell, nothing else: no build, no container, no dependency's code, no
signer downloaded or taken from an artifact. It holds each signature to RFC
8032's deterministic one and verifies it with OpenSSL against the public key in
`src-tauri/updater.json` (for a bridge release, the installer's against the old
one), and only then writes the installer's into `latest.json`. The core's goes
beside it as its own `.sig`, over a different message, so it can't pass for an
installer's.

What the approver checks before the click; give them each with its evidence:

- the run is for tag `v1.2.3` (`gh run view <id>` names the ref), and the
  tag's commit is the bump on `master`;
- `verify` and `build` passed, and build's `sums` step lists the installer,
  the Linux core and `latest.json` with their SHA-256: the files `sign` holds
  the artifact to;
- the workflow file at that commit is the one they expect: the sign job's
  checkout lists only those four files, and its steps are the checksum check
  and `release-sign.ps1` (`git diff <last release tag> <commit> --
  .github/workflows/release.yml scripts/lib.ps1 scripts/release-lib.ps1
  scripts/release-sign.ps1 src-tauri/updater.json` is empty or reviewed);
- the `release` environment's variable `UPDATER_TRUSTED_PUBKEY` is `embedded`,
  unless this is a key rotation's bridge release: then it holds the old public
  key, copied from the `updater.json` of the last published release, never
  from the build (`docs/releasing.md`, "The signing key: rotation and
  recovery"). Set it back to `embedded` once that release is out.

`attest` and `publish` then leave the draft.

On a failure, `gh run view <id> --log-failed`, find the step, and bring a
diagnosis. In `build`, a core that does not load on Debian 13, or "not built
from the same sources and flavor as the installer", is the Linux core's. No
message carries anything of the key or its password, so the step's error can be
quoted whole. In `sign`:

- *Check the bundle against its checksums*: the artifact `sign` downloaded
  is not what `build` hashed. Do not re-run past it; find what changed it.
- *Sign the installer and Linux core*: the error says which check stopped it.
  An empty `UPDATER_TRUSTED_PUBKEY` means the environment lost its variable. A
  key that is not the one the signature is checked against means the wrong
  secret, or a bridge release without the old key set. A key whose checksum
  fails, a password that does not open it, or scrypt parameters refused are the
  secrets (`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`;
  `docs/releasing.md`, "One-time setup"). A signature that is not RFC 8032's or
  does not verify is a stop for the person, not a re-run. Nothing is signed and
  `latest.json` stays unsigned. An error about the Linux core's file (name,
  size, not an x86-64 ELF) is the build's output, not the key.
- *Sign a copy with a throwaway key* (a dry run off a branch): the signing
  code itself fails; the same would stop a release.

A re-run on the same tag is Actions → Release → Run workflow on the tag with
`dry-run` unchecked (`docs/releasing.md`, "Dry runs").

## 5. Verify the draft

Download into a scratch folder under `test-build/` and check every item; the
commands are in `docs/releasing.md` ("Verifying a release").

```powershell
gh release view v1.2.3 --json isDraft,assets,tagName,body
gh release download v1.2.3 -D test-build/release-v1.2.3
```

- **Assets**, ten: the installer `rm-luna_1.2.3_x64-setup.exe` and the Linux
  core `rm-luna-1.2.3-linux-x86_64`, each with its `.sig`; `latest.json`; from
  the `sbom` job `luna-1.2.3-cargo.cdx.json`,
  `luna-1.2.3-linux-x86_64-cargo.cdx.json`,
  `luna-1.2.3-third-party-notices.txt` and
  `luna-1.2.3-linux-x86_64-third-party-notices.txt`; and `SHA256SUMS`. Nothing
  missing, nothing extra; it is still a draft.
- **SHA256SUMS**: every other asset listed and matching (`sha256sum -c
  SHA256SUMS`, or `Get-FileHash` per line).
- **Attestations**: `gh attestation verify <asset> --repo nrubinmosin/luna
  --signer-workflow nrubinmosin/luna/.github/workflows/release.yml` for each
  asset `SHA256SUMS` lists (the provenance covers those, not the sums file
  itself), and the SBOM attestation on the installer and on the Linux core
  (`--predicate-type https://cyclonedx.org/bom`).
- **latest.json**: `version` is 1.2.3; `platforms.windows-x86_64.url` is
  `https://github.com/nrubinmosin/luna/releases/download/v1.2.3/<installer
  name>`, with no Linux platform; its `signature` equals the `.sig` file's
  contents, compared as strings by a command, not by eye; `core_fingerprint` is
  present; `notes` is the CHANGELOG section's opening paragraph.
- **Updater signatures**: the installer's `.sig` is not empty (only a dry run
  off a branch leaves it so) and verifies against the updater's public key for
  this version and file name, the check every installed Luna makes before it
  installs. Luna likewise verifies the core's `.sig` for its exact version
  before copying the core into an environment. `Assert-ReleaseSignature` makes
  it with OpenSSL 3 or 4 (on PATH, or Git for Windows' own), no build: it holds
  `latest.json`'s version and signature to the `.sig`, the `.sig`'s form and
  trusted comment to this installer, version and core fingerprint, and verifies
  it under the key in `src-tauri/updater.json`. It then verifies the core's
  `.sig` too. Run it from a checkout of the release being verified:

  ```powershell
  . ./scripts/lib.ps1; . ./scripts/release-lib.ps1
  Assert-ReleaseSignature test-build/release-v1.2.3 1.2.3
  ```

  For a bridge release, add `-Pubkey <old key>` using the key that
  `UPDATER_TRUSTED_PUBKEY` held for that run (the core is still checked
  against the embedded key).
- **Notes**: the draft's body is the CHANGELOG section, the sections of any
  version since the last published release, the compare link and the Verify
  block whose `SHA256SUMS` match the asset.
- **Plausibility**: the installer is megabytes, not kilobytes; each SBOM lists
  the project's real dependencies; the third-party notices open with
  `Third-party notices for Luna 1.2.3`, this version, and list the components
  the installer carries, since they are the same file it installs beside
  `rm-luna.exe`; the Linux notices open the same way and cover the core. A
  file that hashes right can still be the wrong file.

Report each check as passed or failed with the evidence (hashes compared,
`gh attestation verify` result lines). Any failure means no publish: find the
cause (the run's logs; `scripts/release-bundle.ps1` writes `latest.json`,
`scripts/release-sign.ps1` its signature) and
propose a fix and a re-run or a new version; never edit an asset of the draft
by hand, which would break its checksums and attestations.

## 6. Publish — only on the person's word

```powershell
gh release edit v1.2.3 --draft=false
```

Then confirm
`https://github.com/nrubinmosin/luna/releases/latest/download/latest.json`
serves the new version.

## The signing key

Rotation, a lost key and a leaked one are in `docs/releasing.md` ("The
signing key: rotation and recovery"). A new key is made with OpenSSL through
the release scripts (`. ./scripts/lib.ps1; . ./scripts/release-lib.ps1;
New-UpdaterKey <file>`: the secret key at `<file>`, private from the start,
and its public half at `<file>.pub`), never in the repository and only when
the person asked for a rotation. Its public half goes into
`src-tauri/updater.json` for the bridge release. That release's installer is
signed with the old key but its Linux core with the new one, so `release` also
needs `LUNA_CORE_SIGNING_PRIVATE_KEY` (and its password, if any) for that run,
removed afterwards.

## Without the workflow

`./scripts/release.ps1 -Local` builds, signs and uploads a **published** release
from this machine, Linux core, `.sig` and notices included (no SBOMs, no
attestations), with the key `-UpdaterKey` or
`LUNA_UPDATER_KEY` names. The build runs in Docker on an export of the commit
(`src-tauri/target/release-source`), never on the checkout, and never sees the
key; nothing it made runs on this machine. `release-sign.ps1` alone reads the
key, signing here with the OpenSSL (3 or 4) Git for Windows carries, found through
`HKLM\SOFTWARE\GitForWindows` (so Git for Windows must be installed for all
users), and the release scripts, as the workflow does. `-SkipBuild` signs only
an export of the same commit, and a `-Local` build starts from a cold target
folder. What only the workflow's fresh runners rule out are the Docker cache
volumes every local build shares (`docs/releasing.md`, "Without the
workflow"). A bridge release of a key rotation takes the old public key as
`-TrustedPubkey` (or `LUNA_UPDATER_TRUSTED_PUBKEY`). It is the fallback when
the workflow cannot run; use it only when the person chose it, and
`-Local -DryRun` first.
