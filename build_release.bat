@echo off
cd /d "%~dp0"
echo ============================================================
echo Building AURAForge Gamepad Suite (--onedir Release)
echo ============================================================
taskkill /F /IM AURAForge.exe >nul 2>&1
python -m PyInstaller --noconfirm --clean AURAForge.spec
if errorlevel 1 (
    echo [ERROR] PyInstaller build failed!
    exit /b 1
)
echo.
echo Verifying bundled runtime files...
set "AF_MISSING=0"
for %%F in ("ui\index.html" "assets\auraforge.ico" "drivers\ViGEmBus_Setup.exe" "drivers\HidHide_Setup.exe" "pygame\SDL2.dll" "vgamepad\win\vigem\client\x64\ViGEmClient.dll") do (
    if not exist "dist\AURAForge\_internal\%%~F" (
        echo [CHECK] Not found at expected path: _internal\%%~F
        set "AF_MISSING=1"
    )
)
if "%AF_MISSING%"=="1" echo [WARN] Some expected files were not found - inspect dist\AURAForge\_internal manually.
echo [OK] Standalone build ready at: dist\AURAForge\AURAForge.exe