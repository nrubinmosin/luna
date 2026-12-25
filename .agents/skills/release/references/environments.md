# Environment images and turning Environments on

`docs/releasing.md` ("Releasing the Docker environment image") is the source of
truth and holds the commands for setup, tagging, verification, recovery and key
rotation; read it before the first step. This is the order of work, what to
check, and where to stop for the person.

The image (`ghcr.io/nrubinmosin/env-luna`) has its own series, `env-v<N>`,
apart from app releases: its tags run `env-image.yml`, and its releases are
prereleases that never become `latest`, so `latest.json` is unaffected.

- [What waits for the person](#what-waits-for-the-person)
- [Bootstrap, once](#bootstrap-once)
- [Releasing an image](#releasing-an-image)
- [The app release that turns Environments on](#the-app-release-that-turns-environments-on)
- [Rotating the image key](#rotating-the-image-key)

## What waits for the person

Creating the image key; creating or changing `env-release`, its secret and
variable, tag rules and immutable releases; creating the locator branch or
moving its pointer; pushing an `env-v<N>` tag; approving `env-release`; making
the GHCR package public or granting access to it; and everything the app
release already reserves for their word. Prepare the exact commands and hand
them over unless they asked for that very step. "Is it set up?" and "is the
image good?" are read-only questions: answer them by looking.

## Bootstrap, once

See what already exists before proposing anything. All of these are read-only,
and a 404 or empty output means that step has not been done:

```powershell
gh api repos/nrubinmosin/luna/environments/env-release
gh secret list --repo nrubinmosin/luna --env env-release      # names only
gh variable list --repo nrubinmosin/luna --env env-release
gh api repos/nrubinmosin/luna/git/ref/heads/environment-image-channel
git ls-remote --tags origin 'env-v*'
git show origin/master:src-tauri/src/environments/image-baseline.json   # null: not enabled
```

Then, in the order of the doc's "Bootstrap once":

1. **`env-release`**: the maintainer as required reviewer, administrator
   bypass prevented, deployment from `env-v*` tags only, and the tag ruleset
   covering those tags. Self-review stays allowed, as on `release`: Luna has
   one maintainer, who both pushes the tag and approves the run, so the
   approval is their deliberate second look, not a second person's.
2. **The image key**: a new Ed25519 key, never the updater's or the Linux
   core's. Have the person run the doc's commands themselves, so the private
   key never passes through a session, in a POSIX shell (they pipe binary,
   which PowerShell would corrupt) and a private folder outside the
   repository. It goes into `env-release` only (secret
   `LUNA_ENV_IMAGE_SIGNING_PEM`, variable `LUNA_ENV_IMAGE_PUBLIC_KEY`), never
   into repository-wide secrets or variables, with a backup in their key store.
   The public key file is needed again to verify images.
3. **The locator branch** `environment-image-channel`, with `env-image.txt`
   holding one LF byte.
4. **GHCR**, after the first image run has created the package: make it
   public, then confirm a pull by digest with an empty Docker configuration
   (`docker --config <empty folder under test-build> pull
   ghcr.io/nrubinmosin/env-luna@sha256:...`). Enable immutable releases. Keep
   the per-run image tags of every digest a supported app still uses.

## Releasing an image

**Before the tag**

- Review `docker/env-luna/min-luna.txt` (the oldest Luna that may use the
  image) and the recipe pins; changes to them land on `master` first.
- Check CI is green on the commit. `env-image.yml` only checks that the commit
  is on `master`, not that CI passed, unlike the app release.
- `N` is the next number above every existing `env-v` tag and release; a number
  is never reused.
- A rehearsal publishes nothing: `./scripts/env-image-dry-run.ps1 -Out
  test-build`, or a dispatch of `env-image.yml` on a branch (throwaway key).
  The local one needs Docker's containerd image store: on the classic store
  buildx exports no manifest and the script stops at "Buildx did not export
  a single platform manifest" (`docs/releasing.md` says how to switch).
- A tag whose run fails is never reused: the next image takes the next
  number (`env-v1` failed before publishing anything, so the first published
  image is `env-v2`).

**Tag**, on the person's word:

```powershell
git fetch origin
git tag -a env-v2 origin/master -m "Luna environment image 2"
git push origin refs/tags/env-v2
gh run list --workflow env-image.yml --branch env-v2
```

**The run** is `verify`, `build` (already pushes the image to GHCR), `attest`,
`sign` (waits for `env-release`), `publish`. There is no draft to look over:
once approved, the run publishes the signed descriptor and moves the channel
pointer, and Lunas with Environments enabled can take the image. So the
approval is the last gate. Tell the person it is waiting and give them, with
evidence:

- the commit `verify` printed, equal to `env-v2^{commit}` and on
  `origin/master`;
- `.github/workflows/env-image.yml`, `scripts/env-image-manifest.ps1` and
  `scripts/env-image-verify.ps1` read at that SHA, not on a moving branch
  (the doc has the snippet), and their diff from the previous `env-v` tag;
- the recipe and snapshot pins, and the digest `build` printed.

**Verify what was published** ("Publish and verify" in the doc):

- the release is a prerelease with the one asset `environment-image.json`, and
  `gh api repos/nrubinmosin/luna/releases/latest --jq .tag_name` still names an
  app `v` tag;
- descriptor and signature: `scripts/env-image-baseline.ps1` over the
  downloaded asset and the public key runs the app's own claim checks. Run it
  from a checkout of the app version that will use the image; its output must
  not exist yet;
- digest: the descriptor's equals the one `build` printed;
- attestation: `Assert-EnvImageProvenance` (from `scripts/env-image-verify.ps1`)
  with the tag, its commit and that digest;
- `env-image.txt` on the locator branch names this tag (or a higher one);
- an anonymous pull by digest works.

Report each as passed or failed with the evidence.

**When it fails.** Read `gh run view <id> --log-failed` and bring a diagnosis.
Before the numbered release exists, a re-run of the failed jobs is possible, on
the person's word. Once it exists, never delete it, replace its asset or re-run
with different bytes: a bad image is superseded by a higher `N`. A pointer that
did not advance is recovered by hand as the doc says, only forward, after
verifying the published asset.

## The app release that turns Environments on

Release builds read `src-tauri/src/environments/image-baseline.json`. While it
is `null` they hide Environments entirely, and they do the same, silently, for
a baseline that does not verify (wrong key or signature, installer contract
other than 1, `min_luna` above the app's version). Test builds show
Environments whatever the file holds, so they prove nothing about this.

**While it is `null`**, an app release is an ordinary one with Environments
hidden. Add no Environments announcement, and if collected changelog entries
speak of Docker environments, point them out to the person: they would
announce something users cannot find.

**To enable them**, after bootstrap and a published, verified image:

1. On the bump branch, named `release/v1.2.3` (exempt from the
   changelog-fragment check that a change to the baseline would otherwise
   need), run `-Bump` so Cargo has the final version.
2. From that checkout, download the descriptor of the chosen `env-v<N>`, verify
   it as above, and copy the `image-baseline.json` the script prepared over
   `src-tauri/src/environments/image-baseline.json`. Never write or edit it by
   hand.
3. Write the user-facing Environments note into the version's section:
   creating environments, switching to them, and image updates. The wave's
   fragments left it for this release.
4. Commit both with the bump.

**The gate before the tag**, on the code being released. Without all three
results, do not tag; say which is missing.

- `./scripts/environment-tests.ps1 -Case EndToEnd -Build` on Docker Desktop
  with the VMM backend, and again with WSL 2. It uses fake CLIs and fixtures in
  a background window. Switching the backend changes the machine, so the person
  does that. The evidence is what the run prints, its last lines naming the
  backend: a run that passed removes its folder, so keep the output. One that
  failed leaves its logs and `acceptance.json` in `test-build/provision-*`.
- `./scripts/environment-tests.ps1 -Case ProviderProbe -Build`, the real
  provider check in a guest (`docs/testing.md`, "Operator probe with real
  providers"). The person runs it themselves: it opens a visible window, needs
  them to sign in to two throwaway accounts and spends real quota. Hand them
  the command and the doc's steps, and ask for the result, including that both
  accounts were deleted and cleanup confirmed.

Neither uses the production key or the published image. Before publishing the
app release, have the draft's installer checked on a throwaway Windows:
Settings shows Environments. Say plainly if that, or a real environment created
from the published image, was not checked.

**Later app releases** keep the baseline: check it is not `null` and compare it
with the last release (`git diff <last release tag> --
src-tauri/src/environments/image-baseline.json`). A newer one is prepared the
same way, never an older image.

## Rotating the image key

Only when the person asked, or the key was lost or stolen ("Rotate or recover
the image key" in the doc). Replace the `env-release` secret and variable,
publish a **higher** `env-v<N>` under the new key with `min_luna` at the
upcoming app version, and ship that app release with its new baseline. Older
apps refuse the new signature and stay on what they had. A stolen key is also
revoked promptly and the affected installations investigated.
