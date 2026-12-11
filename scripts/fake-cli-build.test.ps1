#Requires -Version 7.4
# Deterministic guard for the copy boundary. The platform smoke also hashes
# the shared executable under the lock before and after the exclusion build.
$ErrorActionPreference = 'Stop'
function Parse-Script([string]$Name) {
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $Name), [ref]$null, [ref]$errors)
    if ($errors) { throw "$Name does not parse: $errors" }
    $ast
}

$testBuild = Parse-Script 'test-build.ps1'
$stagedCopies = @($testBuild.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'Copy-Item' -and $node.Extent.Text.Contains('rm-luna-test.exe')
}, $true))
if ($stagedCopies.Count -ne 1) { throw 'Expected one staged test executable copy' }
$parent = $stagedCopies[0].Parent
while ($parent -and !($parent -is [System.Management.Automation.Language.CommandAst] -and $parent.GetCommandName() -eq 'Use-BuildLock')) {
    $parent = $parent.Parent
}
if (!$parent -or !$parent.Extent.Text.Contains('Invoke-WinBuild') -or
    $parent.Extent.Text.IndexOf('Invoke-WinBuild') -ge $parent.Extent.Text.IndexOf('Copy-Item')) {
    throw 'The test executable must be built and staged under the same build lock'
}

$smoke = Parse-Script 'fake-cli-tests.ps1'
$release = $smoke.Find({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -eq 'Invoke-WinBuild' -and $node.Extent.Text.Contains('Windows release fake exclusion check')
}, $true)
if (!$release -or !$release.Extent.Text.Contains('CARGO_TARGET_DIR=/app/test-build/fake-cli-release-target') -or
    $release.Extent.Text.Contains('$TestBuildEnv')) {
    throw 'The release exclusion check must not build into the shared test target'
}
$linux = $smoke.Find({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'Invoke-LinuxCargo'
}, $true)
$bash = $linux.CommandElements[-1].Value -replace "`r`n", "`n"
if ($bash -notmatch '(?m)^export LUNA_FLAVOR=release CARGO_TARGET_DIR=/target/fake-cli-release\ncargo clean --locked -p luna\ntimeout 1800 cargo build ') {
    throw 'The shared Linux release target must be cleaned of Luna artifacts under the build lock before compiling'
}
Write-Host 'Fake CLI build isolation checks passed'
