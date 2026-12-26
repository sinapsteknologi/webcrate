param(
    [Parameter(Mandatory = $true)]
    [Alias("Target", "Dir")]
    [string]$Path,

    [switch]$DebugBuild,

    [switch]$AddToUserPath
)

$ErrorActionPreference = "Stop"

# Ensure cargo is on PATH in the current shell session.
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path $cargoBin) -and -not ($env:PATH -split ";" | Where-Object { $_.TrimEnd("\") -ieq $cargoBin.TrimEnd("\") })) {
    $env:PATH = "$cargoBin;$env:PATH"
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo was not found. Install Rust via rustup or restart your terminal after installing Rust."
}

$repoRoot = $PSScriptRoot
Push-Location $repoRoot
try {
    if ($DebugBuild) {
        Write-Host "Building webcrate (debug)..." -ForegroundColor Cyan
        cargo build -p webcrate
        $builtExe = Join-Path $repoRoot "target\debug\webcrate.exe"
    } else {
        Write-Host "Building webcrate (release)..." -ForegroundColor Cyan
        cargo build --release -p webcrate
        $builtExe = Join-Path $repoRoot "target\release\webcrate.exe"
    }
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

$targetDir = [System.IO.Path]::GetFullPath($Path)
New-Item -ItemType Directory -Force -Path $targetDir | Out-Null

$destExe = Join-Path $targetDir "webcrate.exe"
Copy-Item -Force $builtExe $destExe
Write-Host "Deployed webcrate.exe -> $destExe" -ForegroundColor Green

$configFile = Join-Path $targetDir "webcrate.toml"
if (-not (Test-Path $configFile)) {
    & $destExe init $targetDir
    if ($LASTEXITCODE -ne 0) {
        throw "webcrate init failed with exit code $LASTEXITCODE"
    }
} else {
    Write-Host "Existing workspace detected at $targetDir (kept webcrate.toml)." -ForegroundColor Yellow
}

& $destExe --root $targetDir shims sync
if ($LASTEXITCODE -ne 0) {
    throw "webcrate shims sync failed with exit code $LASTEXITCODE"
}

$shimsDir = Join-Path $targetDir "shims"
if ($AddToUserPath) {
    $currentUserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $entries = @()
    if ($currentUserPath) {
        $entries = $currentUserPath -split ";" | Where-Object { $_ -ne "" }
    }
    $alreadyPresent = $entries | Where-Object { $_.TrimEnd("\") -ieq $shimsDir.TrimEnd("\") }
    if (-not $alreadyPresent) {
        $newPath = ($entries + $shimsDir) -join ";"
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
        Write-Host "Added $shimsDir to Windows User PATH. Open a new terminal to use 'webcrate' anywhere." -ForegroundColor Green
    } else {
        Write-Host "$shimsDir is already in Windows User PATH." -ForegroundColor Yellow
    }
}

Write-Host ""
Write-Host "Setup complete!" -ForegroundColor Green
Write-Host "Next steps:"
Write-Host "  cd `"$targetDir`""
Write-Host "  .\webcrate catalog"
Write-Host "  .\webcrate install --stack"
Write-Host "  .\webcrate start"
Write-Host "  .\webcrate status"
Write-Host "  .\webcrate stop"
if (-not $AddToUserPath) {
    Write-Host ""
    Write-Host "Tip: Run '.\shims\activate.ps1' (PowerShell) or 'call .\shims\activate.cmd' (CMD)"
    Write-Host "     or re-run setup.ps1 with -AddToUserPath to use plain 'webcrate' from any folder."
}
