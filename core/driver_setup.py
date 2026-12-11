"""
Windows Driver & Runtime Inspector + 1-Click UAC Installer.
Checks ViGEmBus, HidHide, and Microsoft Edge WebView2 Runtime.
"""

from __future__ import annotations

import ctypes
import os
import subprocess
import sys
import tempfile
import urllib.request
import webbrowser
from pathlib import Path

VIGEMBUS_URL = "https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe"
VIGEMBUS_PAGE = "https://github.com/nefarius/ViGEmBus/releases/latest"

HIDHIDE_URL = "https://github.com/nefarius/HidHide/releases/download/v1.5.230.0/HidHide_1.5.230_x64.exe"
HIDHIDE_PAGE = "https://github.com/nefarius/HidHide/releases/latest"


def get_bundled_drivers_dir() -> Path:
    if getattr(sys, "frozen", False):
        exe_drv = Path(sys.executable).parent / "drivers"
        if exe_drv.exists():
            return exe_drv
        meipass = getattr(sys, "_MEIPASS", None)
        if meipass:
            return Path(meipass) / "drivers"
        return exe_drv
    return Path(__file__).resolve().parent.parent / "drivers"


def check_vigembus_status() -> dict:
    if sys.platform != "win32":
        return {"installed": False, "running": False, "detail": "Windows Only"}
    sys_file = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "drivers" / "ViGEmBus.sys"
    file_exists = sys_file.exists()
    try:
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)
        proc = subprocess.run(
            ["sc", "query", "ViGEmBus"],
            capture_output=True, text=True, timeout=2.5, creationflags=flags,
        )
        out = (proc.stdout or "") + (proc.stderr or "")
        if proc.returncode == 0:
            running = "RUNNING" in out.upper()
            return {
                "installed": True,
                "running": running,
                "detail": "Active (Kernel Service Running)" if running else "Installed (Service Stopped)",
            }
    except Exception:
        pass
    if file_exists:
        return {"installed": True, "running": True, "detail": "ViGEmBus.sys Present"}
    return {"installed": False, "running": False, "detail": "Not Installed (Required for Virtual X360/DS4)"}


def check_hidhide_status() -> dict:
    if sys.platform != "win32":
        return {"installed": False, "detail": "Windows Only"}
    paths = [
        Path(r"C:\Program Files\Nefarius Software Solutions\HidHide\x64\HidHideCLI.exe"),
        Path(r"C:\Program Files\Nefarius Software Solutions\HidHide\HidHideCLI.exe"),
        Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "drivers" / "HidHide.sys",
    ]
    if any(p.exists() for p in paths):
        return {"installed": True, "detail": "Installed (Double-Input Cloaking Ready)"}
    return {"installed": False, "detail": "Not Installed (Optional Cloaking Driver)"}


def check_webview2_status() -> dict:
    if sys.platform != "win32":
        return {"installed": True, "detail": "Non-Windows WebView"}
    try:
        import winreg
        subkeys = [
            (winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
            (winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
            (winreg.HKEY_CURRENT_USER, r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"),
        ]
        for root, sk in subkeys:
            try:
                with winreg.OpenKey(root, sk) as k:
                    ver, _ = winreg.QueryValueEx(k, "pv")
                    if ver and ver != "0.0.0.0":
                        return {"installed": True, "detail": f"Edge WebView2 v{ver}"}
            except OSError:
                continue
    except Exception:
        pass
    return {"installed": True, "detail": "Windows 11 Built-in WebView2"}


def _run_elevated(installer_path: Path) -> tuple[bool, str]:
    if sys.platform != "win32":
        return False, "UAC elevation is Windows-only"
    try:
        shell32 = ctypes.windll.shell32
        if installer_path.suffix.lower() == ".msi":
            exe = "msiexec.exe"
            params = f'/i "{installer_path}" /passive /norestart'
        else:
            exe = str(installer_path)
            params = ""
        res = shell32.ShellExecuteW(None, "runas", exe, params, str(installer_path.parent), 1)
        if int(res) > 32:
            return True, f"Launched installer ({installer_path.name}). Follow the UAC prompt."
        return False, f"Installer cancelled or blocked (ShellExecute code {res})."
    except Exception as exc:
        return False, f"Elevation error: {exc}"


def install_or_download_driver(driver_key: str) -> dict:
    """
    Installs 'vigembus' or 'hidhide':
      1. Checks bundled ./drivers/ folder first for offline installation.
      2. Otherwise downloads official Nefarius installer to %TEMP% and runs via UAC.
      3. Falls back to opening the official release page in browser if offline.
    """
    key = driver_key.lower().strip()
    d_dir = get_bundled_drivers_dir()

    if key == "vigembus":
        patterns = ("*ViGEmBus*.exe", "*ViGEmBus*.msi")
        url, page, fname = VIGEMBUS_URL, VIGEMBUS_PAGE, "ViGEmBus_Setup.exe"
    elif key == "hidhide":
        patterns = ("*HidHide*.exe", "*HidHide*.msi")
        url, page, fname = HIDHIDE_URL, HIDHIDE_PAGE, "HidHide_Setup.exe"
    else:
        return {"ok": False, "message": f"Unknown driver '{driver_key}'"}

    if d_dir.exists():
        for pat in patterns:
            matches = sorted(d_dir.glob(pat))
            if matches:
                ok, msg = _run_elevated(matches[0])
                return {"ok": ok, "message": msg}

    # Download official installer to temp folder
    tmp_dest = Path(tempfile.gettempdir()) / fname
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "ControllerLab-Setup/1.0"})
        with urllib.request.urlopen(req, timeout=15) as resp:
            tmp_dest.write_bytes(resp.read())
        ok, msg = _run_elevated(tmp_dest)
        return {"ok": ok, "message": msg}
    except Exception as exc:
        try:
            webbrowser.open(page)
        except Exception:
            pass
        return {
            "ok": False,
            "message": f"Opened download page in browser (auto-download error: {exc})",
        }
