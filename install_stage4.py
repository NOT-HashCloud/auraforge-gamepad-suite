"""
Stage 4 Installer: Packaging, App Icon, PyInstaller --onedir Spec & Inno Setup Script.
Writes:
  - assets/controllerlab.ico (multi-size 256/64/32/16 Windows icon)
  - download_drivers.py      (optional offline ViGEmBus + HidHide fetcher)
  - ControllerLab.spec       (PyInstaller --onedir spec bundling vgamepad/hidapi/ui)
  - installer.iss            (Inno Setup 6 script for ControllerLab_Setup.exe)
  - build_release.bat        (1-click EXE + Setup compiler)
And patches main.py + core/driver_setup.py for frozen --windowed safety.
"""

from __future__ import annotations

import io
import py_compile
import struct
from pathlib import Path

from core import configure_sdl_environment

configure_sdl_environment()
import pygame

ROOT = Path(__file__).resolve().parent
CORE = ROOT / "core"
ASSETS = ROOT / "assets"
DRIVERS = ROOT / "drivers"
ASSETS.mkdir(exist_ok=True)
DRIVERS.mkdir(exist_ok=True)

FILES: dict[Path, str] = {}


def generate_app_icon(ico_path: Path) -> None:
    """Generates a multi-resolution Windows .ico (256, 64, 32, 16) with zero extra dependencies."""
    pygame.init()
    base = pygame.Surface((256, 256), pygame.SRCALPHA)
    base.fill((0, 0, 0, 0))

    # Outer rounded slate-blue tile
    pygame.draw.rect(base, (15, 23, 42, 255), (8, 8, 240, 240), border_radius=54)
    pygame.draw.rect(base, (37, 99, 235, 255), (8, 8, 240, 240), width=10, border_radius=54)

    # Stylized gamepad body
    pygame.draw.rect(base, (56, 189, 248, 255), (48, 86, 160, 74), border_radius=32)
    pygame.draw.circle(base, (56, 189, 248, 255), (68, 152), 34)
    pygame.draw.circle(base, (56, 189, 248, 255), (188, 152), 34)

    # D-Pad & Face buttons
    pygame.draw.rect(base, (15, 23, 42, 255), (70, 114, 30, 10), border_radius=3)
    pygame.draw.rect(base, (15, 23, 42, 255), (80, 104, 10, 30), border_radius=3)
    for cx, cy, col in [
        (174, 106, (250, 204, 21, 255)),
        (190, 120, (248, 113, 113, 255)),
        (174, 134, (15, 23, 42, 255)),
        (158, 120, (15, 23, 42, 255)),
    ]:
        pygame.draw.circle(base, col, (cx, cy), 7)

    # Analog sticks
    pygame.draw.circle(base, (15, 23, 42, 255), (104, 150), 15)
    pygame.draw.circle(base, (15, 23, 42, 255), (152, 150), 15)

    sizes = [256, 64, 32, 16]
    png_blobs: list[tuple[int, bytes]] = []
    for sz in sizes:
        scaled = base if sz == 256 else pygame.transform.smoothscale(base, (sz, sz))
        buf = io.BytesIO()
        pygame.image.save(scaled, buf, "icon.png")
        png_blobs.append((sz, buf.getvalue()))

    header = struct.pack("<HHH", 0, 1, len(png_blobs))
    entries = bytearray()
    offset = 6 + 16 * len(png_blobs)
    payload = bytearray()

    for sz, data in png_blobs:
        dim = 0 if sz >= 256 else sz
        entries.extend(struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset))
        payload.extend(data)
        offset += len(data)

    ico_path.write_bytes(header + bytes(entries) + bytes(payload))


# =============================================================================
# 1. download_drivers.py (Optional Offline Driver Bundler)
# =============================================================================
FILES[ROOT / "download_drivers.py"] = r'''"""
Optional helper: Pre-downloads official Nefarius ViGEmBus & HidHide installers
into ./drivers/ so PyInstaller and Inno Setup can bundle them for 100% offline PCs.
"""

from __future__ import annotations
import urllib.request
from pathlib import Path
from core.driver_setup import VIGEMBUS_URL, HIDHIDE_URL

DRIVERS_DIR = Path(__file__).resolve().parent / "drivers"


def main() -> None:
    DRIVERS_DIR.mkdir(exist_ok=True)
    targets = [
        ("ViGEmBus_Setup.exe", VIGEMBUS_URL),
        ("HidHide_Setup.exe", HIDHIDE_URL),
    ]
    for fname, url in targets:
        dest = DRIVERS_DIR / fname
        if dest.exists() and dest.stat().st_size > 100_000:
            print(f"  [SKIP] Already downloaded: {dest.name} ({dest.stat().st_size:,} bytes)")
            continue
        print(f"  [DOWN] Downloading {fname} from {url} ...")
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "ControllerLab-Builder/1.0"})
            with urllib.request.urlopen(req, timeout=30) as resp:
                dest.write_bytes(resp.read())
            print(f"  [OK]   Saved {dest} ({dest.stat().st_size:,} bytes)")
        except Exception as exc:
            print(f"  [WARN] Could not download {fname}: {exc}")


if __name__ == "__main__":
    main()
'''

# =============================================================================
# 2. ControllerLab.spec (PyInstaller --onedir Spec)
# =============================================================================
FILES[ROOT / "ControllerLab.spec"] = r'''# -*- mode: python ; coding: utf-8 -*-
"""
PyInstaller --onedir Spec for ControllerLab.
Explicitly bundles:
  - vgamepad native ViGEmClient.dll (x64/x86)
  - hidapi Cython extension
  - pywebview / pythonnet WebView2 runtime bridges
  - ui/ HTML/CSS/JS frontend & assets/controllerlab.ico
  - drivers/ offline installers (if present)
"""

from pathlib import Path
from PyInstaller.utils.hooks import collect_data_files, collect_dynamic_libs

ROOT = Path(SPECPATH)

datas = [
    (str(ROOT / "ui"), "ui"),
    (str(ROOT / "assets"), "assets"),
]
binaries = []

# Bundle offline driver installers if pre-downloaded into ./drivers/
drivers_dir = ROOT / "drivers"
if drivers_dir.exists() and any(drivers_dir.iterdir()):
    datas.append((str(drivers_dir), "drivers"))

# Explicitly collect vgamepad's ViGEmClient.dll & package data
try:
    datas += collect_data_files("vgamepad")
    binaries += collect_dynamic_libs("vgamepad")
except Exception:
    pass

# Explicitly collect pywebview JS bridges & WebView2 DLLs
try:
    datas += collect_data_files("webview")
    binaries += collect_dynamic_libs("webview")
except Exception:
    pass

hiddenimports = [
    "hid",
    "vgamepad",
    "webview",
    "bottle",
    "clr",
]

excludes = [
    "numpy",
    "scipy",
    "pandas",
    "matplotlib",
    "tkinter",
    "pytest",
    "unittest",
]

a = Analysis(
    ["main.py"],
    pathex=[str(ROOT)],
    binaries=binaries,
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=excludes,
    noarchive=False,
    optimize=0,
)

pyz = PYZ(a.pure)

icon_file = ROOT / "assets" / "controllerlab.ico"

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="ControllerLab",
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    console=False,
    disable_windowed_traceback=False,
    icon=str(icon_file) if icon_file.exists() else None,
)

coll = COLLECT(
    exe,
    a.binaries,
    a.datas,
    strip=False,
    upx=False,
    upx_exclude=[],
    name="ControllerLab",
)
'''

# =============================================================================
# 3. installer.iss (Inno Setup 6 Windows Installer Script)
# =============================================================================
FILES[ROOT / "installer.iss"] = r'''; Inno Setup 6 Script for ControllerLab_Setup.exe
#define MyAppName "ControllerLab"
#define MyAppVersion "2.0.0"
#define MyAppPublisher "ControllerLab Engineering"
#define MyAppExeName "ControllerLab.exe"

[Setup]
AppId={{8D69B9E2-5C3F-4E91-9A4A-7F12E8C42026}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
OutputDir=Output
OutputBaseFilename=ControllerLab_Setup
SetupIconFile=assets\controllerlab.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/fast
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
#if FileExists("drivers\ViGEmBus_Setup.exe")
Name: "installvigem"; Description: "Install ViGEmBus Virtual Controller Driver (Required for Xbox 360 / DS4 Emulation)"; GroupDescription: "Optional Kernel Drivers:"
#endif
#if FileExists("drivers\HidHide_Setup.exe")
Name: "installhidhide"; Description: "Install HidHide Double-Input Cloaking Driver (Optional)"; GroupDescription: "Optional Kernel Drivers:"; Flags: unchecked
#endif

[Files]
Source: "dist\ControllerLab\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
#if FileExists("drivers\ViGEmBus_Setup.exe")
Source: "drivers\ViGEmBus_Setup.exe"; DestDir: "{app}\drivers"; Flags: ignoreversion
#endif
#if FileExists("drivers\HidHide_Setup.exe")
Source: "drivers\HidHide_Setup.exe"; DestDir: "{app}\drivers"; Flags: ignoreversion
#endif

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
#if FileExists("drivers\ViGEmBus_Setup.exe")
Filename: "{app}\drivers\ViGEmBus_Setup.exe"; Parameters: "/quiet /norestart"; StatusMsg: "Installing ViGEmBus Virtual Gamepad Driver..."; Tasks: installvigem; Flags: waituntilterminated skipifdoesntexist
#endif
#if FileExists("drivers\HidHide_Setup.exe")
Filename: "{app}\drivers\HidHide_Setup.exe"; Parameters: "/quiet /norestart"; StatusMsg: "Installing HidHide Driver..."; Tasks: installhidhide; Flags: waituntilterminated skipifdoesntexist
#endif
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
'''

# =============================================================================
# 4. build_release.bat (1-Click Build + Verification + Inno Setup Compiler)
# =============================================================================
FILES[ROOT / "build_release.bat"] = r'''@echo off
setlocal
echo ========================================================================
echo CONTROLLERLAB RELEASE BUILD PIPELINE
echo ========================================================================

:: 1. Close any running ControllerLab.exe to avoid PermissionError(13) locks
taskkill /F /IM ControllerLab.exe >nul 2>&1

:: 2. Clean & build PyInstaller --onedir bundle
echo [1/3] Running PyInstaller (--onedir)...
python -m PyInstaller --noconfirm --clean ControllerLab.spec
if errorlevel 1 (
    echo [ERROR] PyInstaller build failed!
    exit /b 1
)

:: 3. Verify critical bundled artifacts
echo [2/3] Verifying bundled binaries and UI assets...
if not exist "dist\ControllerLab\ControllerLab.exe" (
    echo [ERROR] dist\ControllerLab\ControllerLab.exe not found!
    exit /b 1
)
if exist "dist\ControllerLab\_internal\ui\index.html" (
    echo   [OK] UI frontend bundled: _internal\ui\index.html
)
if exist "dist\ControllerLab\_internal\vgamepad\win\vigem\client\x64\ViGEmClient.dll" (
    echo   [OK] Native ViGEmClient.dll bundled for x64!
) else (
    echo   [WARN] ViGEmClient.dll not found in _internal\vgamepad - check vgamepad install.
)

:: 4. Compile Windows Setup Installer if Inno Setup 6 is installed
echo [3/3] Checking for Inno Setup 6 (ISCC.exe)...
set "ISCC_PATH="
if exist "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" set "ISCC_PATH=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if exist "%ProgramFiles%\Inno Setup 6\ISCC.exe" set "ISCC_PATH=%ProgramFiles%\Inno Setup 6\ISCC.exe"
if exist "%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe" set "ISCC_PATH=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"

if defined ISCC_PATH (
    echo   Found ISCC: "%ISCC_PATH%"
    "%ISCC_PATH%" installer.iss
    if errorlevel 1 (
        echo [WARN] Inno Setup compilation reported an error.
    ) else (
        echo   [OK] Windows Installer built: Output\ControllerLab_Setup.exe
    )
) else (
    echo   [SKIP] Inno Setup 6 not installed yet.
    echo          Portable app is ready at: dist\ControllerLab\ControllerLab.exe
    echo          To build ControllerLab_Setup.exe, install Inno Setup 6:
    echo            winget install JRSoftware.InnoSetup
    echo          Then re-run build_release.bat
)

echo ========================================================================
echo BUILD COMPLETE: dist\ControllerLab\ControllerLab.exe
echo ========================================================================
endlocal
'''


def patch_frozen_windowed_safety() -> None:
    """Patches main.py and core/driver_setup.py for --windowed frozen .exe builds."""
    # 1. Patch core/driver_setup.py to check both exe_dir/drivers and _MEIPASS/drivers
    drv_file = CORE / "driver_setup.py"
    if drv_file.exists():
        src = drv_file.read_text(encoding="utf-8")
        old_fn = (
            "def get_bundled_drivers_dir() -> Path:\n"
            '    base = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent\n'
            '    return base / "drivers"'
        )
        new_fn = (
            "def get_bundled_drivers_dir() -> Path:\n"
            '    if getattr(sys, "frozen", False):\n'
            '        exe_drv = Path(sys.executable).parent / "drivers"\n'
            "        if exe_drv.exists():\n"
            "            return exe_drv\n"
            '        meipass = getattr(sys, "_MEIPASS", None)\n'
            "        if meipass:\n"
            '            return Path(meipass) / "drivers"\n'
            "        return exe_drv\n"
            '    return Path(__file__).resolve().parent.parent / "drivers"'
        )
        if old_fn in src:
            drv_file.write_text(src.replace(old_fn, new_fn, 1), encoding="utf-8")
            py_compile.compile(str(drv_file), doraise=True)
            print("  [OK] Patched core\\driver_setup.py for dual-path frozen driver lookup")

    # 2. Patch main.py to guard sys.stdout / sys.stderr in --windowed mode & enable http_server
    main_file = ROOT / "main.py"
    if main_file.exists():
        msrc = main_file.read_text(encoding="utf-8")
        guard = (
            "def _guard_windowed_stdio() -> None:\n"
            "    if sys.stdout is None:\n"
            '        sys.stdout = open(os.devnull, "w", encoding="utf-8")\n'
            "    if sys.stderr is None:\n"
            '        sys.stderr = open(os.devnull, "w", encoding="utf-8")\n\n\n'
        )
        if "_guard_windowed_stdio" not in msrc:
            msrc = msrc.replace("def resolve_ui_index() -> Path:", guard + "def resolve_ui_index() -> Path:", 1)
            msrc = msrc.replace("def main() -> None:\n", "def main() -> None:\n    _guard_windowed_stdio()\n", 1)
            msrc = msrc.replace("webview.start(debug=False)", "webview.start(debug=False, http_server=True)", 1)
            main_file.write_text(msrc, encoding="utf-8")
            py_compile.compile(str(main_file), doraise=True)
            print("  [OK] Patched main.py with --windowed stdio guard & local HTTP asset server")


def main() -> None:
    print("Installing Stage 4 Packaging & Windows Installer Pipeline...")
    ico_path = ASSETS / "controllerlab.ico"
    generate_app_icon(ico_path)
    print(f"  [OK] Generated multi-size app icon: {ico_path.relative_to(ROOT)} ({ico_path.stat().st_size:,} bytes)")

    for path, content in FILES.items():
        path.write_text(content.lstrip("\n"), encoding="utf-8")
        if path.suffix == ".py":
            py_compile.compile(str(path), doraise=True)
        print(f"  [OK] Wrote: {path.relative_to(ROOT)}")

    patch_frozen_windowed_safety()
    print("\nStage 4 ready! Run 'build_release.bat' to compile ControllerLab.exe.")


if __name__ == "__main__":
    main()