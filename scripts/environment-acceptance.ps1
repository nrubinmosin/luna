# Dot-sourced by environment-tests.ps1 within its isolated window run.
function Start-Chat([string]$Path, [int]$Account) {
    Drive @("dialog new-chat $Path", "newchat account $Account", 'newchat worktree', 'newchat tools')
    Expect-Drive 'dialogs' 'new-chat up.*worktree false, tools true, can create true'
    Drive @('newchat create')
}

function Guest([string[]]$Arguments, [int]$Seconds = 20) {
    Docker-Checked (@('exec', '-u', 'agent', $id) + $Arguments) $Seconds
}

function Observe([hashtable]$Request, [int]$Seconds = 15) {
    $argsJson = $Request | ConvertTo-Json -Compress
    Guest @($guestExe, '--environment-provision-test', "$root/luna/acceptance-packet.json", 'guest-acceptance', $argsJson) $Seconds | Out-Null
    Guest @('/usr/bin/cat', "$root/luna/acceptance-packet.json") | ConvertFrom-Json
}

function Assert-AcceptanceMount($Entry) {
    $c = Assert-Container $id $Entry.record.id 'container'
    $v = Docker-Checked @('volume', 'inspect', '--format', '{{json .}}', $volume) | ConvertFrom-Json
    $dataMount = @($c.Mounts | Where-Object {
        $_.Type -ceq 'volume' -and $_.Name -ceq $volume -and $_.Source -ceq $root -and $_.Destination -ceq $root
    })
    $socketMount = @($c.Mounts | Where-Object { $_.Type -ceq 'bind' -and $_.Destination -ceq '/var/run/docker.sock' })
    if ($v.Labels.$owner -cne $Entry.record.id -or $v.Labels.$flavor -cne 'test' -or $v.Labels.$roleLabel -cne 'volume' -or
        $v.CreatedAt -cne $Entry.volume_created -or $v.Mountpoint -cne $root -or $c.Config.WorkingDir -cne "$root/work" -or
        $c.Mounts.Count -ne 2 -or $dataMount.Count -ne 1 -or $socketMount.Count -ne 1) { throw 'Fixture did not get its owned volume and socket mounts' }
    Record-Acceptance 'settingsCreatedOwnedMounts' @{ environment = $Entry.record.id; container = $id; created = $v.CreatedAt; mount = $root; image = $imageId }
}

function Type-Chat([int]$Row, [string]$InputText) {
    Drive @("put 1 $Row", 'focus 1', "text $InputText", 'keys enter')
}

function Check-Marker([int]$Row, [string]$Marker) {
    Drive @("put 1 $Row")
    Expect-Drive "term-marker $Marker" "term-marker $([regex]::Escape($Marker)) present true"
}

function New-AcceptanceMarker {
    'acceptance-' + [guid]::NewGuid().ToString('n').Substring(0, 24)
}

function Invoke-AcceptanceBind {
    $reference = "127.0.0.1:$port/env-luna@$digest"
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
      ${owner}: $($entry.record.id)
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
    Type-Chat 1 'acceptance-compose'
    Until 'authenticated Compose allow receipt' { (Observe @{ op = 'inspect'; id = $chats[0].id; marker = '' }).compose }
    Check-Marker 1 'LUNA-FAKE-GUARD pass acceptance-compose'
    # Record the daemon's create event, never infer an ID from a container
    # name. The project creates no network, image or volume of its own.
    $evidence.composeSince = [DateTimeOffset]::UtcNow.AddSeconds(-5).ToUnixTimeSeconds()
    $evidence.composeProject = $composeProject
    Record-Acceptance 'guardAllowedCompose'
    Assert-Engine
    Guest @('/usr/bin/docker', 'compose', '-f', 'acceptance.yml', 'up', '--no-build', '--pull', 'never') 60 | Out-Null
    if ((Guest @('/usr/bin/cat', "$root/work/acceptance-bind/result")) -cne $nonce) { throw 'Compose child did not copy the bind nonce' }
    Record-Acceptance 'composeReadWriteBind'
}

function Invoke-AcceptanceChats {
    $chats = @(Observe @{ op = 'list' } | Sort-Object provider)
    if ($chats.Count -ne 2 -or $chats[0].provider -cne 'claude' -or $chats[1].provider -cne 'codex' -or
        !$chats[0].pid -or !$chats[1].pid -or $chats[0].pid -eq $chats[1].pid) { throw 'Missing distinct guest chat PIDs' }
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
        $fingerprints += @{ provider = $chat.provider; pid = $chat.pid; chat = $chat.id; conversation = $seen.conversation }
        $marker = New-AcceptanceMarker
        $markers += $marker
        Type-Chat $row $marker
        Check-Marker $row "LUNA-FAKE-ECHO $marker"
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
        Check-Marker $row "LUNA-FAKE-MCP $($chat.id)"
        Guest @('/bin/sh', '-ec', 'test ! -e luna-acceptance-escaped') | Out-Null
        Record-Acceptance "$($chat.provider)PtyHookMcp" @{ rows = $rows; cols = $cols; pid = $chat.pid; conversation = $seen.conversation }
        Observe @{ op = 'helper'; id = $chat.id } 40 | Out-Null
        Record-Acceptance "$($chat.provider)HelperTurn"
    }
    if ($conversations[0] -ceq $conversations[1]) { throw 'Both chats resolved to the same conversation' }
    Record-Acceptance 'uniqueGuestConversations' $fingerprints
    Invoke-AcceptanceBind

    Drive @('panel settings')
    [IO.File]::WriteAllText($fault, 'drop')
    Until 'only the selected relay to close' {
        (Test-Path -LiteralPath $log) -and (Select-String -Quiet -LiteralPath $log -SimpleMatch 'closed selected relay fixture')
    }
    [IO.File]::WriteAllText($fault, '')
    Expect-Drive 'environment state' 'active_id: Some.* Up' 60
    Drive @('panel close')
    for ($i = 0; $i -lt 2; $i++) {
        Check-Marker ($i + 1) "LUNA-FAKE-ECHO $($markers[$i])"
        $marker = New-AcceptanceMarker
        Type-Chat ($i + 1) $marker
        Check-Marker ($i + 1) "LUNA-FAKE-ECHO $marker"
    }
    $reconnected = (Driver @('status', $entry.record.id)).welcome
    if ($reconnected.pid -ne $guestBefore.pid -or $reconnected.started -ne $guestBefore.started -or $reconnected.sessions -ne 2) {
        throw 'Relay reconnect did not keep the original guest core'
    }
    Record-Acceptance 'relayDropAndBacklog' @{ pid = $reconnected.pid; started = $reconnected.started }

    Drive @('panel settings', 'environment attach this-pc')
    Expect-Drive 'environment state' 'active_id: None.* Up'
    Expect-Drive 'dump' 'chats 0 folders 0'
    foreach ($marker in $markers) { Expect-Drive "term-marker $marker" "term-marker $marker present false" }
    Drive @("environment attach $name")
    Expect-Drive 'environment state' 'active_id: Some.* Up'
    Expect-Drive 'dump' 'chats 2 folders 1'
    Drive @('panel close')
    $again = (Driver @('status', $entry.record.id)).welcome
    if ($again.pid -ne $guestBefore.pid -or $again.started -ne $guestBefore.started -or $again.sessions -ne 2) { throw 'Guest core was replaced' }
    $reattached = @(Observe @{ op = 'list' } | Sort-Object provider)
    for ($i = 0; $i -lt 2; $i++) {
        if ($reattached[$i].pid -ne $chats[$i].pid -or $reattached[$i].id -cne $chats[$i].id -or
            (Observe @{ op = 'inspect'; id = $chats[$i].id; marker = '' }).conversation -cne $conversations[$i]) {
            throw 'A PTY process or conversation changed during reattachment'
        }
        Check-Marker ($i + 1) "LUNA-FAKE-ECHO $($markers[$i])"
        $marker = New-AcceptanceMarker
        Type-Chat ($i + 1) $marker
        Check-Marker ($i + 1) "LUNA-FAKE-ECHO $marker"
    }
    Record-Acceptance 'isolatedTargetAndSameLiveSessions' @{ pid = $again.pid; started = $again.started }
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
    Drive @("environment attach $name")
    Expect-Drive 'environment state' 'active_id: Some.* Up'
    Write-Host "Use the disposable Luna Test window only. Its selected environment is $name."
    Write-Host 'In Menu > Accounts, create a Claude account named acceptance-claude and a Codex account named acceptance-codex. Do not copy or sync any account.'
    Write-Host 'Finish Claude sign-in yourself. Let the Codex Sign in pane finish installing Codex, then close that pane when it offers browser login.'
    if ((Read-Host 'Type installed after Codex is installed and the sign-in pane is closed, or stop to abort') -cne 'installed') { throw 'Provider probe canceled' }
    Assert-Engine
    $null = Assert-Container $id $entry.record.id 'container'
    $codexAccount = "$root/luna/accounts/openai/acceptance-codex"
    Guest @('/bin/sh', '-ec', 'test -d "$1" && test ! -L "$1" && test ! -e "$1/auth.json"', 'sh', $codexAccount) | Out-Null
    $codexState = Guest @('/usr/bin/cat', "$root/luna/codex-cli/state.json") | ConvertFrom-Json
    if ($codexState.current.dir -cnotmatch '^[0-9][0-9a-z.~_-]{0,80}$') { throw 'Could not identify the managed guest Codex executable' }
    $codexExe = "$root/luna/codex-cli/versions/$($codexState.current.dir)/bin/codex"
    Guest @('/usr/bin/test', '-x', $codexExe) | Out-Null
    Write-Host 'Run this in another PowerShell terminal and finish the device authorization yourself. Do not share the code.'
    Write-Host "docker --config `"$config`" --host npipe:////./pipe/dockerDesktopLinuxEngine exec -it -u agent -e CODEX_HOME=$codexAccount $id $codexExe login --device-auth"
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
