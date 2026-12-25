#Requires -Version 7.4
# Builds and runs the test flavor without a window, real CLI, or credentials.
# Also checks the final non-test binary for the fake's command and selection keys.
param(
    [Parameter(Mandatory)]
    [ValidateSet('Windows', 'Linux')]
    [string]$Platform
)
. "$PSScriptRoot/lib.ps1"

$build = Get-BuildStamp
if ($Platform -eq 'Linux') {
    Use-BuildLock {
        $image = Build-Image luna-linuxcheck linux-check.Dockerfile
        Invoke-LinuxCargo 'Linux fake CLI smoke' $build $image @'
CARGO_CLEAN
timeout 1800 cargo build --locked --bin luna
stage=$(mktemp -d /tmp/fake-cli-XXXXXXXX)
trap 'rm -rf -- "$stage"' EXIT
mkdir "$stage/test-build"
printf 'luna disposable fake accounts v1\n' > "$stage/test-build/luna-test-fake-root"
mkdir "$stage/test-build/accounts"
cp /target/debug/luna "$stage/test-build/luna"
chown -R nobody:nogroup "$stage"
timeout -k 5 180 runuser -u nobody -- env LUNA_FAKE_CLI=1 "$stage/test-build/luna" fake-cli-check
test ! -L /target/fake-cli-release
export LUNA_FLAVOR=release CARGO_TARGET_DIR=/target/fake-cli-release
CARGO_CLEAN
timeout 1800 cargo build --locked --bin luna
cmp "$stage/test-build/luna" /target/debug/luna
sh /app/scripts/fake-cli-exclusion.sh "$stage/test-build/luna" /target/fake-cli-release/debug/luna
echo 'Linux non-test binary excludes the fake dispatcher and selector'
'@.Replace('CARGO_CLEAN', $CargoClean)
    }
    return
}

if (-not $IsWindows) { throw '-Platform Windows needs a Windows host to run ConPTY' }
$testBuild = Join-Path $RepoRoot 'test-build'
New-Item -ItemType Directory -Force $testBuild | Out-Null
if ((Get-Item -LiteralPath $testBuild).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "Refusing to stage through a junction or symlink: $testBuild"
}
$name = "fake-cli-$([Guid]::NewGuid().ToString('n'))"
$stage = Join-Path $testBuild $name
$exe = Join-Path $stage 'test-build/luna.exe'
New-Item -ItemType Directory (Split-Path $exe) -Force | Out-Null
try {
    New-Item -ItemType Directory (Join-Path $stage 'test-build/accounts') | Out-Null
    [IO.File]::WriteAllText((Join-Path $stage 'test-build/luna-test-fake-root'), "luna disposable fake accounts v1`r`n")
    # The smoke runs a test build. The exclusion check after it is about the
    # exe a release ships, so that one is always built as a release is.
    $testProfile = Get-TestProfile
    Use-BuildLock {
        $image = Build-Image luna-winbuild windows-build.Dockerfile
        Invoke-WinBuild 'Windows fake CLI smoke build' $build $image @"
cd src-tauri
timeout 1800 cargo xwin build --locked --profile $testProfile --bin luna --target x86_64-pc-windows-msvc
cp /app/test-build/target/x86_64-pc-windows-msvc/$testProfile/luna.exe /app/test-build/$name/test-build/luna.exe
"@ $TestBuildEnv
    }
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.ArgumentList.Add('fake-cli-check')
    $start.CreateNoWindow = $true
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['LUNA_FAKE_CLI'] = '1'
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(180000)) { throw 'Windows fake CLI smoke timed out' }
        Write-Host ($stdout.GetAwaiter().GetResult())
        Write-Host ($stderr.GetAwaiter().GetResult())
        if ($process.ExitCode) { throw "Windows fake CLI smoke failed (exit $($process.ExitCode))" }
    } finally {
        if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
    }
    Use-BuildLock {
        $image = Build-Image luna-winbuild windows-build.Dockerfile
        $releaseTarget = Get-Item -LiteralPath (Join-Path $testBuild 'fake-cli-release-target') -ErrorAction SilentlyContinue
        if ($releaseTarget -and ($releaseTarget.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'The fake exclusion target must not link to another target'
        }
        $releaseBuild = @'
cd src-tauri
test_exe=/app/test-build/target/x86_64-pc-windows-msvc/TEST_PROFILE/luna.exe
before=$(sha256sum "$test_exe")
timeout 1800 cargo xwin build --locked --release --bin luna --target x86_64-pc-windows-msvc
test "$before" = "$(sha256sum "$test_exe")"
cp /app/test-build/fake-cli-release-target/x86_64-pc-windows-msvc/release/luna.exe /app/test-build/STAGE/release.exe
'@
        Invoke-WinBuild 'Windows release fake exclusion check' $build $image ($releaseBuild.Replace('STAGE', $name).Replace('TEST_PROFILE', $testProfile)) @(
            '-e', 'LUNA_FLAVOR=release', '-e', 'CARGO_TARGET_DIR=/app/test-build/fake-cli-release-target'
        )
    }
    $positive = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe))
    $negative = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes((Join-Path $stage 'release.exe')))
    foreach ($marker in 'fake-cli-check', 'fake-cli-provision', 'luna-test-fake-cli.json', 'luna-test-fake-root', 'LUNA_FAKE_CLI') {
        if (-not $positive.Contains($marker)) { throw "Test executable does not contain $marker" }
        if ($negative.Contains($marker)) { throw "Release executable contains $marker" }
    }
    Write-Host 'Windows release binary excludes the fake dispatcher and selector'
} finally {
    $resolved = (Resolve-Path -LiteralPath $stage).Path
    if ([IO.Path]::GetDirectoryName($resolved) -ne $testBuild -or [IO.Path]::GetFileName($resolved) -ne $name) {
        throw "Refusing to remove unexpected staging path $resolved"
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
