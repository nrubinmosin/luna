#Requires -Version 7.4
param(
    [Parameter(Mandatory)][ValidateSet('Provision', 'Image')][string]$Case,
    [string]$WindowsExe = 'test-build/rm-luna-test.exe',
    [string]$LinuxCore = 'test-build/provision-artifacts/rm-luna-test-linux-x86_64',
    [string]$OpenSsl = 'openssl'
)
. "$PSScriptRoot/lib.ps1"
. "$PSScriptRoot/release-lib.ps1"

if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Provision needs a Windows x64 host with Docker Desktop Linux'
}
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Use an ordinary Windows terminal' }
$WindowsExe = [IO.Path]::GetFullPath($WindowsExe, $RepoRoot)
$LinuxCore = [IO.Path]::GetFullPath($LinuxCore, $RepoRoot)
foreach ($file in $WindowsExe, $LinuxCore) {
    $testRoot = [IO.Path]::GetFullPath('test-build', $RepoRoot) + [IO.Path]::DirectorySeparatorChar
    if (-not $file.StartsWith($testRoot, [StringComparison]::OrdinalIgnoreCase)) { throw 'Stage both artifacts in the test-build directory' }
    Assert-PlainReleasePath $file
}
if ([Diagnostics.FileVersionInfo]::GetVersionInfo($WindowsExe).ProductName -cne 'Luna Test') {
    throw 'The Windows executable must be the Luna Test build'
}
Assert-LinuxCoreFile $LinuxCore

$nonce = [guid]::NewGuid().ToString('n')
$suffix = '-luna-test'
$parent = '/var/lib/docker/volumes/'
$tail = '/_data/luna/core/core-0000000000000000.sock'
$maxName = 107 - $parent.Length - $tail.Length - $suffix.Length
$name = ('p' + $nonce + ('x' * $maxName)).Substring(0, $maxName)
$volume = "$name$suffix"
$collision = "foreign-$($nonce.Substring(0, 12))"
$foreign = "$collision$suffix"
$root = "$parent$volume/_data"
$image = "env-luna:provision-$nonce$suffix"
$testLabel = 'io.github.nrubinmosin.luna.provision-test'
$owner = 'io.github.nrubinmosin.luna.environment'
$flavor = 'io.github.nrubinmosin.luna.flavor'
$roleLabel = 'io.github.nrubinmosin.luna.role'
$stage = Join-Path $RepoRoot "test-build/provision-$nonce"
Assert-PlainReleasePath $stage -AllowMissing
$assetDir = Join-Path $stage 'environment-test'
$config = Join-Path $stage 'docker-config'
New-Item -ItemType Directory -Path $assetDir, $config | Out-Null
$exe = Join-Path $stage 'rm-luna-test.exe'
$core = Join-Path $assetDir 'luna-linux'
Copy-Item -LiteralPath $WindowsExe -Destination $exe
Copy-Item -LiteralPath $LinuxCore -Destination $core
$report = Join-Path $stage 'report.json'
$registry = Join-Path $stage 'docker-environments/registry.json'


# The test exe supervises each fixture child in a kill-on-close Windows
# job. Its bounded stream capture uses the same deadline as process exit.
function Invoke-ProvisionProcess([string]$Mode, [string[]]$Arguments, [int]$Seconds, [string]$Interrupt) {
    $packet = Join-Path $stage 'process-result.json'
    if (Test-Path -LiteralPath $packet) { Remove-Item -LiteralPath $packet }
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $stage
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.Environment.Clear()
    # Buildx discovery needs the system installation locations even with
    # a private Docker configuration. Keep its temporary files here.
    $start.Environment['SystemRoot'] = [Environment]::GetFolderPath('Windows')
    $start.Environment['ProgramData'] = [Environment]::GetFolderPath('CommonApplicationData')
    $start.Environment['ProgramFiles'] = [Environment]::GetFolderPath('ProgramFiles')
    $start.Environment['USERPROFILE'] = $stage
    $start.Environment['TEMP'] = $stage
    $start.Environment['TMP'] = $stage
    $start.Environment['LUNA_TEST_LINUX_CORE'] = $core
    $start.Environment['LUNA_TEST_WINDOW'] = 'background'
    $start.Environment['LUNA_FAKE_CLI'] = '1'
    if ($Interrupt) { $start.Environment['LUNA_TEST_PROVISION_INTERRUPT'] = $Interrupt }
    foreach ($arg in @('--environment-provision-test', $packet, 'fixture-process', "$Seconds", $Mode) + $Arguments) {
        $start.ArgumentList.Add($arg)
    }
    $p = [Diagnostics.Process]::Start($start)
    try {
        # The supervisor itself has no redirected pipes. If it dies its
        # job closes and terminates any child that still holds one.
        if (-not $p.WaitForExit(($Seconds + 5) * 1000)) {
            $p.Kill($true)
            if (-not $p.WaitForExit(3000)) { throw "Fixture supervisor did not exit after termination ($Mode)" }
            throw "Fixture supervisor timed out ($Mode)"
        }
        if ((Get-Item -LiteralPath $packet).Length -gt 8MB) { throw 'Fixture process result exceeded its limit' }
        $result = Get-Content -LiteralPath $packet -Raw | ConvertFrom-Json
        if ($p.ExitCode) { throw "Fixture process failed ($Mode): $($result.error)" }
        $result
    } finally { $p.Dispose() }
}

function Docker-Checked([string[]]$Arguments, [int]$Seconds = 20, [switch]$AllowFailure) {
    $r = Invoke-ProvisionProcess 'docker' $Arguments $Seconds
    if ($AllowFailure) { return $r }
    if ($r.Code) { throw "docker $($Arguments[0]) failed ($($r.Code)): $($r.Err)" }
    $r.Out
}

function Driver([string[]]$Arguments, [string]$Refused, [string]$Interrupt) {
    if (Test-Path -LiteralPath $report) { Remove-Item -LiteralPath $report }
    $r = Invoke-ProvisionProcess 'driver' $Arguments 180 $Interrupt
    $json = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
    if ($Refused) {
        if ($r.Code -ne 1 -or $json.error -notlike "*$Refused*") { throw "Expected $Refused, got $($json.error)" }
    } elseif ($r.Code) { throw "Provision test driver failed: $($json.error)" }
    $json
}

function Checkpoint {
    $entry = (Get-Content -LiteralPath $registry -Raw | ConvertFrom-Json -AsHashtable).entries |
        Where-Object { $_.record.name -ceq $name }
    if (-not $entry -or $entry.record.id -cnotmatch '^[0-9a-f]{32}$' -or
        $entry.record.engineId -cne $engine -or $entry.record.volume -cne $volume) { throw 'Unexpected environment checkpoint' }
    $entry
}
function Assert-Engine {
    if ((Docker-Checked @('info', '--format', '{{.ID}}')) -cne $engine) { throw 'The Docker engine changed during Provision' }
}
function Assert-Container([string]$Id, [string]$EnvironmentId, [string]$Role) {
    if ($Id -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid Docker container ID' }
    $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $Id) | ConvertFrom-Json
    if ($c.Id -cne $Id -or $c.Config.Labels.$owner -cne $EnvironmentId -or $c.Config.Labels.$flavor -cne 'test' -or
        $c.Config.Labels.$roleLabel -cne $Role -or $c.Image -cne $imageId) { throw "Container ownership changed: $Id" }
    $c
}

function Assert-RemovalReceipt([string]$Receipt, [string]$Observed) {
    if ($Receipt -cnotmatch '^[0-9a-f]{64}$' -or $Observed -cne $Receipt) {
        throw 'No matching creation receipt; container left in place'
    }
}

# An observed name can now point at another ID. The cleanup path must refuse
# it even when an inspected object exists and has readable metadata.
try {
    Assert-RemovalReceipt ('a' * 64) ('b' * 64)
    throw 'Cleanup accepted a replacement ID'
} catch {
    if ($_.Exception.Message -cne 'No matching creation receipt; container left in place') { throw }
}

$engine = Docker-Checked @('info', '--format', '{{.ID}}')
$imageId = $null
$partialId = $null
$fixtureName = "partial-$nonce$suffix"
$cleanup = [Collections.Generic.List[string]]::new()
$registryContainer = $null
$registryImage = $null
$registryName = "registry-$nonce$suffix"
if ($Case -ceq 'Image') {
    . "$PSScriptRoot/env-image-verify.ps1"
}
try {
    if ($Case -ceq 'Image') {
        $registryContext = Join-Path $stage 'registry'
        New-Item -ItemType Directory -Path $registryContext | Out-Null
        # A wrapper keeps the pinned base in BuildKit and gives the only
        # loaded registry image a unique tag and ownership label.
        Set-Content -LiteralPath (Join-Path $registryContext 'Dockerfile') -Value (
            'FROM registry:3.1.4@sha256:d7dbad838027a9f30bac9bf39cb9be62e47b2a90173fd103e81235bc63861309')
        $registryTag = "env-image-fixture:$registryName"
        $registryImage = Use-BuildLock {
            Docker-Checked @('build', '--quiet', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false',
                '--label', "$testLabel=$nonce", '--tag', $registryTag, $registryContext) 360
        }
        Assert-EnvImageDigest $registryImage
        # Desktop's published loopback port belongs to Windows on some
        # backends. Push and pull originate in the Linux daemon, so have the
        # registry listen only on that namespace's loopback. A minimal
        # config also drops the image's default all-interfaces debug port.
        $registryConfig = Join-Path $stage 'registry.yml'
        Set-Content -LiteralPath $registryConfig -Value @'
version: 0.1
storage:
  filesystem:
    rootdirectory: /var/lib/registry
http:
  addr: 127.0.0.1:0
'@
        $registryContainer = Docker-Checked @('container', 'create', '--name', $registryName, '--network', 'host',
            '--mount', "type=bind,source=$registryConfig,target=/etc/distribution/config.yml,readonly",
            '--tmpfs', '/var/lib/registry', '--label', "$testLabel=$nonce", $registryImage)
        if ($registryContainer -cnotmatch '^[0-9a-f]{64}$') { throw 'No registry container creation receipt' }
        Docker-Checked @('container', 'start', $registryContainer) | Out-Null
        $port = $null
        $ready = [Diagnostics.Stopwatch]::StartNew()
        do {
            $logs = Docker-Checked @('container', 'logs', '--tail', '16', $registryContainer) 5 -AllowFailure
            if ($logs.Code) { throw 'Could not read the loopback registry startup log' }
            if ("$($logs.Out)`n$($logs.Err)" -cmatch 'listening on 127\.0\.0\.1:([1-9][0-9]{0,4})"') {
                $port = $Matches[1]
                break
            }
            Start-Sleep -Milliseconds 250
        } while ($ready.Elapsed.TotalSeconds -lt 15)
        if (!$port) { throw 'Fixture registry did not announce a daemon-loopback listener' }
        $address = "127.0.0.1:$port"
        $metadata = Join-Path $stage 'image-build.json'
        $fixtureTag = "$address/env-luna:fixture-$nonce$suffix"
        Use-BuildLock {
            # A cold recipe prints more APT progress than the bounded fixture
            # supervisor's stderr can hold. The metadata file carries the digest.
            Docker-Checked @('buildx', 'build', '--quiet', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false',
                '--load', '--metadata-file', $metadata, '--label', "$testLabel=$nonce", '--tag', $fixtureTag,
                (Join-Path $RepoRoot 'docker/env-luna')) 360 | Out-Host
        }
        $imageId = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $fixtureTag)
        Assert-EnvImageDigest $imageId
        $digest = Get-EnvImageDigest $metadata
        $pushed = Docker-Checked @('image', 'push', $fixtureTag) 120
        if ($pushed -cnotmatch "(?m)digest: $digest size:") { throw 'The loopback registry stored a different platform manifest' }
        Docker-Checked @('image', 'rm', $imageId) | Out-Null
        $fixture = Join-Path $assetDir 'image-fixture.json'
        $key = Join-Path $assetDir 'image-fixture-key.txt'
        & "$PSScriptRoot/env-image-manifest.ps1" -Tag env-v1 -Digest $digest -MinLuna '0.1.0' -Out $fixture -Throwaway -FixturePublicKey $key -OpenSsl $OpenSsl
        $record = Driver @('create-signed', $name, '1', $port)
        $reference = "$address/env-luna@$digest"
        $c = Assert-Container $record.containerId $record.id 'container'
        if ($c.Config.Image -cne $reference -or $record.imageDigest -cne $digest -or $record.imageVersion -ne 1 -or
            (Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'Creation did not use the signed digest' }

        $bad = 'sha256:' + '0' * 64
        & "$PSScriptRoot/env-image-manifest.ps1" -Tag env-v2 -Digest $bad -MinLuna '0.1.0' -Out $fixture -Throwaway -FixturePublicKey $key -OpenSsl $OpenSsl
        Driver @('create-signed', $collision, '2', $port) -Refused "could not pull the authenticated environment image $address/env-luna@$bad" | Out-Null
        if ((Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^$foreign$")) -or
            (Docker-Checked @('container', 'ls', '-aq', '--filter', "name=^/$foreign$"))) {
            throw 'The wrong digest left a provisioned resource'
        }
        Write-Host "Signed image creation used $reference and refused a wrong digest (evidence in $stage)"
        return
    }

    $built = Use-BuildLock {
        Docker-Checked @('build', '--quiet', '--platform', 'linux/amd64', '--label', "$testLabel=$nonce", '--tag', $image,
            (Join-Path $RepoRoot 'docker/env-luna')) 360
    }
    Assert-Engine
    if ($built -cnotmatch '^sha256:[0-9a-f]{64}$') { throw 'Fixture build did not return an image ID' }
    $builtImage = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $built) | ConvertFrom-Json
    if ($builtImage.Id -cne $built -or $builtImage.Config.Labels.$testLabel -cne $nonce) {
        throw 'Fixture build image identity changed'
    }
    $imageId = $built

    if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^${foreign}$")) { throw "Foreign test volume name in use: $foreign" }
    Docker-Checked @('volume', 'create', '--label', "$testLabel=$nonce", $foreign) | Out-Null
    Driver @('create', $collision, $imageId) -Refused 'already in use' | Out-Null
    $reserved = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $foreign) | ConvertFrom-Json
    if ($reserved.Labels.$testLabel -cne $nonce -or $reserved.Labels.$owner) { throw 'Foreign volume ownership changed' }

    Driver @('create', $name, $imageId) -Interrupt 'after-volume' -Refused 'interrupted at after-volume checkpoint' | Out-Null
    $pending = Checkpoint
    # A disposable stopped holder pins the fixture's volume before inserting
    # one directory and a sentinel. This simulates a partial initialization.
    $partialId = Docker-Checked @('container', 'create', '--name', $fixtureName, '--network', 'none', '--read-only',
        '--cap-drop', 'ALL', '--cap-add', 'CHOWN', '--cap-add', 'DAC_OVERRIDE', '--security-opt', 'no-new-privileges=true', '--user', '0:0',
        '--label', "$testLabel=$nonce", '--entrypoint', '/bin/sh',
        '--mount', "type=volume,source=$volume,target=/fixture,volume-nocopy", $imageId,
        '-ec', 'test ! -e /fixture/home; mkdir -m 700 /fixture/work; printf %s "$1" > /fixture/work/provision-sentinel; chown -R 1000:1000 /fixture/work',
        'sh', $nonce)
    if ($partialId -cnotmatch '^[0-9a-f]{64}$') { throw 'Invalid partial fixture holder ID' }
    Assert-Engine
    $v = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
    if ($v.CreatedAt -cne $pending.volume_created -or $v.Labels.$owner -cne $pending.record.id) {
        throw 'Fixture volume changed before the partial seed'
    }
    Docker-Checked @('container', 'start', '-a', $partialId) | Out-Null
    if ((Docker-Checked @('container', 'inspect', '--format', '{{.State.ExitCode}}', $partialId)) -cne '0') {
        throw 'Could not create the partial volume fixture'
    }

    Driver @('create', $name, $imageId) -Interrupt 'after-create' -Refused 'interrupted at after-create checkpoint' | Out-Null
    $created = Checkpoint
    $createdId = $created.record.containerId
    $first = Assert-Container $createdId $pending.record.id 'container'
    if ($first.State.Status -cne 'created' -or $created.volume_created -cne $pending.volume_created -or -not $created.seed_id) {
        throw 'The post-create checkpoint did not record the stopped management container and its volume'
    }
    Driver @('create', $name, $imageId) -Interrupt 'after-seed-removal' -Refused 'interrupted at after-seed-removal checkpoint' | Out-Null
    $removed = Checkpoint
    if ($removed.record.containerId -cne $createdId -or $removed.seed_removed -or
        (Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$($created.seed_id)"))) {
        throw 'Seed-removal retry did not retain the same management container'
    }
    Driver @('create', $name, $imageId) -Interrupt 'after-exe-install' -Refused 'interrupted at after-exe-install checkpoint' | Out-Null
    $installed = Checkpoint
    if ($installed.record.containerId -cne $createdId -or $installed.ready) { throw 'Installation checkpoint did not retain the container' }
    $beforeRetryHash = Docker-Checked @('exec', '-u', 'agent', $createdId, '/usr/bin/sha256sum', "$root/luna/luna")

    $record = Driver @('create', $name, $imageId)
    $duplicate = Driver @('create', $name, $imageId)
    if ($record.id -cne $duplicate.id -or $record.containerId -cne $duplicate.containerId -or $record.volume -cne $volume -or
        $record.engineId -cne $engine -or $record.imageDigest -cne $imageId -or $record.id -cne $pending.record.id -or
        $record.containerId -cne $createdId -or
        $pending.ready -or -not $pending.volume_created) { throw 'Retried or duplicate create did not converge' }
    $id = $record.containerId
    $management = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "label=$owner=$($record.id)",
        '--filter', "label=$roleLabel=container", '--filter', "label=$flavor=test")
    if ($management -cne $id -or
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/work/provision-sentinel")) -cne $nonce -or
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/sha256sum', "$root/luna/luna")) -cne $beforeRetryHash) {
        throw 'Retry did not keep one container, the partially seeded data, and the installed executable'
    }
    $container = Assert-Container $id $record.id 'container'
    if ($container.Config.Env -cnotcontains "LUNA_DOCKER_ENVIRONMENT=$($record.id)" -or
        $container.Config.Env -cnotcontains "LUNA_ENVIRONMENT_VOLUME=$root" -or
        $container.Config.Env -cnotcontains 'LUNA_FAKE_CLI=1') {
        throw 'The container does not carry its environment ID, volume root, and fixture offline mode'
    }
    if ($container.Mounts.Count -ne 2 -or -not ($container.Mounts | Where-Object { $_.Name -ceq $volume -and $_.Source -ceq $root -and $_.Destination -ceq $root }) -or
        -not ($container.Mounts | Where-Object { $_.Type -ceq 'bind' -and $_.Destination -ceq '/var/run/docker.sock' })) {
        throw 'Unexpected environment mount list'
    }
    if ((Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'The test guest unexpectedly has active sessions' }

    $checkGuest = @(
        'test "$(id -u)" = 1000; test "$(id -g)" = 1000; case " $(id -G) " in *" 0 "*) ;; *) exit 1 ;; esac',
        'grep -Eq "^CapEff:[[:space:]]+0+$" /proc/self/status; grep -Eq "^NoNewPrivs:[[:space:]]+1$" /proc/self/status',
        'test -S /var/run/docker.sock; docker version --format "{{.Server.Version}}"; docker compose version',
        'for dir in "$HOME" "$PWD" "${HOME%/home}/luna/accounts" "${HOME%/home}/luna/library"; do test "$(stat -c "%a:%u:%g" "$dir")" = 700:1000:1000; done',
        'ldd "${HOME%/home}/luna/luna" | grep "libgtk-3.so"',
        'set -- "${HOME%/home}"/luna/core/core-*.sock; test "$#" = 1 && test -S "$1" && test "${#1}" = 107'
    ) -join "`n"
    Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $checkGuest) | Out-Host
    Docker-Checked @('exec', '-u', 'agent', $id, "$root/luna/luna", '--environment-provision-test',
        "$root/luna/guard.json", 'guest-guard', $imageId) | Out-Null
    $guard = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/luna/guard.json") | ConvertFrom-Json
    if ($guard.environment -cne $record.id -or $guard.work -cne "$root/work" -or $guard.ownWork -cne 'pass' -or
        $guard.outside -cne 'ask') {
        throw 'The guard did not use the provisioned ID and workspace or classified a bind incorrectly'
    }
    Write-Host 'Provisioned guard: own-work bind passed, outside bind asked (classification only)'
    $wrongVolume = Docker-Checked @('exec', '-u', 'agent', '-e', "LUNA_ENVIRONMENT_VOLUME=$root/work", $id,
        "$root/luna/luna", '--environment-provision-test', "$root/luna/wrong-volume.json", 'guest-accounts') -AllowFailure
    $refusal = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/luna/wrong-volume.json") | ConvertFrom-Json
    if ($wrongVolume.Code -ne 1 -or $refusal.error -cnotlike '*Luna data directly inside it*') {
        throw 'The guest core reader did not reject an inconsistent volume marker'
    }
    Docker-Checked @('exec', '-u', 'agent', $id, "$root/luna/luna", '--environment-provision-test', "$root/luna/provision.json", 'guest-accounts') | Out-Null
    $accounts = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/luna/provision.json") | ConvertFrom-Json
    if ($accounts.root -cne "$root/luna/accounts" -or $accounts.accounts.Count -ne 2 -or
        ($accounts.accounts | Where-Object { $_.path -cnotlike "$root/luna/accounts/*/provision-test" })) {
        throw 'Guest accounts were not created inside the volume'
    }

    $wrongHash = '0' * 64
    $failed = Docker-Checked @('exec', '-i', '-u', 'agent', $id, '/usr/local/bin/install-core.sh', $wrongHash) -AllowFailure
    if (-not $failed.Code) { throw 'A copy with the wrong hash was accepted' }
    $actual = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/sha256sum', "$root/luna/luna")
    if (($actual -split ' ')[0] -ine (Get-FileHash -LiteralPath $core).Hash) { throw 'A failed copy changed the installed executable' }
    Assert-Engine
    $null = Assert-Container $id $record.id 'container'
    if ((Driver @('status', $record.id)).welcome.sessions -ne 0) { throw 'The test guest has active sessions' }
    Docker-Checked @('container', 'stop', '-t', '3', $id) | Out-Null
    $after = Driver @('start', $record.id)
    if ($after.record.containerId -cne $id -or $after.welcome.sessions -ne 0) { throw 'The environment did not restart as itself' }
    if ((Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/cat', "$root/work/provision-sentinel")) -cne $nonce) {
        throw 'Volume content did not survive the second start'
    }
    Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $checkGuest) | Out-Host
    Write-Host "Provision passed for $name using $id (evidence in $stage)"
} finally {
    # Never remove by name. Docker has no immutable volume ID and no
    # compare-and-delete, so even these disposable named volumes stay.
    try {
        Assert-Engine
        if ($partialId -cmatch '^[0-9a-f]{64}$') {
            try {
                $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $partialId) | ConvertFrom-Json
                if ($c.Id -cne $partialId -or $c.Name -cne "/$fixtureName" -or $c.Config.Labels.$testLabel -cne $nonce -or
                    $c.Image -cne $imageId) { throw 'Partial fixture ownership changed' }
                Docker-Checked @('container', 'rm', '-f', $partialId) | Out-Null
            } catch { $cleanup.Add("${fixtureName}: $_") }
        }
        if (Test-Path -LiteralPath $registry) {
            $entry = Checkpoint
            foreach ($item in @(
                @{ Name = $volume; Role = 'container'; Id = $entry.record.containerId },
                @{ Name = "luna-seed-$($entry.record.id)$suffix"; Role = 'seed'; Id = $entry.seed_id }
            )) {
                try {
                    $seen = Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "name=^/$($item.Name)$")
                    if (-not $seen) { continue }
                    Assert-RemovalReceipt $item.Id $seen
                    $c = Assert-Container $item.Id $entry.record.id $item.Role
                    if ($c.Name -cne "/$($item.Name)") { throw 'Container name changed' }
                    if ($item.Role -ceq 'container' -and $entry.ready -and $c.State.Running -and
                        (Driver @('status', $entry.record.id)).welcome.sessions -ne 0) { throw 'Test guest still has sessions' }
                    Assert-Engine
                    Docker-Checked @('container', 'rm', '-f', $item.Id) | Out-Null
                } catch { $cleanup.Add("$($item.Name): $_") }
            }
        }
        foreach ($candidate in $volume, $foreign) {
            if (Docker-Checked @('volume', 'ls', '-q', '--filter', "name=^${candidate}$")) {
                Write-Warning "Named volume left in place (Docker has no ID-conditional removal): $candidate"
            }
        }
        try {
            if ($imageId -cmatch '^sha256:[0-9a-f]{64}$') {
                $observed = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $imageId) -AllowFailure
                if (!$observed.Code) {
                    $im = $observed.Out | ConvertFrom-Json
                    if ($im.Id -cne $imageId -or $im.Config.Labels.$testLabel -cne $nonce) { throw 'Image ownership changed' }
                    Assert-Engine
                    Docker-Checked @('image', 'rm', $imageId) | Out-Null
                }
            } elseif (-not (Docker-Checked @('image', 'inspect', $image) -AllowFailure).Code) {
                throw 'No image ID was recorded; image left in place'
            }
        } catch { $cleanup.Add("${image}: $_") }
        if ($registryContainer -cmatch '^[0-9a-f]{64}$') {
            try {
                $c = Docker-Checked @('container', 'inspect', '--format', '{{json .}}', $registryContainer) | ConvertFrom-Json
                if ($c.Id -cne $registryContainer -or $c.Name -cne "/$registryName" -or $c.Config.Labels.$testLabel -cne $nonce -or
                    $c.Image -cne $registryImage) { throw 'Registry fixture identity changed' }
                Assert-Engine
                Docker-Checked @('container', 'rm', '-fv', $registryContainer) | Out-Null
            } catch { $cleanup.Add("${registryName}: $_") }
        }
        if ($registryImage -cmatch '^sha256:[0-9a-f]{64}$') {
            try {
                $im = Docker-Checked @('image', 'inspect', '--format', '{{json .}}', $registryImage) | ConvertFrom-Json
                if ($im.Id -cne $registryImage -or $im.Config.Labels.$testLabel -cne $nonce) { throw 'Registry image identity changed' }
                Assert-Engine
                Docker-Checked @('image', 'rm', $registryImage) | Out-Null
            } catch { $cleanup.Add("${registryImage}: $_") }
        }
    } catch { $cleanup.Add("engine: $_") }
    if ($cleanup.Count) { throw "Provision cleanup was incomplete: $($cleanup -join '; ')" }
}
