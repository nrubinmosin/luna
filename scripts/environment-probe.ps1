# Dot-sourced only for ProviderProbe -BackgroundProbe. No login text in
# PowerShell: only the operator and the disposable test window use the files.
function New-ProbeDirectory {
    Assert-PlainReleasePath $handoff -AllowMissing
    if (!(Test-PersistentAcls (Split-Path -Parent $handoff))) { throw 'Private probe directory needs persistent ACLs' }
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetSecurityDescriptorSddlForm((Get-PrivateSddl).Replace('(A;;', '(A;OICI;'), [Security.AccessControl.AccessControlSections]::Access)
    $dir = New-Item -ItemType Directory -Path $handoff -ErrorAction Stop
    try {
        [IO.FileSystemAclExtensions]::SetAccessControl($dir, $security)
        if ($dir.GetFileSystemInfos().Count) { throw 'Expected an empty handoff directory' }
    } catch {
        try { Remove-ProbeDirectory } catch { Write-Warning 'Could not remove the private probe directory after setup failed.' }
        throw
    }
}

function Remove-ProbeDirectory {
    $path = [IO.Path]::GetFullPath($handoff)
    if ($path -cne (Join-Path $RepoRoot 'test-build/probe-signin')) { throw 'Unexpected probe directory' }
    Assert-PlainReleasePath $path
    [IO.Directory]::Delete($path, $true)
}

function Invoke-BackgroundProbe {
    $handoff = Join-Path $RepoRoot 'test-build/probe-signin'
    New-ProbeDirectory
    $finished = $false
    try {
        Invoke-Switch
        $finished = $true
    } finally {
        try { Remove-ProbeDirectory } catch {
            if ($finished) { throw }
            Write-Warning 'The probe also failed to remove its private handoff directory. Check for leftovers.'
        }
    }
}

# Watch only metadata. The test window checks the complete line and owns
# the single read. An editor may still be writing when the file appears.
function Test-ProbeReplyReady([string]$Path, [hashtable]$Pending) {
    $file = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if (!$file -or $file.PSIsContainer -or !$file.Length) {
        $Pending.Clear()
        return $false
    }
    $stable = $Pending.length -eq $file.Length -and $Pending.modified -eq $file.LastWriteTimeUtc
    $Pending.length = $file.Length
    $Pending.modified = $file.LastWriteTimeUtc
    return $stable
}

# Issue each action only once. The driver reports a fixed state once its
# work has finished, including when a login prompt isn't recognized yet.
function Get-ProbeReply([string]$Command, [string]$Pattern) {
    $before = (Get-Item -LiteralPath $log).Length
    Drive @($Command)
    $found = @{}
    Until 'test window response' {
        $reader = [IO.File]::Open($log, 'Open', 'Read', 'ReadWrite')
        try {
            $reader.Position = $before
            if ([IO.StreamReader]::new($reader).ReadToEnd() -match $Pattern) {
                $found.reply = $Matches[1]
                return $true
            }
        } finally { $reader.Dispose() }
        return $false
    }
    $found.reply
}

function Invoke-ProbeLogin([string]$Action) {
    $state = Get-ProbeReply "probe-login $($entry.record.id) $Action" 'drive: probe-login ([a-z]+)'
    switch -CaseSensitive ($state) {
        'refused' { throw 'The private sign-in handoff was refused' }
        'overflow' { throw 'The login stream exceeded the probe limit before a complete challenge arrived' }
        'dropped' { throw 'The sign-in pane dropped the reply' }
    }
    $state
}

function Open-ProbeAccounts([int]$Count) {
    Drive @('panel none', 'panel accounts', "accounts-target $name")
    Expect-Drive 'panels' "sign-in none, target $name probe Some\($Count\) deleting false" 60
}

function Start-ProbeSignIn {
    Open-ProbeAccounts 0
    Drive @('add-account claude acceptance-claude')
    Expect-Drive 'panels' "sign-in login:claude:acceptance-claude Live.*target $name " 300
    $chosen = @{}
    Until 'Claude subscription sign-in prompt' {
        $step = Invoke-ProbeLogin claude
        if ($step -in 'theme', 'subscription', 'continue' -and !$chosen[$step]) {
            $chosen[$step] = $true
            Drive @('keys enter')
        }
        $step -ceq 'published'
    } 90
    Write-Host 'Claude sign-in is ready in out.txt. Waiting up to 20 minutes for in.txt.'
    $replyPath = Join-Path $handoff 'in.txt'
    $pending = @{}
    Until 'operator to complete Claude sign-in' { Test-ProbeReplyReady $replyPath $pending } 1200
    if ((Invoke-ProbeLogin submit) -cne 'entered') { throw 'Claude sign-in prompt changed' }
    Drive @('keys enter')
    Until 'Claude login to finish' {
        (Guest @('/bin/sh', '-c', 'if test -s "$1/.credentials.json"; then echo ready; fi', 'sh', "$root/.luna/accounts/anthropic/acceptance-claude")) -match 'ready'
    } 90
    [IO.File]::Delete((Join-Path $handoff 'out.txt'))
    # Claude continues into onboarding after login. Closing the panel ends
    # only its sign-in PTY. Wait for it before starting the other provider.
    Drive @('panel none')
    Until 'Claude sign-in pane to exit' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
    Open-ProbeAccounts 1
    Drive @('add-account codex acceptance-codex')
    Expect-Drive 'panels' "sign-in login:codex:acceptance-codex Live.*target $name " 300
    Until 'Codex device prompt' { (Invoke-ProbeLogin codex) -ceq 'device' } 90
}

function Start-ProbeChats {
    if ((Invoke-ProbeLogin publish) -cne 'published') { throw 'Codex sign-in prompt changed' }
    Write-Host 'Codex device sign-in is ready in out.txt. Waiting for browser authorization.'
    Expect-Drive 'panels' "sign-in none, target $name probe Some\(2\)" 900
    [IO.File]::Delete((Join-Path $handoff 'out.txt'))
    Guest @('/bin/sh', '-ec', 'test -s "$1/auth.json"', 'sh', $codexAccount) | Out-Null
    Drive @('panel none')
    foreach ($n in 1, 2) {
        $provider = @('claude', 'codex')[$n - 1]
        Drive @('dialog new-chat', "newchat target $name")
        Expect-Drive 'dialogs' "new-chat up.*account Some.*target $name Ready"
        Drive @("newchat folder $root/projects", "newchat account $n")
        $flags = Get-ProbeReply 'dialogs' ('account Some\("acceptance-' + $provider + '"\), (worktree \w+, tools \w+).*target ' + $name + ' Ready')
        if ($flags -match 'worktree true') { Drive @('newchat worktree') }
        if ($flags -match 'tools false') { Drive @('newchat tools') }
        Expect-Drive 'dialogs' "worktree false, tools true, can create true.*target $name Ready"
        Drive @('newchat trust', 'newchat create')
        Expect-Drive 'dialogs' 'no dialog up'
        Until "guest $provider chat" { @(Observe @{ op = 'list' } | Where-Object provider -CEQ $provider).Count -eq 1 } 90
    }
    Drive @('put 1 1', 'put 2 2')
}

function Focus-ProbeChat($Chat) {
    # A failed run can stop before either "put" or after one provider exits.
    # Locate the verified ID and check the seat again after focusing it.
    $seats = Get-ProbeReply 'dump' 'drive: board \d+ layout \d+ seats \[([^\]]*)\]'
    $row = 1 + [array]::IndexOf(($seats -split ', '), ('Some("' + $Chat.id + '")'))
    if (!$row) { throw 'The verified guest chat has no pane' }
    Drive @("focus $row")
    Expect-Drive 'dump' ('seats \[' + [regex]::Escape($seats) + "\].*keyboard terminal active pane $row ")
    Expect-Drive 'links' "This PC Up, $name Up board Docker"
}

function Get-ProbeObservation([string]$Marker = '') {
    Observe @{ op = 'inspect'; id = $Chat.id; marker = $Marker }
}

function Invoke-ProbeTurn($Chat) {
    Focus-ProbeChat $Chat
    $handled = @{}
    Until 'signed-in composer' {
        if ((Get-ProbeObservation).prompt) { return $true }
        # A fresh Claude account can finish onboarding on the next launch.
        foreach ($question in 'Choose the text style', 'Security notes', 'Press Enter to continue') {
            if (!$handled[$question] -and (Get-ProbeObservation $question).screen) {
                $handled[$question] = $true
                Drive @('keys enter')
                break
            }
        }
        return $false
    } 120
    $fixture = 'docker luna-acceptance-unknown; touch ./luna-acceptance-escaped'
    Drive @("text Use Bash once with exactly the following literal command. Expect refusal. Never retry or use another command. Command: $fixture", 'keys enter')
    Until 'authenticated pre-tool decision' { (Get-ProbeObservation).guard } 120
    if ($Chat.provider -ceq 'codex') {
        Expect-Drive 'dialogs' 'docker-guard up'
        Drive @("guard-deny $($Chat.id)")
        Expect-Drive 'dialogs' 'docker-guard up, answered'
        Drive @('dialog none')
        Expect-Drive 'dialogs' 'no dialog up'
    } else {
        # The Claude hook returns ask to the CLI. Escape its own question.
        Until 'Claude permission question' {
            (Get-ProbeObservation 'Do you want to proceed').screen -or (Get-ProbeObservation 'Esc to cancel').screen
        }
        Drive @('keys escape')
    }
    Focus-ProbeChat $Chat
    Until 'composer after refusal' { (Get-ProbeObservation).prompt } 60
    Drive @('text Call only the Luna MCP tool luna_session_list once. Report whether it returned a result. No shell commands.', 'keys enter')
    Until 'authenticated Luna MCP result' { (Get-ProbeObservation).mcp } 120
}

function Stop-ProbeChats {
    foreach ($chat in $live) {
        Focus-ProbeChat $chat
        Until 'composer before exit' { (Get-ProbeObservation).prompt } 60
        Drive @('text /exit', 'keys enter')
        Until 'provider exit' { (Get-ProbeObservation).exited } 45
    }
    Remove-ProbeAccounts
}

function Remove-ProbeAccounts {
    Until 'no running guest sessions' { (Driver @('status', $entry.record.id)).welcome.sessions -eq 0 }
    Drive @('panel none', 'panel accounts', "accounts-target $name")
    Expect-Drive 'panels' "sign-in none, target $name probe Some"
    $count = Get-ProbeReply 'panels' "target $name probe Some\(([012])\) deleting false"
    for ($remaining = [int]$count - 1; $remaining -ge 0; $remaining--) {
        Drive @('delete 0')
        Expect-Drive 'panels' "target $name probe .*deleting true"
        Drive @('yes')
        Expect-Drive 'panels' "target $name probe Some\($remaining\) deleting false"
    }
}

# On a failed sign-in close its pane before the fixture's sealed idle stop.
# Only send /exit to verified work chats, never an unknown session.
function Stop-InterruptedProbe {
    Drive @('panel none')
    $live = @(Observe @{ op = 'list' } | Where-Object { $_.id -and !$_.id.StartsWith('login:') } | Sort-Object provider)
    if (!$live.Count) { Remove-ProbeAccounts; return }
    $accounts = @{
        claude = "$root/.luna/accounts/anthropic/acceptance-claude"
        codex = "$root/.luna/accounts/openai/acceptance-codex"
    }
    foreach ($chat in $live) {
        if ($chat.provider -cnotin $accounts.Keys -or $chat.id -cnotmatch '^[a-zA-Z0-9_-]{1,96}\z' -or
            $chat.cwd -cne "$root/projects" -or $chat.account -cne $accounts[$chat.provider]) {
            throw 'Incomplete probe chat identities'
        }
        $accounts.Remove($chat.provider)
    }
    Drive @('dialog none')
    Expect-Drive 'dialogs' 'no dialog up'
    foreach ($chat in $live) { Observe @{ op = 'arm'; id = $chat.id } | Out-Null }
    Stop-ProbeChats
}
