#Requires -Version 7.4
# The steps of the gate: formatting, lints and Rust tests in Docker, and
# PowerShell checks on the host. CI runs these groups by platform
# (.github/workflows/ci.yml), and CI on GitHub is the gate a change passes
# (scripts/ci-wait.ps1 reads it); a run here is for narrowing a failure down,
# one group at a time, as a run that builds holds the machine's build lock
# throughout. `-Group scripts` alone builds nothing and does not wait for it.
#
#   ./scripts/gate.ps1                    the scripts and Linux Rust checks
#   ./scripts/gate.ps1 -Windows           and CI's Windows clippy and
#                                         release-flavor check
#   ./scripts/gate.ps1 -Group scripts     script checks, with no Docker
#   ./scripts/gate.ps1 -Group release     check the Windows release flavor
#
# Stops at the first step that fails and ends on a summary of every step. The
# Windows unit tests are scripts/windows-tests.ps1: they run on a Windows host,
# not in a container.
param(
    [switch]$Windows,
    [ValidateSet('scripts', 'rust', 'windows', 'release')]
    [string[]]$Group = @()
)
. "$PSScriptRoot/lib.ps1"

if (-not $Group) {
    $Group = @('scripts', 'rust')
    # The other lints build the test flavor; only `release` sees what the
    # plain one leaves unused.
    if ($Windows) { $Group += 'windows', 'release' }
}

$build = Get-BuildStamp

# The Rust steps share linux-check's image, volumes and lock (Invoke-LinuxCargo),
# and rebuild the crate itself first, for the reason given there. The images are
# steps of their own, so a broken Dockerfile shows as that.
$images = @{}
$steps = @(
    @{
        Name  = 'toolchain pins agree'
        Group = 'scripts', 'rust', 'windows', 'release'
        Run   = { Assert-ToolchainPins }
    }
    @{
        # The script checks, side by side: each is a process of its own and
        # writes only into folders of its own. A process start is slow on
        # Windows, so one after another they take minutes. All of them run
        # whatever fails, each one's output comes whole as it ends, and the
        # summary gives each its time. One that has not ended by the limit is
        # stopped and fails, with what it had written.
        Name  = 'script tests'
        Group = 'scripts'
        Run   = {
            $shell = (Get-Command sh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
            if (-not $shell -and $IsWindows) {
                # Git for Windows puts git on PATH without its Unix tools.
                $gitRoot = Join-Path (git --exec-path) '../../..' -Resolve
                $shell = Join-Path $gitRoot 'bin/sh.exe'
            }
            if (-not $shell -or -not (Test-Path -LiteralPath $shell -PathType Leaf)) {
                throw 'shell script tests need sh (included with Git for Windows)'
            }
            # The longest first: they start in this order, a processor each.
            $tests = @(
                @{ Name = 'check-private tests'; File = 'scripts/check-private.test.sh' }
                @{ Name = 'gh-private tests'; File = '.agents/hooks/gh-private.test.sh' }
                @{ Name = 'check-commit-msg tests'; File = 'scripts/check-commit-msg.test.sh' }
                @{ Name = 'check-changes tests'; File = 'scripts/check-changes.test.ps1' }
                @{ Name = 'docker-msys tests'; File = '.agents/hooks/docker-msys.test.sh' }
                # The release scripts' logic (release-lib.ps1) is PowerShell,
                # run on the host like the scripts themselves.
                @{ Name = 'release-lib tests'; File = 'scripts/release-lib.test.ps1' }
                # These run check-text.ps1 over the tracked files too.
                @{ Name = 'check-text tests and tracked files'; File = 'scripts/check-text.test.ps1' }
                @{ Name = 'check-changes'; File = 'scripts/check-changes.ps1' }
                @{ Name = 'environment image release tests'; File = 'scripts/env-image-verify.test.ps1' }
                @{ Name = 'toolchain pin tests'; File = 'scripts/toolchain-pins.test.ps1' }
                @{ Name = 'environment cleanup and probe tests'; File = 'scripts/environment-cleanup.test.ps1' }
                @{ Name = 'environment acceptance helper tests'; File = 'scripts/environment-acceptance.test.ps1' }
                @{ Name = 'environment leftovers tests'; File = 'scripts/environment-leftovers.test.ps1' }
                # What ci-wait.ps1 decides on (the run for a commit, the failed
                # jobs), on sample JSON: the script itself needs GitHub.
                @{ Name = 'ci-wait-lib tests'; File = 'scripts/ci-wait-lib.test.ps1' }
                # What the third-party notices are made of (notices-lib.ps1), on
                # a made-up tree: the notices script itself needs the registries.
                @{ Name = 'notices-lib tests'; File = 'scripts/notices-lib.test.ps1' }
                # How live-tests.ps1 finds the test build's managed CLIs, on
                # made-up trees: the live suite itself needs signed-in accounts.
                @{ Name = 'live-tests-lib tests'; File = 'scripts/live-tests-lib.test.ps1' }
                @{ Name = 'check-private-event tests'; File = 'scripts/check-private-event.test.sh' }
                @{ Name = 'nothing private in the tracked files'; File = 'scripts/check-private.sh'; Args = '--tree' }
                @{ Name = 'fake CLI exclusion tests'; File = 'scripts/fake-cli-exclusion.test.sh' }
                @{ Name = 'fake CLI build isolation tests'; File = 'scripts/fake-cli-build.test.ps1' }
                @{ Name = 'Windows test filter tests'; File = 'scripts/windows-tests.test.ps1' }
                @{ Name = 'Linux Cargo lock-wait stream test'; File = 'scripts/linux-cargo.test.ps1'; Args = '-Shell', $shell }
                @{ Name = 'trim-target tests'; File = 'scripts/trim-target.test.sh' }
                @{ Name = 'stale build image tests'; File = 'scripts/build-images.test.ps1' }
                @{ Name = 'build processor limit tests'; File = 'scripts/build-cpus.test.ps1' }
                @{ Name = 'clean.ps1 tests'; File = 'scripts/clean-lib.test.ps1' }
                @{ Name = 'slice branch tests'; File = 'scripts/slice-branches.test.ps1' }
            )
            # The slowest takes about a minute on a runner. A PC building
            # besides gets twice the time; CI ends the whole job after ten.
            $limit = [timespan]::FromMinutes($(if (Test-GitHubRunner) { 5 } else { 10 }))
            Write-Host "side by side: $($tests.Name -join ', ')"
            $broken = [Collections.Generic.List[string]]::new()
            $tests | ForEach-Object -ThrottleLimit ([Environment]::ProcessorCount) -Parallel {
                $test = $_
                $timer = [Diagnostics.Stopwatch]::StartNew()
                $lines = [Collections.Generic.List[string]]::new()
                try {
                    # A process of its own rather than a command of this
                    # pipeline: Ctrl+C then reaches it as it does the gate, and
                    # it cleans up after itself instead of being killed.
                    $file = Join-Path $using:RepoRoot $test.File
                    $start = [Diagnostics.ProcessStartInfo]::new()
                    $stopAt = $using:limit
                    if ($file -like '*.sh') {
                        # A kill from here misses what Git's sh started, which
                        # is no child of it to Windows: timeout stops the whole
                        # group, and the limit below stands behind it.
                        $start.FileName = $using:shell
                        $ahead = '-c', 'command -v timeout >/dev/null && exec timeout -k 5 "$0" sh "$@"; exec sh "$@"',
                            "$($stopAt.TotalSeconds)"
                        $stopAt += [timespan]::FromSeconds(15)
                    } else {
                        $start.FileName = 'pwsh'
                        $ahead = '-NoProfile', '-File'
                    }
                    foreach ($argument in @($ahead) + $file + @($test.Args | Where-Object { $_ })) { $start.ArgumentList.Add($argument) }
                    $start.WorkingDirectory = $using:RepoRoot
                    $start.RedirectStandardOutput = $start.RedirectStandardError = $true
                    $process = [Diagnostics.Process]::Start($start)
                    # Both streams line by line as they come, so that a file
                    # that hangs has still said how far it got.
                    $open = [Collections.Generic.List[IO.StreamReader]]@($process.StandardOutput, $process.StandardError)
                    $reads = [Collections.Generic.List[Threading.Tasks.Task]]::new()
                    foreach ($reader in $open) { $reads.Add($reader.ReadLineAsync()) }
                    $hung = $false
                    while ($open.Count -or -not $process.HasExited) {
                        if ($timer.Elapsed -gt $stopAt) {
                            # What the kill misses can hold a stream open.
                            if ($hung) { break }
                            $hung = $true
                            $process.Kill($true)
                            $stopAt = $timer.Elapsed + [timespan]::FromSeconds(5)
                        }
                        if (-not $open.Count) { Start-Sleep -Milliseconds 100; continue }
                        $i = [Threading.Tasks.Task]::WaitAny($reads.ToArray(), 200)
                        if ($i -lt 0) { continue }
                        $line = $reads[$i].Result
                        if ($null -eq $line) {
                            $open.RemoveAt($i)
                            $reads.RemoveAt($i)
                        } else {
                            $lines.Add($line)
                            $reads[$i] = $open[$i].ReadLineAsync()
                        }
                    }
                    # 124 is timeout's own exit, 137 when it had to kill.
                    if ($process.HasExited -and $process.ExitCode -in 124, 137 -and $timer.Elapsed -ge $using:limit) { $hung = $true }
                    $result = if ($hung) { "FAILED: still running after $($using:limit.TotalSeconds) s, stopped" }
                    elseif ($process.ExitCode) { "FAILED: exit $($process.ExitCode)" }
                    else { 'ok' }
                } catch {
                    $result = "FAILED: $_"
                }
                [pscustomobject]@{ Name = $test.Name; Result = $result; Output = $lines; Time = $timer.Elapsed }
            } | ForEach-Object {
                Write-Host "-- $($_.Name)" -ForegroundColor Cyan
                $_.Output | ForEach-Object { Write-Host $_ }
                if ($_.Result -ne 'ok') {
                    Write-Host "-- $($_.Name): $($_.Result)" -ForegroundColor Red
                    $broken.Add($_.Name)
                }
                $script:results += [pscustomobject]@{ Step = "  $($_.Name)"; Result = $_.Result; Time = '{0:mm\:ss}' -f $_.Time }
            }
            if ($broken) { throw "failed: $($broken -join ', ')" }
        }
    }
    @{
        Name  = 'third-party components listed'
        Group = 'scripts'
        Run   = {
            . (Join-Path $RepoRoot 'scripts/notices-lib.ps1')
            $components = @((Get-Content (Join-Path $RepoRoot 'third-party-licenses/components.json') -Raw | ConvertFrom-Json).components)
            Assert-ComponentTies $components (Get-Content (Join-Path $RepoRoot 'src-tauri/Cargo.lock') -Raw)
        }
    }
    @{
        Name  = 'Linux toolchain image'
        Group = 'rust'
        Run   = { $images.linux = Build-Image luna-linuxcheck linux-check.Dockerfile }
    }
    @{
        # The macOS bundle script (scripts/macos-app.sh), dry-run here; CI's
        # macOS runner makes the real bundle. No volume, no lock.
        Name  = 'macos-app tests'
        Group = 'rust'
        Run   = {
            Invoke-Checked 'macos-app tests' {
                docker run --rm -v "${RepoRoot}:/app:ro" -w /app $images.linux sh scripts/macos-app.test.sh
            }
        }
    }
    @{
        Name  = 'cargo fmt --check'
        Group = 'rust'
        # fmt.ps1 makes what this asks for.
        Run   = { Invoke-LinuxCargo 'cargo fmt' $build $images.linux "$CargoFmt -- --check" }
    }
    @{
        Name  = 'cargo clippy (Linux)'
        Group = 'rust'
        Run   = {
            # The screenshot harness's code only builds with its feature.
            Invoke-LinuxCargo 'cargo clippy' $build $images.linux @"
$CargoClean
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p luna-window --features shots --all-targets -- -D warnings
"@
        }
    }
    @{
        Name  = 'cargo test (Linux)'
        Group = 'rust'
        Run   = {
            Invoke-LinuxCargo 'cargo test' $build $images.linux @"
$CargoClean
cargo test --locked --workspace --lib --bins --tests
"@
        }
    }
    @{
        Name  = 'Windows toolchain image'
        Group = 'windows', 'release'
        Run   = { $images.windows = Build-Image luna-winbuild windows-build.Dockerfile }
    }
    @{
        Name  = 'cargo clippy (Windows)'
        Group = 'windows'
        # The test build's target dir: this checkout's own, and already warm.
        Run   = {
            Invoke-WinBuild 'cargo xwin clippy' $build $images.windows @'
cd src-tauri
cargo xwin clippy --locked --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo xwin clippy --locked -p luna-window --features shots --all-targets --target x86_64-pc-windows-msvc -- -D warnings
'@ $TestBuildEnv
        }
    }
    @{
        Name  = 'cargo check (Windows release)'
        Group = 'release'
        # Use the same image, target and flavor as build-windows.ps1.
        Run   = {
            Invoke-WinBuild 'cargo xwin check' $build $images.windows @'
cd src-tauri
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="$CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS -D warnings"
cargo xwin check --locked --release --lib --bins --target x86_64-pc-windows-msvc
'@
        }
    }
)

$results = @()
$failed = $null
$runSteps = {
    foreach ($step in $steps) {
        if (-not ($step.Group | Where-Object { $_ -in $Group })) { continue }
        if ($failed) {
            $script:results += [pscustomobject]@{ Step = $step.Name; Result = 'not run'; Time = '' }
            continue
        }
        Write-Host "== $($step.Name)" -ForegroundColor Cyan
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $result = 'ok'
        try {
            & $step.Run $step
        } catch {
            $result = "FAILED: $_"
            $script:failed = $step.Name
        }
        $script:results += [pscustomobject]@{
            Step   = $step.Name
            Result = $result
            Time   = '{0:mm\:ss}' -f $timer.Elapsed
        }
    }
}
if ($Group.Count -eq 1 -and $Group[0] -eq 'scripts') {
    & $runSteps
} else {
    Use-BuildLock $runSteps
}

$results | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
if ($failed) {
    Write-Host "gate failed at: $failed" -ForegroundColor Red
    exit 1
}
Write-Host "gate passed ($($Group -join ', '))" -ForegroundColor Green
