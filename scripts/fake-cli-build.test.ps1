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

# Both builds for tests take their profile from lib.ps1's Get-TestProfile, and
# the test build stages the exe of the profile it has just built: another
# profile's folder holds a stale one.
$windowsTests = Parse-Script 'windows-tests.ps1'
function Assert-Assigned($Ast, [string]$Variable, [string]$Value) {
    $set = @($Ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.AssignmentStatementAst] -and $node.Left.Extent.Text -eq $Variable
    }, $true))
    if ($set.Count -ne 1 -or $set[0].Right.Extent.Text -cne $Value) { throw "$Variable must be set once, to $Value" }
}
Assert-Assigned $testBuild '$cargoProfile' 'Get-TestProfile -Full:$Full'
Assert-Assigned $windowsTests '$profileFlags' '"--locked --profile $(Get-TestProfile -Full:$Full) --target x86_64-pc-windows-msvc"'
foreach ($script in $testBuild, $windowsTests) {
    $cargo = @($script.FindAll({
        param($node)
        ($node -is [System.Management.Automation.Language.StringConstantExpressionAst] -or
            $node -is [System.Management.Automation.Language.ExpandableStringExpressionAst]) -and
            $node.Extent.Text -match 'cargo xwin |--release'
    }, $true))
    if (-not $cargo) { throw 'Found no cargo command in a build for tests' }
    foreach ($command in $cargo) {
        if ($command.Extent.Text -match '--release' -or
            $command.Extent.Text -notmatch 'cargo xwin \w+ (--locked --profile \$cargoProfile |\$profileFlags )') {
            throw "A build for tests names its own profile: $($command.Extent.Text)"
        }
    }
}
if (-not $stagedCopies[0].Extent.Text.Contains('target/x86_64-pc-windows-msvc/$cargoProfile/luna.exe')) {
    throw 'test-build.ps1 must stage the exe of the profile it built'
}
if (-not $testBuild.Extent.Text.Contains('windows-tests.ps1" -Build:(-not $NoBuild) -Run -Full:$Full')) {
    throw 'test-build.ps1 -Test must hand -Full on to windows-tests.ps1'
}
# -Full is refused where nothing is built, before anything else is done.
foreach ($refused in @{ File = 'test-build.ps1'; Args = @{ Full = $true; NoBuild = $true } },
    @{ File = 'windows-tests.ps1'; Args = @{ Full = $true; Run = $true } }) {
    $with = $refused.Args
    $said = try { & (Join-Path $PSScriptRoot $refused.File) @with; 'nothing' } catch { "$_" }
    if ($said -notmatch 'build with -Full first') { throw "$($refused.File) took -Full with no build: $said" }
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
$bash = $linux.Find({
    param($node)
    $node -is [System.Management.Automation.Language.StringConstantExpressionAst] -and $node.Value.Contains('fake-cli-check')
}, $true).Value -replace "`r`n", "`n"
# CARGO_CLEAN stands for lib.ps1's $CargoClean.
if ($bash -notmatch '\ACARGO_CLEAN\ntimeout 1800 cargo build ' -or
    $bash -notmatch '(?m)^export LUNA_FLAVOR=release CARGO_TARGET_DIR=/target/fake-cli-release\nCARGO_CLEAN\ntimeout 1800 cargo build ') {
    throw 'The shared Linux targets must be cleaned of Luna artifacts under the build lock before compiling'
}

# Every workspace member is cleaned: another checkout's build of any of them
# would otherwise pass for this one's.
. "$PSScriptRoot/lib.ps1"
$source = Join-Path $RepoRoot 'src-tauri'
$listed = (Get-Content -LiteralPath (Join-Path $source 'Cargo.toml') -Raw) -match '(?m)^members = \[(?<members>[^\]]*)\]'
if (-not $listed) { throw 'src-tauri/Cargo.toml lists no workspace members' }
$members = @([regex]::Matches($Matches.members, '"([^"]*)"') | ForEach-Object {
        $manifest = Join-Path $source $_.Groups[1].Value 'Cargo.toml'
        if ((Get-Content -LiteralPath $manifest -Raw) -notmatch '(?m)^name = "(?<name>[^"]+)"') { throw "$manifest names no package" }
        $Matches.name
    } | Sort-Object)
$cleaned = @([regex]::Matches($CargoClean, '-p (\S+)') | ForEach-Object { $_.Groups[1].Value } | Sort-Object)
if ("$cleaned" -cne "$members") { throw "`$CargoClean cleans $cleaned, not the workspace's $members" }
Write-Host 'Fake CLI build isolation checks passed'
