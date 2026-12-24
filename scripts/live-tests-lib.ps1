# The parts of live-tests.ps1 that find a managed CLI on disk, pick the tests to
# run, hold its lock and make and remove its own account, so that
# scripts/live-tests-lib.test.ps1 can run them on made-up input. Needs lib.ps1.

# The executable the test build's managed copy of a CLI starts, or $null when
# the tree names none that is there. `$Root` is the CLI's folder
# (test-build/claude-cli, test-build/codex-cli), `$Bin` the executable's path
# inside a version folder (claude.exe, bin/codex.exe). As cli.rs reads it:
# `state.json` names the current version folder under `versions/`; a tree
# from Luna 0.19, without one yet, names it in the file `current`, which
# 0.20 reads the same way until its first change migrates the tree.
function Get-ManagedCli([string]$Root, [string]$Bin) {
    $record = Join-Path $Root 'state.json'
    $legacy = Join-Path $Root 'current'
    $dir = $null
    if (Test-Path -LiteralPath $record -PathType Leaf) {
        try {
            $dir = (Get-Content -LiteralPath $record -Raw | ConvertFrom-Json -ErrorAction Stop).current.dir
        } catch {
            Write-Warning "$record does not read ($_): the test build rebuilds it at its next start"
            return $null
        }
    } elseif (Test-Path -LiteralPath $legacy -PathType Leaf) {
        $dir = "$(Get-Content -LiteralPath $legacy -TotalCount 1)".Trim()
    }
    # A folder name and nothing else, as cli.rs `plain_name` takes one.
    if (-not $dir -or $dir -isnot [string] -or $dir -in '.', '..' -or $dir.IndexOfAny([char[]]'/\:') -ge 0) { return $null }
    $exe = Join-Path $Root 'versions' $dir $Bin
    if (Test-Path -LiteralPath $exe -PathType Leaf) { return $exe }
    $null
}

# The live tests a test executable holds, read from what `<exe> live::` prints:
# each ignored test with its reason, the one place that says whether it needs a
# sign-in (src-tauri/src/live.rs). Throws where a reason does not say, and
# where the lines read are not as many as libtest says it ignored.
function Get-LiveTests([string[]]$Lines) {
    $read = 0; $ignored = 0; $counted = $false
    foreach ($line in $Lines) {
        if ($line -cmatch '^test result: .*; (\d+) ignored;') { $ignored += [int]$Matches[1]; $counted = $true }
        if ($line -cnotmatch '^test (live::\S+) \.\.\. ignored(?:, (.*))?$') { continue }
        $read++
        $name, $why = $Matches[1], "$($Matches[2])"
        if ($why -cmatch '^live: a child process') { continue }
        if ($why -cnotmatch '^live: (signed in|no sign-in)\b') { throw "$name does not say whether it needs a sign-in: '$why'" }
        [pscustomobject]@{
            Name     = $name
            Provider = if ($name -clike 'live::claude_*') { 'claude' } else { 'codex' }
            SignIn   = $why -cmatch '^live: signed in\b'
            Renew    = $why -cmatch '-Renew\b'
        }
    }
    if (-not $counted) { throw 'the listing ends with no count of the ignored tests' }
    if ($read -ne $ignored) { throw "libtest ignored $ignored tests and $read of their lines were read: one would be left out unsaid" }
}

# Nothing where a run takes $Test, else why it leaves it out; Optional where the
# run is still a full one without it. $SignedIn and $Cli say, by provider,
# whether there is a signed-in account and a CLI to run.
function Get-LiveLeftOut($Test, [hashtable]$SignedIn, [hashtable]$Cli, [bool]$Renew) {
    $who, $option = if ($Test.Provider -eq 'claude') { 'Claude Code', '-ClaudeAccount' } else { 'Codex', '-CodexAccount' }
    $why, $optional = if ($Test.SignIn -and -not $SignedIn[$Test.Provider]) { "no signed-in $who account ($option)", $false }
    elseif (-not $Cli[$Test.Provider]) { "no $who CLI found", $false }
    elseif ($Test.Renew -and -not $Renew) { "it renews the account's token: run with -Renew", $true }
    if ($why) { [pscustomobject]@{ Name = $Test.Name; Why = $why; Optional = $optional } }
}

# A model endpoint on this machine that refuses every request, for an account
# with no sign-in: a turn against it fails at once and is over. Against a port
# nothing listens on Codex waits for the network for good. Stop it when done.
function Start-RefusingEndpoint {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $job = Start-ThreadJob -ArgumentList $listener -ScriptBlock {
        param($listener)
        $answer = [Text.Encoding]::ASCII.GetBytes("HTTP/1.1 400 Bad Request`r`nContent-Length: 0`r`nConnection: close`r`n`r`n")
        while ($true) {
            try { $client = $listener.AcceptTcpClient() } catch { break }
            try {
                $stream = $client.GetStream()
                $stream.ReadTimeout = 5000
                $buffer = [byte[]]::new(65536)
                $null = $stream.Read($buffer, 0, $buffer.Length)
                $stream.Write($answer, 0, $answer.Length)
                # What is left of the request is taken, or closing would reset
                # the connection with the answer unread.
                $client.Client.Shutdown('Send')
                while ($stream.Read($buffer, 0, $buffer.Length) -gt 0) {}
            } catch {
                # A client that went away, or one that keeps its end open.
            } finally {
                $client.Dispose()
            }
        }
    }
    [pscustomobject]@{ Url = "http://127.0.0.1:$($listener.LocalEndpoint.Port)/v1"; Listener = $listener; Job = $job }
}

function Stop-RefusingEndpoint($Endpoint) {
    $Endpoint.Listener.Stop()
    $Endpoint.Job | Wait-Job -Timeout 15 | Out-Null
    $Endpoint.Job | Remove-Job -Force
}

# The one live run of a checkout: two would share the build and the accounts.
# Closing what this returns lets the next one in, and takes the file away.
function Lock-LiveRun([string]$Path) {
    New-Item -ItemType Directory -Force (Split-Path -Parent $Path) | Out-Null
    try { [IO.FileStream]::new($Path, 'OpenOrCreate', 'ReadWrite', 'None', 1, [IO.FileOptions]::DeleteOnClose) }
    catch [IO.IOException], [UnauthorizedAccessException] {
        throw "another live run of this checkout is going ($Path is held): wait for it to end"
    }
}

# The file that says a folder is the script's own account: it removes none without.
$OwnAccountMarker = '.live-tests-account'

# Why the folder at $Path is not the script's to remove; nothing where it is.
function Get-OwnAccountRefusal([string]$Provider, [string]$Path) {
    if (Test-AccountSignedIn $Provider $Path) { return 'it is signed in' }
    if (-not (Test-Path -LiteralPath (Join-Path $Path $OwnAccountMarker) -PathType Leaf)) {
        "it has no $OwnAccountMarker, so this script did not make it"
    }
}

# Removes the script's own account where it still is that: no sign-in has been
# made in it since, and the marker is there. The marker goes last, so what a
# held file leaves behind can be removed by a later run.
function Remove-OwnAccount([string]$Provider, [string]$Path) {
    $why = Get-OwnAccountRefusal $Provider $Path
    if ($why) { Write-Warning "$Path is left where it is: $why"; return }
    Get-ChildItem -LiteralPath $Path -Force | Where-Object Name -ne $OwnAccountMarker |
        Remove-Item -Recurse -Force -ErrorAction Continue
    if (-not (Get-ChildItem -LiteralPath $Path -Force | Where-Object Name -ne $OwnAccountMarker)) {
        Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Continue
    }
}

# An account of the script's own at $Path, empty but for the marker, in place of
# the one a stopped run left. A folder that holds something and is not that
# stops the run.
function New-OwnAccount([string]$Provider, [string]$Path) {
    if ((Test-Path -LiteralPath $Path) -and (Get-ChildItem -LiteralPath $Path -Force)) {
        $why = Get-OwnAccountRefusal $Provider $Path
        if ($why) { throw "$Path is left alone and these tests need it: $why. Move it elsewhere" }
        Remove-OwnAccount $Provider $Path
        if (Test-Path -LiteralPath $Path) { throw "$Path could not be emptied: is a program still using it?" }
    }
    New-Item -ItemType Directory -Force $Path | Out-Null
    Set-Content -LiteralPath (Join-Path $Path $OwnAccountMarker) -Value 'scripts/live-tests.ps1 made this account, and removes it.'
}

# Sets each variable of $Values in this process, an empty or missing value
# unsetting it (.NET would keep an empty one), and returns what was there, to
# be given back to this.
function Set-EnvVars([hashtable]$Values) {
    $before = @{}
    foreach ($name in $Values.Keys) {
        $before[$name] = [Environment]::GetEnvironmentVariable($name)
        if ([string]::IsNullOrEmpty($Values[$name])) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($name, $Values[$name]) }
    }
    $before
}
