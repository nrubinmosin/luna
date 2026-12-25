#Requires -Version 7.4
# How many processors the build containers get, on a made-up Docker.
. "$PSScriptRoot/lib.ps1"

$calls = [Collections.Generic.List[string]]::new()
$processors = '8'
$help = '      --resource stringArray   Resource limits'
$infoExit = 0
function docker {
    $global:LASTEXITCODE = 0
    if ($args[0] -ceq 'info') { $calls.Add('info'); $global:LASTEXITCODE = $infoExit; return $processors }
    if ("$args" -ceq 'build --help') { return $help }
    $calls.Add("$args")
}
function Assert-Same([string]$What, $Actual, [string]$Expected) {
    if ("$Actual" -cne $Expected) { throw "$What`: expected '$Expected', got '$Actual'" }
}
function Assert-Refused([string]$What, [string]$Pattern) {
    $said = try { "gave $(Get-BuildCpuArgs)" } catch { "$_" }
    if ($said -notmatch $Pattern) { throw "$What`: expected a refusal, got: $said" }
}

$was = $env:LUNA_BUILD_CPUS, $env:GITHUB_ACTIONS
$culture = [cultureinfo]::CurrentCulture
try {
    $env:LUNA_BUILD_CPUS = $env:GITHUB_ACTIONS = $null
    foreach ($case in @('10', '5'), @('7', '3'), @('2', '1'), @('1', '1')) {
        $processors = $case[0]
        Assert-Same "$processors processors" (Get-BuildCpuArgs) "--cpus $($case[1])"
    }
    $processors = ''
    Assert-Refused 'no count' 'did not say how many'
    $processors = '8'
    $infoExit = 1
    Assert-Refused 'a failed docker info' 'did not say how many'
    $infoExit = 0

    # What the runs and the image builds are given.
    $calls.Clear()
    Invoke-WinBuild 'windows' 'test' 'unused' 'true' @('--cpus', '2')
    Invoke-LinuxCargo 'linux' 'test' 'unused' 'true' -Copy $false
    Assert-Same 'the Windows run' ($calls[1] -cmatch '^run --rm --cpus 4 .* --cpus 2 ') 'True'
    Assert-Same 'the Linux run' ($calls[3] -cmatch '^run --rm --init --cpus 4 ') 'True'
    Assert-Same 'an image build' (Get-ImageCpuArgs) '--resource cpu-quota=400000'
    $help = '      --tag stringArray'
    Assert-Same 'an image build without the flag' (Get-ImageCpuArgs) ''
    $help = '      --resource stringArray   Resource limits'

    # The builds for tests: quick on a PC, a release's on a runner and with -Full.
    Assert-Same 'the profile on a PC' (Get-TestProfile) 'quick'
    Assert-Same 'the profile with -Full' (Get-TestProfile -Full) 'release'

    # GitHub's runners have no limit, and nobody asks Docker there.
    $env:GITHUB_ACTIONS = 'true'
    Assert-Same 'the profile in CI' (Get-TestProfile) 'release'
    $calls.Clear()
    Assert-Same 'CI' (Get-BuildCpuArgs) ''
    Assert-Same 'an image build in CI' (Get-ImageCpuArgs) ''
    Invoke-LinuxCargo 'linux' 'test' 'unused' 'true' -Copy $false
    Assert-Same 'the Linux run in CI' ($calls.Count -eq 1 -and $calls[0] -cnotmatch '--cpus') 'True'

    # The override holds in CI and on a PC, whatever the decimal sign there.
    [cultureinfo]::CurrentCulture = [cultureinfo]::GetCultureInfo('de-DE')
    foreach ($ci in 'true', $null) {
        $env:GITHUB_ACTIONS = $ci
        foreach ($case in @('3', '--cpus 3'), @('2.5', '--cpus 2.5'), @('none', ''), @('None', '')) {
            $env:LUNA_BUILD_CPUS = $case[0]
            Assert-Same "LUNA_BUILD_CPUS=$($case[0])" (Get-BuildCpuArgs) $case[1]
        }
    }
    foreach ($bad in '0', '-1', 'half', '2,5', 'NaN') {
        $env:LUNA_BUILD_CPUS = $bad
        Assert-Refused "LUNA_BUILD_CPUS=$bad" 'LUNA_BUILD_CPUS takes'
    }
    Write-Output 'build processor limit tests passed'
} finally {
    [cultureinfo]::CurrentCulture = $culture
    $env:LUNA_BUILD_CPUS, $env:GITHUB_ACTIONS = $was
}
