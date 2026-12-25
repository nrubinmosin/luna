#Requires -Version 7.4
# Builds the crate and its window crate for Linux in Docker and runs their whole
# test suites there: the Unix code (keeper/, procs/unix.rs and parts of
# pty/) that test-build.ps1 -Test, with its Windows binaries, never compiles.
#
#   ./scripts/linux-check.ps1
#   ./scripts/linux-check.ps1 -Filter relay,mcp::size
#                                           the tests whose names contain any of
#                                           these; one that no test's name
#                                           contains fails before any test is run
#
# The checkout goes in read-only, so the check leaves nothing behind in it. Runs
# under pwsh on any host with Docker. scripts/gate.ps1 runs these tests too, with
# the formatter and clippy before them.
param(
    [string[]]$Filter = @()
)
. "$PSScriptRoot/lib.ps1"

# Before the lock and the build: a filter it refuses costs neither.
$tests = Get-LinuxTestScript $Filter
$build = Get-BuildStamp

Use-BuildLock {
    $image = Build-Image luna-linuxcheck linux-check.Dockerfile
    # Why the crate is rebuilt each time: Invoke-LinuxCargo.
    # cargo's errors come on stderr, which a pipe of this script's would leave
    # behind: both go out as one stream.
    Invoke-LinuxCargo 'linux check' $build $image @"
exec 2>&1
$CargoClean
$tests
"@
}
