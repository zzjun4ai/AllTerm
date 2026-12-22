param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$CargoToml = Join-Path $Root "crates\allterm-gpui\Cargo.toml"
$NsiScript = Join-Path $Root "packaging\installer.nsi"
$IconPath = Join-Path $Root "assets\icon-0.3.0.ico"
$ReleaseDir = Join-Path $Root "release"

# 1. Read version from crates/allterm-gpui/Cargo.toml
$tomlContent = Get-Content -LiteralPath $CargoToml -Raw
if ($tomlContent -match '(?m)^version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    throw "Could not parse version from $CargoToml"
}

Write-Host "=== Packaging AllTerm v$Version (Windows x64) ===" -ForegroundColor Cyan

# 2. Build release binary
if (-not $SkipBuild) {
    Write-Host "[1/4] Building release binary..." -ForegroundColor Yellow
    Push-Location $Root
    try {
        cargo build --release -p allterm
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "[1/4] Skipping cargo build (-SkipBuild)." -ForegroundColor DarkGray
}

$BuiltExe = Join-Path $Root "target\release\allterm.exe"
if (-not (Test-Path -LiteralPath $BuiltExe)) {
    throw "Built binary not found: $BuiltExe"
}

# 3. Prepare release directory & portable copy + zip
Write-Host "[2/4] Preparing release folder & portable archive..." -ForegroundColor Yellow
New-Item -ItemType Directory -Force -Path $ReleaseDir | Out-Null

$StagedExe = Join-Path $ReleaseDir "AllTerm.exe"
Copy-Item -LiteralPath $BuiltExe -Destination $StagedExe -Force

$PortableZip = Join-Path $ReleaseDir "AllTerm-$Version-portable-windows-x64.zip"
if (Test-Path -LiteralPath $PortableZip) {
    Remove-Item -LiteralPath $PortableZip -Force
}
Compress-Archive -Path $StagedExe -DestinationPath $PortableZip -CompressionLevel Optimal

# 4. Build NSIS setup installer
Write-Host "[3/4] Building NSIS installer..." -ForegroundColor Yellow
$MakeNsis = $null
$fromPath = Get-Command "makensis" -ErrorAction SilentlyContinue
if ($fromPath) {
    $MakeNsis = $fromPath.Source
} else {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA "tauri\NSIS\makensis.exe"),
        "D:\Scoop\apps\nsis\current\makensis.exe",
        "C:\Program Files (x86)\NSIS\makensis.exe",
        "C:\Program Files\NSIS\makensis.exe"
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c) {
            $MakeNsis = $c
            break
        }
    }
}

$SetupExe = Join-Path $ReleaseDir "AllTerm-$Version-setup.exe"
$artifacts = @($StagedExe, $PortableZip)

if ($MakeNsis) {
    Write-Host "Using makensis: $MakeNsis" -ForegroundColor DarkGray
    & $MakeNsis /V2 /INPUTCHARSET UTF8 "/DVERSION=$Version" "/DEXE_PATH=$StagedExe" "/DICON_PATH=$IconPath" "/DOUT_FILE=$SetupExe" $NsiScript
    if ($LASTEXITCODE -ne 0) {
        throw "makensis failed with exit code $LASTEXITCODE"
    }
    $artifacts += $SetupExe
} else {
    Write-Warning "makensis.exe not found; skipped setup.exe generation (portable exe & zip are ready). Install NSIS via 'scoop install nsis' or 'winget install NSIS.NSIS'."
}

# 5. Generate SHA-256 checksums.json
Write-Host "[4/4] Writing checksums.json..." -ForegroundColor Yellow
$checksums = [ordered]@{}
$summary = @()
foreach ($file in $artifacts) {
    $name = Split-Path -Leaf $file
    $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    $sizeMB = [math]::Round((Get-Item -LiteralPath $file).Length / 1MB, 2)
    $checksums[$name] = $hash
    $summary += [PSCustomObject]@{
        File   = $name
        SizeMB = $sizeMB
        SHA256 = $hash
    }
}

$ChecksumsPath = Join-Path $ReleaseDir "checksums.json"
$checksums | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $ChecksumsPath -Encoding UTF8

Write-Host ""
Write-Host "=== Packaging Complete ===" -ForegroundColor Green
$summary | Format-Table -AutoSize
Write-Host "Checksums written to: $ChecksumsPath"
