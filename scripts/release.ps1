<#
.SYNOPSIS
    Builds a release of Inari and zips it with libmpv for distribution.

.DESCRIPTION
    Produces dist/inari-<version>-windows-x64.zip containing a folder with
    inari.exe, libmpv-2.dll and the README, ready to attach to a GitHub
    release. The version comes from Cargo.toml. libmpv must already be in
    vendor/mpv/: get it from mpv-dev-x86_64-*.7z at
    https://github.com/shinchiro/mpv-winbuild-cmake/releases

.PARAMETER SkipBuild
    Package the existing target/release/inari.exe without rebuilding.

.EXAMPLE
    ./scripts/release.ps1
#>
param([switch]$SkipBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $match = Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) { throw 'No version found in Cargo.toml.' }
    $version = $match.Matches[0].Groups[1].Value

    $dll = 'vendor/mpv/libmpv-2.dll'
    if (-not (Test-Path $dll)) {
        throw "$dll is missing. Get it from mpv-dev-x86_64-*.7z at https://github.com/shinchiro/mpv-winbuild-cmake/releases and put it there."
    }

    if (-not $SkipBuild) {
        # cargo reports progress on stderr, which Windows PowerShell turns into
        # errors under 'Stop' when output is redirected; judge by exit code.
        $ErrorActionPreference = 'Continue'
        cargo build --release
        $ErrorActionPreference = 'Stop'
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit $LASTEXITCODE)." }
    }
    $exe = 'target/release/inari.exe'
    if (-not (Test-Path $exe)) { throw "$exe not found; run without -SkipBuild." }

    $name = "inari-$version-windows-x64"
    $stage = Join-Path 'dist' $name
    $zip = Join-Path 'dist' "$name.zip"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    if (Test-Path $zip) { Remove-Item -Force $zip }
    New-Item -ItemType Directory -Force $stage | Out-Null

    Copy-Item $exe, $dll, 'README.md' -Destination $stage
    if (Test-Path 'LICENSE') { Copy-Item 'LICENSE' -Destination $stage }

    # Zipping the folder (not its contents) so it extracts into one directory.
    Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal
    Remove-Item -Recurse -Force $stage

    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
    $size = '{0:N1} MB' -f ((Get-Item $zip).Length / 1MB)
    Write-Host "Packaged $zip ($size)"
    Write-Host "SHA-256: $hash"
}
finally {
    Pop-Location
}
