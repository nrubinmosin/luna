#Requires -Version 7.4
# Screenshots of the native window's demo scenes (crates/window/src/demo.rs),
# each one opened over a fake host, off screen and never activated, and its
# frame rendered to a PNG inside the app (Window::render_to_image). Nothing of
# a running Luna is touched, and no other window is: the harness photographs
# only its own.
#
#   ./scripts/gpui-shots.ps1                     every scene, both themes
#   ./scripts/gpui-shots.ps1 -Scenes core-down   those whose name holds it
#   ./scripts/gpui-shots.ps1 -Scenes peek,title  those whose name holds one of them
#   ./scripts/gpui-shots.ps1 -NoBuild            with the harness built last time
#   ./scripts/gpui-shots.ps1 -Fit                the fit check, then the scenes at its sizes
#   ./scripts/gpui-shots.ps1 -Scale 100,125,175  each scene at those window scales
#   ./scripts/gpui-shots.ps1 -Size 683x400       at that window size, in logical pixels
#   ./scripts/gpui-shots.ps1 -Cpus 4             with the containers held to 4 CPUs
#
# The shots are taken by up to four of the harness at once, each with a share
# of the scenes (a shot takes about 5 s).
#
# The harness is an exe of its own, luna-window-shots.exe (the window crate's
# `shots` feature), built in the Windows toolchain image like the test build
# and run here, on this machine's GPU and fonts. The release exe never carries
# it: render_to_image is behind gpui's test support. The shots go to -Out
# (relative to the repo root), named <scene>-<light|dark>.png, and
# <scene>-<light|dark>@<pct>.png at a window scale -Scale names (one of the
# steps in crates/window/src/scale.rs; this machine's text size is left
# out, so a shot is at the scale it names).
#
# -Fit is the check that the window fits small screens: first the window
# crate's fit test (src/fit_tests.rs) in the Linux toolchain image, which
# fails when a control of any scene or popup is out of reach (off the window,
# cut off by the frame round it with no scrolling to it, or squeezed to
# nothing) at any of its sizes; then every scene shot at each of those sizes,
# into -Out/fit as <scene>-<theme>-<w>x<h>.png, to look at. They are shot when
# the fit test fails too, and the script then ends as failed.
param(
    [string]$Out = 'test-build/shots/gpui',
    [string[]]$Scenes = @(),
    [switch]$NoBuild,
    [switch]$Fit,
    # Strings split at commas: `pwsh -File` hands `100,125,175` over whole.
    [string[]]$Scale = @(),
    [string[]]$Size = @(),
    # CPUs the build's and the fit check's containers may use, all when 0;
    # lib.ps1's Get-BuildCpus says how many when not given. The harness runs on
    # this machine, outside them.
    [ValidateRange(0, 1024)]
    [double]$Cpus
)
. "$PSScriptRoot/lib.ps1"

$names = @($Scenes -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$sizes = @($Size -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if (@($sizes -notmatch '^\d+x\d+$')) { throw "-Size takes WIDTHxHEIGHT, such as 683x400, not $($Size -join ',')" }
$percents = @($Scale -split ',' | Where-Object { $_ } | ForEach-Object { [int]$_ })
$cpuArgs = @(if ($PSBoundParameters.ContainsKey('Cpus')) { '--cpus', $Cpus.ToString([cultureinfo]::InvariantCulture) })

$exe = Join-Path $RepoRoot 'test-build/luna-window-shots.exe'
$unfit = $null
if ($Fit) {
    $build = Get-BuildStamp
    Use-BuildLock {
        $image = Build-Image luna-linuxcheck linux-check.Dockerfile
        # Selectors are recorded only in a debug build: the test's own profile.
        # The target volume is every checkout's (lib.ps1 Invoke-LinuxCargo):
        # the crate is built anew from this one's sources.
        try {
            Invoke-LinuxCargo 'fit check' $build $image 'cargo clean --locked -p luna-window && cargo test --locked -p luna-window --lib fit_tests' $cpuArgs
        } catch {
            # The shots show what does not fit: they are taken all the same,
            # and the script fails after them.
            $script:unfit = "$_"
            Write-Host "$script:unfit; the shots at its sizes come next"
        }
    }
}
if (-not $NoBuild) {
    $build = Get-BuildStamp
    Use-BuildLock {
        $image = Build-Image luna-winbuild windows-build.Dockerfile
        # The test build's target dir, already warm with gpui; the `quick`
        # profile is release without its slow link-time optimization.
        Invoke-WinBuild 'shots build' $build $image @'
cd src-tauri
cargo xwin build --locked --profile quick -p luna-window --features shots --bin luna-window-shots --target x86_64-pc-windows-msvc
'@ ($TestBuildEnv + $cpuArgs)
    }
    Copy-Item -Force (Join-Path $RepoRoot 'test-build/target/x86_64-pc-windows-msvc/quick/luna-window-shots.exe') $exe
}
if (-not (Test-Path $exe)) { throw "no $exe yet - run without -NoBuild first" }

$outDir = Join-Path $RepoRoot $Out
if ($Fit) { $outDir = Join-Path $outDir 'fit' }
New-Item -ItemType Directory -Force $outDir | Out-Null
# fit_tests.rs `SIZES`, in logical pixels (the shots take the display's own
# scaling).
if ($Fit -and -not $sizes) { $sizes = '1280x800', '1000x700', '900x600', '1280x720', '1024x600', '1024x576', '853x480', '683x400' }

# One run of the harness for each size and scale, or, where that leaves fewer
# than four to run side by side, four of each with a share of the scenes apiece.
$runs = @(foreach ($at in $(if ($sizes) { $sizes } else { '' })) {
        foreach ($pct in $(if ($percents) { $percents } else { 0 })) {
            $options = @(if ($at) { '--size', $at }; if ($pct) { '--scale', $pct })
            $what = "luna-window-shots$(if ($at) { " at $at" })$(if ($pct) { " at $pct%" })"
            [pscustomobject]@{ What = $what; Options = $options }
        }
    })
$parts = if ($runs.Count -lt 4) { 4 } else { 1 }
$jobs = @(foreach ($run in $runs) {
        foreach ($part in 0..($parts - 1)) {
            $share = @(if ($parts -gt 1) { '--part', "$part/$parts" })
            [pscustomobject]@{ What = $run.What; Arguments = @($run.Options) + $share + @($outDir) + $names }
        }
    })
# What each says is printed as it comes; a failed one does not stop the rest.
$failed = @($jobs | ForEach-Object -ThrottleLimit 4 -Parallel {
        $job = $_
        $arguments = $job.Arguments
        & $using:exe @arguments 2>&1 | ForEach-Object { Write-Host "$_" }
        if ($LASTEXITCODE) { "$($job.What) failed (exit $LASTEXITCODE)" }
    })
if (-not $failed) { Get-ChildItem $outDir -Filter *.png | Sort-Object Name | ForEach-Object { Write-Host "  $($_.Name)" } }
$failed = @($unfit) + @($failed | Select-Object -Unique) | Where-Object { $_ }
if ($failed) { throw ($failed -join '; ') }
