#Requires -Version 7.4
# What windows-tests.ps1 -Filter says of tests its build does not hold, on a
# made-up workspace, and that this one's are found.
. "$PSScriptRoot/lib.ps1"

$scratch = New-Item -ItemType Directory -Force (Join-Path $RepoRoot "test-build/windows-filter-$([guid]::NewGuid().ToString('n'))")
try {
    $files = @{
        'Cargo.toml'                         = "[package]`nname = `"app`""
        'src/lib.rs'                         = "#[cfg(debug_assertions)]`nmod gone;`nmod half;`n#[cfg(not(debug_assertions))]`nmod quick;"
        'src/gone/mod.rs'                    = "mod deep;`n#[test]`nfn one() {}"
        'src/gone/deep.rs'                   = "#[test]`nfn two() {}"
        'src/quick.rs'                       = "#[test]`nfn stays() {}"
        'src/half.rs'                        = @'
#[cfg(debug_assertions)]
fn helper() {}

#[test]
fn stays() {}

#[cfg(all(test, debug_assertions))]
mod tests {
    #[test]
    fn three() {
        if true {
        }
    }

    // A word between.
    #[gpui::test]
    async fn four() {}
}

/// Its words.
#[cfg(debug_assertions)]
#[test]
fn five() {}

#[cfg(test)]
mod others {
    #[test]
    fn stays() {}
}
'@
        'crates/window/Cargo.toml'           = "[package]`nname = `"app-window`""
        'crates/window/src/lib.rs'           = 'mod panels;'
        'crates/window/src/panels/tests.rs'  = "#![cfg(debug_assertions)]`n`n#[gpui::test]`nfn six() {}"
    }
    foreach ($file in $files.Keys) {
        $path = Join-Path $scratch.FullName $file
        New-Item -ItemType Directory -Force (Split-Path -Parent $path) | Out-Null
        Set-Content -LiteralPath $path -Value $files[$file]
    }
    $found = @(Get-DebugOnlyTests $scratch.FullName | ForEach-Object { "$($_.Crate) $($_.Name)" } | Sort-Object)
    $expected = @('app gone::deep::two', 'app gone::one', 'app half::five', 'app half::tests::four', 'app half::tests::three',
        'app-window panels::tests::six' | Sort-Object)
    if (Compare-Object $found $expected) { throw "Expected $expected, found $found" }
} finally {
    Remove-Item -LiteralPath $scratch.FullName -Recurse -Force
}

$names = 'half::stays', 'half::others::stays', 'gone_by::x'
$debugOnly = 'half::five', 'half::tests::three', 'gone::one', 'gone::two', 'gone::three', 'gone::four', 'half::stays'
foreach ($case in @(
        @{ Filter = 'others'; Refused = '^$'; Missing = '^$' }
        # An ordinary miss.
        @{ Filter = 'rely'; Refused = '^-Filter rely matches no test in DIR \(one that a macro'; Missing = '^$' }
        @{ Filter = 'five'; Refused = '^-Filter five names only tests that need debug_assertions, .*: half::five\. .*linux-check\.ps1 -Filter five, or .*CI'; Missing = '.' }
        @{ Filter = 'gone::'; Refused = ': gone::one, gone::two, gone::three, and 1 more\.'; Missing = '.' }
        # Runs, and says what it leaves out: what the build holds is not of it.
        @{ Filter = 'half::'; Refused = '^$'; Missing = '^NOT RUN: at least 2 .*: half::five, half::tests::three\. .*linux-check\.ps1 -Filter half:: runs them' }
        @{ Filter = 'others', 'five', 'rely'; Refused = '(?s)^-Filter five names only.*\n-Filter rely matches no test in DIR \(one that a macro'; Missing = '.' })) {
    $faults = Get-FilterFaults $case.Filter $names $debugOnly 'DIR'
    foreach ($of in 'Refused', 'Missing') {
        if ("$($faults.$of)" -cnotmatch $case[$of]) { throw "-Filter $($case.Filter): $of is '$($faults.$of)'" }
    }
}

# The native window's own, which a filter for them has to be told of.
$own = @(Get-DebugOnlyTests | Where-Object Crate -EQ 'luna-window')
if ($own.Count -lt 50) { throw "Found $($own.Count) tests of luna-window behind debug_assertions" }
Write-Output 'Windows test filter tests passed'
