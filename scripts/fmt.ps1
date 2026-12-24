#Requires -Version 7.4
# rustfmt of the pinned toolchain over the workspace, writing to the tree
# (gate.ps1 -Group rust only checks). It builds no crate, so it takes no build
# lock; a machine without the Linux toolchain image makes that first. A file it
# rewrites comes out with LF endings, which git commits like any other.
#
#   ./scripts/fmt.ps1
. "$PSScriptRoot/lib.ps1"

$image = Build-Image luna-linuxcheck linux-check.Dockerfile
Invoke-Checked 'cargo fmt' {
    # No network: formatting reads the sources alone.
    docker run --rm --network none -v "${RepoRoot}:/app" -w /app/src-tauri $image bash -c $CargoFmt
}
Write-Host 'formatted; git diff shows what changed'
