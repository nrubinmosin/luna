#Requires -Version 7.4
# Waits for CI (.github/workflows/ci.yml) on GitHub to finish for one commit and
# reports how it ended. The gate a change passes is that run, which starts when
# the branch is pushed. Read-only: it never reruns, cancels or triggers
# anything, and pushes nothing.
#
#   ./scripts/ci-wait.ps1                          HEAD of this checkout, on its branch
#   ./scripts/ci-wait.ps1 -Sha b41a20a3            that commit, on whatever branch it ran
#   ./scripts/ci-wait.ps1 -Branch slice/x -Sha b41a20a3
#
# Waits first for the run to appear (GitHub may lag behind the push), then
# for it to complete. It does not wait out a failing run: each poll reads the
# run's status and jobs in one call, and as soon as a job has failed it reports
# the failure (with the jobs still running) and exits 1. A job that was
# stopped (canceled) while the run goes on counts as a failure too, once it is
# seen on two polls in a row; the run's own canceled conclusion exits 1 at once.
# -WaitAll waits for the whole run instead. A rerun of the run is followed.
# A rate limit from GitHub (HTTP 403/429) is waited out with a growing pause
# (2, 4, 8 minutes, then 10) and is not counted as a gh failure.
# Exit codes:
#   0  the run succeeded; prints its id, url and every job's conclusion
#   1  the run did not succeed (or, without -WaitAll, a job of it failed);
#      prints each failed job with its failing steps and the tail of its log
#   2  -TimeoutMinutes passed first; says what it last saw
#   3  gh is missing or not logged in, or the repository, branch or commit could
#      not be worked out, or gh kept failing
[CmdletBinding()]
param(
    # The commit to wait for, a full sha or a prefix of at least 7 characters;
    # HEAD of this checkout by default.
    [string]$Sha,
    # The branch it was pushed to. By default the checkout's current one, or with
    # -Sha any: the run is then looked up by the commit alone.
    [string]$Branch,
    # owner/name on GitHub; taken from the origin remote by default.
    [string]$Repo,
    [int]$TimeoutMinutes = 120,
    # Seconds between polls; keep it well clear of GitHub's rate limit.
    [int]$PollSeconds = 60,
    # Wait for the whole run even when a job has already failed.
    [switch]$WaitAll,
    # How many lines of each failed job's log are shown (the last ones).
    [int]$LogLines = 40
)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/ci-wait-lib.ps1"

function Stop-Script([int]$Code, [string]$Message) {
    Write-Host $Message -ForegroundColor $(if ($Code -eq 3) { 'Red' } else { 'Yellow' })
    exit $Code
}

# The first line git prints for these arguments; a failed git, or nothing, ends
# the script with $Failure.
function Get-GitLine([string[]]$GitArgs, [string]$Failure) {
    $out = git -C $RepoRoot @GitArgs 2>$null
    if ($LASTEXITCODE -or -not $out) { Stop-Script 3 $Failure }
    "$(@($out)[0])".Trim()
}

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    Stop-Script 3 'gh (the GitHub CLI) is not on PATH: it reads the CI runs. Install it from https://cli.github.com and run `gh auth login`.'
}

$given = [bool]$Sha
if (-not $Sha) { $Sha = Get-GitLine @('rev-parse', 'HEAD') 'git rev-parse HEAD failed: pass -Sha' }
if ($Sha -notmatch '^[0-9a-fA-F]{7,40}$') { Stop-Script 3 "-Sha should be 7 to 40 hex characters, not '$Sha'" }
if (-not $Branch -and $given) {
    $full = Resolve-CiSha $Sha $RepoRoot
    if (-not $full) { Stop-Script 3 "GitHub finds a run by the full sha only, and '$Sha' names no single commit in this checkout: pass all 40 characters, git fetch it, or pass -Branch" }
    $Sha = $full
} elseif (-not $Branch) {
    $Branch = Get-GitLine @('rev-parse', '--abbrev-ref', 'HEAD') 'no current branch (no commit yet): pass -Branch'
    if ($Branch -eq 'HEAD') { Stop-Script 3 'no current branch (a detached HEAD): pass -Branch' }
}
if (-not $Repo) {
    $origin = Get-GitLine @('remote', 'get-url', 'origin') 'no origin remote: pass -Repo owner/name'
    $Repo = Get-RepoFromUrl $origin
    if (-not $Repo) { Stop-Script 3 "origin is not a GitHub URL ($origin): pass -Repo owner/name" }
}

exit (Wait-Ci -Repo $Repo -Branch $Branch -Sha $Sha -TimeoutMinutes $TimeoutMinutes -PollSeconds $PollSeconds -WaitAll $WaitAll.IsPresent -LogLines $LogLines)
