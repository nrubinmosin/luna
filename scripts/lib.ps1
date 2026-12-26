# What the scripts in this folder share. Each one dot-sources it first:
#
#   . "$PSScriptRoot/lib.ps1"
#
# Everything here goes by $RepoRoot, never by the current directory, so every
# script runs the same from wherever it is started.
$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot

# The commit a build is made from, resolved on the host rather than in build.rs:
# inside the container the repo's .git may be a worktree pointer at a path that
# only exists here. A trailing + means the tree had uncommitted changes.
function Get-BuildStamp {
    $stamp = (git -C $RepoRoot rev-parse --short HEAD)
    if ($LASTEXITCODE) { throw "git rev-parse failed (exit $LASTEXITCODE)" }
    $stamp = $stamp.Trim()
    # Empty output means a clean tree only when git ran at all.
    $changes = git -C $RepoRoot status --porcelain
    if ($LASTEXITCODE) { throw "git status failed (exit $LASTEXITCODE)" }
    if ($changes) { $stamp = "$stamp+" }
    $stamp
}

# Runs a native command and throws when it fails. A native command's exit code
# does not trip $ErrorActionPreference, so without this a failed step would go
# on to the next one with whatever the last run left behind.
#
#   Invoke-Checked 'docker build' { docker build ... }
#
# The block looks its variables up through the call stack, this function's own
# parameters first: hence names no caller would use for a variable of its own.
function Invoke-Checked([string]$CheckedWhat, [scriptblock]$CheckedBlock) {
    & $CheckedBlock
    if ($LASTEXITCODE) {
        # 125 is docker's own: the container never started.
        $hint = if ($LASTEXITCODE -eq 125) { "; $(Get-MountHint)" }
        throw "$CheckedWhat failed (exit $LASTEXITCODE)$hint"
    }
}

# What to do when Docker Desktop refused a mount. It asks to share each new
# folder a script mounts unless a folder above it is shared; the main checkout
# covers its worktrees in .claude/worktrees. A shared folder that is gone at
# Docker Desktop's next start stops it ("Shared folder invalid"), so not a
# worktree's or a temporary one.
function Get-MountHint {
    $common = git -C $RepoRoot rev-parse --path-format=absolute --git-common-dir 2>$null
    $main = if ($common) { [IO.Path]::GetFullPath((Split-Path -Parent $common)) } else { $RepoRoot }
    "if Docker refused a mount, add $main once under Docker Desktop's Settings > Resources > File sharing; it covers the worktrees in it"
}

# The base images the Dockerfiles in docker/ build on, one per FROM line:
# File, Line, Repo, Tag and Digest. Each FROM names its image by
# tag and digest, the tag for people, the digest so the tag cannot move under a
# build; both are bumped by hand (docs/adr/0029-dependencies-move-by-hand.md).
function Get-BaseImages {
    foreach ($file in Get-ChildItem (Join-Path $RepoRoot 'docker') -Filter *.Dockerfile) {
        foreach ($from in Select-String -Path $file.FullName -Pattern '^FROM\s+(\S+)') {
            $ref = $from.Matches[0].Groups[1].Value
            $parsed = $ref -match '^(?<repo>[^:@]+):(?<tag>[^@]+)(@(?<digest>sha256:[0-9a-f]{64}))?$'
            [pscustomobject]@{
                File   = "docker/$($file.Name)"
                Line   = $from.Line
                Ref    = $ref
                Repo   = if ($parsed) { $Matches.repo }
                Tag    = if ($parsed) { $Matches.tag }
                Digest = if ($parsed) { $Matches.digest }
            }
        }
    }
}

# Luna's own build images, one per Dockerfile Build-Image is given: the only
# ones it ever removes a tag of.
$LunaBuildImages = 'luna-linuxcheck', 'luna-winbuild', 'luna-linux-core-runtime', 'luna-fuzz'

# Drops the tags older Dockerfiles left behind once no build used them for a
# week. Every build tags its image anew, so Docker's tag time is when it was
# last used, and a worktree still on an older Dockerfile keeps that one. Only
# hash tags of the images above go, never $Keep, and never one a container
# holds (`docker image rm` refuses without -f).
function Remove-StaleBuildImages([string]$Keep, [timespan]$Unused = '7.00:00:00') {
    $pattern = "^($($LunaBuildImages -join '|')):[0-9a-f]{12}$"
    foreach ($tag in @(docker image ls --format '{{.Repository}}:{{.Tag}}') -cmatch $pattern) {
        if ($tag -ceq $Keep) { continue }
        $json = docker image inspect --format '{{json .Metadata.LastTagTime}}' $tag
        if ($LASTEXITCODE) { continue }
        $used = [datetimeoffset]::new(($json | ConvertFrom-Json))
        # Year 1: never tagged here, so nothing says when it was last used.
        if ($used.Year -lt 2000 -or [datetimeoffset]::UtcNow - $used -lt $Unused) { continue }
        docker image rm $tag | Out-Null
        if (-not $LASTEXITCODE) { Write-Host "removed $tag, a build image unused since $($used.ToString('yyyy-MM-dd'))" }
    }
    # A tag that would not go fails nothing: callers read this.
    $global:LASTEXITCODE = 0
}

# Whether this is one of GitHub's runners rather than a person's PC.
function Test-GitHubRunner { $env:GITHUB_ACTIONS -ceq 'true' }

# The cargo profile the builds for tests use, which is also the name of the
# folder it builds into. On a PC, where a build holds everyone's build lock, the
# `quick` one (Cargo.toml). GitHub's runners build as the release does, and so
# does a script's -Full, for measuring speed or load. debug_assertions are off
# in both.
function Get-TestProfile([switch]$Full) {
    if ($Full -or (Test-GitHubRunner)) { 'release' } else { 'quick' }
}

# How many of Docker's processors a container that compiles may use, 0 for all:
# half of them, so that a build leaves room for the other work on a person's
# PC. GitHub's runners do nothing else and give all. LUNA_BUILD_CPUS overrides
# both: a number, or `none` for no limit.
function Get-BuildCpus {
    $set = "$env:LUNA_BUILD_CPUS".Trim()
    if ($set -eq 'none') { return 0 }
    if ($set) {
        # A cast reads the point as the decimal sign in any culture.
        if ($set -match '^\d{1,4}(\.\d{1,2})?$' -and [double]$set) { return [double]$set }
        throw "LUNA_BUILD_CPUS takes a number of processors above 0, or none, not '$set'"
    }
    if (Test-GitHubRunner) { return 0 }
    # Docker's own count: Docker Desktop's machine may have fewer than the PC.
    $count = "$(docker info --format '{{.NCPU}}')"
    if ($LASTEXITCODE -or $count -notmatch '^[1-9]\d*$') { throw "docker info did not say how many processors Docker has (exit $LASTEXITCODE)" }
    [math]::Max(1, [math]::Floor([int]$count / 2))
}

# That limit as `docker run` arguments. Cargo and the test harness read
# the quota it sets and start as many jobs, rounded down. Of two --cpus Docker
# takes the last, so a caller's own goes after these.
function Get-BuildCpuArgs {
    $cpus = Get-BuildCpus
    if ($cpus) { '--cpus', $cpus.ToString([cultureinfo]::InvariantCulture) }
}

# The same limit for `docker build`, which counts in microseconds of each
# 100 ms. A Docker without --resource builds unlimited. The flag is no part of
# the layer cache's key.
function Get-ImageCpuArgs {
    $cpus = Get-BuildCpus
    if ($cpus -and "$(docker build --help)" -match '--resource\b') { '--resource', "cpu-quota=$([int]($cpus * 100000))" }
}

# Builds one of the toolchain images in docker/
# and returns the image to run. The tag is a hash of what the image is built
# from, the Dockerfile: every checkout on the machine shares Docker, and under a
# plain name a checkout with another Dockerfile, building in between, would have
# this one run in its image.
function Build-Image([string]$Name, [string]$Dockerfile) {
    $file = Join-Path $RepoRoot "docker/$Dockerfile"
    $text = (Get-Content $file -Raw) -replace "`r`n", "`n"
    $sha = [Security.Cryptography.SHA256]::Create()
    $hash = -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text))[0..5] | ForEach-Object { $_.ToString('x2') })
    $image = "${Name}:$hash"
    $cpus = @(Get-ImageCpuArgs)
    Invoke-Checked "docker build of $image" {
        docker build @cpus -t $image -f $file (Join-Path $RepoRoot 'docker') | Out-Host
    }
    Remove-StaleBuildImages $image
    $image
}

# A bash script for `bash -c`, with the CRLFs a Windows checkout gives a here-string
# taken out. The scripts keep double quotes out of these: Windows PowerShell breaks
# up a native argument with one in it.
function ConvertTo-BashScript([string]$Script) {
    $Script -replace "`r`n", "`n"
}

# The named volumes the Windows toolchain image (windows-build.Dockerfile) caches
# into. Every checkout on the machine shares them, hence Use-BuildLock.
function Get-WinBuildVolumes {
    @(
        '-v', 'luna-xwin-cache:/xwin-cache',
        '-v', 'luna-cargo-registry:/usr/local/cargo/registry'
    )
}

# The workspace members, by name: a plain `cargo fmt` would take the root
# package alone, and `--all` the vendored crates too (fmt.ps1, gate.ps1).
$CargoMembers = '-p luna -p luna-window -p luna-docker-proxy'
$CargoFmt = "cargo fmt $CargoMembers"
# What a build in the target volume every checkout shares starts with, so that
# it takes no member as another checkout left it (Invoke-LinuxCargo).
$CargoClean = "cargo clean --locked $CargoMembers"

# The test flavor's build environment (test-build.ps1, windows-tests.ps1), with
# a cargo target dir of its own in test-build/, so a test build never overwrites
# the release exe.
$TestBuildEnv = @(
    '-e', 'LUNA_FLAVOR=test',
    '-e', 'CARGO_TARGET_DIR=/app/test-build/target'
)

# The directories a container run mounts into, or makes inside, the checkout.
# The containers run as root (the toolchain images keep their caches under root's
# cargo and home), so on a Linux host whatever the container creates there is
# root-owned, and the host user could then neither write into it nor clear it:
# a CI runner failed on test-build/ exactly so. Docker Desktop maps ownership and
# never shows it. Making them first, as the invoking user, leaves root free to
# write in them and the user free to as well. Running the containers as the host
# user instead would need every cache volume and /usr/local/cargo to be theirs.
function Initialize-HostDirs([string[]]$Names = @('test-build', 'src-tauri/target'), [string]$Root = $RepoRoot) {
    foreach ($name in $Names) {
        New-Item -ItemType Directory -Force (Join-Path $Root $name) | Out-Null
    }
}

# LNK4099 is lld-link saying the MSVC CRT import libraries ship without debug
# info; it comes by the hundred and means nothing for us. Only that warning is
# ignored, and only for the MSVC target, which is the one these builds make.
# Runs a bash script at the repo root in a Windows toolchain image, the checkout
# (or the tree $Root names) mounted at /app with the shared caches. $DockerArgs
# are extra `docker run` arguments (environment, mounts). Call it inside
# Use-BuildLock.
function Invoke-WinBuild([string]$What, [string]$Build, [string]$Image, [string]$Script, [string[]]$DockerArgs = @(), [string]$Root = $RepoRoot) {
    $cmd = ConvertTo-BashScript "set -e`n$Script"
    Initialize-HostDirs -Root $Root
    $volumes = Get-WinBuildVolumes
    $cpus = @(Get-BuildCpuArgs)
    Invoke-Checked $What {
        docker run --rm @cpus `
          -e LUNA_BUILD=$Build `
          -e CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C link-arg=/IGNORE:4099" `
          @DockerArgs `
          -v "${Root}:/app" `
          @volumes `
          -w /app `
          $Image `
          bash -c $cmd
    }
}

# The target volume is held to this size (trim-target.sh): the units used longest
# ago go after a run, and never one used in the last two days. A warm set of
# checks and shots is some 14 GB.
$LinuxTargetMaxMiB = 20 * 1024

# Runs a bash script in src-tauri/ in a Linux toolchain image (linux-check.Dockerfile),
# with the checkout read-only, so it leaves nothing behind there. Call it inside
# Use-BuildLock.
#
# On Windows the script runs on a copy of the checkout in the container's own
# file system, not on the bind mount: the mount answers a name no Windows file
# can have (`C:\acc`, which tests use for a path that is not there) with
# "Invalid argument" rather than "not found", and tests that pass on a Linux
# host fail. The copy leaves out what git and the builds keep.
#
# Every checkout shares the target volume under the same /app path, and cargo goes
# by file times: a checkout whose sources are older than the last build would pass
# for up to date. So a script that builds the crates starts with $CargoClean,
# which takes every member; their dependencies stay cached. A volume to each
# checkout would cost a full build and 6 GB apiece. That clean takes the
# incremental folders too, so none would ever be read back: CARGO_INCREMENTAL=0.
#
# That rebuild and what it makes are one step, under a lock in the volume itself:
# with another check's build landing between the two, this one would run that
# one's tests and report them as its own. Use-BuildLock cannot promise that: off
# Windows it stops at the user, and a Docker daemon may have several. This lock
# goes with the container, however it ends.
#
# A Windows checkout (-Copy) is not mounted as it is: its mount answers a name
# Windows cannot hold with "Invalid argument" instead of "not found", which
# tests then see. It is copied first into a volume of the run's own, mounted
# read-only at /app like CI's checkout.
$LinuxCheckoutCopy = @'
set -e -o pipefail
tar -C /checkout --exclude=./.git --exclude=./.claude/worktrees --exclude=./test-build --exclude=./src-tauri/target --exclude=./src-tauri/fuzz/target -cf - . | tar -C /app -xf -
'@

function Invoke-LinuxCargo([string]$What, [string]$Build, [string]$Image, [string]$Script, [string[]]$DockerArgs = @(), [bool]$Copy = $IsWindows) {
    $cmd = ConvertTo-BashScript @"
set -e
exec 9>/target/.linux-check.lock
flock -n 9 || { echo 'another Linux check is using these volumes; waiting for it' >&2; flock 9; }
# After the run, so that what it used counts as used; still under the lock.
trap 'if [ -f /app/scripts/trim-target.sh ]; then bash /app/scripts/trim-target.sh /target $LinuxTargetMaxMiB >&2 || true; fi' EXIT
cd /app/src-tauri
$Script
"@
    $cpus = @(Get-BuildCpuArgs)
    $volume = if ($Copy) { "luna-checkout-$([guid]::NewGuid().ToString('n'))" }
    $source = if ($volume) { $volume } else { $RepoRoot }
    try {
        if ($volume) {
            Invoke-Checked "$What (copying the checkout)" {
                docker run --rm -v "${RepoRoot}:/checkout:ro" -v "${volume}:/app" $Image bash -c (ConvertTo-BashScript $LinuxCheckoutCopy)
            }
        }
        # --init: the keeper's tests leave orphans to PID 1, and only a real init
        # reaps them; otherwise they stay zombies and look alive to kill(pid, 0).
        Invoke-Checked $What {
            docker run --rm --init @cpus `
              -e CI `
              -e LUNA_BUILD=$Build `
              -e LUNA_FLAVOR=test `
              -e CARGO_TARGET_DIR=/target `
              -e CARGO_INCREMENTAL=0 `
              @DockerArgs `
              -v "${source}:/app:ro" `
              -v luna-linux-target:/target `
              -v luna-linux-cargo-registry:/usr/local/cargo/registry `
              -w /app `
              $Image `
              bash -c $cmd
        }
    } finally {
        if ($volume) { docker volume rm $volume | Out-Null }
    }
}

# The bash that builds the workspace's tests and runs them, or those whose names
# contain any of $Filter. Each of those must be in the name of one that runs, not
# only of ignored ones, or what it was to run would be missed with nothing said. The strings are split at commas:
# `pwsh -File` hands a list over whole.
function Get-LinuxTestScript([string[]]$Filter = @()) {
    $cargo = 'cargo test --locked --workspace --lib --bins --tests'
    if ($Filter.Count -eq 0) { return $cargo }
    $filters = @($Filter -split ',' | ForEach-Object { $_.Trim() })
    # They go into the script as they are.
    if (@($filters -cnotmatch '^[a-zA-Z0-9_:]+$').Count) { throw '-Filter needs a test name fragment in each position' }
    @"
$cargo --no-run
list() { $cargo -- --list "`$@" 2>/dev/null | sed -n 's/: test`$//p'; }
ignored=`$(list --ignored)
names=`$(list | grep -vxF -e "`$ignored" || true)
for part in $($filters -join ' '); do
    case "`$names" in
        *"`$part"*) ;;
        *) echo "-Filter `$part matches no test that runs"; exit 1 ;;
    esac
done
$cargo -- $($filters -join ' ')
"@
}

# The tests behind `#[cfg(debug_assertions)]`, on themselves, their module or
# their file: Linux's builds and CI's `rust-linux` hold them, and no Windows
# build for tests does (Get-TestProfile). Read off the sources, so no build is
# needed to name them: a module is where its file is (no `#[path]`), and an end
# of one in a file is at its own indent, as rustfmt leaves it. A test that a
# macro makes is not found. Each as its crate and the name its executable lists.
function Get-DebugOnlyTests([string]$Workspace = (Join-Path $RepoRoot 'src-tauri')) {
    $gate = '^\s*#!?\[cfg\((?!.*\bnot\().*\bdebug_assertions\b'
    foreach ($manifest in Get-Item (Join-Path $Workspace 'Cargo.toml'), (Join-Path $Workspace 'crates/*/Cargo.toml') -ErrorAction SilentlyContinue) {
        $source = Join-Path $manifest.DirectoryName 'src'
        if (-not (Test-Path -LiteralPath $source)) { continue }
        $crate = if ((Get-Content -LiteralPath $manifest.FullName -Raw) -match '(?m)^name\s*=\s*"([^"]+)"') { $Matches[1] }
        # By module, those with a gate in them; a gated `mod x;` adds x's files.
        # (PSBase, as a module may be called `keys`.)
        $files = [Collections.Generic.Dictionary[string, string]]::new()
        $lib = Test-Path -LiteralPath (Join-Path $source 'lib.rs')
        foreach ($file in [IO.Directory]::EnumerateFiles($source, '*.rs', 'AllDirectories')) {
            $module = [IO.Path]::GetRelativePath($source, $file) -replace '\.rs$'
            # An executable over the library, whose tests are the library's.
            if ($lib -and $module -match '^(main$|bin\b)') { continue }
            $module = $module -replace '[\\/]', '::' -replace '(^|::)(lib|main|mod)$'
            $files[$module] = $file
        }
        $todo = [Collections.Generic.Queue[object]]::new()
        foreach ($module in $files.PSBase.Keys) {
            if ([IO.File]::ReadAllText($files[$module]).Contains('debug_assertions')) { $todo.Enqueue(@($module, $false)) }
        }
        $names = [Collections.Generic.HashSet[string]]::new()
        while ($todo.Count) {
            $module, $all = $todo.Dequeue()
            # The modules open around a line, each with its indent and gate.
            $in = [Collections.Generic.Stack[object]]::new()
            $in.Push(@{ Name = $module; Indent = -1; Gated = $all })
            $gated = $false; $test = $false
            foreach ($line in [IO.File]::ReadAllLines($files[$module])) {
                if ($line -match '^\s*#!?\[') {
                    if ($line -match $gate) { if ($line.TrimStart().StartsWith('#!')) { $in.Peek().Gated = $true } else { $gated = $true } }
                    elseif ($line -match '^\s*#\[(\w+::)*test\b') { $test = $true }
                    continue
                }
                if ($line -match '^\s*(//|$)') { continue }
                $here = $in.Peek()
                if ($line -match '^( *)\}' -and $Matches[1].Length -eq $here.Indent) { [void]$in.Pop() }
                elseif ($line -match '^( *)(?:pub(?:\([^)]*\))? )?mod (\w+)( \{$|;)') {
                    $inner = @($here.Name, $Matches[2] -ne '') -join '::'
                    $gated = $gated -or $here.Gated
                    if ($Matches[3] -ne ';') { $in.Push(@{ Name = $inner; Indent = $Matches[1].Length; Gated = $gated }) }
                    elseif ($gated) {
                        foreach ($child in $files.PSBase.Keys) { if ($child -ceq $inner -or $child.StartsWith("${inner}::")) { $todo.Enqueue(@($child, $true)) } }
                    }
                } elseif ($test -and ($gated -or $here.Gated) -and $line -match '^\s*(?:pub(?:\([^)]*\))? )?(?:async )?fn (\w+)') {
                    [void]$names.Add((@($here.Name, $Matches[1] -ne '') -join '::'))
                }
                $gated = $false; $test = $false
            }
        }
        foreach ($name in $names) { [pscustomobject]@{ Crate = $crate; Name = $name } }
    }
}

# What windows-tests.ps1 -Filter says of its $Filters, the build holding $Names
# and lacking $DebugOnly: Refused, why the run cannot be (a fragment that is in
# no test's name there), or Missing, the tests it leaves out unasked.
function Get-FilterFaults([string[]]$Filters, [string[]]$Names, [string[]]$DebugOnly, [string]$Dir) {
    $of = { param($Part, $All) @($All | Where-Object { $_ -and $_.Contains($Part) }) }
    $some = { param($All) (@($All | Select-Object -First 3) -join ', ') + $(if ($All.Count -gt 3) { ", and $($All.Count - 3) more" }) }
    $lacking = @($DebugOnly | Where-Object { $_ -cnotin $Names })
    $refused = foreach ($part in $Filters) {
        if (& $of $part $Names) { continue }
        $behind = @(& $of $part $lacking)
        if (-not $behind) {
            "-Filter $part matches no test in $Dir (one that a macro makes behind debug_assertions is not told apart: ./scripts/linux-check.ps1 -Filter $part has those)"
            continue
        }
        "-Filter $part names only tests that need debug_assertions, which no Windows build for tests has, in CI either: " +
        "$(& $some $behind). Run them with ./scripts/linux-check.ps1 -Filter $part, or push and read CI's rust-linux"
    }
    $missing = @($lacking | Where-Object { $name = $_; $Filters.Where({ $name.Contains($_) }, 'First') })
    [pscustomobject]@{
        Refused = @($refused) -join "`n"
        Missing = if ($missing) {
            "NOT RUN: at least $($missing.Count) that -Filter names need debug_assertions, which this build lacks: $(& $some $missing). " +
            "./scripts/linux-check.ps1 -Filter $($Filters -join ',') runs them, and so does CI's rust-linux"
        }
    }
}

# The Rust toolchain is pinned in rust-toolchain.toml, the Docker images and
# Cargo.toml. Agreement keeps rustup from fetching another toolchain at build
# time. Each base image also needs a digest to pin its contents.
function Assert-ToolchainPins {
    $toolchain = Get-Content (Join-Path $RepoRoot 'src-tauri/rust-toolchain.toml') -Raw
    if ($toolchain -notmatch '(?m)^channel\s*=\s*"(\d+\.\d+\.\d+)"') {
        throw 'src-tauri/rust-toolchain.toml should pin an exact channel = "x.y.z"'
    }
    $rust = $Matches[1]
    $problems = @()
    $manifest = Get-Content (Join-Path $RepoRoot 'src-tauri/Cargo.toml') -Raw
    if ($manifest -notmatch "(?m)^rust-version\s*=\s*`"$([regex]::Escape($rust))`"") {
        $problems += "src-tauri/Cargo.toml rust-version is not $rust"
    }
    foreach ($base in Get-BaseImages) {
        if (-not $base.Digest) {
            $problems += "$($base.File) has $($base.Line), with no @sha256: digest"
        } elseif ($base.Repo -eq 'rust' -and $base.Tag -notmatch "^$([regex]::Escape($rust))-") {
            $problems += "$($base.File) has $($base.Line), not rust:$rust-* (rust-toolchain.toml)"
        }
    }
    # The environment image's recipe is no *.Dockerfile of docker/, and the
    # proxy's build test takes buildx and Compose from the image the recipe
    # copies them from.
    $recipe = 'docker/env-luna/Dockerfile'
    $plugins = $null
    foreach ($from in Select-String -LiteralPath (Join-Path $RepoRoot $recipe) -Pattern '^FROM\s+(\S+)(?:\s+AS\s+(\S+))?') {
        $ref, $stage = $from.Matches[0].Groups[1, 2].Value
        if ($ref -cnotmatch '@sha256:[0-9a-f]{64}$') { $problems += "$recipe has $($from.Line), with no @sha256: digest" }
        if ($stage -ceq 'plugins') { $plugins = $ref }
    }
    $test = 'scripts/docker-proxy-build-test.ps1'
    $client = (Select-String -LiteralPath (Join-Path $RepoRoot $test) -Pattern "^\`$client = '([^']+)'").Matches
    if (!$plugins -or !$client -or $client[0].Groups[1].Value -cne $plugins) {
        $problems += "$test `$client is not the plugins image of $recipe ($plugins)"
    }
    if ($problems) {
        throw "the toolchain pins disagree: $($problems -join '; ')"
    }
    Write-Host "Rust $rust, base images pinned by digest"
}

# Runs $Body as the only Luna build on this machine, from any checkout: the named
# volumes are shared, and two builds setting up the MSVC CRT in luna-xwin-cache at
# once break each other ("Failed to setup MSVC CRT"). Linux builds have their
# own volumes but share the machine's CPU and Docker's disk. Off Windows a named
# mutex reaches only the user's own processes, so the Linux check also locks its
# volumes. A test that runs a build script against a fake docker sets
# $LunaBuildLockName to a name of its own, which the scripts it calls see: it
# builds nothing, so it does not wait behind a build.
function Use-BuildLock([scriptblock]$Body) {
    # Looked up in place: $Body would see a local of this function's.
    $lock = [System.Threading.Mutex]::new($false,
        (Get-Variable LunaBuildLockName -ValueOnly -ErrorAction SilentlyContinue) ?? 'Global\luna-docker-build')
    $held = $false
    try {
        try {
            if (-not $lock.WaitOne(0)) {
                Write-Host 'another Luna build is running; waiting for it'
                [void]$lock.WaitOne()
            }
        } catch [System.Threading.AbandonedMutexException] {
            # A build that died holding it: the mutex is ours now.
        }
        $held = $true
        & $Body
    } finally {
        if ($held) { $lock.ReleaseMutex() }
        $lock.Dispose()
    }
}

# Removes $Shortcut if it points at $Exe: another checkout's test build may have
# written its own under the name since this one did.
function Remove-ShortcutOf([string]$Shortcut, [string]$Exe) {
    if (-not (Test-Path -LiteralPath $Shortcut)) { return }
    if ((New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut).TargetPath -eq $Exe) {
        Remove-Item -LiteralPath $Shortcut -Force
    }
}

# Removes a test build's $Shortcut whose build is not running: one a logoff or a
# reboot left, having ended the watcher along with it.
function Remove-LeftShortcut([string]$Shortcut) {
    if (-not (Test-Path -LiteralPath $Shortcut)) { return }
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut).TargetPath
    if ([IO.Path]::GetFileName($target) -ne 'rm-luna-test.exe') { return }
    if (Get-Process -Name rm-luna-test -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $target }) { return }
    Remove-ShortcutOf $Shortcut $target
}

# Waits until no process runs $Exe, then removes $Shortcut if it still points
# there. A test build that restarts itself starts the new window before
# the old one is gone, and a second look a poll later covers the rest.
function Remove-ShortcutAfter([string]$Shortcut, [string]$Exe, [int]$PollSeconds = 2) {
    $name = [IO.Path]::GetFileNameWithoutExtension($Exe)
    $running = { [bool](Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe }) }
    do {
        do { Start-Sleep -Seconds $PollSeconds } while (& $running)
        Start-Sleep -Seconds $PollSeconds
    } while (& $running)
    Remove-ShortcutOf $Shortcut $Exe
}

# Remove-ShortcutAfter in a hidden pwsh of its own, which outlives the script.
# Started through the shell, so it holds none of the caller's output handles: a
# caller that reads them would otherwise wait for the test build to exit.
function Start-ShortcutRemoval([string]$Shortcut, [string]$Exe) {
    $quoted = { param($Text) "'$($Text -replace "['\u2018\u2019\u201a\u201b]", '$0$0')'" }
    $command = ". $(& $quoted (Join-Path $PSScriptRoot 'lib.ps1')); Remove-ShortcutAfter $(& $quoted $Shortcut) $(& $quoted $Exe)"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    Start-Process -FilePath ([Environment]::ProcessPath) -WindowStyle Hidden -ArgumentList '-NoProfile', '-EncodedCommand', $encoded
}

# The account live-tests.ps1 makes, empties and removes for itself, under each
# provider's folder of test-build/accounts: test-accounts.ps1 makes none by it.
$OwnAccountName = 'live-signed-out'

# Whether an account folder holds a login its CLI can start on, by the rule
# Luna's own spawns go by (agents/spawn/account.rs `signed_in`): Claude Code's
# OAuth refresh token, not past its refreshTokenExpiresAt, or Codex's ChatGPT
# access and refresh tokens or API key, none of them blank (Claude Code blanks
# its tokens once a refresh is refused). Under auth_mode chatgptAuthTokens
# (tokens a host application supplies, which carry an empty refresh token) the
# access token alone counts: Codex 0.169.0 keeps those in memory and writes no
# such auth.json, but would load one. A file that is there and cannot be read
# counts as signed in, so that nothing takes a login for absent. $Provider is
# the accounts folder's name for it, anthropic or openai.
function Test-AccountSignedIn([string]$Provider, [string]$Path) {
    $file = if ($Provider -eq 'anthropic') { '.credentials.json' } else { 'auth.json' }
    try { $raw = Get-Content -LiteralPath (Join-Path $Path $file) -Raw -ErrorAction Stop }
    catch [Management.Automation.ItemNotFoundException] { return $false }
    catch { return $true }
    $json = try { $raw | ConvertFrom-Json -AsHashtable } catch { $null }
    if (-not $json) { return $false }
    $text = { param($Value) $Value -is [string] -and $Value.Trim() -ne '' }
    if ($Provider -eq 'anthropic') {
        $oauth = $json.claudeAiOauth
        if (-not ($oauth -is [hashtable] -and (& $text $oauth.refreshToken))) { return $false }
        # An end that is no whole number of milliseconds is no end, as in Rust.
        $end = $oauth.refreshTokenExpiresAt
        return -not ($end -is [long] -or $end -is [int]) -or $end -lt 0 -or [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() -lt $end
    }
    $tokens = $json.tokens
    $external = $json.auth_mode -ceq 'chatgptAuthTokens'
    ($tokens -is [hashtable] -and (& $text $tokens.access_token) -and ($external -or (& $text $tokens.refresh_token))) -or (& $text $json.OPENAI_API_KEY)
}

# Whether $Path is a junction or symlink (any reparse point), not following it.
function Test-Link([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    [bool]($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint))
}
