<#
.SYNOPSIS
    Builds a release of Inari: a Windows installer and a portable zip.

.DESCRIPTION
    Produces, in dist/:
      inari-<version>-windows-x64-setup.exe  installer (installer/inari.iss)
      inari-<version>-windows-x64.zip        portable: a folder with inari.exe,
                                             libmpv-2.dll, LICENSE and README
    ready to attach to a GitHub release, and prints their SHA-256 hashes.

    The version comes from Cargo.toml. libmpv must already be in vendor/mpv/:
    get it from mpv-dev-x86_64-*.7z at
    https://github.com/shinchiro/mpv-winbuild-cmake/releases
    The installer needs Inno Setup 6.3 or later (https://jrsoftware.org/isinfo.php).

.PARAMETER SkipBuild
    Package the existing target/release/inari.exe without rebuilding.

.PARAMETER NoInstaller
    Only make the portable zip.

.EXAMPLE
    ./scripts/release.ps1

.NOTES
    Pushing a version tag runs this on GitHub Actions and publishes the
    release there (.github/workflows/release.yml).
#>
param([switch]$SkipBuild, [switch]$NoInstaller)

$ErrorActionPreference = 'Stop'

# The newest Inno Setup compiler, found through its uninstall registration.
function Find-Iscc {
    $keys = @(
        'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
    )
    Get-ItemProperty $keys -ErrorAction SilentlyContinue |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -like 'Inno Setup*' -and $_.InstallLocation } |
        Sort-Object { [version]($_.DisplayVersion -replace '[^\d.].*$', '') } -Descending |
        ForEach-Object { Join-Path $_.InstallLocation 'ISCC.exe' } |
        Where-Object { Test-Path $_ } |
        Select-Object -First 1
}

# Where Inno Setup installs by default, for when it isn't registered.
function Find-IsccFallback {
    @(
        (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe'),
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}

function Show-Artifact([string]$path) {
    $hash = (Get-FileHash $path -Algorithm SHA256).Hash.ToLower()
    $size = '{0:N1} MB' -f ((Get-Item $path).Length / 1MB)
    Write-Host "Packaged $path ($size)"
    Write-Host "  SHA-256: $hash"
}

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
    $iscc = $null
    if (-not $NoInstaller) {
        $iscc = Find-Iscc
        if (-not $iscc) { $iscc = Find-IsccFallback }
        if (-not $iscc) {
            throw 'Inno Setup not found. Install it (https://jrsoftware.org/isinfo.php) or pass -NoInstaller.'
        }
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
    New-Item -ItemType Directory -Force 'dist' | Out-Null

    if ($iscc) {
        $setup = Join-Path 'dist' "$name-setup.exe"
        if (Test-Path $setup) { Remove-Item -Force $setup }
        $ErrorActionPreference = 'Continue'
        & $iscc /Q "/DAppVersion=$version" 'installer\inari.iss'
        $ErrorActionPreference = 'Stop'
        if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (exit $LASTEXITCODE)." }
        Show-Artifact $setup
    }

    $stage = Join-Path 'dist' $name
    $zip = Join-Path 'dist' "$name.zip"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    if (Test-Path $zip) { Remove-Item -Force $zip }
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item $exe, $dll, 'LICENSE', 'README.md' -Destination $stage
    # Zipping the folder (not its contents) so it extracts into one directory.
    Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal
    Remove-Item -Recurse -Force $stage
    Show-Artifact $zip
}
finally {
    Pop-Location
}
