#Requires -Version 7.4
# Tests for ci-wait-lib.ps1, on sample JSON and logs as `gh` prints them.
# Run: pwsh scripts/ci-wait-lib.test.ps1 (the gate runs it with the scripts group)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/ci-wait-lib.ps1"

$failures = 0
function Check([string]$Name, [scriptblock]$Test) {
    try {
        & $Test
        Write-Host "ok   $Name"
    } catch {
        $script:failures++
        Write-Host "FAIL ${Name}: $_" -ForegroundColor Red
    }
}
function Assert-Equal($Actual, $Expected) {
    if ($Actual -cne $Expected) { throw "expected '$Expected', got '$Actual'" }
}
function Assert-Throws([scriptblock]$Block, [string]$Like) {
    try { & $Block } catch {
        if ("$_" -notlike "*$Like*") { throw "threw '$_', not *$Like*" }
        return
    }
    throw 'did not throw'
}

# GitHub's own spelling of a run or job that was stopped.
# lang-check: allow
$stopped = 'cancelled'

$runs = @"
[
  {"databaseId":300,"headSha":"bbbbbbb1111111111111111111111111111111aa","status":"in_progress","conclusion":"","workflowName":"CI","url":"u300"},
  {"databaseId":250,"headSha":"aaaaaaa2222222222222222222222222222222bb","status":"completed","conclusion":"failure","workflowName":"CI","url":"u250"},
  {"databaseId":200,"headSha":"aaaaaaa2222222222222222222222222222222bb","status":"completed","conclusion":"success","workflowName":"Security","url":"u200"},
  {"databaseId":100,"headSha":"aaaaaaa2222222222222222222222222222222bb","status":"completed","conclusion":"$stopped","workflowName":"CI","url":"u100"}
]
"@ | ConvertFrom-Json

Check 'the run is picked by its commit, not by being the newest' {
    Assert-Equal (Select-CiRun $runs 'aaaaaaa2222222222222222222222222222222bb').databaseId 250
    Assert-Equal (Select-CiRun $runs 'bbbbbbb1').databaseId 300
}
Check 'a prefix of the sha matches, in any case' {
    Assert-Equal (Select-CiRun $runs 'AAAAAAA2').databaseId 250
}
Check 'of several runs for one commit the newest wins, another workflow ignored' {
    Assert-Equal (Select-CiRun $runs 'aaaaaaa').databaseId 250
    Assert-Equal (Select-CiRun $runs 'aaaaaaa' 'Security').databaseId 200
}
Check 'no run for a commit gives nothing' {
    Assert-Equal ($null -eq (Select-CiRun $runs 'ccccccc')) $true
    Assert-Equal ($null -eq (Select-CiRun @() 'ccccccc')) $true
}
Check 'a sha too short to tell commits apart is refused' {
    Assert-Throws { Select-CiRun $runs 'aaa' } 'at least 7'
}

Check 'the repository comes out of an origin URL in each form' {
    Assert-Equal (Get-RepoFromUrl 'https://github.com/nrubinmosin/luna.git') 'nrubinmosin/luna'
    Assert-Equal (Get-RepoFromUrl 'https://github.com/nrubinmosin/luna') 'nrubinmosin/luna'
    Assert-Equal (Get-RepoFromUrl 'https://user@github.com/o/r.git') 'o/r'
    Assert-Equal (Get-RepoFromUrl 'git@github.com:o/r.git') 'o/r'
    Assert-Equal (Get-RepoFromUrl 'ssh://git@github.com/o/r.git') 'o/r'
    Assert-Equal ($null -eq (Get-RepoFromUrl 'https://example.com/o/r.git')) $true
    Assert-Equal ($null -eq (Get-RepoFromUrl 'E:\some\path')) $true
}

$jobs = @"
[
  {"name":"frontend","status":"completed","conclusion":"success","steps":[
    {"number":1,"name":"Set up job","conclusion":"success"}]},
  {"name":"rust-linux","status":"completed","conclusion":"failure","steps":[
    {"number":1,"name":"Set up job","conclusion":"success"},
    {"number":3,"name":"Run ./scripts/gate.ps1 -Group rust","conclusion":"failure"},
    {"number":4,"name":"Post Run actions/checkout","conclusion":"skipped"}]},
  {"name":"windows-build","status":"completed","conclusion":"$stopped","steps":[]},
  {"name":"windows-tests","status":"completed","conclusion":"skipped","steps":[]},
  {"name":"extra","status":"in_progress","conclusion":"","steps":[]}
]
"@ | ConvertFrom-Json

Check 'jobs are listed with their conclusion, or their status while running' {
    $lines = @(Format-CiJobs $jobs)
    Assert-Equal $lines.Count 5
    Assert-Equal $lines[0].Trim() 'success        frontend'
    Assert-Equal $lines[4].Trim() 'in_progress    extra'
}
Check 'failed jobs come with their failing steps, skipped ones left out' {
    $lines = @(Format-FailedJobs $jobs)
    Assert-Equal ($lines -join '|') "  rust-linux: failure|    step 3: Run ./scripts/gate.ps1 -Group rust (failure)|  windows-build: $stopped"
}
Check 'no failures give no lines' {
    Assert-Equal @(Format-FailedJobs @($jobs[0], $jobs[3])).Count 0
}

$esc = [char]27
$log = (1..5 | ForEach-Object { "rust-linux`tRun gate`t2026-11-19T17:13:1$($_).0000000Z line $_" }) -join "`r`n"
$log += "`r`nrust-linux`tRun gate`t2026-11-19T17:13:20.0000000Z ${esc}[31merror${esc}[0m: boom`r`n"
$log += "windows-build`tBuild`t2026-11-19T17:13:21.0000000Z only line`r`n"

Check 'a failed log is cut to the last lines of each job, stamps and colors dropped' {
    $lines = @(Format-FailedLog $log 2)
    Assert-Equal ($lines -join '|') '--- rust-linux / Run gate|    (4 earlier lines left out)|line 5|error: boom|--- windows-build / Build|only line'
}
Check 'a log with room for all of it is shown whole' {
    $lines = @(Format-FailedLog $log 40)
    Assert-Equal $lines.Count 9
    Assert-Equal $lines[1] 'line 1'
}
Check 'an empty log gives nothing' {
    Assert-Equal @(Format-FailedLog '').Count 0
}

Check 'a failure is seen in a run that is still going, unfinished jobs left out' {
    $live = @"
[
  {"databaseId":11,"name":"frontend","status":"in_progress","conclusion":"","steps":[
    {"number":2,"name":"Build","conclusion":""}]},
  {"databaseId":12,"name":"rust-linux","status":"completed","conclusion":"failure","steps":[
    {"number":3,"name":"Run gate","conclusion":"failure"},
    {"number":4,"name":"Post","conclusion":""}]},
  {"databaseId":13,"name":"windows-build","status":"queued","conclusion":"","steps":[]}
]
"@ | ConvertFrom-Json
    $failed = @(Get-FailedJobs $live)
    Assert-Equal $failed.Count 1
    Assert-Equal $failed[0].databaseId 12
    Assert-Equal (@(Format-FailedJobs $live) -join '|') '  rust-linux: failure|    step 3: Run gate (failure)'
    $running = @(Format-RunningJobs $live)
    Assert-Equal $running.Count 2
    Assert-Equal $running[0].Trim() 'in_progress    frontend'
    Assert-Equal $running[1].Trim() 'queued         windows-build'
}
Check 'a run going well has no failed jobs' {
    Assert-Equal @(Get-FailedJobs @($jobs[0], $jobs[3], $jobs[4])).Count 0
}

Check 'a log loses real escape codes and the literal ^[ gh prints for them' {
    $lit = "rust-linux`tRun gate`t2026-11-19T17:13:20.0000000Z ^[[31;1merror^[[0m: boom ^[[K done`r`n"
    Assert-Equal (@(Format-FailedLog $lit) -join '|') '--- rust-linux / Run gate|error: boom  done'
    Assert-Equal (Remove-AnsiCodes "${esc}[1mA${esc}[0m ^[[32mB^[[0m [x] ^C") 'A B [x] ^C'
}

Check 'GitHub rate limit answers are told from other failures' {
    Assert-Equal (Test-GhRateLimit 'HTTP 403: API rate limit exceeded for user ID 1. (https://api.github.com/x)') $true
    Assert-Equal (Test-GhRateLimit 'HTTP 429: You have exceeded a secondary rate limit') $true
    Assert-Equal (Test-GhRateLimit 'HTTP 403: You have exceeded a secondary rate limit. Please wait') $true
    Assert-Equal (Test-GhRateLimit 'HTTP 403: Resource not accessible by integration') $false
    Assert-Equal (Test-GhRateLimit 'HTTP 502: Bad Gateway') $false
    Assert-Equal (Test-GhRateLimit 'error connecting to api.github.com') $false
    Assert-Equal (Test-GhRateLimit '') $false
}
Check 'the rate-limit wait doubles from 2 minutes and stops at 10' {
    Assert-Equal ((1..6 | ForEach-Object { Get-RateLimitWaitSeconds $_ }) -join ',') '120,240,480,600,600,600'
}
Check 'gh refusing escape sequences is recognized' {
    Assert-Equal (Test-GhEscapeRefusal 'the response contains terminal escape sequences; use --allow-escape-sequences to print it') $true
    Assert-Equal (Test-GhEscapeRefusal 'HTTP 404: Not Found') $false
}

Check 'a prefix shared by two commits throws with both listed, a longer one picks' {
    $two = @"
[
  {"databaseId":2,"headSha":"abcdef0111111111111111111111111111111111","workflowName":"CI"},
  {"databaseId":1,"headSha":"abcdef0222222222222222222222222222222222","workflowName":"CI"}
]
"@ | ConvertFrom-Json
    Assert-Throws { Select-CiRun $two 'abcdef0' } 'abcdef0222'
    Assert-Equal (Select-CiRun $two 'abcdef01').databaseId 2
}
Check 'a job log from the REST endpoint is cut to its tail, stamps and codes dropped' {
    $raw = (1..5 | ForEach-Object { "2026-11-19T17:13:1$($_).0000000Z line $_" }) -join "`n"
    $raw += "`n2026-11-19T17:13:20.0000000Z ^[[31merror^[[0m: boom`n"
    Assert-Equal (@(Format-JobLogTail 'rust-linux' $raw 2) -join '|') '--- rust-linux|    (4 earlier lines left out)|line 5|error: boom'
    Assert-Equal @(Format-JobLogTail 'x' '').Count 0
}

# The polling loop and its exit codes, with gh, the clock and sleeping replaced:
# a reply script maps a gh command (a fragment of its arguments) to the answers
# it gives in turn, the last one repeating.
$script:clock = [DateTime]'2026-01-01T00:00:00Z'
$script:sleeps = @()
$script:calls = @()
$script:replies = @{}
function Get-CiNow { $script:clock }
function Start-CiSleep([int]$Seconds) { $script:sleeps += $Seconds; $script:clock = $script:clock.AddSeconds($Seconds) }
# The real call, before the replacement below: `gh` is a program here that
# writes to both streams, as gh does beside its JSON.
Check 'what gh says on stderr beside a successful answer is not part of it' {
    $exit = 0
    function gh { pwsh -NoProfile -Command "[Console]::Error.WriteLine('hint: try gh event listen'); '{`"status`":`"completed`"}'; exit $exit" }
    $r = Invoke-Gh @('run', 'view', '1')
    Assert-Equal $r.Code 0
    Assert-Equal (($r.Out -join "`n") | ConvertFrom-Json).status 'completed'
    $exit = 1
    $r = Invoke-Gh @('run', 'view', '1')
    Assert-Equal $r.Code 1
    if (($r.Out -join "`n") -notmatch 'hint: try') { throw "a failed call lost what gh said: $($r.Out)" }
}

function Invoke-Gh([string[]]$GhArgs) {
    $line = $GhArgs -join ' '
    $script:calls += $line
    # The longest fragment that fits wins, so that '--log-failed' beats 'run view'.
    $key = @($script:replies.Keys | Where-Object { $line -like "*$_*" } | Sort-Object Length -Descending)[0]
    if ($key) {
        $queue = @($script:replies[$key])
        $reply = $queue[0]
        if ($queue.Count -gt 1) { $script:replies[$key] = $queue[1..($queue.Count - 1)] }
        return [pscustomobject]$reply
    }
    [pscustomobject]@{ Code = 1; Out = @("no reply scripted for: $line") }
}
function Ok($Text) { @{ Code = 0; Out = @($Text) } }
function Fail($Text) { @{ Code = 1; Out = @($Text) } }
$limit = 'HTTP 403: API rate limit exceeded for user ID 1.'
$listOk = Ok '[{"databaseId":7,"headSha":"aaaaaaa2222222222222222222222222222222bb","status":"in_progress","conclusion":"","workflowName":"CI","url":"u7"}]'
function Get-View([int]$Attempt, [string]$Status, [string]$Conclusion, [string]$JobList, [int]$Id = 7) {
    Ok "{`"databaseId`":$Id,`"attempt`":$Attempt,`"status`":`"$Status`",`"conclusion`":`"$Conclusion`",`"url`":`"u7`",`"jobs`":[$JobList]}"
}
function New-RunList([int[]]$Ids) {
    Ok ('[' + (($Ids | ForEach-Object { "{`"databaseId`":$_,`"headSha`":`"aaaaaaa2222222222222222222222222222222bb`",`"status`":`"in_progress`",`"conclusion`":`"`",`"workflowName`":`"CI`",`"url`":`"u$_`"}" }) -join ',') + ']')
}
function New-Job([int]$Id, [string]$Name, [string]$Status, [string]$Conclusion) {
    "{`"databaseId`":$Id,`"name`":`"$Name`",`"status`":`"$Status`",`"conclusion`":`"$Conclusion`",`"steps`":[{`"number`":3,`"name`":`"Gate`",`"conclusion`":`"$Conclusion`"}]}"
}
function Invoke-Wait([hashtable]$Replies, [hashtable]$Params = @{}) {
    $script:clock = [DateTime]'2026-01-01T00:00:00Z'
    $script:sleeps = @(); $script:calls = @(); $script:replies = $Replies
    $of = @{ Repo = 'o/r'; Branch = 'slice/x'; Sha = 'aaaaaaa2' }
    foreach ($key in $Params.Keys) { $of[$key] = $Params[$key] }
    $out = Wait-Ci @of 6>&1
    [pscustomobject]@{
        Code = [int]@($out | Where-Object { $_ -is [int] })[-1]
        Text = (@($out | Where-Object { $_ -isnot [int] }) | ForEach-Object { "$_" }) -join "`n"
    }
}
$authOk = Ok 'Logged in'
$running = New-Job 1 'frontend' 'in_progress' ''
$bad = New-Job 2 'rust-linux' 'completed' 'failure'
$good = New-Job 3 'scripts' 'completed' 'success'

Check 'a run that succeeds exits 0 with its jobs, after waiting for it' {
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = @((Get-View 1 'in_progress' '' $running), (Get-View 1 'completed' 'success' $good))
    }
    Assert-Equal $r.Code 0
    Assert-Equal ($r.Text -like '*Run 7: success*scripts*') $true
    Assert-Equal ($script:sleeps -join ',') '60'
}
Check 'a failed job ends the wait at once, with the running jobs and its log from the API' {
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = Get-View 1 'in_progress' '' "$running,$bad"
        'actions/jobs/2/logs' = Ok "2026-11-19T17:13:11.0000000Z compiling`n2026-11-19T17:13:12.0000000Z error: boom"
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like '*still going*rust-linux: failure*step 3: Gate*Still running*frontend*--- rust-linux*error: boom*left going*') $true
    Assert-Equal $script:sleeps.Count 0
    Assert-Equal (@($script:calls | Where-Object { $_ -like '*--log-failed*' }).Count) 0
}
Check 'a log the API refuses is said to come when the run ends' {
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = Get-View 1 'in_progress' '' "$running,$bad"
        'actions/jobs/2/logs' = Fail 'HTTP 404: logs are not there yet'
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like '*log available when the run ends*') $true
}
Check '-WaitAll goes on past a failed job and reads the logs once the run is complete' {
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = @((Get-View 1 'in_progress' '' "$running,$bad"), (Get-View 1 'completed' 'failure' "$good,$bad"))
        '--log-failed' = Ok "rust-linux`tGate`t2026-11-19T17:13:12.0000000Z error: boom"
    } @{ WaitAll = $true }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like '*Run 7: failure*--- rust-linux / Gate*error: boom*') $true
    Assert-Equal ($script:sleeps -join ',') '60'
}
Check 'a rerun between polls is followed: the new attempt decides, the old one never does' {
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = @((Get-View 1 'in_progress' '' $running), (Get-View 2 'in_progress' '' $running), (Get-View 2 'completed' 'success' $good))
    }
    Assert-Equal $r.Code 0
    Assert-Equal ($r.Text -like '*following attempt 2*') $true
}
Check 'a run the system canceled exits 1, saying so' {
    $stopped = Get-StoppedConclusion
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = Get-View 1 'completed' $stopped (New-Job 1 'frontend' 'completed' $stopped)
        '--log-failed' = Ok ''
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like "*Run 7: $stopped*") $true
}
Check 'a single stopped job is given one poll before it counts as a failure' {
    $stopped = Get-StoppedConclusion
    $job = New-Job 1 'frontend' 'completed' $stopped
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = @((Get-View 1 'in_progress' '' "$job,$running"), (Get-View 1 'in_progress' '' "$job,$running"))
        'actions/jobs/1/logs' = Fail 'HTTP 404'
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($script:sleeps -join ',') '60'
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = @((Get-View 1 'in_progress' '' "$job,$running"), (Get-View 1 'completed' $stopped "$job"))
        '--log-failed' = Ok ''
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like "*Run 7: $stopped*") $true
    Assert-Equal ($r.Text -like '*still going*') $false
}
Check 'a rate limit is waited out with a growing pause and never counts as a failure' {
    $r = Invoke-Wait @{
        'auth status' = $authOk
        'run list' = @((Fail $limit), (Fail $limit), (Fail $limit), (Fail $limit), (Fail $limit), (Fail $limit), $listOk)
        'run view' = Get-View 1 'completed' 'success' $good
    }
    Assert-Equal $r.Code 0
    Assert-Equal ($script:sleeps -join ',') '120,240,480,600,600,600'
}
Check 'a rate-limited login check waits instead of reporting a missing login' {
    $r = Invoke-Wait @{
        'auth status' = @((Fail $limit), $authOk); 'run list' = $listOk
        'run view' = Get-View 1 'completed' 'success' $good
    }
    Assert-Equal $r.Code 0
    Assert-Equal ($script:sleeps -join ',') '120'
}
Check 'a login check that fails otherwise exits 3' {
    $r = Invoke-Wait @{ 'auth status' = Fail 'You are not logged into any GitHub hosts' }
    Assert-Equal $r.Code 3
    Assert-Equal ($r.Text -like '*not logged in*') $true
}
Check 'waiting out a rate limit stops at the timeout, exit 2' {
    $r = Invoke-Wait @{ 'auth status' = $authOk; 'run list' = Fail $limit } @{ TimeoutMinutes = 5 }
    Assert-Equal $r.Code 2
    Assert-Equal ($r.Text -like '*rate limit*') $true
}
Check 'five failing calls of one kind end the wait with 3, other kinds succeeding between' {
    $r = Invoke-Wait @{ 'auth status' = $authOk; 'run list' = $listOk; 'run view' = Fail 'connection reset' }
    Assert-Equal $r.Code 3
    Assert-Equal (@($script:calls | Where-Object { $_ -like 'run view*' }).Count) 5
    $r = Invoke-Wait @{
        'auth status' = $authOk; 'run list' = $listOk
        'run view' = @((Fail 'x'), (Fail 'x'), (Fail 'x'), (Fail 'x'), (Get-View 1 'in_progress' '' $running), (Fail 'x'), (Fail 'x'), (Get-View 1 'completed' 'success' $good))
    }
    Assert-Equal $r.Code 0
}
Check 'a run that never finishes ends at the timeout with exit 2 and what was last seen' {
    $r = Invoke-Wait @{ 'auth status' = $authOk; 'run list' = $listOk; 'run view' = Get-View 1 'in_progress' '' $running } @{ TimeoutMinutes = 3 }
    Assert-Equal $r.Code 2
    Assert-Equal ($r.Text -like '*Timed out after 3 min*attempt 1*in_progress*') $true
}
Check 'a commit with no run yet is waited for' {
    $r = Invoke-Wait @{
        'auth status' = $authOk
        'run list' = @((Ok '[]'), $listOk)
        'run view' = Get-View 1 'completed' 'success' $good
    }
    Assert-Equal $r.Code 0
    Assert-Equal ($r.Text -like '*no CI run on slice/x at all*') $true
}
Check 'without a branch the run is found by the commit, and its branch is named' {
    $sha = 'aaaaaaa2222222222222222222222222222222bb'
    $list = Ok "[{`"databaseId`":7,`"headSha`":`"$sha`",`"headBranch`":`"slice/other`",`"workflowName`":`"CI`"}]"
    $r = Invoke-Wait @{ 'auth status' = $authOk; "--commit $sha" = @((Ok '[]'), $list); 'run view' = Get-View 1 'completed' 'success' $good } @{ Branch = ''; Sha = $sha }
    Assert-Equal $r.Code 0
    Assert-Equal ($r.Text -like '*no CI run for aaaaaaa2 on any branch yet*run 7 is on branch slice/other*Run 7: success*') $true
    Assert-Equal (@($script:calls | Where-Object { $_ -like '*--branch*' }).Count) 0
}
Check 'a prefix is made a full sha from the checkout, or nothing where it names no commit' {
    $head = "$(git -C $RepoRoot rev-parse HEAD)".Trim()
    Assert-Equal (Resolve-CiSha $head.Substring(0, 12).ToUpperInvariant() $RepoRoot) $head
    Assert-Equal ($null -eq (Resolve-CiSha '0000000' $RepoRoot)) $true
    Assert-Equal (Resolve-CiSha ('0' * 40) $RepoRoot) ('0' * 40)
}
Check 'an ambiguous sha prefix exits 3 naming the commits' {
    $two = Ok '[{"databaseId":7,"headSha":"aaaaaaa2111111111111111111111111111111aa","workflowName":"CI"},{"databaseId":6,"headSha":"aaaaaaa2222222222222222222222222222222bb","workflowName":"CI"}]'
    $r = Invoke-Wait @{ 'auth status' = $authOk; 'run list' = $two }
    Assert-Equal $r.Code 3
    Assert-Equal ($r.Text -like '*aaaaaaa2111*aaaaaaa2222*') $true
}

Check 'a newer run for the same commit is followed, the older one never decides' {
    $r = Invoke-Wait @{
        'auth status' = $authOk
        'run list' = @((New-RunList 7), (New-RunList 9, 7))
        'run view 7' = Get-View 1 'in_progress' '' $running
        'run view 9' = Get-View 1 'completed' 'failure' "$good,$bad" 9
        '--log-failed' = Ok ''
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like '*newer run for this commit, 9*Run 9: failure*') $true
}
Check 'a run that completed is checked against a newer one before it counts as success' {
    $r = Invoke-Wait @{
        'auth status' = $authOk
        'run list' = @((New-RunList 7), (New-RunList 9, 7))
        'run view 7' = Get-View 1 'completed' 'success' $good
        'run view 9' = @((Get-View 1 'in_progress' '' $running 9), (Get-View 1 'completed' 'failure' "$bad" 9))
        '--log-failed' = Ok ''
    }
    Assert-Equal $r.Code 1
    Assert-Equal ($r.Text -like '*newer run for this commit, 9*Run 9: failure*') $true
}
Check 'the last pause before the deadline is cut to what is left, for a final poll' {
    $r = Invoke-Wait @{ 'auth status' = $authOk; 'run list' = $listOk; 'run view' = Get-View 1 'in_progress' '' $running } @{ TimeoutMinutes = 2; PollSeconds = 50 }
    Assert-Equal $r.Code 2
    Assert-Equal ($script:sleeps -join ',') '50,50,20'
    Assert-Equal (@($script:calls | Where-Object { $_ -like 'run view*' }).Count) 4
}
Check 'a rate-limit pause crossing the deadline is cut too' {
    $r = Invoke-Wait @{ 'auth status' = $authOk; 'run list' = Fail $limit } @{ TimeoutMinutes = 5 }
    Assert-Equal $r.Code 2
    Assert-Equal ($script:sleeps -join ',') '120,180'
}
Check 'a job log tail ends at the last ##[error] line, not the cleanup after it' {
    $raw = (@('step one', '##[error]Process completed with exit code 1.', 'Post job cleanup.', 'Cleaning up orphan processes') | ForEach-Object { "2026-11-19T17:13:11.0000000Z $_" }) -join "`n"
    Assert-Equal (@(Format-JobLogTail 'j' $raw 40) -join '|') '--- j|step one|##[error]Process completed with exit code 1.'
}

if ($failures) { Write-Host "$failures failed" -ForegroundColor Red; exit 1 }
Write-Host 'all passed'
