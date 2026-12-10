#Requires -Version 7.4
param([Parameter(Mandatory)][string]$Shell)
. "$PSScriptRoot/lib.ps1"

# Run the real shell wrapper without Docker. Simulate a busy lock followed
# by acquisition, and keep both the lock file and output in this directory.
$scratch = New-Item -ItemType Directory -Force (Join-Path $RepoRoot "test-build/linux-cargo-$([guid]::NewGuid().ToString('n'))")
$stderr = Join-Path $scratch.FullName 'stderr.txt'
function docker {
    if ($args[-3] -cne 'bash' -or $args[-2] -cne '-c') { throw 'Expected the Linux Cargo shell wrapper' }
    $wrapper = $args[-1].Replace('exec 9>/target/.linux-check.lock', 'exec 9>./linux-check.lock').Replace('cd /app/src-tauri', 'cd .')
    if ($wrapper -eq $args[-1] -or $wrapper.Contains('/target/')) { throw 'Could not isolate the wrapper lock file' }
    $flock = @'
flock() {
    case "$*" in
        '-n 9') return 1 ;;
        '9') return 0 ;;
        *) exit 2 ;;
    esac
}
'@
    Set-Content -LiteralPath 'wrapper.sh' -Value (ConvertTo-BashScript "$flock`n$wrapper") -Encoding utf8NoBOM -NoNewline
    & $Shell ./wrapper.sh 2> $stderr
}

Push-Location $scratch.FullName
try {
    $json = Invoke-LinuxCargo 'baseline stdout under contention' 'test' 'unused' 'printf ''%s\n'' ''{"version":42}'''
    $baseline = ($json -join "`n") | ConvertFrom-Json
    if ($baseline.version -ne 42 -or (Get-Content -LiteralPath $stderr -Raw) -notmatch 'another Linux check is using these volumes; waiting for it') {
        throw 'Expected baseline JSON on stdout and the lock-wait notice on stderr'
    }
    Write-Output 'Linux Cargo lock-wait stream test passed'
} finally {
    Pop-Location
    foreach ($file in @('wrapper.sh', 'linux-check.lock', 'stderr.txt')) {
        Remove-Item -LiteralPath (Join-Path $scratch.FullName $file) -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $scratch.FullName
}
