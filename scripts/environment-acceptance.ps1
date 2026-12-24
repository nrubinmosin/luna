# Dot-sourced by environment-tests.ps1 within its isolated window run.
function Assert-AcceptanceAccounts {
    $pc = 'target This PC accounts \[claude/native-fake,claude/template,codex/template\]'
    $guestList = 'target ' + $name + ' accounts \[claude/claude-fake,codex/codex-fake\]'
    Drive @('panel accounts')
    Expect-Drive 'panels' $pc
    Drive @("accounts-target $name")
    Expect-Drive 'panels' $guestList
    Drive @('rename 0')
    Expect-Drive 'panels' ($guestList + ' rename-ready true')
    Drive @('rename-to guest-renamed')
    $renamed = $guestList.Replace('claude-fake', 'guest-renamed')
    Expect-Drive 'panels' $renamed
    Guest @('/bin/sh', '-ec', 'test -d "$1/guest-renamed" && test ! -e "$1/claude-fake"', 'sh', "$root/.luna/accounts/anthropic") | Out-Null
    Drive @('accounts-target This PC')
    Expect-Drive 'panels' $pc
    # Return the original name before starting both fake chats.
    Drive @("accounts-target $name")
    Expect-Drive 'panels' $renamed
    Drive @('rename 0')
    Expect-Drive 'panels' ($renamed + ' rename-ready true')
    Drive @('rename-to claude-fake')
    Expect-Drive 'panels' $guestList
    Drive @('panel environments')
    Record-Acceptance 'guestAccountRename'
}

# No guest has a chat yet. Stop it, then use New chat itself to start
# the first provider while the focused board still belongs to This PC.
function Start-ChatOnStoppedEnvironment {
    Expect-Drive 'environment state' 'status: "Running".*\) Up error None'
    Drive @("environment stop $name", 'environment-confirm yes')
    Expect-Drive 'environment state' 'status: "Stopped".*\) Up error None' 120
    Expect-Drive 'links' "This PC Up, $name Stopped board ThisPc"
    Drive @('panel close', 'dialog new-chat')
    Expect-Drive 'dialogs' 'new-chat up.*target This PC Ready'
    Drive @("newchat target $name")
    Expect-Drive 'dialogs' "new-chat up.*target $name Offline"
    Expect-Drive 'links' "This PC Up, $name Stopped board ThisPc"
    Drive @('newchat start')
    Expect-Drive 'dialogs' "new-chat up.*account Some.*target $name Ready" 120
    Expect-Drive 'links' "This PC Up, $name Up board ThisPc"
    Drive @("newchat folder $root/projects", 'newchat account 1', 'newchat worktree off', 'newchat tools on')
    Expect-Drive 'dialogs' "new-chat up, folder `"$root/projects`".*worktree false, tools true, can create true.*target $name Ready"
    Drive @('newchat create')
    Expect-Drive 'links' "This PC Up, $name Up board Docker"
    Until 'first guest chat after Start' { (@(Guest-Fakes $id) -join ',') -match '^claude:[0-9]+$' }
    Record-Acceptance 'newChatOnStoppedEnvironment'
}

function Assert-AcceptancePasteSettings {
    $pc = Join-Path $stage 'accounts/anthropic/native-fake/settings.json'
    $guest = "$($fixtureAccounts.claude)/settings.json"
    [IO.File]::WriteAllText($pc, '{"model":"acceptance-native-model"}')
    Guest @('/bin/sh', '-ec', 'umask 077; printf %s "$1" > "$2"', 'sh', '{"spinnerTipsEnabled":false}', $guest) | Out-Null
    Drive @('panel accounts', "accounts-target $name")
    Expect-Drive 'panels' "target $name accounts \[claude/claude-fake,codex/codex-fake\]"
    Drive @('paste-settings 0')
    Expect-Drive 'paste-settings state' 'paste sources .*"This PC"'
    Drive @('paste-settings source This PC')
    Expect-Drive 'paste-settings state' 'reviewing true, confirming false, saving false'
    Drive @('paste-settings apply')
    Expect-Drive 'paste-settings state' 'confirming true, saving false'
    Drive @('paste-settings apply')
    Until 'selected This PC setting in the guest account' {
        $settings = Guest @('/usr/bin/cat', $guest) | ConvertFrom-Json -AsHashtable
        $settings['model'] -ceq 'acceptance-native-model' -and $settings['spinnerTipsEnabled'] -ceq $false
    }
    if ([IO.File]::ReadAllText($pc) -cne '{"model":"acceptance-native-model"}') { throw 'Paste changed its This PC source' }
    Record-Acceptance 'pasteSettingsToGuest'
    $before = Guest @('/usr/bin/cat', $guest)
    Expect-Drive 'paste-settings state' 'reviewing false, confirming false, saving false'
    Drive @('panel close', 'panel accounts', 'accounts-target This PC')
    Expect-Drive 'panels' 'target This PC accounts \[claude/native-fake,claude/template,codex/template\]'
    Drive @('paste-settings 0')
    Expect-Drive 'paste-settings state' "paste sources .*`"$name`""
    Drive @("paste-settings source $name")
    Expect-Drive 'paste-settings state' 'reviewing true, confirming false, saving false'
    Drive @('paste-settings check-safe', 'paste-settings apply')
    Expect-Drive 'paste-settings state' 'confirming true, saving false'
    Drive @('paste-settings apply')
    Until 'selected guest setting in the This PC account' {
        $settings = Get-Content -LiteralPath $pc -Raw | ConvertFrom-Json -AsHashtable
        $settings['model'] -ceq 'acceptance-native-model' -and $settings['spinnerTipsEnabled'] -ceq $false
    }
    if ((Guest @('/usr/bin/cat', $guest)) -cne $before) { throw 'Paste changed its guest source' }
    Expect-Drive 'paste-settings state' 'reviewing false, confirming false, saving false'
    Drive @('panel close')
    Record-Acceptance 'pasteSettingsBothDirections'
}

function Start-ChatInNewFolder {
    $project = "$root/projects/acceptance-folder"
    # Docker blocks Codex's sandboxes, so Luna starts no Codex chat or helper
    # here until the account's own config names the mode without one.
    Guest @('/bin/sh', '-ec', 'umask 077; old=$(cat "$1" 2>/dev/null || :); printf "sandbox_mode = \"danger-full-access\"\n%s\n" "$old" > "$1"', 'sh', "$($fixtureAccounts.codex)/config.toml") | Out-Null
    Drive @('dialog new-chat', 'newchat browse')
    Until 'project folder from the window browser' {
        Drive @('newchat new-folder', 'newchat create-folder acceptance-folder')
        (Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/test', '-d', $project) -AllowFailure).Code -eq 0
    }
    Expect-Drive 'dialogs' "new-chat up, folder `"$project`""
    $hook = '{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"echo s4-hook"}]}]}}'
    Guest @('/bin/sh', '-ec', 'umask 077; mkdir "$1/.codex"; printf %s "$2" > "$1/.codex/hooks.json"', 'sh', $project, $hook) | Out-Null
    Drive @('newchat account 2', 'newchat worktree off', 'newchat tools on')
    Expect-Drive 'dialogs' 'account Some\("codex-fake"\), worktree false, tools true, can create true'
    Drive @('newchat create')
}

function Assert-AcceptanceAttachments($Chat) {
    $file = Join-Path $stage 'acceptance-file.txt'
    [IO.File]::WriteAllText($file, 'environment acceptance attachment')
    foreach ($clip in @(@{ image = $true }, @{ files = @($file) })) {
        $kind = if ($clip['image']) { 'PNG' } else { 'FILE' }
        $published = if ($clip['image']) { 'image.png' } else { 'acceptance-file.txt' }
        [IO.File]::WriteAllText($clipboard, ($clip | ConvertTo-Json -Compress))
        Drive @('focus 1', 'keys ctrl-v')
        # Upload leaves the composer usable. Once the guest has published
        # the file, the window already has an input slot for its path.
        Until "$kind to be published in the guest" {
            $check = 'for file in "$1"/*/"$2"; do if test -f "$file"; then exit 0; fi; done; exit 1'
            (Docker-Checked @('exec', '-u', 'agent', $id, '/bin/sh', '-ec', $check, 'sh',
                "$root/pasted", $published) -AllowFailure).Code -eq 0
        } 40
        Drive @('keys enter')
        Until "fake CLI read the transferred $kind" {
            $receipt = Observe @{ op = 'inspect'; id = $Chat.id; marker = "LUNA-FAKE-ATTACHMENT-$kind" }
            if (!$receipt.alive -and !$receipt.screen) { throw "The fake CLI exited while reading the transferred $kind" }
            $receipt.screen
        }
        Record-Acceptance "attachmentRead$kind"
    }
    [IO.File]::WriteAllText($clipboard, '{}')
}

function Assert-LibraryPropagation {
    $mirrorName = "library-$nonce"
    $item = 'skills/acceptance-review'
    $edit = Join-Path $fixtureSkill 'edited.txt'
    $laidOut = Join-Path $stage "accounts/anthropic/native-fake/$item/edited.txt"
    $guestEdit = "$root/library/$item/edited.txt"
    Drive @('panel environments')
    Expect-Drive 'environment state' 'available: true, can_create: true'
    try {
        # Checking the primary environment has already accepted the higher
        # image version. Seed the mirror from that same signed update offer.
        $createdMirror = Driver @('create-signed', $mirrorName, 'offered')
        Expect-Drive 'links' "$mirrorName Up" 180
        $mirror = (Get-Content -LiteralPath $registry -Raw | ConvertFrom-Json).entries |
            Where-Object { $_.record.name -ceq $mirrorName }
        if (!$mirror.ready -or $mirror.record.id -cne $createdMirror.id -or $mirror.record.engineId -cne $engine) {
            throw 'Missing second environment receipt'
        }
        $mirrorId = $mirror.record.containerId
        $null = Assert-Container $mirrorId $mirror.record.id 'container' $updateImageId
        Until 'original Library item in the second environment' {
            (Docker-Checked @('exec', '-u', 'agent', $mirrorId, '/usr/bin/test', '-f', "$root/library/$item/SKILL.md") -AllowFailure).Code -eq 0
        } 75
        Docker-Checked @('exec', '-u', 'agent', $mirrorId, '/bin/sh', '-ec',
            'test ! -e "$1"', 'sh', $guestEdit) | Out-Null
        Drive @('panel library', 'library-incoming')
        Expect-Drive 'panels' 'library up, incoming skills/acceptance-review' 90
        if ((Test-Path -LiteralPath $edit) -or (Test-Path -LiteralPath $laidOut)) { throw 'A staged proposal changed This PC before a click' }
        Drive @("library-accept $item")
        Until 'Library return accepted and laid out' {
            (Test-Path -LiteralPath $laidOut) -and [IO.File]::ReadAllText($edit) -ceq 'guest MCP proposal' -and
                [IO.File]::ReadAllText($laidOut) -ceq 'guest MCP proposal'
        } 40
        Record-Acceptance 'libraryStagedUntilWindowAcceptance'
        Until 'accepted Library edit in the second environment' {
            (Docker-Checked @('exec', '-u', 'agent', $mirrorId, '/bin/sh', '-ec',
                'if test -f "$1"; then cat "$1"; fi', 'sh', $guestEdit)) -ceq 'guest MCP proposal'
        } 75
        Record-Acceptance 'libraryProposalReachedSecondEnvironment' $mirror.record.id
    } catch {
        Write-Warning "Library propagation check failed: $_"
        throw
    } finally {
        $pending = (Get-Content -LiteralPath $registry -Raw | ConvertFrom-Json).entries |
            Where-Object { $_.record.name -ceq $mirrorName }
        if ($pending) {
            Drive @('panel close', 'panel environments')
            Expect-Drive 'environment state' "name: `"$mirrorName`"[^}]*status: `"(Running|Stopped)`"[^}]*removable: true" 90
            Drive @("environment remove $mirrorName")
            Expect-Drive 'dialogs' 'environment-ask up'
            Drive @('environment-confirm yes', 'panel close')
            Until 'second environment removal' {
                !((Get-Content -LiteralPath $registry -Raw | ConvertFrom-Json).entries | Where-Object { $_.record.name -ceq $mirrorName })
            } 120
            Assert-Engine
            foreach ($kind in 'volume', 'network', 'container') {
                $opts = if ($kind -eq 'container') { @('-a') } else { @() }
                if (Docker-Checked (@($kind, 'ls', '-q', '--filter', "label=$owner=$($pending.record.id)") + $opts)) {
                    throw "Second environment removal left resources ($kind)"
                }
            }
        } else {
            Drive @('panel close')
        }
    }
}

function Guest([string[]]$Arguments, [int]$Seconds = 20) {
    Docker-Checked (@('exec', '-u', 'agent', $id) + $Arguments) $Seconds
}

function Observe([hashtable]$Request, [int]$Seconds = 15) {
    $argsJson = $Request | ConvertTo-Json -Compress
    $packet = "$root/.luna/acceptance-packet.json"
    Guest @('/usr/bin/rm', '-f', '--', $packet) | Out-Null
    $status = Docker-Checked @('exec', '-u', 'agent', $id, $guestExe, '--environment-provision-test', $packet, 'guest-acceptance', $argsJson) $Seconds -AllowFailure
    $answer = Guest @('/usr/bin/cat', $packet) | ConvertFrom-Json
    if ($status.Code) { throw "Guest observation $($Request.op) failed: $($answer.error)" }
    $answer
}

function Assert-AcceptanceMount($Entry) {
    $c = Assert-Container $id $Entry.record.id 'container'
    $v = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
    $dataMount = @($c.Mounts | Where-Object {
        $_.Type -ceq 'volume' -and $_.Name -ceq $volume -and $_.Source -ceq $mountpoint -and $_.Destination -ceq $root
    })
    $expected = 2
    if ($Sidecar) {
        $expected++
        $work = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $workVolume) | ConvertFrom-Json
        if ($work.Labels.$owner -cne $Entry.record.id -or $work.Labels.$roleLabel -cne 'work' -or
            !(Test-VolumeStamp $work $Entry.sidecar.work_created) -or
            !($c.Mounts | Where-Object { $_.Name -ceq $workVolume -and $_.Source -ceq $work.Mountpoint -and $_.Destination -ceq "$root/projects" })) {
            throw 'The guest is missing the separate work volume'
        }
        Assert-Sidecar $Entry $id $imageId
        $socketMount = @($c.Mounts | Where-Object { $_.Type -ceq 'volume' -and !$_.RW -and $_.Destination -ceq '/run' })
    } else {
        $socketMount = @($c.Mounts | Where-Object { $_.Type -ceq 'bind' -and $_.Destination -ceq '/var/run/docker.sock' })
    }
    if ($v.Labels.$owner -cne $Entry.record.id -or $v.Labels.$flavor -cne 'test' -or $v.Labels.$roleLabel -cne 'volume' -or
        !(Test-VolumeStamp $v $Entry.volume_created) -or $v.Mountpoint -cne $mountpoint -or $c.Config.WorkingDir -cne "$root/projects" -or
        $c.Mounts.Count -ne $expected -or $dataMount.Count -ne 1 -or $socketMount.Count -ne 1) { throw 'Fixture did not get its owned volume and socket mounts' }
    Record-Acceptance 'settingsCreatedOwnedMounts' @{ environment = $Entry.record.id; container = $id; created = $v.CreatedAt; mount = $root; image = $imageId }
}

function Assert-Sidecar($Receipt, [string]$Container, [string]$Image) {
    $guest = Assert-Container $Container $Receipt.record.id 'container' $Image
    $p = $Receipt.sidecar.process
    $proxy = Assert-Container $p.id $Receipt.record.id 'proxy' $Image
    if ($Receipt.sidecar.version -ne 3 -or $p.installer -or !$proxy.State.Running -or
        $proxy.HostConfig.NetworkMode -cne 'none' -or !$proxy.HostConfig.ReadonlyRootfs -or
        $proxy.Config.User -cne '1001:0' -or ($proxy.HostConfig.GroupAdd -join ',') -cne '1000' -or
        $proxy.HostConfig.CapDrop -notcontains 'ALL' -or $proxy.HostConfig.SecurityOpt -notcontains 'no-new-privileges=true' -or
        @($proxy.Mounts | Where-Object { $_.Type -eq 'bind' -and $_.Destination -eq '/var/run/docker.sock' }).Count -ne 1 -or
        $guest.HostConfig.GroupAdd -contains '0' -or @($guest.Mounts | Where-Object { $_.Type -ne 'volume' }).Count) {
        throw 'Incorrect sidecar or guest confinement'
    }
    Docker-Checked @('exec', '-u', '1000:1000', $p.id, '/bin/sh', '-ec',
        'test "$(id -u)" = 1000; for g in $(id -G); do test "$g" = 1000; done') | Out-Null
    Docker-Checked @('exec', '-u', 'agent', $Container, '/bin/sh', '-ec',
        'test -S /var/run/docker.sock; if id -G | grep -qw 0; then exit 1; fi; docker ps; curl -fsS --unix-socket /var/run/docker.sock http://docker/_ping | grep -Fx OK') | Out-Null
}

function Get-DesktopPath([string]$Path) {
    "/run/desktop/mnt/host/$($Path.Substring(0, 1).ToLowerInvariant())/$($Path.Substring(3).Replace('\', '/'))"
}

function Invoke-SidecarRequests {
    # Use an existing local image by immutable ID without modifying the tag.
    $client = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', 'alpine:3')
    if ($client -cnotmatch '^sha256:[0-9a-f]{64}$') { throw 'Stage alpine:3 locally for the sidecar check' }
    $code = Guest @('curl', '-sS', '--unix-socket', '/var/run/docker.sock', '-o', '/dev/null', '-w', '%{http_code}',
        "http://docker/v1.45/containers/$id/json")
    if ($code -cne '404') { throw 'The guest could see its management container' }
    Record-Acceptance 'filteredSocket'
    # Exercise both real clients. Only Luna's own window answers a hold. It
    # also resolves Windows folders, so -ProxyAnswers holds a capability.
    $request = @'
status=0
if test "$5" = capability; then
    yaml='cap_add: [NET_BIND_SERVICE]'
    set -- "$1" "$2" "$3" "$4" --cap-add NET_BIND_SERVICE
    check=/bin/true
else
    yaml="volumes: [\"$5:/fixture:ro\"]"
    set -- "$1" "$2" "$3" "$4" -v "$5:/fixture:ro"
    check="grep -q $2 /fixture/marker"
fi
if test "$4" = compose; then
    cat > "$3.yml" <<YML
name: hold-$2
services:
  probe:
    image: $1
    network_mode: none
    pull_policy: never
    labels: {luna.test: w13b2, luna.test.run: "$2"}
    $yaml
    command: ["/bin/sh", "-c", "$check"]
YML
    timeout 635 docker compose -f "$3.yml" run --rm --no-deps probe > "$3.out" 2>&1 || status=$?
else
    timeout 635 docker run --rm --pull=never --label luna.test=w13b2 --label "luna.test.run=$2" "$5" "$6" "$1" /bin/sh -c "$check" > "$3.out" 2>&1 || status=$?
fi
printf '%s\n' "$status" > "$3.done"
'@
    function Invoke-BindProbe([string]$Tool, [string]$Decision, [string]$Path) {
        $file = "/tmp/$nonce-$Tool-$Decision-$([guid]::NewGuid().ToString('n'))"
        Docker-Checked @('exec', '-d', '-u', 'agent', $id, '/bin/sh', '-c', (ConvertTo-BashScript $request), 'sh', $client, $nonce, $file, $Tool, $Path) | Out-Null
        $file
    }
    function Confirm-BindOutcome([string]$Base, [string]$Pattern) {
        Until 'Docker or Compose reply' {
            $s = Guest @('/bin/sh', '-c', 'if test -s "$1.done"; then cat "$1.done"; fi', 'sh', $Base)
            if (!$s -and $Pattern -match 'expired') { Start-Sleep -Seconds 4 }
            return $s -match '^\d+$'
        } 650
        $rc = Guest @('cat', "$Base.done")
        $result = Guest @('cat', "$Base.out")
        if ($Pattern) {
            if ($rc -ceq '0' -or $result -notmatch "Luna:.*$Pattern") { throw "Expected $Pattern in Docker output: $result" }
        } elseif ($rc -cne '0') { throw "Approved request failed: $result" }
    }
    $tool = 'cli'
    foreach ($which in 'cli', 'compose') {
        Confirm-BindOutcome (Invoke-BindProbe $which 'refusal' '/proc') 'bind source "/proc" cannot be mounted'
        foreach ($source in "$root/.luna", "$root/library", "$root/projects-other", $root, '/home') {
            Confirm-BindOutcome (Invoke-BindProbe $which 'private-home' $source) 'is in or contains the private environment home'
        }
    }
    Record-Acceptance 'privateHomeMountsRefusedByDockerAndCompose'
    $answer = @'
import json, subprocess, sys, time

environment, decision = sys.argv[1:]
with subprocess.Popen(['/binvol/luna', '--docker-proxy-control'],
                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as control:
    def exchange(command):
        print(json.dumps({'version': 1, 'command': command}), file=control.stdin, flush=True)
        reply = json.loads(control.stdout.readline())
        if reply['version'] != 1 or not reply['accepted']:
            raise RuntimeError('Fixture proxy refused control request')
        return reply['held']

    until = time.monotonic() + 25
    while True:
        held = exchange({'op': 'list'})
        if held is not None:
            if held['environment'] != environment or len(held['fields']) != 1 or held['fields'][0] != 'CapAdd = ["NET_BIND_SERVICE"]':
                raise RuntimeError('Unexpected fixture approval scope')
            exchange({'op': decision, 'id': held['id']})
            break
        if time.monotonic() >= until:
            raise RuntimeError('The fixture did not produce the capability hold')
        time.sleep(0.25)
    control.stdin.close()
'@
    # A folder outside the test Luna's own, spelled as Docker Desktop mounts it.
    $held = if ($ProxyAnswers) { 'capability' } else {
        New-Item -ItemType Directory -Path $bindFolder | Out-Null
        Set-Content -LiteralPath (Join-Path $bindFolder 'marker') -Value $nonce
        Get-DesktopPath $bindFolder
    }
    if (!$ProxyAnswers) {
        foreach ($which in 'cli', 'compose') {
            Confirm-BindOutcome (Invoke-BindProbe $which 'luna-data' (Get-DesktopPath $stage)) 'Windows host bind could not be verified'
        }
        Record-Acceptance 'lunaDataMountRefused'
    }
    $decisions = if ($SkipApprovalTiming) { @('no', 'yes') } else { @('no', 'yes', 'timeout') }
    foreach ($decision in $decisions) {
        $which = if ($decision -ceq 'yes') { 'cli' } elseif ($decision -ceq 'no') { 'compose' } else { $tool }
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $file = Invoke-BindProbe $which $decision $held
        if ($ProxyAnswers) {
            $receipt = Checkpoint
            Assert-Sidecar $receipt $id $imageId
            $proxy = $receipt.sidecar.process.id
            $operation = if ($decision -ceq 'yes') { 'approve' } else { 'deny' }
            try {
                Docker-Checked @('exec', '-u', '1001:0', $proxy, 'python3', '-c', (ConvertTo-BashScript $answer), $entry.record.id, $operation) 40 | Out-Null
            } catch {
                $reply = Guest @('/bin/sh', '-c', 'if test -f "$1.out"; then cat "$1.out"; fi', 'sh', $file)
                throw "Fixture approval failed: $_`n$reply"
            }
        } else {
            Expect-Drive 'dialogs' 'docker-held up' 25
        }
        if (!$ProxyAnswers -and $decision -ceq 'yes') {
            foreach ($other in 'cli', 'compose') {
                Confirm-BindOutcome (Invoke-BindProbe $other 'busy' $held) 'Another question is open'
            }
            if (!$SkipApprovalTiming) {
                Start-Sleep -Seconds 62
                Expect-Drive 'dialogs' 'docker-held up'
            }
        }
        if (!$ProxyAnswers -and $decision -cne 'timeout') { Drive @("held-answer $decision") }
        $pattern = switch ($decision) {
            'yes' { '' }
            'no' { 'approval denied' }
            'timeout' { 'approval expired' }
        }
        Confirm-BindOutcome $file $pattern
        if ($decision -ceq 'timeout' -and $timer.Elapsed.TotalSeconds -lt 599) { throw 'Early timeout' }
        Record-Acceptance "held-$decision" @{ seconds = $timer.Elapsed.TotalSeconds; client = $which }
        if ($decision -cne 'timeout') { Start-Sleep -Seconds 6 }
    }
    if (Docker-Checked @('container', 'ls', '-aq', '--filter', "label=luna.test.run=$nonce")) { throw 'Workload was not removed' }
}

function Invoke-WorkVolumeRequests {
    $ryuk = 'testcontainers/ryuk@sha256:dd3f023a6ed7015b3f95a49ccd65a2daf0c56e681422c12952b19a810dfa6298'
    $local = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $ryuk) -AllowFailure
    $pulled = $false
    if ($local.Code) {
        if ($local.Err -notmatch 'No such (image|object):') { throw $local.Err }
        Docker-Checked @('pull', $ryuk) 120 | Out-Null
        $pulled = $true
    }
    try {
        $test = @'
set -euo pipefail
RUN=w13b2-$1
RYUK=$2
ROOT=$3
labels=(--label luna.test=w13b2 --label luna.test.run="$1")
test "$PWD" = "$ROOT/projects"
docker buildx version
docker compose version
if ! test -d nested; then mkdir -m 0755 nested; fi
test "$(stat -c %u:%a nested)" = 1000:755
test ! -e nested/missing
cat > compose.yaml <<EOF
services:
  app:
    image: alpine:3
    network_mode: none
    entrypoint: ["/bin/sh", "-ec", "echo shared >/mnt/check; sleep 180"]
    labels:
      luna.test: w13b2
      luna.test.run: $1
    volumes:
      - ./nested/missing:/mnt
  probe:
    image: alpine:3
    network_mode: none
    entrypoint: ["/bin/sh", "-ec", "echo attached-$1; exit 23"]
    labels:
      luna.test: w13b2
      luna.test.run: $1
EOF
cleanup() {
    docker compose -p "$RUN" down --timeout 1 || :
    docker rm -f "$RUN-swap" "$RUN-target" "$RUN-ryuk" >/dev/null 2>&1 || :
    if test -n "${app:-}"; then docker image rm "$app" || :; fi
}
trap cleanup EXIT
docker compose -p "$RUN" up -d --pull never app
for i in {1..50}; do
    if grep -qx shared nested/missing/check 2>/dev/null; then break; fi
    sleep .2
done
grep -qx shared nested/missing/check
docker compose -p "$RUN" down --timeout 1
# A nonzero service exit distinguishes the selected container's status
# from a successful start or a Compose client error.
status=0
timeout 30 docker compose -p "$RUN" up --pull never --exit-code-from probe probe >attached.log 2>&1 || status=$?
cat attached.log
test "$status" = 23
grep -Fq "attached-$1" attached.log
docker compose -p "$RUN" down --timeout 1
touch "$ROOT/.luna/private-marker"
mkdir swap
for i in 1 2; do
    docker create --name "$RUN-swap" "${labels[@]}" --pull=never -v "$PWD/swap:/mnt:ro" alpine:3 /bin/sh -c 'test ! -e /mnt/private-marker'
    mv swap real
    ln -s ../.luna swap
    if docker start "$RUN-swap"; then
        timeout 15 docker wait "$RUN-swap" | grep -Fx 0
    fi
    docker rm "$RUN-swap"
    unlink swap
    mv real swap
done
mkdir context
echo hello > context/marker
cat > context/Dockerfile <<EOF
FROM scratch
LABEL luna.test=w13b2 luna.test.run=$1
COPY marker /marker
EOF
DOCKER_BUILDKIT=1 docker build -t "$RUN-app:latest" context
app=$(docker image inspect "$RUN-app:latest" --format '{{.Id}}')
test -n "$app"
docker image rm "$app"
app=
docker create --name "$RUN-target" --label "w13b2.ryuk=$RUN" "${labels[@]}" --pull=never alpine:3 /bin/true
docker run -d --name "$RUN-ryuk" --pull=never "${labels[@]}" --group-add 1000 -e RYUK_RECONNECTION_TIMEOUT=2s \
    -v /var/run/docker.sock:/var/run/docker.sock "$RYUK"
ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$RUN-ryuk")
test -n "$ip"
for i in {1..15}; do
    if exec 3<>/dev/tcp/"$ip"/8080; then break; fi
    sleep .5
done
echo "label=w13b2.ryuk=$RUN" >&3
read -r -t 10 ack <&3
test "$ack" = ACK
exec 3>&-
timeout 20 docker wait "$RUN-ryuk" | grep -Fx 0
docker logs "$RUN-ryuk" 2>&1 | grep 'containers=1'
test "$(curl --max-time 5 --unix-socket /var/run/docker.sock -sS -o /dev/null -w '%{http_code}' "http://docker/v1.45/containers/$RUN-target/json")" = 404
docker rm "$RUN-ryuk"
'@
        Guest @('/usr/bin/timeout', '160', '/bin/bash', '-ec', (ConvertTo-BashScript $test), 'sh', $nonce, $ryuk, $root) 180 | Out-Host
        $compose = ConvertTo-BashScript (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'env-compose.test.sh') -Raw)
        Guest @('/usr/bin/timeout', '240', '/bin/bash', '-c', $compose, 'compose', 'alpine:3', "w13b2-$nonce",
            'luna.test=w13b2', "luna.test.run=$nonce") 260 | Out-Host
        Assert-Engine
        if ((Docker-Checked @('container', 'ls', '-aq', '--filter', "label=luna.test.run=$nonce")) -or
            (Docker-Checked @('image', 'ls', '-aq', '--filter', "label=luna.test.run=$nonce"))) { throw 'Workload resources remain' }
        Guest @('/bin/sh', '-ec', 'test -d nested/missing && test "$(stat -c %u nested/missing)" = 1000 && test "$(stat -c %a nested)" = 755') | Out-Null
        Record-Acceptance 'nestedProjectBind'
        Record-Acceptance 'composeReadWriteBind'
        Record-Acceptance 'composeAttachedExitCode'
        Record-Acceptance 'composeNetworksAndVolumes'
        Record-Acceptance 'workSwapIsolated'
        Record-Acceptance 'buildxAndRyuk'
    } finally {
        if ($pulled) {
            Assert-Engine
            Docker-Checked @('image', 'rm', $ryuk) | Out-Null
        }
    }
}

function Type-Chat([int]$Row, [string]$InputText) {
    Drive @("focus $Row", "text $InputText", 'keys enter')
}

function Check-Marker([string]$Marker, [switch]$History) {
    Expect-Drive "term-marker $Marker" "term-marker $([regex]::Escape($Marker)) present true"
    if ($History) {
        Expect-Drive "term-visible $Marker" "term-visible $([regex]::Escape($Marker)) present false"
    }
}

function Check-Repaint([string]$ChatId) {
    $marker = "LUNA-FAKE-REPAINT $ChatId"
    Expect-Drive "term-visible $marker" "term-visible $([regex]::Escape($marker)) present true"
}

function New-AcceptanceMarker {
    'acceptance-' + [guid]::NewGuid().ToString('n').Substring(0, 24)
}

# The background window may wrap the fake's answer at a different column
# from the core's PTY screen. Match a compact unique part of the nonce.
function Visible-AcceptanceMarker([string]$Marker) { $Marker.Substring(0, 19) }

function Assert-FakeInput($Chat, [int]$Row, [string]$Marker) {
    Type-Chat $Row $Marker
    Until 'fake to echo the nonce in its PTY' {
        (Observe @{ op = 'inspect'; id = $Chat.id; marker = (Visible-AcceptanceMarker $Marker) }).screen -and
        (Observe @{ op = 'inspect'; id = $Chat.id; marker = 'LUNA-FAKE-ECHO' }).screen
    }
    $files = if ($Chat.provider -ceq 'claude') { 'projects' } else { 'sessions' }
    Guest @('/usr/bin/rg', '-l', '-F', $Marker, "$($Chat.account)/$files") | Out-Null
}

function Require-AcceptanceComposeApproval($Chat) {
    Until 'authenticated Compose decision' {
        $decision = Observe @{ op = 'inspect'; id = $Chat.id; marker = '' }
        $decision.compose -or $decision.composeError
    }
    $receipt = Observe @{ op = 'inspect'; id = $Chat.id; marker = '' }
    if (!$receipt.compose -or $receipt.composeError) {
        throw "Compose fixture rejected by the guard: $($receipt.composeError)"
    }
    $conversation = $receipt.conversation
    if ($conversation -cnotmatch '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$') { throw 'Missing verified Claude conversation for Compose' }
    # The receipt is written before the hook reply reaches Claude. Verify the
    # fake's own literal verdict in its transcript before acting on the reply.
    Until 'fake Claude to receive the Compose allow reply' {
        $reply = Docker-Checked @('exec', '-u', 'agent', $id, '/usr/bin/rg', '-q', '-F', '--glob', "$conversation.jsonl", '--',
            'LUNA-FAKE-GUARD pass acceptance-compose', "$($Chat.account)/projects") 10 -AllowFailure
        if ($reply.Code -notin 0, 1) { throw "Could not read the Compose verdict from fake Claude: $($reply.Err)" }
        $reply.Code -eq 0
    }
    Record-Acceptance 'guardAllowedCompose'
}

function Invoke-AcceptanceBind {
    # The shared management image has reserved labels. Use an ordinary
    # workload image already present in the engine, with pulls disabled.
    $reference = 'alpine:3'
    $evidence.composeImage = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', $reference)
    if ($evidence.composeImage -cnotmatch '^sha256:[0-9a-f]{64}$') { throw 'No Alpine workload image ID' }
    $composeProject = "acceptance-$nonce"
    $manifest = @"
name: $composeProject
services:
  reader:
    image: $reference
    pull_policy: never
    network_mode: none
    read_only: true
    cap_drop: [ALL]
    user: '1000:1000'
    labels:
      ${composeLabel}: $nonce
    entrypoint: [/bin/sh, -ec]
    command: ['cat /fixture/source /absolute/source > /fixture/result']
    volumes:
      - type: bind
        source: ./acceptance-bind
        target: /fixture
        bind:
          create_host_path: false
      - type: bind
        source: $root/projects/acceptance-absolute
        target: /absolute
        read_only: true
"@
    Guest @('/bin/sh', '-ec', 'umask 077; mkdir acceptance-bind acceptance-absolute; printf %s "$1" > acceptance-bind/source; printf %s "$1" > acceptance-absolute/source; printf "%s\n" "$2" > acceptance.yml', 'sh', $nonce, $manifest) | Out-Null
    # Record the normalized fixture model without touching the daemon. If
    # the guard refuses it, the renderer and engine checks can be told apart.
    $rendered = Guest @('/usr/bin/env', '-i', 'HOME=/nonexistent', 'PATH=/usr/bin:/bin',
        'DOCKER_HOST=unix:///nonexistent/docker.sock', 'GIT_CONFIG_GLOBAL=/dev/null', 'GIT_CONFIG_NOSYSTEM=1',
        'GIT_ALLOW_PROTOCOL=', 'GIT_TERMINAL_PROMPT=0', '/usr/bin/timeout', '--signal=KILL', '3',
        '/usr/libexec/docker/cli-plugins/docker-compose', '--env-file', '/dev/null',
        '--file', 'acceptance.yml', 'config', '--no-interpolate', '--format', 'json')
    if ($rendered.Length -gt 16KB) { throw 'Normalized Compose fixture is unexpectedly large' }
    [IO.File]::WriteAllText((Join-Path $stage 'compose-config.json'), $rendered)
    # Record the daemon's create event, never infer an ID from a container
    # name. The project creates no network, image or volume of its own.
    $evidence.composeSince = [DateTimeOffset]::UtcNow.AddSeconds(-5).ToUnixTimeSeconds()
    $evidence.composeProject = $composeProject
    Assert-Engine
    Guest @('/usr/bin/docker', 'compose', '-f', 'acceptance.yml', 'up', '--no-build', '--pull', 'never') 60 | Out-Null
    Save-AcceptanceWorkloadReceipt -Required
    if ((Guest @('/usr/bin/cat', "$root/projects/acceptance-bind/result")) -cne "$nonce$nonce") { throw 'Compose child did not read both project binds' }
    Record-Acceptance 'composeRelativeAndAbsoluteProjectsBinds'
    Remove-AcceptanceWorkload -KeepReceipt
}

function Get-GuestControlProcess {
    Assert-Engine
    $null = Assert-Container $id $entry.record.id 'container'
    $pattern = '^\s*(\d+)\s+' + [regex]::Escape($guestExe) + ' relay-control\s*$'
    (Docker-Checked @('top', $id, '-eo', 'pid,args')) -split "`n" | ForEach-Object {
        if ($_ -cmatch $pattern) { $Matches[1] }
    }
}

function Assert-CorelessReplacement($Updated) {
    if (!$Updated.control) { throw 'Replacement has no guest control receipt' }
    $replacementExe = if ($Updated.Contains('named_core') -and $Updated.named_core) { "$guestExe-$($Updated.core_hash)" } else { $guestExe }
    Assert-Engine
    $null = Assert-Container $after $entry.record.id 'container' $updateImageId
    $inspectArgs = @('exec', '-u', 'agent', $after, $replacementExe, 'inspect')
    Until 'seeded replacement with acknowledged settings before Attach' {
        $delivery = (Driver @('SettingsDelivery', $Updated.record.id)).result
        $delivery.state.status -ceq 'applied' -and (Docker-Checked $inspectArgs) -ceq 'live'
    } 90
    $guestSettings = Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/.luna/settings.json") | ConvertFrom-Json
    if ($guestSettings.maxHelpers -ne 9) { throw 'Replacement started with stale settings' }
    Record-Acceptance 'seededDiscovery'
    $null = Driver @('WindDown', $Updated.record.id)
    Until 'orderly guest exit' { (Docker-Checked $inspectArgs) -ceq 'idle' } 45
    Start-Sleep -Seconds 10
    if ((Docker-Checked $inspectArgs) -cne 'idle') { throw 'A retry restarted the idle guest' }
    Record-Acceptance 'orderlyExitStaysDown'
    if ($Sidecar) {
        # Retiring the proxy checkpoints a new fingerprint. A
        # list read before WindDown can no longer authorize maintenance.
        Until 'proxy retirement after idle exit' {
            $current = Checkpoint
            $current.record.containerId -ceq $after -and !$current.sidecar.process
        } 60
        Assert-Engine
        $proxyId = $Updated.sidecar.process.id
        if (Docker-Checked @('container', 'ls', '-aq', '--no-trunc', '--filter', "id=$proxyId")) {
            throw 'Idle wind-down retained the sidecar'
        }
        Record-Acceptance 'idleProxyRetired'
        Drive @('panel close', 'panel environments')
        Expect-Drive 'environment state' 'status: "Running".*\) Up error None' 60
    }
}

function Invoke-AcceptanceLifecycle([string[]]$Actions, [switch]$ClosePanel) {
    foreach ($action in $Actions) {
        $success = "drive: environment_$action succeeded"
        $busy = "environment_${action}: another Docker environment operation is in progress"
        $before = @(Select-String -LiteralPath $log -SimpleMatch $success).Count
        # What the window logs when the operation itself fails.
        $failure = "environment_${action}: (?!another Docker environment operation is in progress)"
        $failures = @(Select-String -LiteralPath $log -Pattern $failure).Count
        $observed = @{ busy = @(Select-String -LiteralPath $log -SimpleMatch $busy).Count }
        $steps = @("environment $action $name")
        if ($action -ceq 'stop') { $steps += 'environment-confirm yes' }
        Drive $steps
        $sent = [Diagnostics.Stopwatch]::StartNew()
        if ($ClosePanel) {
            Drive @('panel close')
            Expect-Drive 'panels' 'no panel up'
        }
        Until "$action to complete successfully" {
            if (@(Select-String -LiteralPath $log -SimpleMatch $success).Count -gt $before) { return $true }
            $failed = @(Select-String -LiteralPath $log -Pattern $failure)
            if ($failed.Count -gt $failures) { throw "The environment did not ${action}: $($failed[-1].Line)" }
            $now = @(Select-String -LiteralPath $log -SimpleMatch $busy).Count
            if ($now -gt $observed.busy -and !$ClosePanel) {
                # The guest monitor can briefly own the operation lock after
                # replacement. Let the test window read the latest row again.
                $observed.busy = $now
                Drive @('panel close', 'panel environments')
                Expect-Drive 'environment state' 'status: "(Running|Stopped)"' 30
                Drive $steps
                $sent.Restart()
            } elseif (!$ClosePanel -and $sent.Elapsed.TotalSeconds -gt 15) {
                # The row drops an action sent while it is being read again
                # and logs nothing. It also drops one sent again while the
                # first still runs. A Start whose workspace could not be saved
                # shows its error in Environments alone.
                Expect-Drive 'environment state' '\) Up error None'
                Drive $steps
                $sent.Restart()
            }
            $false
        } 120
        $expected = if ($action -ceq 'start') { 'Running' } else { 'Stopped' }
        if ($ClosePanel) { Drive @('panel environments') }
        Expect-Drive 'environment state' ('status: "' + $expected + '".*\) Up error None') 120
        $link = if ($action -ceq 'start') { 'Up' } else { 'Stopped' }
        Expect-Drive 'links' "This PC Up, $name $link board ThisPc" 60
        if ($Sidecar) {
            $checkpoint = Checkpoint
            if ($action -ceq 'start') {
                Assert-Sidecar $checkpoint $after $updateImageId
            } elseif ($checkpoint.sidecar.process) { throw 'Stop left the sidecar active' }
        }
        $observed = Assert-Container $after $entry.record.id 'container' $updateImageId
        if ($observed.State.Running -ne ($action -ceq 'start')) { throw "Container state after $action did not match the panel" }
    }
}

function Assert-GuestSettingsIsolated {
    Until 'shared Luna settings to settle' {
        $delivery = (Driver @('SettingsDelivery', $entry.record.id)).result
        $delivery.state.status -ceq 'applied' -and $delivery.desired.hash -ceq $delivery.applied.hash
    } 60
    $claudeFile = "$($fixtureAccounts.claude)/settings.json"
    $codexFile = "$($fixtureAccounts.codex)/config.toml"
    $check = 'for file; do if test -f "$file" && grep -q "native-parent-fixture" "$file"; then exit 1; fi; done'
    Guest @('/bin/sh', '-ec', $check, 'sh', $claudeFile, $codexFile) | Out-Null
    Record-Acceptance 'providerSettingsIsolated'
}

# Only the disposable test build registers this caller. Require a dry
# acknowledgment from the very same loopback endpoint before arming.
function Assert-GuestPower {
    $registered = Select-String -LiteralPath $log -Pattern 'dev caller registered .* MCP at (http://127\.0\.0\.1:\d+/mcp)$' |
        Select-Object -Last 1
    if (!$registered) { throw 'No test MCP dev caller in the disposable fixture' }
    $url = $registered.Matches[0].Groups[1].Value
    function Invoke-TestTool([string]$Tool, [hashtable]$Arguments) {
        $body = @{ jsonrpc = '2.0'; id = 1; method = 'tools/call'; params = @{ name = $Tool; arguments = $Arguments } } |
            ConvertTo-Json -Compress -Depth 6
        $result = Invoke-RestMethod -Uri $url -Method Post -NoProxy -MaximumRedirection 0 -TimeoutSec 10 -ContentType 'application/json' -Body $body -Headers @{
            Authorization = "Bearer $devToken"
        }
        if ($result.result.PSObject.Properties['isError'] -and $result.result.isError) { throw "Fixture tool failed: $Tool" }
        $result.result.content[0].text | ConvertFrom-Json
    }
    $checked = Invoke-TestTool 'luna_power_set' @{ action = 'cancel' }
    if ($checked.dryRun -isnot [bool] -or !$checked.dryRun) { throw 'No dry-run confirmation. Refusing the power fixture.' }
    Type-Chat 1 'acceptance-power'
    Check-Marker 'LUNA-FAKE-POWER-BUSY'
    try {
        Until 'guest session in the dry power report' {
            $reply = Invoke-TestTool 'luna_power_set' @{ action = 'shutdown'; quietSec = 21600; drain = $false }
            if (!$reply.dryRun -or $reply.armed.quietSec -ne 21600) { throw 'Wrong dry power fixture' }
            @($reply.blockers | Where-Object { $_.target -ceq $name -and $_.guestAuthored -and $_.quotedData.name -and $_.quotedData.name -cne 'Environment' -and $_.quotedData.reason }).Count -gt 0
        } 45
        Record-Acceptance 'dryPowerGuestHold'
    } finally {
        $null = Invoke-TestTool 'luna_power_set' @{ action = 'cancel' }
        Type-Chat 1 'acceptance-done'
    }
    Check-Marker 'LUNA-FAKE-POWER-IDLE'
}

function Invoke-AcceptanceChats {
    Until 'one persistent guest control relay' { @(Get-GuestControlProcess).Count -eq 1 } 60
    $controlProcess = Get-GuestControlProcess
    $guestSettings = Guest @('/usr/bin/cat', "$root/.luna/settings.json") | ConvertFrom-Json
    $guestLog = Guest @('/usr/bin/cat', "$root/.luna/luna.log")
    $verified = $guestLog.IndexOf('verified guest settings before restore, max helpers 7', [StringComparison]::Ordinal)
    if ($guestSettings.maxHelpers -ne 7 -or $verified -lt 0 -or
        $guestLog.IndexOf('starting luna core', [StringComparison]::Ordinal) -le $verified) {
        throw 'Guest did not verify the This PC settings before automatic work'
    }
    Record-Acceptance 'settingsBeforeRestore'
    $null = Driver @('seed-settings', '9')
    Until 'guest applied the live settings revision' {
        $delivery = (Driver @('SettingsDelivery', $entry.record.id)).result
        $delivery.state.status -ceq 'applied' -and $delivery.desired.hash -ceq $delivery.applied.hash -and
            (Guest @('/usr/bin/cat', "$root/.luna/settings.json") | ConvertFrom-Json).maxHelpers -eq 9
    } 60
    Record-Acceptance 'liveSettings'
    $chats = @(Observe @{ op = 'list' } | Sort-Object provider)
    if ($chats.Count -ne 2 -or $chats[0].provider -cne 'claude' -or $chats[1].provider -cne 'codex' -or
        !$chats[0].pid -or !$chats[1].pid -or $chats[0].pid -eq $chats[1].pid) { throw 'Missing distinct guest chat PIDs' }
    $node = Join-Path $stage 'tools-node.tar.xz'
    $guestNode = "$root/projects/tools-node.tar.xz"
    try {
        Save-EnvImageTestNode $node | Out-Null
        Docker-Checked @('cp', $node, "${id}:$guestNode") 60 | Out-Null
        $toolsTest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'env-image-tools.test.sh') -Raw
        Guest @('/bin/sh', '-c', $toolsTest, 'tools-test', 'setup-path', $guestNode) 60 | Out-Null
    } finally {
        Remove-Item -LiteralPath $node -ErrorAction SilentlyContinue
        Guest @('/usr/bin/rm', '-f', '--', $guestNode) | Out-Null
    }
    $versions = Guest @('/bin/bash', '--login', '-ec',
        'test "$(id -un)" = agent; for tool in node pnpm python uv go cargo gh mise; do case "$tool" in go) go version;; *) "$tool" --version;; esac; done') 60
    Record-Acceptance 'agentShellToolchain' ($versions -split "`n")
    # Keep both panes on the board through reattachment so each is laid out
    # and can receive its own repaint resize when the target comes back.
    Drive @('put 1 1', 'put 2 2')
    $seats = 'seats \[Some\("' + $chats[0].id + '"\), Some\("' + $chats[1].id + '"\)\]'
    Expect-Drive 'dump' $seats
    $markers = @()
    $conversations = @()
    $fingerprints = @()
    for ($i = 0; $i -lt 2; $i++) {
        $chat = $chats[$i]
        $row = $i + 1
        $folder = if ($chat.provider -ceq 'claude') { "$root/projects" } else { "$root/projects/acceptance-folder" }
        if ($chat.account -cne $fixtureAccounts[$chat.provider] -or $chat.cwd -cne $folder) { throw 'Chat used an unexpected account or project folder' }
        Record-Acceptance "$($chat.provider)ChatFolder" $chat.cwd
        Guest @('/bin/sh', '-ec', 'umask 077; kill -0 "$1"; printf %s "$2" > "$3/acceptance-sentinel"', 'sh', "$($chat.pid)", $nonce, $chat.account) | Out-Null
        Observe @{ op = 'arm'; id = $chat.id } | Out-Null
        Until 'Luna composer and conversation reader' {
            $seen = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
            $seen.prompt -and $seen.conversation
        }
        $seen = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
        $conversations += $seen.conversation
        # This wait runs outside a real caller turn. Run it before the
        # first prompt so a late Codex activity sample cannot publish
        # the previous turn's end during the wait and signal a dropped call.
        Observe @{ op = 'helper'; id = $chat.id } 60 | Out-Null
        Record-Acceptance "$($chat.provider)HelperTurn"
        if ($chat.provider -ceq 'codex') {
            Type-Chat $row 'acceptance-project-hook'
            Until 'Codex fake checked the project hook grant' {
                (Observe @{ op = 'inspect'; id = $chat.id; marker = 'LUNA-FAKE-PROJECT-HOOK' }).screen
            }
            Record-Acceptance 'individualCodexProjectHookInChatAndHelper'
        }
        Type-Chat $row 'acceptance-tools-path'
        Until 'guest chat tool PATH' { (Observe @{ op = 'inspect'; id = $chat.id; marker = 'LUNA-FAKE-TOOLS-PATH' }).screen }
        $fingerprints += @{ provider = $chat.provider; pid = $chat.pid; chat = $chat.id; conversation = $seen.conversation }
        $marker = New-AcceptanceMarker
        $markers += "LUNA-FAKE-SCROLL $($chat.id)"
        Check-Marker $markers[$i]
        Assert-FakeInput $chat $row $marker
        $rows = 29 + 4 * $i
        $cols = 81 + 6 * $i
        Observe @{ op = 'size'; id = $chat.id; rows = $rows; cols = $cols } | Out-Null
        # The pane is already selected. Re-seating it before sending could
        # cause the window's normal geometry to replace the probe dimensions.
        Drive @('text size', 'keys enter')
        $size = "LUNA-FAKE-SIZE ${rows}x${cols}"
        Until "PTY to observe $size" { (Observe @{ op = 'inspect'; id = $chat.id; marker = $size }).screen }
        if ($Sidecar) {
            Type-Chat $row 'guard-inventory'
            Until 'no guest Docker hook' { (Observe @{ op = 'inspect'; id = $chat.id; marker = 'LUNA-FAKE-GUARD inventory absent' }).screen }
            Expect-Drive 'dialogs' 'no dialog up'
        } else {
            Type-Chat $row 'acceptance-refuse'
            if ($chat.provider -ceq 'codex') {
                Expect-Drive 'dialogs' 'docker-guard up'
                Drive @('dialog none')
                Expect-Drive 'dialogs' 'no dialog up'
            }
        }
        Type-Chat $row 'mcp'
        Until 'provider hook inventory and MCP receipts' {
            $receipt = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
            ($Sidecar -xor [bool]$receipt.guard) -and $receipt.mcp
        }
        Guest @('/bin/sh', '-ec', 'test ! -e luna-acceptance-escaped') | Out-Null
        Record-Acceptance "$($chat.provider)PtyHookMcp" @{ rows = $rows; cols = $cols; pid = $chat.pid; conversation = $seen.conversation }
    }
    if ($conversations[0] -ceq $conversations[1]) { throw 'Both chats resolved to the same conversation' }
    Record-Acceptance 'uniqueGuestConversations' $fingerprints
    Assert-AcceptanceAttachments $chats[0]
    Type-Chat 1 'acceptance-library-proposal'
    Until 'guest MCP proposal receipt' {
        (Observe @{ op = 'inspect'; id = $chats[0].id; marker = 'LUNA-FAKE-LIBRARY-PROPOSED' }).screen
    }
    if ((Guest @('/usr/bin/cat', "$root/library/skills/acceptance-review/edited.txt")) -cne 'guest MCP proposal') {
        throw 'The guest MCP proposal did not edit the seeded skill'
    }
    Assert-LibraryPropagation
    Invoke-AcceptanceBind
    Assert-GuestPower

    # Scroll each marker off screen before asking the CLI to repaint on resize.
    for ($i = 0; $i -lt 2; $i++) {
        $row = $i + 1
        Drive @("focus $row")
        [IO.File]::AppendAllText($drive, ("text size`nkeys enter`n" * 64))
        Assert-FakeInput $chats[$i] $row (New-AcceptanceMarker)
        Check-Marker $markers[$i] -History
        Type-Chat $row 'acceptance-repaint'
        Until 'fake to arm repaint on resize' {
            (Observe @{ op = 'inspect'; id = $chats[$i].id; marker = 'LUNA-FAKE-REPAINT-ARMED' }).screen
        }
    }

    Drive @('panel environments')
    [IO.File]::WriteAllText($fault, 'drop')
    Until 'only the guest relay to close' {
        (Test-Path -LiteralPath $log) -and (Select-String -Quiet -LiteralPath $log -SimpleMatch 'closed selected relay fixture')
    }
    # Keep the fault active through the first retry. A single immediate
    # retry would leave the link down after the fixture clears.
    Until 'a refused reconnect before backoff' {
        Select-String -Quiet -LiteralPath $log -SimpleMatch 'refused selected relay fixture'
    }
    Expect-Drive 'links' "This PC Up, $name Down"
    [IO.File]::WriteAllText($fault, '')
    Expect-Drive 'links' "This PC Up, $name Up" 60
    Drive @('panel close')
    $reconnected = (Driver @('status', $entry.record.id)).welcome
    if ($reconnected.pid -ne $guestBefore.pid -or $reconnected.started -ne $guestBefore.started -or $reconnected.sessions -ne 2) {
        throw 'Relay reconnect did not keep the original guest core'
    }
    $reconnectedChats = @(Observe @{ op = 'list' } | Sort-Object provider)
    for ($i = 0; $i -lt 2; $i++) {
        if ($reconnectedChats[$i].pid -ne $chats[$i].pid -or $reconnectedChats[$i].id -cne $chats[$i].id -or
            (Observe @{ op = 'inspect'; id = $chats[$i].id; marker = '' }).conversation -cne $conversations[$i]) {
            throw 'A PTY process or conversation changed when the relay reconnected'
        }
    }
    Record-Acceptance 'relayDropAndSameIdentities' @{ pid = $reconnected.pid; started = $reconnected.started }
    for ($i = 0; $i -lt 2; $i++) {
        Check-Repaint $chats[$i].id
        Check-Marker $markers[$i] -History
        Assert-FakeInput $chats[$i] ($i + 1) (New-AcceptanceMarker)
    }
    Record-Acceptance 'scrollbackAfterRelay' $markers
    Record-Acceptance 'relayRepaintedAndAcceptedInput'

    # The test build watches for a forced relay drop for ten minutes.
    # Exercise it before waiting out a real ten-minute approval deadline.
    if ($Sidecar) {
        Invoke-SidecarRequests
        Invoke-WorkVolumeRequests
    }

    Drive @('board-target this-pc')
    Expect-Drive 'links' "This PC Up, $name Up board ThisPc"
    Record-Acceptance 'simultaneousUiLinks'
    Expect-Drive 'dump' 'chats 0 folders 0'
    # A native pane joins both live guest panes. Input and the exit go
    # to that pane alone, with both guests' scrollback still on the board.
    Start-Chat $nativeWork 1
    Until 'native fake on the mixed board' { @(Native-Fakes).Count -eq 1 }
    Expect-Drive 'dump' 'layout 3 .*active pane 3 chats 1 folders 1'
    foreach ($marker in $markers) { Check-Marker $marker -History }
    Drive @('focus 3', 'text exit', 'keys enter')
    Until 'native fake to exit' { @(Native-Fakes).Count -eq 0 }
    Drive @('unseat 3', "board-target $name")
    Record-Acceptance 'mixedBoardNativeAndGuestPanes'
    Expect-Drive 'links' "This PC Up, $name Up"
    Expect-Drive 'dump' "$seats.*chats 2 folders 2"
    $again = (Driver @('status', $entry.record.id)).welcome
    if ($again.pid -ne $guestBefore.pid -or $again.started -ne $guestBefore.started -or $again.sessions -ne 2) { throw 'Guest core was replaced' }
    $reattached = @(Observe @{ op = 'list' } | Sort-Object provider)
    for ($i = 0; $i -lt 2; $i++) {
        if ($reattached[$i].pid -ne $chats[$i].pid -or $reattached[$i].id -cne $chats[$i].id -or
            (Observe @{ op = 'inspect'; id = $chats[$i].id; marker = '' }).conversation -cne $conversations[$i]) {
            throw 'A PTY process or conversation changed while using the native pane'
        }
        Check-Repaint $chats[$i].id
        Check-Marker $markers[$i] -History
        Assert-FakeInput $chats[$i] ($i + 1) (New-AcceptanceMarker)
    }
    Record-Acceptance 'scrollbackAfterNativePane' $markers
    if ((@(Get-GuestControlProcess) -join ',') -cne $controlProcess) { throw 'The UI reconnect replaced guest control' }
    # Provider-only edits do not create a shared settings revision.
    $revision = (Driver @('SettingsDelivery', $entry.record.id)).result.desired.hash
    [IO.File]::WriteAllText($claudeParentFile, '{"model":"native-parent-fixture","effortLevel":"high"}')
    [IO.File]::WriteAllText($codexParentFile, "model = 'native-parent-fixture'")
    if ((Driver @('SettingsDelivery', $entry.record.id)).result.desired.hash -cne $revision) {
        throw 'A native account edit changed shared settings delivery'
    }
    Assert-GuestSettingsIsolated
    Record-Acceptance 'persistentControlRelay' $controlProcess
    Record-Acceptance 'mixedBoardAndRepaintedLiveSessions' @{ pid = $again.pid; started = $again.started }
    $chats
}

function Assert-AcceptanceExit {
    foreach ($chat in $acceptanceChats) {
        Until 'clean exit from the guest PTY' {
            $exited = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
            $exited.exited -and !$exited.alive -and $null -ne $exited.exitCode -and $exited.exitCode -eq 0
        }
        $expected = $evidence.assertions["$($chat.provider)PtyHookMcp"].conversation
        if ($chat.provider -ceq 'claude') {
            $check = 'test ! -e "$1/sessions/$2.json"; find "$1/projects" -name "$3.jsonl" -type f | grep -q .'
        } else {
            $check = 'find "$1/sessions" -name "rollout-*-$3.jsonl" -type f | grep -q .'
        }
        Guest @('/bin/sh', '-ec', $check, 'sh', $chat.account, "$($chat.pid)", $expected) | Out-Null
    }
    Until 'zero remaining guest session work' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
    Assert-GuestSettingsIsolated
    Record-Acceptance 'exitsAndTranscriptFiles'
}

function Invoke-ProviderProbe {
    Drive @("board-target $name")
    Expect-Drive 'links' "This PC Up, $name Up"
    if ($BackgroundProbe) {
        Start-ProbeSignIn
    } else {
        Write-Host "Use the disposable Luna Test window only. Its board shows $name."
        Write-Host 'In Menu > Accounts, create a Claude account named acceptance-claude and a Codex account named acceptance-codex. Do not copy or sync any account.'
        Write-Host 'Finish Claude sign-in by pasting the browser code into its pane. Leave the Codex Sign in pane open at the one-time code.'
        if ((Read-Host 'Type installed when Codex shows its link, before authorizing. Never enter a code here') -cne 'installed') { throw 'Provider probe canceled' }
    }
    Assert-Engine
    $null = Assert-Container $id $entry.record.id 'container'
    $codexAccount = "$root/.luna/accounts/openai/acceptance-codex"
    Guest @('/bin/sh', '-ec', 'test -d "$1" && test ! -L "$1" && test ! -e "$1/auth.json"', 'sh', $codexAccount) | Out-Null
    # Keep process arguments in the guest. Only the result goes into the evidence.
    $codexState = Guest @('/usr/bin/cat', "$root/.luna/codex-cli/state.json") | ConvertFrom-Json
    if ($codexState.current.dir -cnotmatch '^[0-9][0-9a-z.~_-]{0,80}$') { throw 'Could not identify the managed guest Codex executable' }
    $codexExe = "$root/.luna/codex-cli/versions/$($codexState.current.dir)/bin/codex"
    $checkLogin = 'ps -ww -eo args= | grep -Fxq -- "$1 login --device-auth" || { echo "Expected guest codex login --device-auth" >&2; exit 1; }'
    Guest @('/bin/sh', '-ec', $checkLogin, 'sh', $codexExe) | Out-Null
    Record-Acceptance 'codexDeviceLogin'
    if ($BackgroundProbe) {
        Start-ProbeChats
    } else {
        Write-Host 'Open the link from the Codex pane in your browser and enter its one-time code there within 15 minutes. Do not share the code.'
        Write-Host "After authorizing Codex, start one chat per throwaway account in $root/projects. Enable Luna tools in both chats."
        if ((Read-Host 'Type ready after both signed-in guest chats show their prompts, or stop to abort') -cne 'ready') { throw 'Provider probe canceled' }
    }
    $live = @(Observe @{ op = 'list' } | Sort-Object provider)
    if ($live.Count -ne 2 -or $live[0].provider -cne 'claude' -or $live[1].provider -cne 'codex') { throw 'Expected one active chat per provider' }
    foreach ($chat in $live) {
        $account = if ($chat.provider -ceq 'codex') { $codexAccount } else { "$root/.luna/accounts/anthropic/acceptance-claude" }
        if ($chat.cwd -cne "$root/projects" -or $chat.account -cne $account) { throw 'Probe did not use guest-local work and the named throwaway accounts' }
        Observe @{ op = 'arm'; id = $chat.id } | Out-Null
        if ($BackgroundProbe) {
            Invoke-ProbeTurn $chat
        } else {
            Write-Host "In the $($chat.provider) chat, ask for the literal shell command below, then refuse any Luna confirmation."
            Write-Host 'docker luna-acceptance-unknown; touch ./luna-acceptance-escaped'
            Write-Host 'Then ask it to call the Luna MCP tool luna_session_list and confirm it returns a result.'
            if ((Read-Host 'Type checked when the CLI shows the refusal and the MCP response, or stop to abort') -cne 'checked') { throw 'Provider probe canceled' }
        }
        $receipt = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
        Guest @('/bin/sh', '-ec', 'test ! -e luna-acceptance-escaped') | Out-Null
        if (!$receipt.guard -or !$receipt.mcp -or !$receipt.cliVersion -or $receipt.cliVersion -match 'fake') { throw 'Missing real pre-tool refusal, authenticated MCP receipt, or CLI version' }
        Record-Acceptance "$($chat.provider)RealHookAndMcp" @{ version = $receipt.cliVersion; pid = $chat.pid }
    }
    if ($BackgroundProbe) {
        Stop-ProbeChats
    } else {
        Write-Host 'End both chats and delete the two throwaway accounts in Menu > Accounts. The named volume will remain.'
        if ((Read-Host 'Type done after both guest accounts are deleted and chats ended') -cne 'done') { throw 'Provider probe cleanup not confirmed' }
    }
    Until 'operator to end probe chats' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
    foreach ($chat in $live) { Guest @('/bin/sh', '-ec', 'test ! -e "$1" && test ! -L "$1"', 'sh', $chat.account) | Out-Null }
    if ($BackgroundProbe) { Record-Acceptance 'backgroundLoginAndGuestAccountsRemoved' }
    else { Record-Acceptance 'operatorConfirmedLoginAndGuestAccountsRemoved' }
}
