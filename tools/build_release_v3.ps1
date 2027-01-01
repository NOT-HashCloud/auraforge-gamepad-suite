$ErrorActionPreference = "Stop" ;
$RepoRoot = Split-Path -Parent ($PSScriptRoot) ;
$RustDir  = Join-Path ($RepoRoot) "rust" ;

Write-Host "=== AURAForge v3.0 Release LTO Build & Installer ===" ;
Set-Location ($RustDir) ;
cargo test --workspace ;
if ($LASTEXITCODE -ne 0) { throw "Workspace tests failed" } ;

cargo build --release --workspace ;
if ($LASTEXITCODE -ne 0) { throw "Release LTO build failed (pause Kaspersky Free and retry)" } ;

$AppExe = Join-Path ($RustDir) "target\release\auraforge-app.exe" ;
$CliExe = Join-Path ($RustDir) "target\release\auraforge-cli.exe" ;
Get-Item ($AppExe), ($CliExe) | Select-Object Name, @{Name="SizeMB";Expression={[Math]::Round($_.Length/1MB, 2)}} | Format-Table -AutoSize ;

$Iscc = @(
    (Get-Command "iscc.exe" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source),
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe",
    (Join-Path ($env:LOCALAPPDATA) "Programs\Inno Setup 6\ISCC.exe"),
    "C:\Program Files (x86)\Inno Setup 7\ISCC.exe",
    (Join-Path ($env:LOCALAPPDATA) "Programs\Inno Setup 7\ISCC.exe")
) | Where-Object { $_ -and (Test-Path ($_)) } | Select-Object -First 1 ;

Set-Location ($RepoRoot) ;
if ($Iscc) {
    & ($Iscc) (Join-Path ($RepoRoot) "installer_v3.iss") ;
    $SetupExe = Join-Path ($RepoRoot) "installer_output\AURAForge_v3_0_Setup.exe" ;
    if (Test-Path ($SetupExe)) {
        Write-Host ("[OK] Built Installer: " + ($SetupExe) + " (" + [Math]::Round((Get-Item ($SetupExe)).Length/1MB, 2) + " MB)") ;
    }
} else {
    Write-Host "[INFO] ISCC.exe not found; release binaries are ready in rust\target\release\." ;
}