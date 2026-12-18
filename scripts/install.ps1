# Syntra v1.0+ SHA-256 verified installer for Windows x86_64.
# Usage:
#   irm https://raw.githubusercontent.com/OTopman/syntra/main/scripts/install.ps1 | iex

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$Arch = $env:PROCESSOR_ARCHITECTURE
if ($Arch -and $Arch.ToUpperInvariant() -ne 'AMD64') {
    throw "Unsupported Windows architecture '$Arch' (prebuilt Windows archives target x86_64/AMD64; build from source with 'cargo build --release --bin syn')."
}

$Repo = if ($env:SYNTRA_REPO) { $env:SYNTRA_REPO } else { 'OTopman/syntra' }
if (($Repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$') -or ($Repo.Contains('..'))) {
    throw "Invalid SYNTRA_REPO '$Repo' (expected owner/repo)"
}
$Version = if ($env:SYNTRA_VERSION) { $env:SYNTRA_VERSION } else { 'v1.0.0' }
if (($Version -notmatch '^v\d+\.\d+\.\d+([-.][A-Za-z0-9.]+)?$') -or ($Version.Contains('..'))) {
    throw "Invalid SYNTRA_VERSION '$Version' (expected vMAJOR.MINOR.PATCH)"
}
$InstallDir = if ($env:SYNTRA_INSTALL_DIR) { $env:SYNTRA_INSTALL_DIR } else { Join-Path $HOME '.syntra' }

$Archive = "syntra-$Version-windows-x86_64.zip"
$BaseUrl = "https://github.com/$Repo/releases/download/$Version"
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("syntra-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    $ArchivePath = Join-Path $TmpDir $Archive
    $SumsPath = Join-Path $TmpDir 'SHA256SUMS.txt'

    Write-Host "Downloading $Archive and SHA256SUMS.txt from $Repo ($Version)..."
    Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/$Archive" -OutFile $ArchivePath
    Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath

    Write-Host "Verifying SHA-256 checksum..."
    $Expected = $null
    foreach ($line in Get-Content $SumsPath) {
        $parts = $line.Trim() -split '\s+'
        if ($parts.Length -ge 2) {
            $name = $parts[1].TrimStart('*')
            if ($name -eq $Archive) {
                $Expected = $parts[0].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $Expected) {
        throw "Checksum entry for $Archive not found in SHA256SUMS.txt"
    }
    $Actual = (Get-FileHash -Algorithm SHA256 -Path $ArchivePath).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        throw "SHA-256 mismatch for $Archive (expected $Expected, got $Actual)"
    }

    # Verify Zip entries do not escape TmpDir (Zip Slip protection) before extraction.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $FullTmp = [System.IO.Path]::GetFullPath($TmpDir)
    $Zip = [System.IO.Compression.ZipFile]::OpenRead($ArchivePath)
    try {
        foreach ($entry in $Zip.Entries) {
            $dest = [System.IO.Path]::GetFullPath((Join-Path $FullTmp $entry.FullName))
            if (-not $dest.StartsWith($FullTmp + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
                throw "Refusing to extract unsafe Zip entry: $($entry.FullName)"
            }
        }
    } finally {
        $Zip.Dispose()
    }

    Expand-Archive -Path $ArchivePath -DestinationPath $TmpDir -Force
    $StageDir = Join-Path $TmpDir "syntra-$Version-windows-x86_64"

    $BinDir = Join-Path $InstallDir 'bin'
    $StdlibDir = Join-Path $InstallDir 'share\syntra\stdlib'
    $DocsDir = Join-Path $InstallDir 'docs'
    New-Item -ItemType Directory -Force -Path $BinDir, $StdlibDir, $DocsDir | Out-Null

    $SynDest = Join-Path $BinDir 'syn.exe'
    $SynStage = Join-Path $BinDir ("syn.exe.new." + [System.Guid]::NewGuid().ToString('N'))
    Copy-Item (Join-Path $StageDir 'bin\syn.exe') $SynStage -Force
    try {
        Move-Item -Path $SynStage -Destination $SynDest -Force
    } catch {
        Remove-Item -Force $SynStage -ErrorAction SilentlyContinue
        throw
    }
    Copy-Item (Join-Path $StageDir 'share\syntra\stdlib\*.syn') $StdlibDir -Force
    Copy-Item (Join-Path $StageDir 'docs\*') $DocsDir -Force -ErrorAction SilentlyContinue
    foreach ($lic in @('LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE')) {
        $licPath = Join-Path $StageDir $lic
        if (Test-Path $licPath) {
            Copy-Item $licPath (Join-Path $InstallDir $lic) -Force
        }
    }

    Write-Host ""
    Write-Host "Installed Syntra $Version to $InstallDir"
    & (Join-Path $BinDir 'syn.exe') --version
    Write-Host ""
    Write-Host "Add Syntra to your User PATH safely in PowerShell (avoids setx 1024-char truncation):"
    Write-Host "  `$u = [Environment]::GetEnvironmentVariable('Path', 'User')"
    Write-Host "  if (`$u -notlike '*$BinDir*') { [Environment]::SetEnvironmentVariable('Path', `"$BinDir;`$u`", 'User') }"
} finally {
    Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
}
