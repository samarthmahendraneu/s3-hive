$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path "$PSScriptRoot\..\..").Path
$CargoToml = Get-Content (Join-Path $RootDir "Cargo.toml") -Raw
$WorkspaceVersion = if ($CargoToml -match '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') { $Matches[1] } else { "0.1.2" }
$Version = if ($env:S3_HIVE_VERSION) { $env:S3_HIVE_VERSION } else { $WorkspaceVersion }
$DistDir = Join-Path $RootDir "dist\windows"
$PortableDir = Join-Path $DistDir "s3-hive-$Version-windows-x64"
$DesktopExe = Join-Path $RootDir "target\release\s3-fly-desktop.exe"
$NodeExe = Join-Path $RootDir "target\release\s3-fly-node.exe"
$HiveExe = Join-Path $RootDir "target\release\s3-hive.exe"

if (-not (Test-Path $DesktopExe)) {
    throw "Missing $DesktopExe; run cargo build --release -p s3-fly-desktop -p s3-fly-server -p s3-hive first."
}

function Find-SignTool {
    $cmd = Get-Command signtool.exe -CommandType Application -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Path }
    $sdk = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending | Select-Object -First 1
    if ($sdk) { return $sdk.FullName }
    return $null
}

$HasPfxSigning = -not [string]::IsNullOrWhiteSpace($env:WINDOWS_CERT_PFX_PATH)
$HasThumbprintSigning = -not [string]::IsNullOrWhiteSpace($env:WINDOWS_CERT_THUMBPRINT)
$SigningEnabled = $HasPfxSigning -or $HasThumbprintSigning
$TimestampUrl = if ($env:WINDOWS_TIMESTAMP_URL) { $env:WINDOWS_TIMESTAMP_URL } else { "http://timestamp.digicert.com" }
$SignToolPath = $null

if ($SigningEnabled) {
    $SignToolPath = Find-SignTool
    if (-not $SignToolPath) {
        throw "Windows Authenticode signing requested, but signtool.exe was not found in PATH or Windows Kits 10."
    }
    if ($HasPfxSigning -and -not (Test-Path $env:WINDOWS_CERT_PFX_PATH)) {
        throw "WINDOWS_CERT_PFX_PATH points to a missing file: $($env:WINDOWS_CERT_PFX_PATH)"
    }
    Write-Host "Windows Authenticode signing enabled via $SignToolPath (RFC 3161 timestamp: $TimestampUrl)"
} else {
    Write-Host "Windows Authenticode credentials not configured; building unsigned binaries (see desktop/CODE_SIGNING.md)."
}

function Invoke-AuthenticodeSign {
    param(
        [Parameter(Mandatory = $true)]
        [string]$FilePath
    )
    if (-not $SigningEnabled) { return }
    if (-not (Test-Path $FilePath)) {
        throw "Cannot sign missing artifact: $FilePath"
    }

    $signArgs = @(
        "sign",
        "/fd", "SHA256",
        "/tr", $TimestampUrl,
        "/td", "SHA256",
        "/d", "S3-Hive",
        "/du", "https://github.com/samarthmahendraneu/s3-hive"
    )
    if ($HasPfxSigning) {
        $signArgs += @("/f", $env:WINDOWS_CERT_PFX_PATH)
        if (-not [string]::IsNullOrWhiteSpace($env:WINDOWS_CERT_PASSWORD)) {
            $signArgs += @("/p", $env:WINDOWS_CERT_PASSWORD)
        }
    } elseif ($HasThumbprintSigning) {
        $signArgs += @("/sha1", $env:WINDOWS_CERT_THUMBPRINT)
    }
    $signArgs += $FilePath

    & $SignToolPath @signArgs
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe failed for $FilePath with exit code $LASTEXITCODE."
    }

    $sig = Get-AuthenticodeSignature -FilePath $FilePath
    $allowUntrusted = $env:WINDOWS_ALLOW_UNTRUSTED_CERT -eq "1"
    if ($sig.Status -ne "Valid" -and -not ($allowUntrusted -and $sig.Status -eq "UnknownError")) {
        throw "Authenticode signature verification failed for ${FilePath}: $($sig.Status) ($($sig.StatusMessage))"
    }
    Write-Host "Verified Authenticode signature on $(Split-Path -Leaf $FilePath): $($sig.Status)"
}

if (Test-Path $DistDir) { Remove-Item -Recurse -Force $DistDir }
New-Item -ItemType Directory -Force -Path $PortableDir | Out-Null

$StagedBinaries = @()
$StagedDesktop = Join-Path $PortableDir "s3-fly-desktop.exe"
Copy-Item $DesktopExe $StagedDesktop
$StagedBinaries += $StagedDesktop

if (Test-Path $NodeExe) {
    $StagedNode = Join-Path $PortableDir "s3-fly-node.exe"
    Copy-Item $NodeExe $StagedNode
    $StagedBinaries += $StagedNode
}
if (Test-Path $HiveExe) {
    $StagedHive = Join-Path $PortableDir "s3-hive.exe"
    Copy-Item $HiveExe $StagedHive
    $StagedBinaries += $StagedHive
}
Copy-Item (Join-Path $RootDir "desktop\assets\s3-hive.svg") (Join-Path $PortableDir "s3-hive.svg")

# Sign staged executables before archiving so both the portable .zip and Inno Setup installer ship signed binaries.
foreach ($bin in $StagedBinaries) {
    Invoke-AuthenticodeSign -FilePath $bin
}

@"
S3-Hive for Windows ($Version)
==============================
- Double-click s3-fly-desktop.exe to launch the native GPU-accelerated S3-Hive Desktop app.
- Run s3-hive.exe --help (or s3-fly-node.exe --help) for the headless S3-compatible storage node CLI.
- Data is stored locally in %LOCALAPPDATA%\S3-Hive (override with S3_FLY_DATA_DIR).
"@ | Set-Content (Join-Path $PortableDir "README.txt")

$ZipPath = Join-Path $DistDir "s3-hive-windows-x86_64.zip"
Compress-Archive -Path "$PortableDir\*" -DestinationPath $ZipPath -Force
Write-Host "Built portable Windows archive: $ZipPath"

$IsccPath = (Get-Command iscc.exe -CommandType Application -ErrorAction SilentlyContinue).Path
$InstalledIscc = "C:\Program Files (x86)\Inno Setup 6\ISCC.exe"
if (-not $IsccPath -and (Test-Path $InstalledIscc)) {
    $IsccPath = $InstalledIscc
}
if ($IsccPath) {
    & $IsccPath "/DMyAppVersion=$Version" "/DSourceDir=$PortableDir" (Join-Path $RootDir "desktop\windows\s3-hive.iss")
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup failed with exit code $LASTEXITCODE."
    }
    $InstallerExe = Join-Path $DistDir "S3-Hive-Setup-$Version-x64.exe"
    if (Test-Path $InstallerExe) {
        Invoke-AuthenticodeSign -FilePath $InstallerExe
    }
    Write-Host "Built Windows installer in $DistDir"
} else {
    Write-Host "Inno Setup (iscc) not found; skipping .exe installer generation (portable zip ready)."
}

Get-ChildItem $DistDir | Format-Table Name, Length
