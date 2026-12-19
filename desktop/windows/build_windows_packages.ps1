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

if (Test-Path $DistDir) { Remove-Item -Recurse -Force $DistDir }
New-Item -ItemType Directory -Force -Path $PortableDir | Out-Null

Copy-Item $DesktopExe (Join-Path $PortableDir "s3-fly-desktop.exe")
if (Test-Path $NodeExe) {
    Copy-Item $NodeExe (Join-Path $PortableDir "s3-fly-node.exe")
}
if (Test-Path $HiveExe) {
    Copy-Item $HiveExe (Join-Path $PortableDir "s3-hive.exe")
}
Copy-Item (Join-Path $RootDir "desktop\assets\s3-hive.svg") (Join-Path $PortableDir "s3-hive.svg")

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
    & $IsccPath "/DMyAppVersion=$Version" (Join-Path $RootDir "desktop\windows\s3-hive.iss")
    if ($LASTEXITCODE -ne 0) {
        throw "Inno Setup failed with exit code $LASTEXITCODE."
    }
    Write-Host "Built Windows installer in $DistDir"
} else {
    Write-Host "Inno Setup (iscc) not found; skipping .exe installer generation (portable zip ready)."
}

Get-ChildItem $DistDir | Format-Table Name, Length
