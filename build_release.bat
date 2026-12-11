@echo off
echo ============================================================
echo Building AURAForge Gamepad Suite (--onedir Release)
echo ============================================================
taskkill /F /IM AURAForge.exe >nul 2>&1
python -m PyInstaller --noconfirm --clean AURAForge.spec
if errorlevel 1 (
    echo [ERROR] PyInstaller build failed!
    exit /b 1
)
echo [OK] Standalone build ready at: dist\AURAForge\AURAForge.exe