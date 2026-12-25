# The parts of ci-wait.ps1 that decide rather than talk to GitHub, so that
# scripts/ci-wait-lib.test.ps1 can run them on sample JSON from `gh`.

# "owner/name" from a remote URL (https or ssh form, with or without .git), or
# $null when it is not a GitHub one.
function Get-RepoFromUrl([string]$Url) {
    if ($Url -match '^(?:https?://(?:[^/@]+@)?github\.com/|(?:ssh://)?git@github\.com[:/])(?<repo>[^/\s]+/[^/\s]+?)(?:\.git)?/?$') {
        return $Matches.repo
    }
    $null
}

# The full sha of a commit given by a prefix, from the checkout at $Root; a full
# one is taken as it is, there or not. $null when the prefix fits no commit there,
# or several.
function Resolve-CiSha([string]$Sha, [string]$Root) {
    if ($Sha.Length -eq 40) { return $Sha.ToLowerInvariant() }
    $full = git -C $Root rev-parse --verify --quiet "$Sha^{commit}" 2>$null
    if ($LASTEXITCODE) { return $null }
    "$full".Trim()
}

# The ci.yml run for a commit among what `gh run list` returned for a branch, or
# for the commit: one whose head is $Sha (a full sha, or a prefix of at least 7 characters).
# Several runs can share a commit (a rerun, a push and a pull request): the
# newest, by id, is the one that counts. $null when there is none yet. A prefix
# that fits runs of different commits is refused, naming them.
function Select-CiRun($Runs, [string]$Sha, [string]$Workflow = 'CI') {
    if ($Sha.Length -lt 7) { throw "a sha of at least 7 characters is needed, not '$Sha'" }
    $found = @($Runs |
        Where-Object { $_.workflowName -eq $Workflow -and $_.headSha -and $_.headSha.StartsWith($Sha, [StringComparison]::OrdinalIgnoreCase) })
    $heads = @($found | ForEach-Object { $_.headSha.ToLowerInvariant() } | Select-Object -Unique)
    if ($heads.Count -gt 1) { throw "the sha prefix '$Sha' fits runs of several commits ($($heads -join ', ')): pass more of it" }
    $found | Sort-Object { [long]$_.databaseId } -Descending | Select-Object -First 1
}

# One line per job of a run (`gh run view --json jobs`): its name and what it
# ended in, or where it still is.
function Format-CiJobs($Jobs) {
    foreach ($job in $Jobs) {
        $state = if ($job.conclusion) { $job.conclusion } else { $job.status }
        '  {0,-14} {1}' -f $state, $job.name
    }
}

# True for a job or step conclusion that counts as a failure. Skipped and
# neutral are not; an empty one is a job or step that has not finished.
function Test-BadConclusion($Conclusion) {
    $Conclusion -and $Conclusion -notin @('success', 'skipped', 'neutral')
}

# The jobs of a run that have ended in a failure so far; unfinished ones are
# never in it, so it can be asked of a run that is still going.
function Get-FailedJobs($Jobs) {
    @($Jobs | Where-Object { Test-BadConclusion $_.conclusion })
}

# What failed in a run: each job that did not succeed with the steps that did
# not, as lines. Skipped jobs and steps are not failures; a job that failed
# without a failing step (a runner lost, a timeout) is listed as it is.
function Format-FailedJobs($Jobs) {
    foreach ($job in Get-FailedJobs $Jobs) {
        "  $($job.name): $($job.conclusion)"
        foreach ($step in $job.steps | Where-Object { Test-BadConclusion $_.conclusion }) {
            "    step $($step.number): $($step.name) ($($step.conclusion))"
        }
    }
}

# The jobs of a run that have not completed yet, as lines (name and status).
function Format-RunningJobs($Jobs) {
    foreach ($job in $Jobs | Where-Object { $_.status -ne 'completed' }) {
        '  {0,-14} {1}' -f $job.status, $job.name
    }
}

# True when the text of a failed gh call is GitHub's rate limit (HTTP 403 or 429,
# primary or secondary): a reason to wait, not a failure of the call.
function Test-GhRateLimit([string]$Text) {
    $Text -match '(?i)rate limit' -and $Text -match '(?i)\b(403|429)\b|API rate limit exceeded|secondary rate limit'
}

# True when gh refused to print a response because it holds terminal escape
# sequences and asks for --allow-escape-sequences.
function Test-GhEscapeRefusal([string]$Text) {
    $Text -match 'allow-escape-sequences'
}

# Seconds to wait after the Nth rate-limit answer in a row (1-based): 2, 4, 8
# minutes, then 10 at the most.
function Get-RateLimitWaitSeconds([int]$Attempt) {
    [int][Math]::Min(600, 120 * [Math]::Pow(2, [Math]::Max(0, $Attempt - 1)))
}

# Text without terminal color codes, whether a real ESC or the literal "^["
# that gh on this PC prints in its place.
function Remove-AnsiCodes([string]$Text) {
    $Text -replace "$([char]27)\[[0-9;]*[A-Za-z]", '' -replace '\^\[\[[0-9;]*[A-Za-z]', ''
}

# `gh run view --log-failed`'s lines ("job<TAB>step<TAB>timestamp text") cut to
# the last $Lines of each job, which is where a failure is reported, under a
# heading of the job and step; the timestamp and any color codes are dropped.
function Format-FailedLog([string]$Log, [int]$Lines = 40) {
    $groups = [ordered]@{}
    foreach ($line in $Log -split "\r?\n") {
        $parts = $line -split "`t", 3
        if ($parts.Count -lt 3) { continue }
        $key = "$($parts[0]) / $($parts[1])"
        if (-not $groups.Contains($key)) { $groups[$key] = [System.Collections.Generic.List[string]]::new() }
        $text = Remove-AnsiCodes ($parts[2] -replace '^\S+Z ?', '')
        $groups[$key].Add($text)
    }
    foreach ($key in $groups.Keys) {
        $all = $groups[$key]
        "--- $key"
        if ($all.Count -gt $Lines) { "    ($($all.Count - $Lines) earlier lines left out)" }
        $all | Select-Object -Last $Lines
    }
}

# Cut from a job's whole log (the REST endpoint's text, "timestamp text" lines) to
# its last $Lines up to the last ##[error] line, where the failure is, not the
# post-job cleanup after it, under a heading with the job's name; stamps and
# color codes are dropped.
function Format-JobLogTail([string]$Name, [string]$Log, [int]$Lines = 40) {
    $all = @($Log -split "\r?\n" | Where-Object { $_ } | ForEach-Object { Remove-AnsiCodes ($_ -replace '^\S+Z ?', '') })
    $lastError = -1
    for ($i = 0; $i -lt $all.Count; $i++) { if ($all[$i] -match '##\[error\]') { $lastError = $i } }
    if ($lastError -ge 0) { $all = @($all[0..$lastError]) }
    if (-not $all) { return }
    "--- $Name"
    if ($all.Count -gt $Lines) { "    ($($all.Count - $Lines) earlier lines left out)" }
    $all | Select-Object -Last $Lines
}

# What a run's own conclusion says when it was stopped; GitHub's spelling.
function Get-StoppedConclusion { 'cancelled' } # lang-check: allow

# --- The wait itself. Everything that talks to gh, the clock or sleeping goes
# through Invoke-Gh, Get-CiNow and Start-CiSleep, which the tests replace.

function Get-CiNow { [DateTime]::UtcNow }
function Start-CiSleep([int]$Seconds) { Start-Sleep -Seconds $Seconds }

# Ends the wait with an exit code and a message; Wait-Ci turns it into its result.
function Stop-Ci([int]$Code, [string]$Message) {
    $e = [System.Exception]::new($Message)
    $e.Data['ExitCode'] = $Code
    throw $e
}

# Whether this gh's subcommand takes --allow-escape-sequences (gh 2.108 does not
# know it on `run view`); asked once per subcommand.
$script:CiEscapeFlag = @{}
function Test-GhEscapeFlag([string[]]$GhArgs) {
    [string[]]$words = if ($GhArgs[0] -eq 'run') { $GhArgs[0], $GhArgs[1] } else { $GhArgs[0] }
    $key = $words -join ' '
    if (-not $script:CiEscapeFlag.ContainsKey($key)) {
        $help = gh @words --help 2>&1
        $script:CiEscapeFlag[$key] = ($help -join "`n") -match 'allow-escape-sequences'
    }
    $script:CiEscapeFlag[$key]
}

# Runs gh; when it refuses a response for its terminal escape sequences, once
# more with the flag it names, if this gh has it. Out is what a successful call
# printed, without what it said on stderr beside it (a hint to try another
# command, on a branch with an open pull request), which would leave its JSON
# unreadable; a failed call's Out has both, for its message.
function Invoke-Gh([string[]]$GhArgs) {
    $out = gh @GhArgs 2>&1
    $code = $LASTEXITCODE
    if ($code -and (Test-GhEscapeRefusal ($out -join "`n")) -and (Test-GhEscapeFlag $GhArgs)) {
        $out = gh @GhArgs --allow-escape-sequences 2>&1
        $code = $LASTEXITCODE
    }
    if (-not $code) { $out = @($out | Where-Object { $_ -isnot [System.Management.Automation.ErrorRecord] }) }
    [pscustomobject]@{ Code = $code; Out = $out }
}

# Invoke-Gh, but a rate limit is waited out (and the call made again) rather
# than returned; the deadline bounds the waiting.
function Invoke-GhPatient($Ctx, [string[]]$GhArgs) {
    while ($true) {
        $r = Invoke-Gh $GhArgs
        if (-not $r.Code) { $Ctx.RateHits = 0; return $r }
        $text = ($r.Out -join "`n").Trim()
        if (-not (Test-GhRateLimit $text)) { return $r }
        $Ctx.RateHits++
        $wait = Get-RateLimitWaitSeconds $Ctx.RateHits
        $remaining = ($Ctx.Deadline - (Get-CiNow)).TotalSeconds
        if ($remaining -le 0) {
            Stop-Ci 2 "Timed out after $($Ctx.TimeoutMinutes) min, waiting out GitHub's rate limit. Last seen: $($Ctx.Last). Nothing was rerun or canceled."
        }
        # A pause that would cross the deadline is cut to what is left, for one more try.
        $wait = [int][Math]::Ceiling([Math]::Min($wait, $remaining))
        Write-Host "GitHub's rate limit is hit; waiting $([Math]::Round($wait / 60, 1)) min: $($text -replace '\s+', ' ')" -ForegroundColor DarkYellow
        Start-CiSleep $wait
    }
}

# gh's JSON, parsed and held in a .Json property (an empty list is nothing to
# return otherwise), or $null for a failed call, which is tried again at the
# next poll. Failures are counted per kind of call, so that successful calls of
# another kind do not hide a kind that keeps failing; five in a row end the wait.
function Get-CiJson($Ctx, [string]$Kind, [string[]]$GhArgs) {
    $r = Invoke-GhPatient $Ctx $GhArgs
    $text = ($r.Out -join "`n").Trim()
    if (-not $r.Code) {
        try {
            $json = $text | ConvertFrom-Json
            $Ctx.Failures[$Kind] = 0
            return [pscustomobject]@{ Json = $json }
        } catch {
            $text = "unreadable answer: $text"
        }
    }
    $Ctx.Failures[$Kind] = 1 + [int]$Ctx.Failures[$Kind]
    if ($Ctx.Failures[$Kind] -ge 5) { Stop-Ci 3 "gh failed five times in a row ($Kind), last: gh $($GhArgs -join ' ')`n$text" }
    Write-Host "gh failed (will retry): $($text -replace '\s+', ' ')" -ForegroundColor DarkYellow
    $null
}

# Prints a run that did not succeed: its jobs, what failed, what still runs and
# the failed logs. $Running says the run has not ended: its logs then come from
# the job log endpoint, which GitHub answers while the run goes on.
function Write-RunFailure($Ctx, $Run, $Jobs, [bool]$Running) {
    Write-Host ''
    Write-Host "Run $($Run.databaseId): $(if ($Running) { 'a job has failed, the run is still going' } else { $Run.conclusion })"
    Write-Host $Run.url
    Format-CiJobs $Jobs | Write-Host
    Write-Host ''
    Write-Host 'Failed:' -ForegroundColor Red
    Format-FailedJobs $Jobs | Write-Host
    if (-not $Running) {
        $r = Invoke-Gh @('run', 'view', "$($Run.databaseId)", '-R', $Ctx.Repo, '--log-failed')
        if ($r.Code) {
            Write-Host "(the failed logs could not be read: $(($r.Out -join ' ').Trim()); see $($Run.url))"
        } else {
            Write-Host ''
            Format-FailedLog ($r.Out -join "`n") $Ctx.LogLines | Write-Host
        }
        return
    }
    $unfinished = @(Format-RunningJobs $Jobs)
    if ($unfinished) {
        Write-Host ''
        Write-Host 'Still running (not waited for):'
        $unfinished | Write-Host
    }
    foreach ($job in Get-FailedJobs $Jobs | Select-Object -First 3) {
        $r = Invoke-Gh @('api', "repos/$($Ctx.Repo)/actions/jobs/$($job.databaseId)/logs")
        Write-Host ''
        if ($r.Code -or -not $r.Out) {
            Write-Host "($($job.name): log available when the run ends: $(($r.Out -join ' ').Trim()); see $($Run.url))"
        } else {
            Format-JobLogTail $job.name ($r.Out -join "`n") $Ctx.LogLines | Write-Host
        }
    }
    Write-Host ''
    Write-Host 'The run was left going; nothing was rerun or canceled. -WaitAll waits for all of it.'
}

# The newest ci.yml run of the commit when it is newer than $RunId (or when there
# is no $RunId yet), else $null; also $null when the list could not be read. When
# no run exists yet it sets what was last seen.
function Get-NewerCiRun($Ctx, [string]$Branch, [string]$Sha, [string]$Short, $RunId) {
    # Without a branch GitHub is asked for the commit, by its full sha.
    $by = if ($Branch) { '--branch', $Branch } else { '--commit', $Sha }
    $runs = Get-CiJson $Ctx 'list' (@('run', 'list', '-R', $Ctx.Repo) + $by + @('--workflow', 'ci.yml', '--limit', '50',
            '--json', 'databaseId,headSha,headBranch,status,conclusion,workflowName,url'))
    if ($null -eq $runs) { return $null }
    $runs = @($runs.Json)
    try { $run = Select-CiRun $runs $Sha } catch { Stop-Ci 3 $_.Exception.Message }
    if ($run) {
        if (-not $RunId -or [long]$run.databaseId -gt [long]$RunId) { return $run }
        return $null
    }
    if (-not $RunId) {
        $newest = @($runs | Sort-Object { [long]$_.databaseId } -Descending | Select-Object -First 1)
        $Ctx.Last = if (-not $Branch) { "no CI run for $Short on any branch yet (is it the tip of a push?)" } elseif ($newest) { "no CI run for $Short on $Branch ($(@($runs).Count) runs there, the newest for $($newest[0].headSha.Substring(0, 8)))" } else { "no CI run on $Branch at all" }
    }
    $null
}

function Wait-CiRun($Ctx, [string]$Branch, [string]$Sha, [int]$PollSeconds, [bool]$WaitAll) {
    $Repo = $Ctx.Repo
    # gh's own message says which account or host is the problem.
    $auth = Invoke-GhPatient $Ctx @('auth', 'status')
    if ($auth.Code) { Stop-Ci 3 "gh is not logged in (run 'gh auth login'):`n$($auth.Out -join "`n")" }

    $short = $Sha.Substring(0, [Math]::Min(8, $Sha.Length))
    Write-Host "Waiting for CI on $Repo, $(if ($Branch) { "branch $Branch" } else { 'any branch' }), commit $short (up to $($Ctx.TimeoutMinutes) min)"
    $runId = $null
    $attempt = $null
    $lastPrinted = $null
    $stoppedPolls = 0
    while ($true) {
        # The commit can have several runs (a push and a pull request): the
        # newest is followed, so each poll looks again, not only until one is found.
        $found = Get-NewerCiRun $Ctx $Branch $Sha $short $runId
        if ($found) {
            if ($runId) { Write-Host "a newer run for this commit, $($found.databaseId): following it instead of $runId" }
            elseif (-not $Branch) { Write-Host "run $($found.databaseId) is on branch $($found.headBranch)" }
            $runId = $found.databaseId
            $attempt = $null
            $stoppedPolls = 0
        }
        if ($runId) {
            # One call answers for status, conclusion, attempt and jobs, so they
            # always belong together: a rerun between two calls cannot pair the
            # old attempt's conclusion with the new one's jobs.
            $view = Get-CiJson $Ctx 'view' @('run', 'view', "$runId", '-R', $Repo, '--json', 'databaseId,attempt,status,conclusion,url,jobs')
            if ($null -ne $view) {
                $view = $view.Json
                if ($null -ne $attempt -and $view.attempt -ne $attempt) {
                    Write-Host "run $runId was run again: following attempt $($view.attempt)"
                    $stoppedPolls = 0
                }
                $attempt = $view.attempt
                $Ctx.Last = "run $runId (attempt $attempt): $($view.status)"
                if ($view.status -eq 'completed') {
                    Write-Host "$((Get-Date).ToString('HH:mm:ss'))  $($Ctx.Last)"
                    # A run started since the last look would be the one that counts.
                    $found = Get-NewerCiRun $Ctx $Branch $Sha $short $runId
                    if ($found) {
                        Write-Host "a newer run for this commit, $($found.databaseId): following it instead of $runId"
                        $runId = $found.databaseId
                        $attempt = $null
                        $stoppedPolls = 0
                        continue
                    }
                    if ($view.conclusion -eq 'success') {
                        Write-Host ''
                        Write-Host "Run $($view.databaseId): $($view.conclusion)"
                        Write-Host $view.url
                        Format-CiJobs $view.jobs | Write-Host
                        return 0
                    }
                    Write-RunFailure $Ctx $view $view.jobs $false
                    return 1
                }
                if (-not $WaitAll) {
                    $failed = @(Get-FailedJobs $view.jobs)
                    if ($failed) {
                        # A job stopped while the run goes on may be a newer push
                        # taking the run down, which the run's own conclusion
                        # settles at the next poll; stopped jobs alone are given
                        # that one poll, any other failure ends the wait now.
                        $onlyStopped = -not ($failed | Where-Object { $_.conclusion -ne (Get-StoppedConclusion) })
                        if ($onlyStopped -and $stoppedPolls -lt 1) {
                            $stoppedPolls++
                        } else {
                            Write-RunFailure $Ctx $view $view.jobs $true
                            return 1
                        }
                    } else {
                        $stoppedPolls = 0
                    }
                }
            }
        }
        if ($Ctx.Last -ne $lastPrinted) {
            Write-Host "$((Get-Date).ToString('HH:mm:ss'))  $($Ctx.Last)"
            $lastPrinted = $Ctx.Last
        }
        $remaining = ($Ctx.Deadline - (Get-CiNow)).TotalSeconds
        if ($remaining -le 0) {
            Stop-Ci 2 "Timed out after $($Ctx.TimeoutMinutes) min. Last seen: $($Ctx.Last). Nothing was rerun or canceled."
        }
        # The last pause is cut to what is left, so that the deadline gets a final poll.
        Start-CiSleep ([int][Math]::Ceiling([Math]::Min($PollSeconds, $remaining)))
    }
}

# Waits for the CI run of a commit and prints how it ended; returns the exit code
# of ci-wait.ps1 (0 success, 1 failed, 2 timeout, 3 gh or the arguments).
function Wait-Ci([string]$Repo, [string]$Branch, [string]$Sha, [int]$TimeoutMinutes = 120, [int]$PollSeconds = 60, [bool]$WaitAll = $false, [int]$LogLines = 40) {
    $ctx = @{
        Repo = $Repo; TimeoutMinutes = $TimeoutMinutes; LogLines = $LogLines
        Deadline = (Get-CiNow).AddMinutes($TimeoutMinutes)
        Last = 'nothing yet'; RateHits = 0; Failures = @{}
    }
    try {
        return (Wait-CiRun $ctx $Branch $Sha $PollSeconds $WaitAll)
    } catch {
        if (-not $_.Exception.Data.Contains('ExitCode')) { throw }
        $code = [int]$_.Exception.Data['ExitCode']
        Write-Host $_.Exception.Message -ForegroundColor $(if ($code -eq 3) { 'Red' } else { 'Yellow' })
        return $code
    }
}
