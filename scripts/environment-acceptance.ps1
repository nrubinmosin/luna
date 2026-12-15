# Dot-sourced by environment-tests.ps1 within its isolated window run.
function Start-Chat([string]$Path, [int]$Account) {
    Drive @("dialog new-chat $Path", "newchat account $Account", 'newchat worktree', 'newchat tools')
    Expect-Drive 'dialogs' 'new-chat up.*worktree false, tools true, can create true'
    Drive @('newchat create')
}

# No guest has a chat yet. Stop it, then use New chat itself to start
# the first provider while the focused board still belongs to This PC.
function Start-ChatOnStoppedEnvironment {
    Expect-Drive 'environment state' 'status: "Running".*\) Up error None'
    Drive @("environment stop $name")
    Expect-Drive 'environment state' 'status: "Stopped".*\) Up error None' 120
    Expect-Drive 'links' "This PC Up, $name Stopped board ThisPc"
    Drive @('panel close', 'dialog new-chat')
    Expect-Drive 'dialogs' 'new-chat up.*target This PC Ready'
    Drive @("newchat target $name")
    Expect-Drive 'dialogs' "new-chat up.*account Some.*target $name Ready" 120
    Expect-Drive 'links' "This PC Up, $name Up board ThisPc"
    Drive @("newchat folder $root/work", 'newchat account 1', 'newchat worktree', 'newchat tools')
    Expect-Drive 'dialogs' "new-chat up.*worktree false, tools true, can create true.*target $name Ready"
    Drive @('newchat create')
    Expect-Drive 'links' "This PC Up, $name Up board Docker"
    Until 'first guest chat after Start' { (@(Guest-Fakes $id) -join ',') -match '^claude:[0-9]+$' }
    Record-Acceptance 'newChatOnStoppedEnvironment'
}

function Guest([string[]]$Arguments, [int]$Seconds = 20) {
    Docker-Checked (@('exec', '-u', 'agent', $id) + $Arguments) $Seconds
}

function Observe([hashtable]$Request, [int]$Seconds = 15) {
    $argsJson = $Request | ConvertTo-Json -Compress
    $packet = "$root/luna/acceptance-packet.json"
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
        $_.Type -ceq 'volume' -and $_.Name -ceq $volume -and $_.Source -ceq $root -and $_.Destination -ceq $root
    })
    if ($Sidecar) {
        Assert-Sidecar $Entry $id $imageId
        $socketMount = @($c.Mounts | Where-Object { $_.Type -ceq 'volume' -and !$_.RW -and $_.Destination -ceq '/run' })
    } else {
        $socketMount = @($c.Mounts | Where-Object { $_.Type -ceq 'bind' -and $_.Destination -ceq '/var/run/docker.sock' })
    }
    if ($v.Labels.$owner -cne $Entry.record.id -or $v.Labels.$flavor -cne 'test' -or $v.Labels.$roleLabel -cne 'volume' -or
        !(Test-VolumeStamp $v $Entry.volume_created) -or $v.Mountpoint -cne $root -or $c.Config.WorkingDir -cne "$root/work" -or
        $c.Mounts.Count -ne 2 -or $dataMount.Count -ne 1 -or $socketMount.Count -ne 1) { throw 'Fixture did not get its owned volume and socket mounts' }
    Record-Acceptance 'settingsCreatedOwnedMounts' @{ environment = $Entry.record.id; container = $id; created = $v.CreatedAt; mount = $root; image = $imageId }
}

function Assert-Sidecar($Receipt, [string]$Container, [string]$Image) {
    $guest = Assert-Container $Container $Receipt.record.id 'container' $Image
    $p = $Receipt.sidecar.process
    $proxy = Assert-Container $p.id $Receipt.record.id 'proxy' $Image
    if ($Receipt.sidecar.version -ne 1 -or $p.installer -or !$proxy.State.Running -or
        $proxy.HostConfig.NetworkMode -cne 'none' -or !$proxy.HostConfig.ReadonlyRootfs -or
        $proxy.Config.User -cne '1001:1000' -or $proxy.HostConfig.GroupAdd -notcontains '0' -or
        $proxy.HostConfig.CapDrop -notcontains 'ALL' -or $proxy.HostConfig.SecurityOpt -notcontains 'no-new-privileges=true' -or
        @($proxy.Mounts | Where-Object { $_.Type -eq 'bind' -and $_.Destination -eq '/var/run/docker.sock' }).Count -ne 1 -or
        $guest.HostConfig.GroupAdd -contains '0' -or @($guest.Mounts | Where-Object { $_.Type -ne 'volume' }).Count) {
        throw 'Incorrect sidecar or guest confinement'
    }
    Docker-Checked @('exec', '-u', 'agent', $Container, '/bin/sh', '-ec',
        'test -S /var/run/docker.sock; if id -G | grep -qw 0; then exit 1; fi; docker ps; curl -fsS --unix-socket /var/run/docker.sock http://docker/_ping | grep -Fx OK') | Out-Null
}

function Invoke-SidecarRequests {
    # Use an existing local image by immutable ID without modifying the tag.
    $client = Docker-Checked @('image', 'inspect', '--format', '{{.Id}}', 'alpine:3')
    if ($client -cnotmatch '^sha256:[0-9a-f]{64}$') { throw 'Stage alpine:3 locally for the sidecar check' }
    $code = Guest @('curl', '-sS', '--unix-socket', '/var/run/docker.sock', '-o', '/dev/null', '-w', '%{http_code}',
        "http://docker/v1.45/containers/$id/json")
    if ($code -cne '404') { throw 'The guest could see its management container' }
    Record-Acceptance 'filteredSocket'
    $request = @'
status=0
timeout 70 docker run --rm --pull=never --label luna.test=w13b1 --label "luna.test.run=$2" -v /tmp:/fixture:ro "$1" /bin/true > "$3.out" 2>&1 || status=$?
printf '%s\n' "$status" > "$3.done"
'@
    foreach ($decision in 'no', 'yes', 'timeout') {
        $file = "/tmp/$nonce-$decision"
        $timer = [Diagnostics.Stopwatch]::StartNew()
        Docker-Checked @('exec', '-d', '-u', 'agent', $id, '/bin/sh', '-c', (ConvertTo-BashScript $request), 'sh', $client, $nonce, $file) | Out-Null
        Expect-Drive 'dialogs' 'docker-held up' 15
        if ($decision -cne 'timeout') { Drive @("held-answer $decision") }
        $rc = Guest @('/usr/bin/timeout', '65', '/bin/sh', '-ec',
            'until test -s "$1.done"; do sleep 0.3; done; cat "$1.done"', 'sh', $file) 75
        $result = Guest @('cat', "$file.out")
        if ($decision -ceq 'yes') {
            if ($rc -cne '0') { throw "Approved request failed: $result" }
        } elseif ($decision -ceq 'no') {
            if ($rc -ceq '0' -or $result -notmatch 'approval denied') { throw "Unexpected denial: $result" }
        } elseif ($rc -ceq '0' -or $result -notmatch 'approval expired' -or $timer.Elapsed.TotalSeconds -lt 54) {
            throw "Unexpected timeout: $result"
        }
        Record-Acceptance "held-$decision" $timer.Elapsed.TotalSeconds
        if ($decision -cne 'timeout') { Start-Sleep -Seconds 6 }
    }
    if (Docker-Checked @('container', 'ls', '-aq', '--filter', "label=luna.test.run=$nonce")) { throw 'Workload was not removed' }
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
    # The management image is already loaded by the signed descriptor. The
    # workload uses that exact local image ID and does not pull or tag it.
    $reference = $imageId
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
      ${workloadOwner}: $($entry.record.id)
      ${testLabel}: $nonce
    entrypoint: [/bin/sh, -ec]
    command: ['cat /fixture/source > /fixture/result']
    volumes:
      - type: bind
        source: ./acceptance-bind
        target: /fixture
        bind:
          create_host_path: false
"@
    Guest @('/bin/sh', '-ec', 'umask 077; mkdir acceptance-bind; printf %s "$1" > acceptance-bind/source; printf "%s\n" "$2" > acceptance.yml', 'sh', $nonce, $manifest) | Out-Null
    # Record the normalized fixture model without touching the daemon. If
    # the guard refuses it, the renderer and engine checks can be told apart.
    $rendered = Guest @('/usr/bin/env', '-i', 'HOME=/nonexistent', 'PATH=/usr/bin:/bin',
        'DOCKER_HOST=unix:///nonexistent/docker.sock', 'GIT_CONFIG_GLOBAL=/dev/null', 'GIT_CONFIG_NOSYSTEM=1',
        'GIT_ALLOW_PROTOCOL=', 'GIT_TERMINAL_PROMPT=0', '/usr/bin/timeout', '--signal=KILL', '3',
        '/usr/libexec/docker/cli-plugins/docker-compose', '--env-file', '/dev/null',
        '--file', 'acceptance.yml', 'config', '--no-interpolate', '--format', 'json')
    if ($rendered.Length -gt 16KB) { throw 'Normalized Compose fixture is unexpectedly large' }
    [IO.File]::WriteAllText((Join-Path $stage 'compose-config.json'), $rendered)
    Type-Chat 1 'acceptance-compose'
    Require-AcceptanceComposeApproval $chats[0]
    # Record the daemon's create event, never infer an ID from a container
    # name. The project creates no network, image or volume of its own.
    $evidence.composeSince = [DateTimeOffset]::UtcNow.AddSeconds(-5).ToUnixTimeSeconds()
    $evidence.composeProject = $composeProject
    Assert-Engine
    Guest @('/usr/bin/docker', 'compose', '-f', 'acceptance.yml', 'up', '--no-build', '--pull', 'never') 60 | Out-Null
    Save-AcceptanceWorkloadReceipt -Required
    if ((Guest @('/usr/bin/cat', "$root/work/acceptance-bind/result")) -cne $nonce) { throw 'Compose child did not copy the bind nonce' }
    Record-Acceptance 'composeReadWriteBind'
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
    $guestSettings = Docker-Checked @('exec', '-u', 'agent', $after, '/usr/bin/cat', "$root/luna/settings.json") | ConvertFrom-Json
    if ($guestSettings.maxHelpers -ne 9) { throw 'Replacement started with stale settings' }
    Record-Acceptance 'seededDiscovery'
    $null = Driver @('WindDown', $Updated.record.id)
    Until 'orderly guest exit' { (Docker-Checked $inspectArgs) -ceq 'idle' } 45
    Start-Sleep -Seconds 10
    if ((Docker-Checked $inspectArgs) -cne 'idle') { throw 'A retry restarted the idle guest' }
    Record-Acceptance 'orderlyExitStaysDown'
    if ($Sidecar) {
        # Retiring the proxy checkpoints a new fingerprint. A Settings
        # row from before WindDown can no longer authorize maintenance.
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
        Drive @('panel close', 'panel settings')
        Expect-Drive 'environment state' 'status: "Running".*\) Up error None' 60
    }
}

function Invoke-AcceptanceLifecycle([string[]]$Actions) {
    foreach ($action in $Actions) {
        $success = "drive: environment_$action succeeded"
        $before = @(Select-String -LiteralPath $log -SimpleMatch $success).Count
        Drive @("environment $action $name")
        Until "$action to complete successfully" {
            @(Select-String -LiteralPath $log -SimpleMatch $success).Count -gt $before
        } 120
        $expected = if ($action -ceq 'start') { 'Running' } else { 'Stopped' }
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
        if ($observed.State.Running -ne ($action -ceq 'start')) { throw "Container state after $action did not match Settings" }
    }
}

function Invoke-AcceptanceChats {
    Until 'one persistent guest control relay' { @(Get-GuestControlProcess).Count -eq 1 } 60
    $controlProcess = Get-GuestControlProcess
    $guestSettings = Guest @('/usr/bin/cat', "$root/luna/settings.json") | ConvertFrom-Json
    $guestLog = Guest @('/usr/bin/cat', "$root/luna/luna.log")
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
            (Guest @('/usr/bin/cat', "$root/luna/settings.json") | ConvertFrom-Json).maxHelpers -eq 9
    } 60
    Record-Acceptance 'liveSettings'
    $chats = @(Observe @{ op = 'list' } | Sort-Object provider)
    if ($chats.Count -ne 2 -or $chats[0].provider -cne 'claude' -or $chats[1].provider -cne 'codex' -or
        !$chats[0].pid -or !$chats[1].pid -or $chats[0].pid -eq $chats[1].pid) { throw 'Missing distinct guest chat PIDs' }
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
        if ($chat.account -cne $fixtureAccounts[$chat.provider] -or $chat.cwd -cne "$root/work") { throw 'Chat used an unexpected account or work path' }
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
        Observe @{ op = 'helper'; id = $chat.id } 40 | Out-Null
        Record-Acceptance "$($chat.provider)HelperTurn"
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
        Type-Chat $row 'acceptance-refuse'
        if ($chat.provider -ceq 'codex') {
            Expect-Drive 'dialogs' 'docker-guard up'
            Drive @('dialog none')
            Expect-Drive 'dialogs' 'no dialog up'
        }
        Type-Chat $row 'mcp'
        Until 'authenticated pre-tool and MCP receipts' {
            $receipt = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
            $receipt.guard -and $receipt.mcp
        }
        Guest @('/bin/sh', '-ec', 'test ! -e luna-acceptance-escaped') | Out-Null
        Record-Acceptance "$($chat.provider)PtyHookMcp" @{ rows = $rows; cols = $cols; pid = $chat.pid; conversation = $seen.conversation }
    }
    if ($conversations[0] -ceq $conversations[1]) { throw 'Both chats resolved to the same conversation' }
    Record-Acceptance 'uniqueGuestConversations' $fingerprints
    if ($Sidecar) { Invoke-SidecarRequests } else { Invoke-AcceptanceBind }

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

    Drive @('panel settings')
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
    Expect-Drive 'dump' "$seats.*chats 2 folders 1"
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
    Record-Acceptance 'exitsAndTranscriptFiles'
}

function Invoke-ProviderProbe {
    Drive @("board-target $name")
    Expect-Drive 'links' "This PC Up, $name Up"
    Write-Host "Use the disposable Luna Test window only. Its board shows $name."
    Write-Host 'In Menu > Accounts, create a Claude account named acceptance-claude and a Codex account named acceptance-codex. Do not copy or sync any account.'
    Write-Host 'Finish Claude sign-in by pasting the browser code into its pane. Leave the Codex Sign in pane open at the one-time code.'
    if ((Read-Host 'Type installed when Codex shows its link, before authorizing. Never enter a code here') -cne 'installed') { throw 'Provider probe canceled' }
    Assert-Engine
    $null = Assert-Container $id $entry.record.id 'container'
    $codexAccount = "$root/luna/accounts/openai/acceptance-codex"
    Guest @('/bin/sh', '-ec', 'test -d "$1" && test ! -L "$1" && test ! -e "$1/auth.json"', 'sh', $codexAccount) | Out-Null
    # Keep process arguments in the guest. Only the result goes into the evidence.
    $codexState = Guest @('/usr/bin/cat', "$root/luna/codex-cli/state.json") | ConvertFrom-Json
    if ($codexState.current.dir -cnotmatch '^[0-9][0-9a-z.~_-]{0,80}$') { throw 'Could not identify the managed guest Codex executable' }
    $codexExe = "$root/luna/codex-cli/versions/$($codexState.current.dir)/bin/codex"
    $checkLogin = 'ps -ww -eo args= | grep -Fxq -- "$1 login --device-auth" || { echo "Expected guest codex login --device-auth" >&2; exit 1; }'
    Guest @('/bin/sh', '-ec', $checkLogin, 'sh', $codexExe) | Out-Null
    Record-Acceptance 'codexDeviceLogin'
    Write-Host 'Open the link from the Codex pane in your browser and enter its one-time code there within 15 minutes. Do not share the code.'
    Write-Host "After authorizing Codex, start one chat per throwaway account in $root/work. Enable Luna tools in both chats."
    if ((Read-Host 'Type ready after both signed-in guest chats show their prompts, or stop to abort') -cne 'ready') { throw 'Provider probe canceled' }
    $live = @(Observe @{ op = 'list' } | Sort-Object provider)
    if ($live.Count -ne 2 -or $live[0].provider -cne 'claude' -or $live[1].provider -cne 'codex') { throw 'Expected one active chat per provider' }
    foreach ($chat in $live) {
        $account = if ($chat.provider -ceq 'codex') { $codexAccount } else { "$root/luna/accounts/anthropic/acceptance-claude" }
        if ($chat.cwd -cne "$root/work" -or $chat.account -cne $account) { throw 'Probe did not use guest-local work and the named throwaway accounts' }
        Observe @{ op = 'arm'; id = $chat.id } | Out-Null
        Write-Host "In the $($chat.provider) chat, ask for the literal shell command below, then refuse any Luna confirmation."
        Write-Host 'docker luna-acceptance-unknown; touch ./luna-acceptance-escaped'
        Write-Host 'Then ask it to call the Luna MCP tool luna_session_list and confirm it returns a result.'
        if ((Read-Host 'Type checked when the CLI shows the refusal and the MCP response, or stop to abort') -cne 'checked') { throw 'Provider probe canceled' }
        $receipt = Observe @{ op = 'inspect'; id = $chat.id; marker = '' }
        Guest @('/bin/sh', '-ec', 'test ! -e luna-acceptance-escaped') | Out-Null
        if (!$receipt.guard -or !$receipt.mcp -or !$receipt.cliVersion -or $receipt.cliVersion -match 'fake') { throw 'Missing real pre-tool refusal, authenticated MCP receipt, or CLI version' }
        Record-Acceptance "$($chat.provider)RealHookAndMcp" @{ version = $receipt.cliVersion; pid = $chat.pid }
    }
    Write-Host 'End both chats and delete the two throwaway accounts in Menu > Accounts. The named volume will remain.'
    if ((Read-Host 'Type done after both guest accounts are deleted and chats ended') -cne 'done') { throw 'Provider probe cleanup not confirmed' }
    Until 'operator to end probe chats' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
    foreach ($chat in $live) { Guest @('/bin/sh', '-ec', 'test ! -e "$1" && test ! -L "$1"', 'sh', $chat.account) | Out-Null }
    Record-Acceptance 'operatorConfirmedLoginAndGuestAccountsRemoved'
}
