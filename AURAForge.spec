# -*- mode: python ; coding: utf-8 -*-
"""
PyInstaller --onedir Spec for AURAForge Gamepad Suite.
"""

from pathlib import Path
from PyInstaller.utils.hooks import collect_data_files, collect_dynamic_libs

ROOT = Path(SPECPATH)

datas = [
    (str(ROOT / "ui"), "ui"),
    (str(ROOT / "assets"), "assets"),
]
binaries = []

drivers_dir = ROOT / "drivers"
if drivers_dir.exists() and any(drivers_dir.iterdir()):
    datas.append((str(drivers_dir), "drivers"))

for pkg in ("vgamepad", "webview"):
    try:
        datas += collect_data_files(pkg)
        binaries += collect_dynamic_libs(pkg)
    except Exception:
        pass

hiddenimports = ["hid", "vgamepad", "webview", "bottle", "clr"]
excludes = ["numpy", "scipy", "pandas", "matplotlib", "tkinter", "pytest", "unittest"]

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
icon_file = ROOT / "assets" / "auraforge.ico"

exe = EXE(
    pyz,
    a.scripts,
    [],
    exclude_binaries=True,
    name="AURAForge",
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
    name="AURAForge",
)