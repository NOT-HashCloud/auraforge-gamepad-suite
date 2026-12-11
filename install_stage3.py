"""
Stage 3 Installer: Driver Manager, 7-Tab pywebview Frontend & Desktop Entry Point.
Writes:
  - core/driver_setup.py
  - ui/styles.css
  - ui/index.html
  - ui/app.js
  - main.py
And upgrades core/diagnostics.py to measure live resting Direct HID polling rate.
"""

from __future__ import annotations
import py_compile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CORE = ROOT / "core"
UI = ROOT / "ui"
CORE.mkdir(exist_ok=True)
UI.mkdir(exist_ok=True)

FILES: dict[Path, str] = {}

# =============================================================================
# 1. core/driver_setup.py
# =============================================================================
FILES[CORE / "driver_setup.py"] = r'''"""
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
    base = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    return base / "drivers"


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
'''

# =============================================================================
# 2. ui/styles.css
# =============================================================================
FILES[UI / "styles.css"] = r'''/* DSX v3 / Synapse Inspired Dark Slate Theme */
:root {
  --bg-app: #0b1120;
  --bg-sidebar: #0f172a;
  --bg-card: #151f34;
  --bg-card-alt: #0f172a;
  --bg-hover: #1e293b;
  --border: rgba(148, 163, 184, 0.15);
  --border-bright: rgba(56, 189, 248, 0.45);
  --text-main: #f1f5f9;
  --text-muted: #94a3b8;
  --accent: #38bdf8;
  --accent-blue: #3b82f6;
  --accent-purple: #8b5cf6;
  --pass: #22c55e;
  --warn: #f59e0b;
  --fail: #ef4444;
  --radius: 12px;
}

* { box-sizing: border-box; user-select: none; }

html, body {
  margin: 0;
  padding: 0;
  height: 100%;
  background: var(--bg-app);
  color: var(--text-main);
  font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
  font-size: 13.5px;
  overflow: hidden;
}

.app-shell {
  display: flex;
  height: 100vh;
  width: 100vw;
}

/* SIDEBAR */
.sidebar {
  width: 224px;
  min-width: 224px;
  background: var(--bg-sidebar);
  border-right: 1px solid var(--border);
  display: flex;
  flex-direction: column;
  padding: 16px 12px;
  gap: 6px;
}

.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 4px 10px 14px 10px;
  border-bottom: 1px solid var(--border);
  margin-bottom: 8px;
}

.brand-icon {
  width: 34px;
  height: 34px;
  border-radius: 9px;
  background: linear-gradient(135deg, #2563eb, #06b6d4);
  display: flex;
  align-items: center;
  justify-content: center;
  font-weight: 800;
  font-size: 15px;
  color: #fff;
  box-shadow: 0 4px 14px rgba(37, 99, 235, 0.35);
}

.brand-title { font-weight: 700; font-size: 14.5px; letter-spacing: 0.2px; }
.brand-sub { font-size: 11px; color: var(--text-muted); }

.nav-btn {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 10px 12px;
  border: 1px solid transparent;
  border-radius: 9px;
  background: transparent;
  color: var(--text-muted);
  font-size: 13px;
  font-weight: 600;
  text-align: left;
  cursor: pointer;
  transition: all 0.14s ease;
}

.nav-btn:hover { background: var(--bg-hover); color: var(--text-main); }

.nav-btn.active {
  background: rgba(59, 130, 246, 0.16);
  color: #fff;
  border-color: rgba(59, 130, 246, 0.45);
  box-shadow: inset 3px 0 0 var(--accent);
}

.nav-sep {
  height: 1px;
  background: var(--border);
  margin: 6px 4px;
}

.sidebar-footer {
  margin-top: auto;
  padding: 10px;
  background: rgba(15, 23, 42, 0.7);
  border: 1px solid var(--border);
  border-radius: 9px;
  font-size: 11.5px;
  color: var(--text-muted);
  line-height: 1.5;
}

/* MAIN AREA */
.main-area {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-width: 0;
  overflow: hidden;
}

/* TOP HEADER */
.topbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 18px;
  background: var(--bg-sidebar);
  border-bottom: 1px solid var(--border);
  flex-wrap: wrap;
}

.top-left, .top-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

select, input[type="text"], input[type="number"] {
  background: var(--bg-app);
  color: var(--text-main);
  border: 1px solid var(--border);
  border-radius: 7px;
  padding: 6px 10px;
  font-size: 12.5px;
  outline: none;
}

select:focus, input:focus { border-color: var(--accent); }

.pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 10px;
  border-radius: 99px;
  font-size: 11.5px;
  font-weight: 700;
  background: var(--bg-card);
  border: 1px solid var(--border);
  color: var(--text-main);
}

.pill.pass { background: rgba(34, 197, 94, 0.16); border-color: rgba(34, 197, 94, 0.45); color: #86efac; }
.pill.warn { background: rgba(245, 158, 11, 0.16); border-color: rgba(245, 158, 11, 0.45); color: #fcd34d; }
.pill.fail { background: rgba(239, 68, 68, 0.18); border-color: rgba(239, 68, 68, 0.45); color: #fca5a5; }
.pill.info { background: rgba(56, 189, 248, 0.15); border-color: rgba(56, 189, 248, 0.4); color: #7dd3fc; }

/* BUTTONS */
.btn {
  padding: 7px 12px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--bg-card);
  color: var(--text-main);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
  transition: all 0.12s ease;
}

.btn:hover { background: var(--bg-hover); border-color: rgba(148, 163, 184, 0.35); }
.btn.primary { background: #2563eb; border-color: #3b82f6; color: #fff; }
.btn.primary:hover { background: #1d4ed8; }
.btn.purple { background: #7c3aed; border-color: #8b5cf6; color: #fff; }
.btn.purple:hover { background: #6d28d9; }
.btn.teal { background: #0e7490; border-color: #06b6d4; color: #fff; }
.btn.success { background: #16a34a; border-color: #22c55e; color: #fff; }
.btn.success:hover { background: #15803d; }
.btn.danger { background: #dc2626; border-color: #ef4444; color: #fff; }
.btn.warn { background: #d97706; border-color: #f59e0b; color: #fff; }
.btn.active-choice { background: #2563eb; border-color: #60a5fa; color: #fff; }
.btn.sm { padding: 5px 9px; font-size: 11.5px; }

/* BANNERS */
.banner {
  margin: 10px 18px 0 18px;
  padding: 10px 14px;
  border-radius: 9px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  font-size: 12.5px;
}

.banner.auto { background: rgba(30, 58, 138, 0.75); border: 1px solid #60a5fa; }
.banner.warn { background: rgba(120, 53, 15, 0.78); border: 1px solid #fbbf24; }
.banner.pass { background: rgba(20, 83, 45, 0.75); border: 1px solid #4ade80; }
.hidden { display: none !important; }

/* WORKSPACE & PANELS */
.workspace {
  flex: 1;
  overflow-y: auto;
  padding: 14px 18px 22px 18px;
}

.tab-pane { display: none; }
.tab-pane.active { display: block; }

.grid-3 { display: grid; grid-template-columns: 1.35fr 1fr 1fr; gap: 14px; margin-bottom: 14px; }
.grid-2 { display: grid; grid-template-columns: 1fr 1fr; gap: 14px; margin-bottom: 14px; }
.grid-auto { display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); gap: 10px; margin-bottom: 14px; }

@media (max-width: 1120px) {
  .grid-3, .grid-2 { grid-template-columns: 1fr; }
}

.card {
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 14px 16px;
}

.card-hdr {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 11px;
}

.card-title {
  font-size: 12.5px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.6px;
  color: #cbd5e1;
}

.kpi-box {
  background: var(--bg-card-alt);
  border: 1px solid var(--border);
  border-radius: 9px;
  padding: 10px 12px;
}
.kpi-box small { display: block; color: var(--text-muted); font-size: 11px; margin-bottom: 3px; }
.kpi-box strong { font-size: 17px; color: #fff; }

/* AXIS BARS */
.axis-row {
  display: grid;
  grid-template-columns: 78px 66px 1fr 118px 54px;
  align-items: center;
  gap: 8px;
  padding: 5px 0;
  border-bottom: 1px solid rgba(148, 163, 184, 0.08);
  font-size: 12px;
}

.bar-track {
  position: relative;
  height: 13px;
  background: var(--bg-card-alt);
  border-radius: 99px;
  overflow: hidden;
  border: 1px solid var(--border);
}

.bar-fill {
  position: absolute;
  top: 0;
  bottom: 0;
  background: linear-gradient(90deg, #2563eb, #38bdf8);
  border-radius: 99px;
}

.bar-fill.full { background: linear-gradient(90deg, #16a34a, #4ade80); }

.bar-needle {
  position: absolute;
  top: -1px;
  bottom: -1px;
  width: 3px;
  background: #facc15;
}

/* DIGITAL BUTTON GRID */
.btn-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(106px, 1fr));
  gap: 7px;
}

.pad-cell {
  background: var(--bg-card-alt);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 7px 8px;
  transition: transform 0.06s ease, background 0.08s ease;
}

.pad-cell.tested { background: rgba(22, 163, 74, 0.16); border-color: rgba(34, 197, 94, 0.4); }
.pad-cell.pressed { background: rgba(56, 189, 248, 0.32); border-color: #38bdf8; transform: scale(0.98); }
.pad-cell.warn { background: rgba(217, 119, 6, 0.24); border-color: #f59e0b; }
.pad-cell.fail { background: rgba(220, 38, 38, 0.25); border-color: #ef4444; }
.pad-cell .b-name { font-weight: 700; font-size: 12px; color: #fff; }
.pad-cell .b-meta { font-size: 10.5px; color: var(--text-muted); margin-top: 2px; }

/* SUB-TABS (DS4WINDOWS) */
.subtabs {
  display: flex;
  gap: 8px;
  margin-bottom: 14px;
  border-bottom: 1px solid var(--border);
  padding-bottom: 10px;
  flex-wrap: wrap;
}

.subtab-btn {
  padding: 8px 15px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--bg-card-alt);
  color: var(--text-muted);
  font-weight: 600;
  font-size: 12.5px;
  cursor: pointer;
}

.subtab-btn.active {
  background: #2563eb;
  border-color: #60a5fa;
  color: #fff;
}

/* SLIDERS & FORM ROWS */
.ctrl-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 7px 0;
  border-bottom: 1px solid rgba(148, 163, 184, 0.08);
}

.ctrl-row label { color: #cbd5e1; font-size: 12.5px; min-width: 135px; }
.ctrl-row .val-badge {
  min-width: 56px;
  text-align: right;
  font-family: Consolas, monospace;
  font-size: 12px;
  color: var(--accent);
}

input[type="range"] {
  flex: 1;
  accent-color: #38bdf8;
  cursor: pointer;
}

/* TABLES */
table { width: 100%; border-collapse: collapse; font-size: 12.5px; }
th, td { text-align: left; padding: 8px 10px; border-bottom: 1px solid var(--border); }
th { color: var(--text-muted); font-weight: 600; }

/* CANVASES & SVG */
canvas {
  background: var(--bg-card-alt);
  border: 1px solid var(--border);
  border-radius: 9px;
  display: block;
}

.svg-wrap {
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--bg-card-alt);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 8px;
}

.remap-target-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(135px, 1fr));
  gap: 6px;
  max-height: 330px;
  overflow-y: auto;
  padding-right: 4px;
}

/* MODAL (FIRST RUN WIZARD) */
.modal-backdrop {
  position: fixed;
  inset: 0;
  background: rgba(2, 6, 23, 0.82);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 999;
}

.modal-card {
  width: 620px;
  max-width: 92vw;
  background: var(--bg-card);
  border: 1px solid var(--border-bright);
  border-radius: 14px;
  padding: 22px 24px;
  box-shadow: 0 20px 50px rgba(0, 0, 0, 0.6);
}

.swatch-row { display: flex; gap: 7px; flex-wrap: wrap; align-items: center; }
.swatch {
  width: 28px;
  height: 28px;
  border-radius: 7px;
  border: 2px solid rgba(255,255,255,0.2);
  cursor: pointer;
}
.swatch.active { border-color: #facc15; transform: scale(1.08); }
'''

# =============================================================================
# 3. ui/index.html
# =============================================================================
FILES[UI / "index.html"] = r'''<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>ControllerLab — Diagnostic Suite, PlayStation Lab &amp; DS4Windows</title>
  <link rel="stylesheet" href="styles.css">
</head>
<body>
<div class="app-shell" id="appRoot">

  <!-- LEFT SIDEBAR -->
  <aside class="sidebar">
    <div class="brand">
      <div class="brand-icon">CL</div>
      <div>
        <div class="brand-title">ControllerLab</div>
        <div class="brand-sub">Diagnostics &bull; DSX &bull; DS4W</div>
      </div>
    </div>

    <button class="nav-btn active" data-tab="0" onclick="switchTab(0)">1. Diagnostics</button>
    <button class="nav-btn" data-tab="1" onclick="switchTab(1)">2. Sensors &amp; Polling</button>
    <button class="nav-btn" data-tab="2" onclick="switchTab(2)">3. PS5 Lab &amp; Audio</button>
    <button class="nav-btn" data-tab="3" onclick="switchTab(3)">4. Tools &amp; QC History</button>
    <button class="nav-btn" data-tab="4" onclick="switchTab(4)">5. DS4Windows Clone</button>
    <div class="nav-sep"></div>
    <button class="nav-btn" data-tab="5" onclick="switchTab(5)">6. Settings &amp; Drivers</button>
    <button class="nav-btn" data-tab="6" onclick="switchTab(6)">7. Help &amp; Guide</button>

    <div class="sidebar-footer" id="sidebarFooter">
      <div>HIDAPI: <b id="sbHid">--</b></div>
      <div>ViGEmBus: <b id="sbVigem">--</b></div>
      <div>HidHide: <b id="sbHidHide">--</b></div>
    </div>
  </aside>

  <!-- MAIN CONTENT AREA -->
  <div class="main-area">

    <!-- TOP HEADER BAR -->
    <header class="topbar">
      <div class="top-left">
        <select id="padSelect" onchange="onSelectController(this.value)">
          <option value="0">Waiting for controller...</option>
        </select>
        <span class="pill info" id="badgeBus">--</span>
        <span class="pill" id="badgeBoard">--</span>
        <span class="pill" id="badgePower">Power: --</span>
        <span class="pill" id="badgePoll">Poll: --</span>
        <span class="pill" id="badgeRumble">Rumble: --</span>
      </div>
      <div class="top-right">
        <button class="btn purple" onclick="apiAction('auto_self')" title="Shortcut: A">Auto Self-Test</button>
        <button class="btn teal" onclick="apiAction('guided_full')" title="Shortcut: G">Guided Test</button>
        <button class="btn primary" onclick="apiAction('calib')" title="Shortcut: Space">Calibrate</button>
        <button class="btn" onclick="apiAction('rumble')" title="Shortcut: V">Rumble</button>
        <button class="btn" onclick="apiAction('reset')" title="Shortcut: R">Reset</button>
        <button class="btn success" onclick="apiAction('export_report')" title="Shortcut: Enter">Export Report</button>
      </div>
    </header>

    <!-- DYNAMIC BANNERS -->
    <div id="conflictBanner" class="banner warn hidden">
      <span id="conflictText">Conflicting input software detected.</span>
      <button class="btn sm" onclick="dismissConflict()">Dismiss</button>
    </div>

    <div id="statusBanner" class="banner auto hidden">
      <div>
        <div style="font-weight:700;margin-bottom:2px" id="bannerTitle">Status</div>
        <div id="bannerSub">Prompt</div>
      </div>
      <div style="display:flex;gap:6px" id="bannerActions"></div>
    </div>

    <!-- SCROLLABLE WORKSPACE -->
    <main class="workspace">

      <!-- EMPTY STATE -->
      <div id="emptyState" class="card" style="text-align:center;padding:60px 20px">
        <h2 style="margin:0 0 8px 0">Waiting for Controller...</h2>
        <p style="color:var(--text-muted);margin:0 0 18px 0">Connect a PlayStation DualSense, DualShock 4, Xbox, Switch, or Generic USB/Bluetooth Gamepad.</p>
        <button class="btn primary" onclick="refreshControllers()">Rescan Devices</button>
      </div>

      <div id="connectedViews" class="hidden">

        <!-- =============================================================== -->
        <!-- TAB 0: DIAGNOSTICS                                              -->
        <!-- =============================================================== -->
        <section class="tab-pane active" id="tab-0">
          <div class="grid-3">
            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Live Interactive Controller Map</span>
                <span class="pill info" id="diagDeadzoneRec">Rec Deadzone: 5%</span>
              </div>
              <div class="svg-wrap" id="liveSvgContainer"></div>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Left Stick Circularity</span>
                <span class="pill" id="lsCircBadge">0/36</span>
              </div>
              <canvas id="lsCircCanvas" width="230" height="230" style="margin:0 auto"></canvas>
              <div style="text-align:center;font-size:12px;color:var(--text-muted);margin-top:8px" id="lsCoordText">X: +0.000 &bull; Y: +0.000</div>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Right Stick Circularity</span>
                <span class="pill" id="rsCircBadge">0/36</span>
              </div>
              <canvas id="rsCircCanvas" width="230" height="230" style="margin:0 auto"></canvas>
              <div style="text-align:center;font-size:12px;color:var(--text-muted);margin-top:8px" id="rsCoordText">X: +0.000 &bull; Y: +0.000</div>
            </div>
          </div>

          <div class="grid-2">
            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Analog Axes, Drift &amp; Full Travel</span>
                <span style="font-size:11.5px;color:var(--text-muted)">Press Space hands-off to calibrate</span>
              </div>
              <div id="axesContainer"></div>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title" id="tpCardTitle">Capacitive Multi-Touch Surface</span>
                <span class="pill" id="tpBadge">0/4 Corners</span>
              </div>
              <canvas id="touchpadCanvas" width="440" height="175" style="width:100%;max-width:460px;margin:0 auto"></canvas>
              <div style="text-align:center;font-size:11.5px;color:var(--text-muted);margin-top:8px" id="tpMetaText">Swipe all 4 corners with 1 or 2 fingers</div>
            </div>
          </div>

          <div class="card">
            <div class="card-hdr">
              <span class="card-title" id="btnCardTitle">Digital Buttons &amp; Mechanical Switch Chatter</span>
              <span style="font-size:11.5px;color:var(--text-muted)">True bounce filter (&lt;5ms gap + &lt;18ms micro-pulse)</span>
            </div>
            <div class="btn-grid" id="buttonsGrid"></div>
          </div>
        </section>

        <!-- =============================================================== -->
        <!-- TAB 1: SENSORS & POLLING                                        -->
        <!-- =============================================================== -->
        <section class="tab-pane" id="tab-1">
          <div class="grid-2">
            <div class="card">
              <div class="card-hdr">
                <span class="card-title">6-Axis Gyroscope &amp; Accelerometer Attitude</span>
                <span class="pill info" id="imuSourceBadge">Direct HID</span>
              </div>
              <div style="display:flex;gap:18px;align-items:center;flex-wrap:wrap">
                <canvas id="horizonCanvas" width="200" height="200"></canvas>
                <div style="flex:1;min-width:210px;line-height:1.9;font-size:13px" id="imuStatsList"></div>
              </div>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Polling Rate, Interval Jitter &amp; Spikes</span>
                <span class="pill info" id="pollHzBig">0 Hz</span>
              </div>
              <div class="grid-auto" style="margin-bottom:10px">
                <div class="kpi-box"><small>Average Rate</small><strong id="kpiAvgHz">0 Hz</strong></div>
                <div class="kpi-box"><small>Peak Rate</small><strong id="kpiPeakHz">0 Hz</strong></div>
                <div class="kpi-box"><small>Mean / Jitter</small><strong id="kpiJitter">0.00 ms</strong></div>
                <div class="kpi-box"><small>Lag Spikes</small><strong id="kpiOutliers">0</strong></div>
              </div>
              <canvas id="pollingCanvas" width="520" height="125" style="width:100%"></canvas>
            </div>
          </div>

          <div class="card">
            <div class="card-hdr">
              <span class="card-title">Stick &amp; Trigger Effective ADC Bit-Depth Resolution</span>
              <span style="font-size:11.5px;color:var(--text-muted)">Move sticks slowly end-to-end to sample quantization steps</span>
            </div>
            <div id="bitDepthContainer"></div>
          </div>
        </section>

        <!-- =============================================================== -->
        <!-- TAB 2: PS5 LAB & AUDIO                                          -->
        <!-- =============================================================== -->
        <section class="tab-pane" id="tab-2">
          <div class="grid-2">
            <div class="card">
              <div class="card-hdr">
                <span class="card-title">PS5 DualSense Adaptive Triggers (DSX Atomic HID)</span>
                <span class="pill info" id="ps5TrigStatus">Ready</span>
              </div>
              <div style="margin-bottom:12px">
                <div style="font-size:12px;color:var(--text-muted);margin-bottom:6px">L2 Left Trigger Preset:</div>
                <div style="display:flex;gap:6px;flex-wrap:wrap" id="l2PresetBtns"></div>
              </div>
              <div style="margin-bottom:14px">
                <div style="font-size:12px;color:var(--text-muted);margin-bottom:6px">R2 Right Trigger Preset:</div>
                <div style="display:flex;gap:6px;flex-wrap:wrap" id="r2PresetBtns"></div>
              </div>
              <div class="ctrl-row">
                <label>L2 Pull Depth</label>
                <div class="bar-track" style="flex:1"><div class="bar-fill" id="ps5L2Bar" style="left:0;width:0%"></div></div>
                <span class="val-badge" id="ps5L2Pct">0%</span>
              </div>
              <div class="ctrl-row">
                <label>R2 Pull Depth</label>
                <div class="bar-track" style="flex:1"><div class="bar-fill" id="ps5R2Bar" style="left:0;width:0%"></div></div>
                <span class="val-badge" id="ps5R2Pct">0%</span>
              </div>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">RGB Lightbar, Player LEDs &amp; Mic Mute LED</span>
                <span class="pill" id="hwMicBtnBadge">Mic Btn: Released</span>
              </div>
              <div style="font-size:12px;color:var(--text-muted);margin-bottom:6px">Lightbar Color &amp; Effects:</div>
              <div class="swatch-row" style="margin-bottom:14px">
                <div class="swatch" style="background:#0050ff" title="Blue" onclick="apiAction('led_mode','Blue')"></div>
                <div class="swatch" style="background:#ef4444" title="Red" onclick="apiAction('led_mode','Red')"></div>
                <div class="swatch" style="background:#22c55e" title="Green" onclick="apiAction('led_mode','Green')"></div>
                <div class="swatch" style="background:#9333ea" title="Purple" onclick="apiAction('led_mode','Purple')"></div>
                <div class="swatch" style="background:#06b6d4" title="Cyan" onclick="apiAction('led_mode','Cyan')"></div>
                <div class="swatch" style="background:#f97316" title="Orange" onclick="apiAction('led_mode','Orange')"></div>
                <div class="swatch" style="background:#ffffff" title="White" onclick="apiAction('led_mode','White')"></div>
                <button class="btn sm purple" onclick="apiAction('led_mode','Rainbow')">Rainbow</button>
                <button class="btn sm teal" onclick="apiAction('led_mode','Battery')">Battery</button>
                <button class="btn sm" onclick="apiAction('led_mode','Off')">Off</button>
                <input type="color" id="customColorPicker" value="#0050ff" onchange="onCustomColor(this.value)" title="Custom RGB">
              </div>

              <div style="font-size:12px;color:var(--text-muted);margin-bottom:6px">PS5 White Player Indicator LEDs:</div>
              <div style="display:flex;gap:6px;margin-bottom:14px" id="playerLedBtns">
                <button class="btn sm" onclick="apiAction('player_leds',0)">Off</button>
                <button class="btn sm" onclick="apiAction('player_leds',1)">1 LED</button>
                <button class="btn sm" onclick="apiAction('player_leds',2)">2 LED</button>
                <button class="btn sm" onclick="apiAction('player_leds',3)">3 LED</button>
                <button class="btn sm" onclick="apiAction('player_leds',4)">4 LED</button>
                <button class="btn sm" onclick="apiAction('player_leds',5)">5 LED</button>
              </div>

              <div style="font-size:12px;color:var(--text-muted);margin-bottom:6px">PS5 Orange Mic Mute LED:</div>
              <div style="display:flex;gap:6px" id="micLedBtns">
                <button class="btn sm" onclick="apiAction('mic_led',0)">Off</button>
                <button class="btn sm warn" onclick="apiAction('mic_led',1)">Solid Orange</button>
                <button class="btn sm warn" onclick="apiAction('mic_led',2)">Pulse Orange</button>
              </div>
            </div>
          </div>

          <div class="grid-2">
            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Genuine vs. Clone Hardware Authenticity Inspector</span>
                <span class="pill pass" id="authBadge">PASS</span>
              </div>
              <table id="inspectorTable"></table>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">USB Speaker Tone &amp; 48kHz Stereo Microphone Test</span>
                <span class="pill info" id="audioBusNotice">USB Audio</span>
              </div>
              <div style="display:flex;align-items:center;gap:10px;margin-bottom:14px;flex-wrap:wrap">
                <button class="btn primary" onclick="apiAction('audio_tone')">Play Stereo Sweep (L &rarr; R &rarr; Both)</button>
                <span style="font-size:12px;color:var(--text-muted)" id="speakerStatusText">Ready</span>
              </div>
              <div style="display:flex;align-items:center;gap:10px;margin-bottom:10px;flex-wrap:wrap">
                <button class="btn success" id="micToggleBtn" onclick="apiAction('mic_toggle')">Start Live Mic Meter</button>
                <span style="font-size:12px;color:var(--text-muted)" id="micStatusText">Stopped</span>
              </div>
              <div class="bar-track" style="height:20px;margin-bottom:8px">
                <div class="bar-fill full" id="micLevelBar" style="left:0;width:0%"></div>
              </div>
              <div style="font-size:11.5px;color:var(--text-muted)">
                Note: Windows exposes DualSense built-in Speaker &amp; Microphone over <b>USB only</b> (Bluetooth carries HID + Haptics only).
              </div>
            </div>
          </div>
        </section>

        <!-- =============================================================== -->
        <!-- TAB 3: TOOLS & QC HISTORY                                       -->
        <!-- =============================================================== -->
        <section class="tab-pane" id="tab-3">
          <div class="grid-2">
            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Zero-Driver Touchpad-to-Mouse</span>
                <button class="btn sm" id="btnTouchMouse" onclick="apiAction('toggle_mouse')">Disabled (M)</button>
              </div>
              <div class="ctrl-row">
                <label>Cursor Sensitivity</label>
                <input type="range" id="rngTouchSens" min="0.6" max="3.0" step="0.1" value="1.6" oninput="apiAction('mouse_sens', parseFloat(this.value))">
                <span class="val-badge" id="valTouchSens">1.6x</span>
              </div>
              <p style="font-size:12px;color:var(--text-muted);line-height:1.6;margin-bottom:0">
                &bull; <b>1 Finger:</b> Move Windows Cursor &nbsp;|&nbsp; <b>2 Fingers:</b> Smooth Vertical Scroll<br>
                &bull; <b>TouchClk (B15):</b> Left Click &nbsp;|&nbsp; <b>R1 Bumper:</b> Right Click
              </p>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Perceptual Trigger-to-Haptics Live Feedback</span>
                <button class="btn sm" id="btnTrigHaptics" onclick="apiAction('toggle_haptics')">Disabled</button>
              </div>
              <div class="ctrl-row">
                <label>Motor Balance Mode</label>
                <div style="display:flex;gap:6px">
                  <button class="btn sm" id="hapModeBalanced" onclick="apiAction('haptics_mode','Balanced')">Balanced Dual</button>
                  <button class="btn sm" id="hapModeSplit" onclick="apiAction('haptics_mode','Split')">Split (L2=Bass / R2=Treble)</button>
                </div>
              </div>
              <p style="font-size:12px;color:var(--text-muted);line-height:1.6;margin-bottom:0">
                Uses a smooth <b>x<sup>1.6</sup> perceptual curve</b> with dirty-state atomic HID updates so trigger rumble feels responsive without 25Hz packet stutter or wiping Adaptive Triggers.
              </p>
            </div>
          </div>

          <div class="card">
            <div class="card-hdr">
              <span class="card-title">Repair Shop Before / After QC History</span>
              <button class="btn sm success" onclick="apiAction('export_report')">Save Run to QC History</button>
            </div>
            <div id="qcHistoryWrap"></div>
          </div>
        </section>

        <!-- =============================================================== -->
        <!-- TAB 4: DS4WINDOWS CLONE (4 SUB-TABS)                            -->
        <!-- =============================================================== -->
        <section class="tab-pane" id="tab-4">
          <div class="subtabs">
            <button class="subtab-btn active" data-sub="0" onclick="switchDs4Sub(0)">1. Service &amp; Profiles</button>
            <button class="subtab-btn" data-sub="1" onclick="switchDs4Sub(1)">2. Sticks &amp; Response Curves</button>
            <button class="subtab-btn" data-sub="2" onclick="switchDs4Sub(2)">3. Gyro, Touchpad &amp; Lightbar</button>
            <button class="subtab-btn" data-sub="3" onclick="switchDs4Sub(3)">4. Visual Button Remapper</button>
          </div>

          <!-- SUB-TAB 0: SERVICE & PROFILES -->
          <div class="ds4-sub" id="ds4-sub-0">
            <div class="grid-2">
              <div class="card">
                <div class="card-hdr">
                  <span class="card-title">Virtual Controller Service</span>
                  <span class="pill" id="ds4RunBadge">Stopped</span>
                </div>
                <div style="display:flex;gap:10px;align-items:center;margin-bottom:14px;flex-wrap:wrap">
                  <button class="btn success" id="ds4StartBtn" style="padding:10px 20px;font-size:14px" onclick="apiAction('ds4_toggle')">Start DS4Windows</button>
                  <div style="display:flex;gap:6px">
                    <button class="btn" id="ds4OutX360" onclick="updateDs4Field('output_mode','Xbox 360')">Emulate Xbox 360</button>
                    <button class="btn" id="ds4OutDS4" onclick="updateDs4Field('output_mode','DualShock 4')">Emulate DualShock 4</button>
                  </div>
                </div>
                <div style="font-size:12.5px;color:var(--text-muted);line-height:1.7" id="ds4DriverInfo"></div>
              </div>

              <div class="card">
                <div class="card-hdr">
                  <span class="card-title">Profile Manager</span>
                  <span style="font-size:11.5px;color:var(--accent)" id="ds4StatusMsg">Ready</span>
                </div>
                <div style="display:flex;gap:8px;margin-bottom:12px">
                  <select id="ds4ProfileSelect" style="flex:1" onchange="apiAction('ds4_select_profile', parseInt(this.value))"></select>
                  <button class="btn primary" onclick="apiAction('ds4_save_profiles')">Save</button>
                </div>
                <div style="display:flex;gap:8px;flex-wrap:wrap">
                  <input type="text" id="newProfName" placeholder="New profile name..." style="flex:1">
                  <button class="btn teal" onclick="createNewProfile()">+ Create</button>
                  <button class="btn" onclick="apiAction('ds4_dup_profile')">Duplicate</button>
                  <button class="btn danger" onclick="apiAction('ds4_del_profile')">Delete</button>
                  <button class="btn" onclick="apiAction('ds4_reset_profiles')">Reset Defaults</button>
                </div>
              </div>
            </div>

            <div class="card">
              <div class="card-hdr">
                <span class="card-title">Live Shaped Virtual Controller Output Monitor</span>
                <span class="pill info" id="ds4GameRumbleBadge">Game Rumble: L=0 R=0</span>
              </div>
              <div class="grid-auto">
                <div class="kpi-box"><small>Virtual Left Stick</small><strong id="ds4OutLS">+0.00, +0.00</strong></div>
                <div class="kpi-box"><small>Virtual Right Stick</small><strong id="ds4OutRS">+0.00, +0.00</strong></div>
                <div class="kpi-box"><small>Virtual L2 / LT</small><strong id="ds4OutL2">0.0%</strong></div>
                <div class="kpi-box"><small>Virtual R2 / RT</small><strong id="ds4OutR2">0.0%</strong></div>
              </div>
              <div style="font-size:12.5px;color:var(--text-muted)">Active Virtual Buttons: <b style="color:#fff" id="ds4OutBtns">None</b></div>
            </div>
          </div>

          <!-- SUB-TAB 1: STICKS & RESPONSE CURVES -->
          <div class="ds4-sub hidden" id="ds4-sub-1">
            <div class="grid-2">
              <div class="card">
                <div class="card-hdr">
                  <span class="card-title">Left Stick Shaping &amp; Response Curve</span>
                  <select id="lsCurveSelect" onchange="updateDs4Field('ls_curve', this.value)"></select>
                </div>
                <canvas id="lsCurveCanvas" width="340" height="190" style="margin:0 auto 10px auto"></canvas>
                <div class="ctrl-row"><label>Deadzone</label><input type="range" id="rngLsDz" min="0" max="0.35" step="0.01" oninput="updateDs4Field('ls_deadzone',parseFloat(this.value))"><span class="val-badge" id="valLsDz">8%</span></div>
                <div class="ctrl-row"><label>Anti-Deadzone</label><input type="range" id="rngLsAdz" min="0" max="0.30" step="0.01" oninput="updateDs4Field('ls_anti_deadzone',parseFloat(this.value))"><span class="val-badge" id="valLsAdz">0%</span></div>
                <div class="ctrl-row"><label>Max Zone</label><input type="range" id="rngLsMax" min="0.70" max="1.00" step="0.01" oninput="updateDs4Field('ls_max_zone',parseFloat(this.value))"><span class="val-badge" id="valLsMax">100%</span></div>
                <div class="ctrl-row"><label>Sensitivity</label><input type="range" id="rngLsSens" min="0.50" max="2.50" step="0.05" oninput="updateDs4Field('ls_sensitivity',parseFloat(this.value))"><span class="val-badge" id="valLsSens">1.00x</span></div>
              </div>

              <div class="card">
                <div class="card-hdr">
                  <span class="card-title">Right Stick Shaping &amp; Response Curve</span>
                  <select id="rsCurveSelect" onchange="updateDs4Field('rs_curve', this.value)"></select>
                </div>
                <canvas id="rsCurveCanvas" width="340" height="190" style="margin:0 auto 10px auto"></canvas>
                <div class="ctrl-row"><label>Deadzone</label><input type="range" id="rngRsDz" min="0" max="0.35" step="0.01" oninput="updateDs4Field('rs_deadzone',parseFloat(this.value))"><span class="val-badge" id="valRsDz">8%</span></div>
                <div class="ctrl-row"><label>Anti-Deadzone</label><input type="range" id="rngRsAdz" min="0" max="0.30" step="0.01" oninput="updateDs4Field('rs_anti_deadzone',parseFloat(this.value))"><span class="val-badge" id="valRsAdz">0%</span></div>
                <div class="ctrl-row"><label>Max Zone</label><input type="range" id="rngRsMax" min="0.70" max="1.00" step="0.01" oninput="updateDs4Field('rs_max_zone',parseFloat(this.value))"><span class="val-badge" id="valRsMax">100%</span></div>
                <div class="ctrl-row"><label>Sensitivity</label><input type="range" id="rngRsSens" min="0.50" max="2.50" step="0.05" oninput="updateDs4Field('rs_sensitivity',parseFloat(this.value))"><span class="val-badge" id="valRsSens">1.00x</span></div>
              </div>
            </div>

            <div class="card">
              <div class="card-hdr"><span class="card-title">L2 / R2 Analog Trigger Deadzones &amp; Hair-Trigger Sensitivity</span></div>
              <div class="grid-3" style="margin-bottom:0">
                <div class="ctrl-row"><label>L2 Deadzone</label><input type="range" id="rngL2Dz" min="0" max="0.30" step="0.01" oninput="updateDs4Field('l2_deadzone',parseFloat(this.value))"><span class="val-badge" id="valL2Dz">2%</span></div>
                <div class="ctrl-row"><label>R2 Deadzone</label><input type="range" id="rngR2Dz" min="0" max="0.30" step="0.01" oninput="updateDs4Field('r2_deadzone',parseFloat(this.value))"><span class="val-badge" id="valR2Dz">2%</span></div>
                <div class="ctrl-row"><label>Trigger Sens</label><input type="range" id="rngTrigSens" min="0.50" max="2.50" step="0.05" oninput="updateDs4Field('trigger_sensitivity',parseFloat(this.value))"><span class="val-badge" id="valTrigSens">1.00x</span></div>
              </div>
            </div>
          </div>

          <!-- SUB-TAB 2: GYRO, TOUCHPAD & LIGHTBAR -->
          <div class="ds4-sub hidden" id="ds4-sub-2">
            <div class="grid-2">
              <div class="card">
                <div class="card-hdr"><span class="card-title">6-Axis Gyro Aiming &amp; Steering Wheel</span></div>
                <div class="ctrl-row">
                  <label>Gyro Output Mode</label>
                  <select id="ds4GyroMode" onchange="updateDs4Field('gyro_mode', this.value)"></select>
                </div>
                <div class="ctrl-row">
                  <label>Gyro Sensitivity</label>
                  <input type="range" id="rngGyroSens" min="0.4" max="3.5" step="0.1" oninput="updateDs4Field('gyro_sensitivity',parseFloat(this.value))">
                  <span class="val-badge" id="valGyroSens">1.4x</span>
                </div>
                <div class="ctrl-row">
                  <label>Invert Vertical Gyro Y</label>
                  <input type="checkbox" id="chkGyroInv" onchange="updateDs4Field('gyro_invert_y', this.checked)">
                </div>
              </div>

              <div class="card">
                <div class="card-hdr"><span class="card-title">Touchpad, Lightbar &amp; Haptic Boost</span></div>
                <div class="ctrl-row">
                  <label>Touchpad Mode</label>
                  <select id="ds4TouchMode" onchange="updateDs4Field('touchpad_mode', this.value)"></select>
                </div>
                <div class="ctrl-row">
                  <label>Touchpad Sensitivity</label>
                  <input type="range" id="rngDs4TpSens" min="0.6" max="3.0" step="0.1" oninput="updateDs4Field('touchpad_sens',parseFloat(this.value))">
                  <span class="val-badge" id="valDs4TpSens">1.6x</span>
                </div>
                <div class="ctrl-row">
                  <label>Lightbar Integration</label>
                  <select id="ds4LedMode" onchange="updateDs4Field('lightbar_mode', this.value)"></select>
                </div>
                <div class="ctrl-row">
                  <label>Game Rumble Boost</label>
                  <input type="range" id="rngRumbleBoost" min="0" max="2.0" step="0.05" oninput="updateDs4Field('rumble_boost',parseFloat(this.value))">
                  <span class="val-badge" id="valRumbleBoost">100%</span>
                </div>
                <div class="ctrl-row">
                  <label>Hold Share + D-Pad Media</label>
                  <input type="checkbox" id="chkShiftMedia" onchange="updateDs4Field('shift_share_media', this.checked)">
                </div>
                <div class="ctrl-row">
                  <label>Idle Auto-Disconnect</label>
                  <select id="ds4IdleMin" onchange="updateDs4Field('idle_disconnect_min', parseInt(this.value))">
                    <option value="0">Disabled</option>
                    <option value="5">5 Minutes</option>
                    <option value="10">10 Minutes</option>
                    <option value="15">15 Minutes</option>
                    <option value="30">30 Minutes</option>
                  </select>
                </div>
              </div>
            </div>
          </div>

          <!-- SUB-TAB 3: VISUAL BUTTON REMAPPER -->
          <div class="ds4-sub hidden" id="ds4-sub-3">
            <div class="grid-2">
              <div class="card">
                <div class="card-hdr">
                  <span class="card-title">1. Click Any Button on Controller to Remap</span>
                  <button class="btn sm danger" onclick="apiAction('ds4_clear_remaps')">Clear All Remaps</button>
                </div>
                <div class="svg-wrap" id="remapSvgContainer"></div>
                <div style="margin-top:10px;font-size:12px;color:var(--text-muted)" id="activeRemapsSummary">No custom remaps active (all 1:1).</div>
              </div>

              <div class="card">
                <div class="card-hdr">
                  <span class="card-title">2. Assign Action to: <b style="color:#facc15" id="remapSelectedLbl">Cross</b></span>
                  <span class="pill info" id="remapCurrentTarget">Default (1:1)</span>
                </div>
                <div class="remap-target-grid" id="remapTargetsGrid"></div>
              </div>
            </div>
          </div>
        </section>

      </div><!-- /connectedViews -->

      <!-- =============================================================== -->
      <!-- TAB 5: SETTINGS & DRIVERS                                       -->
      <!-- =============================================================== -->
      <section class="tab-pane" id="tab-5">
        <div class="grid-2">
          <div class="card">
            <div class="card-hdr"><span class="card-title">Diagnostic Thresholds &amp; Chatter Debounce</span></div>
            <div class="ctrl-row">
              <label>Chatter Bounce Gap (ms)</label>
              <input type="range" id="setChatterGap" min="2" max="15" step="0.5" oninput="saveSetting('chatter_gap_ms', parseFloat(this.value))">
              <span class="val-badge" id="valChatterGap">5.0 ms</span>
            </div>
            <div class="ctrl-row">
              <label>Chatter Max Micro-Hold</label>
              <input type="range" id="setChatterHold" min="8" max="35" step="1" oninput="saveSetting('chatter_max_hold_ms', parseFloat(this.value))">
              <span class="val-badge" id="valChatterHold">18 ms</span>
            </div>
            <div class="ctrl-row">
              <label>Stick Drift WARN / FAIL</label>
              <div style="display:flex;gap:8px;align-items:center">
                <input type="number" id="setDriftWarn" min="1" max="20" step="0.5" style="width:70px" onchange="saveSetting('stick_drift_warn_pct', parseFloat(this.value))"> %
                <input type="number" id="setDriftFail" min="3" max="35" step="0.5" style="width:70px" onchange="saveSetting('stick_drift_fail_pct', parseFloat(this.value))"> %
              </div>
            </div>
            <div class="ctrl-row">
              <label>Gyro Drift FAIL (deg/s)</label>
              <input type="number" id="setGyroFail" min="1" max="15" step="0.5" style="width:80px" onchange="saveSetting('gyro_drift_fail_dps', parseFloat(this.value))">
            </div>
          </div>

          <div class="card">
            <div class="card-hdr"><span class="card-title">Audio Endpoints, Reports &amp; Interface</span></div>
            <div class="ctrl-row">
              <label>Speaker Output Device</label>
              <select id="setSpeakerDev" style="flex:1" onchange="saveSetting('preferred_speaker', this.value)"></select>
            </div>
            <div class="ctrl-row">
              <label>Microphone Input Device</label>
              <select id="setMicDev" style="flex:1" onchange="saveSetting('preferred_mic', this.value)"></select>
            </div>
            <div class="ctrl-row">
              <label>Auto-Cloak via HidHide</label>
              <input type="checkbox" id="setAutoCloak" onchange="saveSetting('auto_cloak_hidhide', this.checked)">
            </div>
            <div class="ctrl-row">
              <label>Auto-Open HTML Report</label>
              <input type="checkbox" id="setAutoOpenHtml" onchange="saveSetting('auto_open_html_report', this.checked)">
            </div>
            <div class="ctrl-row">
              <label>UI Zoom Scale</label>
              <select id="setUiScale" onchange="applyUiScale(parseInt(this.value))">
                <option value="90">90%</option>
                <option value="100" selected>100% (Default)</option>
                <option value="110">110%</option>
                <option value="120">120%</option>
              </select>
            </div>
            <div style="margin-top:10px;display:flex;gap:8px;flex-wrap:wrap">
              <button class="btn" onclick="openReportsDir()">Open Reports Folder</button>
              <button class="btn" onclick="refreshSystemInfo()">Refresh Audio &amp; Drivers</button>
            </div>
          </div>
        </div>

        <div class="card">
          <div class="card-hdr">
            <span class="card-title">Kernel Drivers &amp; Conflicting Process Health</span>
            <button class="btn sm" onclick="openSetupModal()">Open Setup Wizard</button>
          </div>
          <div id="driverCardsContainer"></div>
        </div>
      </section>

      <!-- =============================================================== -->
      <!-- TAB 6: HELP & GUIDE                                             -->
      <!-- =============================================================== -->
      <section class="tab-pane" id="tab-6">
        <div class="card" style="margin-bottom:14px">
          <div class="card-hdr"><span class="card-title">USB vs. Bluetooth Hardware Feature Matrix</span></div>
          <table>
            <tr><th>Feature</th><th>PS5 DualSense (USB)</th><th>PS5 DualSense (Bluetooth)</th><th>PS4 DualShock 4</th><th>Xbox Series / 360</th></tr>
            <tr><td>6-Axis Gyro &amp; Accel</td><td>Yes (Direct HID)</td><td>Yes (Direct HID 0x31)</td><td>Yes (SDL2)</td><td>No (Hardware lacks IMU)</td></tr>
            <tr><td>Capacitive Touchpad</td><td>Yes (2-Finger)</td><td>Yes (2-Finger)</td><td>Yes (2-Finger)</td><td>N/A</td></tr>
            <tr><td>Adaptive Triggers (L2/R2)</td><td>Yes (Atomic HID)</td><td>Yes (Atomic HID + CRC32)</td><td>N/A</td><td>N/A</td></tr>
            <tr><td>RGB, Player &amp; Mic LEDs</td><td>Yes</td><td>Yes</td><td>RGB Lightbar</td><td>N/A</td></tr>
            <tr><td>Built-in Speaker &amp; Mic</td><td><b>Yes (48kHz USB Audio)</b></td><td><b>Blocked by Windows BT</b></td><td>USB / Official Dongle</td><td>Headset Jack</td></tr>
            <tr><td>BDM Board &amp; MAC Serial</td><td>Yes (0x09 / 0x20)</td><td>Yes (0x09 / 0x20)</td><td>MAC via USB</td><td>VID:PID</td></tr>
          </table>
        </div>

        <div class="grid-2">
          <div class="card">
            <div class="card-hdr"><span class="card-title">Diagnostic Metrics Glossary</span></div>
            <ul style="line-height:1.75;color:var(--text-muted);padding-left:18px;margin:0">
              <li><b style="color:#fff">Resting Drift %:</b> Distance from center (0.00) when untouched. &lt;5% PASS, 5–10% WARN, &gt;10% FAIL (potentiometer wear or spring fatigue).</li>
              <li><b style="color:#fff">2D Circularity Error %:</b> Average outer-gate deviation from a perfect 1.00 circle. Genuine Sony OEM sticks typically score <b>7%–11%</b>; calibrated Hall/TMR sticks score <b>3%–7%</b>.</li>
              <li><b style="color:#fff">Mechanical Switch Chatter:</b> Unintended electrical contact bounce (&lt;5ms gap paired with &lt;18ms micro-pulse).</li>
              <li><b style="color:#fff">PS5 Special Buttons:</b> <b>B15 TouchClk</b> = pressing the touchpad down; <b>B16 MicMute</b> = small button directly underneath the PS logo.</li>
            </ul>
          </div>

          <div class="card">
            <div class="card-hdr"><span class="card-title">Keyboard Shortcuts &amp; Troubleshooting</span></div>
            <table>
              <tr><th>Key</th><th>Action</th></tr>
              <tr><td><b>1 – 7</b></td><td>Switch main navigation tabs</td></tr>
              <tr><td><b>A / G</b></td><td>Start Hands-Off Auto Self-Test / Guided Full Test</td></tr>
              <tr><td><b>Space</b></td><td>Run 3-second Hands-Off Drift &amp; Gyro Calibration</td></tr>
              <tr><td><b>V / M / R</b></td><td>Test Rumble / Toggle Touchpad Mouse / Reset Session</td></tr>
              <tr><td><b>Enter</b></td><td>Export Offline SVG HTML + JSON + TXT Report</td></tr>
            </table>
            <div style="margin-top:12px;display:flex;gap:10px;align-items:center">
              <button class="btn primary" onclick="exportDebugLog()">Export System Debug Log</button>
              <span style="font-size:11.5px;color:var(--text-muted)" id="debugLogStatus"></span>
            </div>
          </div>
        </div>
      </section>

    </main>
  </div>
</div>

<!-- FIRST-RUN DRIVER & ENVIRONMENT SETUP WIZARD MODAL -->
<div id="setupModal" class="modal-backdrop hidden">
  <div class="modal-card">
    <h2 style="margin:0 0 6px 0">Welcome to ControllerLab Setup</h2>
    <p style="color:var(--text-muted);margin:0 0 16px 0;font-size:13px">
      Diagnostics, PlayStation Adaptive Triggers, 6-Axis IMU, and Touchpad Mouse work immediately with <b>zero drivers</b>.
      To emulate a virtual Xbox 360 or DualShock 4 controller in games, check optional drivers below:
    </p>
    <div id="modalDriverList" style="margin-bottom:16px"></div>
    <div id="modalInstallMsg" style="font-size:12px;color:var(--accent);margin-bottom:12px"></div>
    <div style="display:flex;justify-content:flex-end;gap:10px">
      <button class="btn" onclick="refreshSystemInfo()">Re-check Status</button>
      <button class="btn primary" onclick="finishFirstRun()">Continue to ControllerLab</button>
    </div>
  </div>
</div>

<script src="app.js"></script>
</body>
</html>
'''

# =============================================================================
# 4. ui/app.js
# =============================================================================
FILES[UI / "app.js"] = r'''/* ControllerLab 60 FPS Frontend Engine */
let currentTab = 0;
let currentDs4Sub = 0;
let lastPadSignature = "";
let lastEditTs = 0;
let conflictDismissed = false;
let latestState = null;
let pollInFlight = false;

/* ---------- SVG CONTROLLER GENERATOR (LIVE MAP & VISUAL REMAPPER) ---------- */
const SVG_BUTTON_SPOTS = [
  { id: "L2", x: 95, y: 26, w: 52, h: 20, rx: 6, lbl: "L2" },
  { id: "R2", x: 313, y: 26, w: 52, h: 20, rx: 6, lbl: "R2" },
  { id: "L1", x: 90, y: 50, w: 62, h: 20, rx: 6, lbl: "L1" },
  { id: "R1", x: 308, y: 50, w: 62, h: 20, rx: 6, lbl: "R1" },
  { id: "D-Up", x: 103, y: 102, w: 24, h: 24, rx: 5, lbl: "U" },
  { id: "D-Down", x: 103, y: 150, w: 24, h: 24, rx: 5, lbl: "D" },
  { id: "D-Left", x: 79, y: 126, w: 24, h: 24, rx: 5, lbl: "L" },
  { id: "D-Right", x: 127, y: 126, w: 24, h: 24, rx: 5, lbl: "R" },
  { id: "Triangle", x: 332, y: 98, w: 28, h: 28, rx: 14, lbl: "△" },
  { id: "Circle", x: 360, y: 126, w: 28, h: 28, rx: 14, lbl: "○" },
  { id: "Cross", x: 332, y: 154, w: 28, h: 28, rx: 14, lbl: "✕" },
  { id: "Square", x: 304, y: 126, w: 28, h: 28, rx: 14, lbl: "□" },
  { id: "Share", x: 152, y: 84, w: 22, h: 16, rx: 5, lbl: "SH" },
  { id: "Options", x: 286, y: 84, w: 22, h: 16, rx: 5, lbl: "OP" },
  { id: "TouchClk", x: 180, y: 76, w: 100, h: 54, rx: 8, lbl: "TOUCH" },
  { id: "PS", x: 217, y: 170, w: 26, h: 20, rx: 8, lbl: "PS" },
  { id: "MicMute", x: 220, y: 196, w: 20, h: 12, rx: 4, lbl: "MIC" },
  { id: "L3", x: 155, y: 172, w: 40, h: 40, rx: 20, lbl: "L3" },
  { id: "R3", x: 265, y: 172, w: 40, h: 40, rx: 20, lbl: "R3" }
];

function buildControllerSVG(prefix, clickable) {
  let parts = [
    `<svg viewBox="0 0 460 255" width="100%" style="max-width:430px;height:auto">`,
    `<path d="M95,68 C58,72 34,115 28,178 C24,218 48,242 78,232 C104,222 122,198 148,198 L312,198 C338,198 356,222 382,232 C412,242 436,218 432,178 C426,115 402,72 365,68 Z" fill="#1e293b" stroke="#475569" stroke-width="2.5"/>`,
    `<rect id="${prefix}-ledbar" x="176" y="73" width="108" height="60" rx="10" fill="none" stroke="#38bdf8" stroke-width="2" opacity="0.7"/>`
  ];
  for (const b of SVG_BUTTON_SPOTS) {
    const cursor = clickable ? "cursor:pointer" : "";
    const clickAttr = clickable ? `onclick="selectRemapBtn('${b.id}')"` : "";
    parts.push(
      `<g ${clickAttr} style="${cursor}">`,
      `<rect id="${prefix}-btn-${b.id}" x="${b.x}" y="${b.y}" width="${b.w}" height="${b.h}" rx="${b.rx}" fill="#0f172a" stroke="#64748b" stroke-width="1.6"/>`,
      `<text x="${b.x + b.w / 2}" y="${b.y + b.h / 2 + 4}" text-anchor="middle" fill="#cbd5e1" font-size="10" font-weight="700">${b.lbl}</text>`,
      `</g>`
    );
  }
  if (!clickable) {
    parts.push(
      `<circle id="${prefix}-stick-l" cx="175" cy="192" r="10" fill="#38bdf8" opacity="0.85"/>`,
      `<circle id="${prefix}-stick-r" cx="285" cy="192" r="10" fill="#38bdf8" opacity="0.85"/>`,
      `<circle id="${prefix}-tp-f0" cx="230" cy="103" r="5" fill="#38bdf8" visibility="hidden"/>`,
      `<circle id="${prefix}-tp-f1" cx="230" cy="103" r="5" fill="#f472b6" visibility="hidden"/>`
    );
  }
  parts.push(`</svg>`);
  return parts.join("");
}

/* ---------- NAVIGATION & ACTIONS ---------- */
function switchTab(idx) {
  currentTab = idx;
  document.querySelectorAll(".nav-btn").forEach(b => b.classList.toggle("active", parseInt(b.dataset.tab) === idx));
  document.querySelectorAll(".tab-pane").forEach((p, i) => p.classList.toggle("active", i === idx));
  if (idx === 5) refreshSystemInfo();
}

function switchDs4Sub(idx) {
  currentDs4Sub = idx;
  document.querySelectorAll(".subtab-btn").forEach(b => b.classList.toggle("active", parseInt(b.dataset.sub) === idx));
  document.querySelectorAll(".ds4-sub").forEach((p, i) => p.classList.toggle("hidden", i !== idx));
}

async function apiAction(action, value = null) {
  if (!window.pywebview || !window.pywebview.api) return;
  lastEditTs = Date.now();
  try {
    await window.pywebview.api.run_action(action, value);
  } catch (e) { console.error(e); }
}

async function onSelectController(val) {
  if (!window.pywebview) return;
  lastPadSignature = "";
  await window.pywebview.api.select_controller(parseInt(val));
}

async function refreshControllers() {
  if (window.pywebview) await window.pywebview.api.refresh_controllers();
}

function onCustomColor(hex) {
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  apiAction("custom_rgb", [r, g, b]);
}

function updateDs4Field(field, val) {
  lastEditTs = Date.now();
  const payload = {};
  payload[field] = val;
  apiAction("ds4_update_profile", payload);
}

function createNewProfile() {
  const inp = document.getElementById("newProfName");
  const name = (inp.value || "").trim() || "Custom Profile";
  inp.value = "";
  apiAction("ds4_new_profile", name);
}

function selectRemapBtn(btnId) {
  apiAction("ds4_select_btn", btnId);
}

async function saveSetting(key, val) {
  lastEditTs = Date.now();
  if (!window.pywebview) return;
  const obj = {};
  obj[key] = val;
  await window.pywebview.api.update_settings(obj);
}

function applyUiScale(pct) {
  document.documentElement.style.zoom = (pct / 100).toString();
  saveSetting("ui_scale_pct", pct);
}

async function openReportsDir() {
  if (window.pywebview) await window.pywebview.api.open_reports_folder();
}

async function exportDebugLog() {
  if (!window.pywebview) return;
  const res = await window.pywebview.api.export_debug_log();
  document.getElementById("debugLogStatus").textContent = res.path ? `Saved: ${res.path}` : "Failed";
}

function dismissConflict() { conflictDismissed = true; document.getElementById("conflictBanner").classList.add("hidden"); }
function openSetupModal() { document.getElementById("setupModal").classList.remove("hidden"); refreshSystemInfo(); }

async function finishFirstRun() {
  document.getElementById("setupModal").classList.add("hidden");
  if (window.pywebview) await window.pywebview.api.complete_first_run();
}

async function triggerDriverInstall(key) {
  if (!window.pywebview) return;
  document.getElementById("modalInstallMsg").textContent = `Launching ${key} installer...`;
  const res = await window.pywebview.api.install_driver(key);
  document.getElementById("modalInstallMsg").textContent = res.message || "";
}

/* ---------- SYSTEM & DRIVER INFO ---------- */
async function refreshSystemInfo() {
  if (!window.pywebview || !window.pywebview.api) return;
  const info = await window.pywebview.api.get_system_info();
  if (!info) return;

  const spkSel = document.getElementById("setSpeakerDev");
  const spkOpts = ["Auto (Controller USB)", "System Default", ...(info.audio_outputs || [])];
  spkSel.innerHTML = spkOpts.map(o => `<option value="${escapeHtml(o)}">${escapeHtml(o)}</option>`).join("");
  spkSel.value = info.settings.preferred_speaker || "Auto (Controller USB)";

  const micSel = document.getElementById("setMicDev");
  const micOpts = ["Auto (Controller USB)", "System Default", ...(info.audio_inputs || [])];
  micSel.innerHTML = micOpts.map(o => `<option value="${escapeHtml(o)}">${escapeHtml(o)}</option>`).join("");
  micSel.value = info.settings.preferred_mic || "Auto (Controller USB)";

  const vigem = info.drivers.vigembus;
  const hh = info.drivers.hidhide;
  const wv2 = info.drivers.webview2;

  const cardsHtml = `
    <table>
      <tr><th>Component</th><th>Status</th><th>Action</th></tr>
      <tr>
        <td><b>ViGEmBus Virtual Gamepad Driver</b></td>
        <td><span class="pill ${vigem.installed ? 'pass' : 'warn'}">${escapeHtml(vigem.detail)}</span></td>
        <td><button class="btn sm primary" onclick="triggerDriverInstall('vigembus')">${vigem.installed ? 'Repair / Reinstall' : 'Install ViGEmBus (Admin)'}</button></td>
      </tr>
      <tr>
        <td><b>HidHide Double-Input Cloaking Driver</b></td>
        <td><span class="pill ${hh.installed ? 'pass' : ''}">${escapeHtml(hh.detail)}</span></td>
        <td><button class="btn sm" onclick="triggerDriverInstall('hidhide')">${hh.installed ? 'Reinstall HidHide' : 'Install HidHide (Optional)'}</button></td>
      </tr>
      <tr>
        <td><b>Microsoft Edge WebView2 UI Runtime</b></td>
        <td><span class="pill pass">${escapeHtml(wv2.detail)}</span></td>
        <td><span style="color:var(--text-muted);font-size:11.5px">Active</span></td>
      </tr>
    </table>`;
  document.getElementById("driverCardsContainer").innerHTML = cardsHtml;
  document.getElementById("modalDriverList").innerHTML = cardsHtml;

  if (!info.settings.first_run_completed && !vigem.installed) {
    document.getElementById("setupModal").classList.remove("hidden");
  }
}

/* ---------- HELPERS ---------- */
function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function canSyncInputs() {
  const tag = document.activeElement ? document.activeElement.tagName : "";
  if (tag === "INPUT" || tag === "SELECT") return false;
  return (Date.now() - lastEditTs) > 350;
}

function setupHiDPICanvas(canvas) {
  const dpr = window.devicePixelRatio || 1;
  const logicalW = parseInt(canvas.getAttribute("data-lw") || canvas.width);
  const logicalH = parseInt(canvas.getAttribute("data-lh") || canvas.height);
  if (!canvas.hasAttribute("data-lw")) {
    canvas.setAttribute("data-lw", logicalW);
    canvas.setAttribute("data-lh", logicalH);
    canvas.style.width = logicalW + "px";
    canvas.style.height = logicalH + "px";
  }
  if (canvas.width !== Math.round(logicalW * dpr) || canvas.height !== Math.round(logicalH * dpr)) {
    canvas.width = Math.round(logicalW * dpr);
    canvas.height = Math.round(logicalH * dpr);
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { ctx, w: logicalW, h: logicalH };
}

/* ---------- STATIC DOM BUILDERS ON CONTROLLER CHANGE ---------- */
function rebuildControllerDOM(snap) {
  const s = snap.session;
  const c = snap.constants;

  // Axes rows
  document.getElementById("axesContainer").innerHTML = s.axes.map(a => `
    <div class="axis-row">
      <div><b>#${a.index} ${escapeHtml(a.label)}</b></div>
      <div id="ax-val-${a.index}" style="font-family:Consolas,monospace">+0.000</div>
      <div class="bar-track">
        <div class="bar-fill" id="ax-fill-${a.index}"></div>
        <div class="bar-needle" id="ax-ndl-${a.index}"></div>
      </div>
      <div id="ax-drf-${a.index}" style="font-size:11px;color:var(--text-muted)">Drf: 0.0%</div>
      <div><span class="pill" id="ax-st-${a.index}">PASS</span></div>
    </div>
  `).join("");

  // Bit-depth rows
  document.getElementById("bitDepthContainer").innerHTML = s.axes.map(a => `
    <div class="axis-row" style="grid-template-columns:90px 140px 1fr 140px">
      <div><b>#${a.index} ${escapeHtml(a.label)}</b></div>
      <div id="bd-steps-${a.index}">0 steps</div>
      <div class="bar-track"><div class="bar-fill" id="bd-bar-${a.index}" style="left:0;width:0%"></div></div>
      <div id="bd-bits-${a.index}" style="text-align:right;font-family:Consolas,monospace">0.00-bit</div>
    </div>
  `).join("");

  // Buttons grid
  document.getElementById("buttonsGrid").innerHTML = s.buttons.map(b => `
    <div class="pad-cell" id="bcell-${b.index}">
      <div class="b-name">${escapeHtml(b.display)}</div>
      <div class="b-meta" id="bmeta-${b.index}">Hits: 0 &bull; Clean</div>
    </div>
  `).join("");

  // PS5 Trigger preset buttons
  document.getElementById("l2PresetBtns").innerHTML = c.ds5_triggers.map(m =>
    `<button class="btn sm" id="l2p-${m}" onclick="apiAction('ps5_l2','${m}')">${m}</button>`
  ).join("");
  document.getElementById("r2PresetBtns").innerHTML = c.ds5_triggers.map(m =>
    `<button class="btn sm" id="r2p-${m}" onclick="apiAction('ps5_r2','${m}')">${m}</button>`
  ).join("");

  // DS4Windows static selects
  const curveHtml = c.curves.map(x => `<option value="${x}">${x}</option>`).join("");
  document.getElementById("lsCurveSelect").innerHTML = curveHtml;
  document.getElementById("rsCurveSelect").innerHTML = curveHtml;
  document.getElementById("ds4GyroMode").innerHTML = c.gyro_modes.map(x => `<option value="${x}">${x}</option>`).join("");
  document.getElementById("ds4TouchMode").innerHTML = c.touch_modes.map(x => `<option value="${x}">${x}</option>`).join("");
  document.getElementById("ds4LedMode").innerHTML = c.lightbar_modes.map(x => `<option value="${x}">${x}</option>`).join("");

  // Remap target buttons
  document.getElementById("remapTargetsGrid").innerHTML = c.remap_targets.map(t =>
    `<button class="btn sm" data-target="${escapeHtml(t)}" onclick="apiAction('ds4_set_remap', '${escapeHtml(t)}')">${escapeHtml(t)}</button>`
  ).join("");
}

/* ---------- 60 FPS RENDERERS ---------- */
function renderLiveSVG(s) {
  const pressedSet = new Set();
  const alias = {
    "A": "Cross", "B": "Circle", "X": "Square", "Y": "Triangle",
    "LB": "L1", "RB": "R1", "Back": "Share", "Create": "Share",
    "Start": "Options", "Guide": "PS", "LS": "L3", "RS": "R3"
  };
  for (const b of s.buttons) {
    if (b.pressed && b.label) pressedSet.add(alias[b.label] || b.label);
  }
  for (const h of s.hats) {
    if (h.hy === 1) pressedSet.add("D-Up");
    if (h.hy === -1) pressedSet.add("D-Down");
    if (h.hx === -1) pressedSet.add("D-Left");
    if (h.hx === 1) pressedSet.add("D-Right");
  }
  if (s.axes.length > 4 && s.axes[4].current > -0.4) pressedSet.add("L2");
  if (s.axes.length > 5 && s.axes[5].current > -0.4) pressedSet.add("R2");

  for (const spot of SVG_BUTTON_SPOTS) {
    const el = document.getElementById(`live-btn-${spot.id}`);
    if (el) {
      const act = pressedSet.has(spot.id);
      el.setAttribute("fill", act ? "#2563eb" : "#0f172a");
      el.setAttribute("stroke", act ? "#7dd3fc" : "#64748b");
    }
  }
  const rgb = s.ps5.custom_rgb || [0, 80, 255];
  const led = document.getElementById("live-ledbar");
  if (led) led.setAttribute("stroke", `rgb(${rgb[0]},${rgb[1]},${rgb[2]})`);

  if (s.sticks.length >= 1) {
    const sl = document.getElementById("live-stick-l");
    if (sl) {
      sl.setAttribute("cx", (175 + s.sticks[0].x * 14).toFixed(1));
      sl.setAttribute("cy", (192 + s.sticks[0].y * 14).toFixed(1));
    }
  }
  if (s.sticks.length >= 2) {
    const sr = document.getElementById("live-stick-r");
    if (sr) {
      sr.setAttribute("cx", (285 + s.sticks[1].x * 14).toFixed(1));
      sr.setAttribute("cy", (192 + s.sticks[1].y * 14).toFixed(1));
    }
  }

  for (let fid = 0; fid < 2; fid++) {
    const dot = document.getElementById(`live-tp-f${fid}`);
    const f = s.touchpad.fingers.find(x => x.id === fid);
    if (dot) {
      if (f) {
        dot.setAttribute("visibility", "visible");
        dot.setAttribute("cx", (184 + f.x * 92).toFixed(1));
        dot.setAttribute("cy", (80 + f.y * 46).toFixed(1));
      } else {
        dot.setAttribute("visibility", "hidden");
      }
    }
  }
}

function drawStickCanvas(canvasId, stick, badgeId, coordId) {
  const canvas = document.getElementById(canvasId);
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);
  const cx = w / 2, cy = h / 2, rUnit = 78;

  ctx.strokeStyle = "#1e293b";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(12, cy); ctx.lineTo(w - 12, cy);
  ctx.moveTo(cx, 12); ctx.lineTo(cx, h - 12);
  ctx.stroke();

  ctx.setLineDash([4, 4]);
  ctx.strokeStyle = "#475569";
  ctx.beginPath(); ctx.arc(cx, cy, rUnit, 0, Math.PI * 2); ctx.stroke();
  ctx.setLineDash([]);

  if (!stick) return;

  // Outer gate polygon
  const pts = [];
  stick.bins.forEach((val, idx) => {
    if (val > 0) {
      const rad = (idx * 10) * Math.PI / 180;
      const rr = Math.min(1.25, val) * rUnit;
      pts.push([cx + Math.cos(rad) * rr, cy + Math.sin(rad) * rr]);
    }
  });
  if (pts.length >= 3) {
    ctx.fillStyle = "rgba(56, 189, 248, 0.22)";
    ctx.strokeStyle = "#38bdf8";
    ctx.lineWidth = 1.8;
    ctx.beginPath();
    pts.forEach(([px, py], i) => i === 0 ? ctx.moveTo(px, py) : ctx.lineTo(px, py));
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
  }

  // Trace dots
  ctx.fillStyle = "rgba(56, 189, 248, 0.65)";
  for (const [tx, ty] of stick.trace) {
    ctx.fillRect(cx + tx * rUnit - 1, cy + ty * rUnit - 1, 2, 2);
  }

  // Live position
  const lx = cx + stick.x * rUnit, ly = cy + stick.y * rUnit;
  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(lx, ly, 5.5, 0, Math.PI * 2); ctx.fill();

  const bEl = document.getElementById(badgeId);
  if (bEl) {
    bEl.textContent = stick.err_pct !== null ? `Err: ${stick.err_pct.toFixed(1)}%` : `${stick.sectors}/36`;
    bEl.className = "pill " + (stick.err_pct !== null ? (stick.err_pct < 12 ? "pass" : "warn") : "");
  }
  const cEl = document.getElementById(coordId);
  if (cEl) cEl.textContent = `X: ${stick.x >= 0 ? '+' : ''}${stick.x.toFixed(3)} • Y: ${stick.y >= 0 ? '+' : ''}${stick.y.toFixed(3)}`;
}

function drawTouchpadCanvas(tp) {
  const canvas = document.getElementById("touchpadCanvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const w = canvas.width, h = canvas.height;
  ctx.clearRect(0, 0, w, h);

  const hw = w / 2, hh = h / 2;
  const quads = [["TL", 0, 0], ["TR", hw, 0], ["BL", 0, hh], ["BR", hw, hh]];
  for (const [q, qx, qy] of quads) {
    const hit = tp.quadrants.includes(q);
    ctx.fillStyle = hit ? "rgba(22, 163, 74, 0.25)" : "#0f172a";
    ctx.fillRect(qx + 2, qy + 2, hw - 4, hh - 4);
    ctx.fillStyle = "#64748b";
    ctx.font = "11px Segoe UI";
    ctx.fillText(q, qx + 10, qy + 18);
  }

  for (const [tx, ty, fid] of tp.trail) {
    ctx.fillStyle = fid === 0 ? "#38bdf8" : "#f472b6";
    ctx.beginPath(); ctx.arc(tx * (w - 12) + 6, ty * (h - 12) + 6, 2.2, 0, Math.PI * 2); ctx.fill();
  }
  for (const f of tp.fingers) {
    ctx.fillStyle = f.id === 0 ? "#38bdf8" : "#f472b6";
    ctx.beginPath(); ctx.arc(f.x * (w - 12) + 6, f.y * (h - 12) + 6, 7.5, 0, Math.PI * 2); ctx.fill();
  }

  document.getElementById("tpBadge").textContent = `${tp.quadrants.length}/4 Corners • ${tp.max_fingers}F`;
  document.getElementById("tpBadge").className = "pill " + (tp.quadrants.length === 4 ? "pass" : "");
  document.getElementById("tpMetaText").textContent =
    `Span: ${tp.span_x}% × ${tp.span_y}% • Touch Downs: ${tp.downs} • Motion Packets: ${tp.moves}`;
}

function drawHorizonCanvas(m) {
  const canvas = document.getElementById("horizonCanvas");
  if (!canvas) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);
  const cx = w / 2, cy = h / 2, r = 82;

  ctx.save();
  ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.clip();
  ctx.translate(cx, cy);
  ctx.rotate((m.roll * Math.PI) / 180);
  const py = Math.max(-r, Math.min(r, m.pitch * 1.4));

  ctx.fillStyle = "#0c4a6e";
  ctx.fillRect(-r * 2, -r * 2, r * 4, r * 2 + py);
  ctx.fillStyle = "#1e293b";
  ctx.fillRect(-r * 2, py, r * 4, r * 2);

  ctx.strokeStyle = "#38bdf8";
  ctx.lineWidth = 2.5;
  ctx.beginPath(); ctx.moveTo(-r, py); ctx.lineTo(r, py); ctx.stroke();
  ctx.restore();

  ctx.strokeStyle = "#475569";
  ctx.lineWidth = 2;
  ctx.beginPath(); ctx.arc(cx, cy, r, 0, Math.PI * 2); ctx.stroke();
  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(cx, cy, 4, 0, Math.PI * 2); ctx.fill();
}

function drawPollingCanvas(intervals) {
  const canvas = document.getElementById("pollingCanvas");
  if (!canvas) return;
  const ctx = canvas.getContext("2d");
  const w = canvas.width, h = canvas.height;
  ctx.clearRect(0, 0, w, h);
  if (!intervals || intervals.length < 3) {
    ctx.fillStyle = "#64748b";
    ctx.font = "12px Segoe UI";
    ctx.fillText("Waiting for HID/stick interval packets...", 18, h / 2);
    return;
  }
  const maxV = Math.max(10, Math.min(30, Math.max(...intervals)));
  const bw = Math.max(2, (w - 16) / intervals.length);
  intervals.forEach((dt, i) => {
    const bh = Math.min(h - 16, (dt / maxV) * (h - 18));
    ctx.fillStyle = dt > 12 ? "#ef4444" : (dt > 6.5 ? "#f59e0b" : "#38bdf8");
    ctx.fillRect(8 + i * bw, h - 8 - bh, Math.max(1.5, bw - 0.8), bh);
  });
}

function drawCurveCanvas(canvasId, pts, dz, maxZ, rawX, rawY, outX, outY) {
  const canvas = document.getElementById(canvasId);
  if (!canvas || !pts) return;
  const { ctx, w, h } = setupHiDPICanvas(canvas);
  ctx.clearRect(0, 0, w, h);
  const pad = 22, gw = w - pad * 2, gh = h - pad * 2;

  // Deadzone shaded band
  ctx.fillStyle = "rgba(239, 68, 68, 0.16)";
  ctx.fillRect(pad, pad, gw * dz, gh);

  // Linear reference
  ctx.setLineDash([4, 4]);
  ctx.strokeStyle = "#334155";
  ctx.beginPath(); ctx.moveTo(pad, pad + gh); ctx.lineTo(pad + gw, pad); ctx.stroke();
  ctx.setLineDash([]);

  // Shaped response curve
  ctx.strokeStyle = "#38bdf8";
  ctx.lineWidth = 2.4;
  ctx.beginPath();
  pts.forEach(([x, y], i) => {
    const px = pad + x * gw, py = pad + gh - y * gh;
    i === 0 ? ctx.moveTo(px, py) : ctx.lineTo(px, py);
  });
  ctx.stroke();

  // Live input -> output dot
  const inR = Math.min(1, Math.hypot(rawX, rawY));
  const outR = Math.min(1, Math.hypot(outX, outY));
  ctx.fillStyle = "#facc15";
  ctx.beginPath(); ctx.arc(pad + inR * gw, pad + gh - outR * gh, 5, 0, Math.PI * 2); ctx.fill();
}

/* ---------- MAIN STATE UPDATE LOOP ---------- */
function renderState(snap) {
  latestState = snap;

  // Sidebar footer
  document.getElementById("sbHid").textContent = snap.system.has_hidapi ? "Active" : "Missing";
  document.getElementById("sbVigem").textContent = snap.system.has_vgamepad ? "Loaded" : "Zero-Driver";
  document.getElementById("sbHidHide").textContent = snap.system.hidhide_available ? "Ready" : "Optional";

  // Conflict banner
  if (snap.system.conflicts && snap.system.conflicts.length > 0 && !conflictDismissed) {
    document.getElementById("conflictBanner").classList.remove("hidden");
    document.getElementById("conflictText").textContent =
      `Conflicting software running (${snap.system.conflicts.join(", ")}). Close them if Adaptive Triggers or Rumble are blocked.`;
  } else {
    document.getElementById("conflictBanner").classList.add("hidden");
  }

  // Controller dropdown
  const padSel = document.getElementById("padSelect");
  const listSig = (snap.controller_list || []).join("|");
  if (padSel.getAttribute("data-sig") !== listSig && canSyncInputs()) {
    padSel.setAttribute("data-sig", listSig);
    padSel.innerHTML = snap.controller_count > 0
      ? snap.controller_list.map((nm, i) => `<option value="${i}">${escapeHtml(nm)}</option>`).join("")
      : `<option value="0">Waiting for controller...</option>`;
    padSel.value = String(snap.active_idx);
  }

  if (!snap.connected || !snap.session) {
    document.getElementById("emptyState").classList.remove("hidden");
    document.getElementById("connectedViews").classList.add("hidden");
    return;
  }

  document.getElementById("emptyState").classList.add("hidden");
  document.getElementById("connectedViews").classList.remove("hidden");

  const s = snap.session;
  const sig = `${s.guid}_${s.axes.length}_${s.buttons.length}`;
  if (sig !== lastPadSignature) {
    lastPadSignature = sig;
    rebuildControllerDOM(snap);
  }

  // Top badges
  document.getElementById("badgeBus").textContent = `${s.family} • ${s.bus}`;
  document.getElementById("badgeBoard").textContent = s.board_revision !== "N/A" ? s.board_revision : s.vid_pid;
  document.getElementById("badgePower").textContent = `Bat: ${s.power}`;
  const hzVal = s.polling.avg_hz > 0 ? `${s.polling.avg_hz.toFixed(0)} Hz` : (s.polling.peak_hz > 0 ? `${s.polling.peak_hz.toFixed(0)} Hz` : "Idle");
  document.getElementById("badgePoll").textContent = `Poll: ${hzVal}`;
  const rBadge = document.getElementById("badgeRumble");
  rBadge.textContent = `Rumble: ${s.rumble_short}`;
  rBadge.className = "pill " + (s.rumble_code === "SUPPORTED_FELT" ? "pass" : (s.rumble_code === "NO_RESPONSE" ? "fail" : ""));

  // Dynamic Status Banner (Auto-Test / Rumble Confirm / Calibration / Report Toast)
  const sb = document.getElementById("statusBanner");
  const bTitle = document.getElementById("bannerTitle");
  const bSub = document.getElementById("bannerSub");
  const bAct = document.getElementById("bannerActions");

  if (s.auto.active) {
    sb.className = "banner auto";
    bTitle.textContent = `${s.auto.mode} [${s.auto.step_num}/${s.auto.total_steps}] — ${s.auto.stage_title}`;
    bSub.textContent = s.auto.prompt;
    let btns = `<button class="btn sm danger" onclick="apiAction('stop_auto')">Stop (Esc)</button>`;
    if (s.auto.stage_id === "RUMBLE_CONFIRM") {
      btns = `<button class="btn sm success" onclick="apiAction('rumble_yes')">YES Felt It</button>
              <button class="btn sm warn" onclick="apiAction('rumble_no')">NO Vibe</button>
              <button class="btn sm primary" onclick="apiAction('rumble')">Pulse Again</button>` + btns;
    } else if (!["IDLE_CHECK", "CALIB_DRIFT", "LED_CYCLE", "RUMBLE_SWEEP"].includes(s.auto.stage_id)) {
      btns = `<button class="btn sm" onclick="apiAction('skip_auto')">Skip</button>
              <button class="btn sm danger" onclick="apiAction('fail_auto')">Mark Broken</button>` + btns;
    }
    if (bAct.getAttribute("data-stage") !== s.auto.stage_id) {
      bAct.setAttribute("data-stage", s.auto.stage_id);
      bAct.innerHTML = btns;
    }
  } else if (s.rumble_code === "AWAITING_CONFIRM") {
    sb.className = "banner warn";
    bTitle.textContent = "Physical Rumble Confirmation";
    bSub.textContent = "Did the controller vibrate? Click YES or NO (or press Cross / Circle on controller).";
    if (bAct.getAttribute("data-stage") !== "MANUAL_RUMBLE") {
      bAct.setAttribute("data-stage", "MANUAL_RUMBLE");
      bAct.innerHTML = `<button class="btn sm success" onclick="apiAction('rumble_yes')">YES Felt It</button>
                        <button class="btn sm danger" onclick="apiAction('rumble_no')">NO Vibe</button>
                        <button class="btn sm primary" onclick="apiAction('rumble')">Pulse Again</button>`;
    }
  } else if (s.calibrating) {
    sb.className = "banner warn";
    bTitle.textContent = `HANDS OFF CONTROLLER! Calibrating... (${s.calib_remaining}s)`;
    bSub.textContent = "Measuring resting stick drift, trigger bleed, and 6-axis gyroscope noise floor.";
    bAct.setAttribute("data-stage", "CALIB");
    bAct.innerHTML = "";
  } else {
    sb.classList.add("hidden");
  }

  // Render active tab only for maximum 60 FPS performance
  if (currentTab === 0) {
    document.getElementById("diagDeadzoneRec").textContent = `Rec Deadzone: ${s.recommended_deadzone_pct}%`;
    renderLiveSVG(s);
    drawStickCanvas("lsCircCanvas", s.sticks[0], "lsCircBadge", "lsCoordText");
    drawStickCanvas("rsCircCanvas", s.sticks[1], "rsCircBadge", "rsCoordText");
    drawTouchpadCanvas(s.touchpad);

    for (const a of s.axes) {
      const vEl = document.getElementById(`ax-val-${a.index}`);
      const fEl = document.getElementById(`ax-fill-${a.index}`);
      const nEl = document.getElementById(`ax-ndl-${a.index}`);
      const dEl = document.getElementById(`ax-drf-${a.index}`);
      const sEl = document.getElementById(`ax-st-${a.index}`);
      if (!vEl) continue;
      vEl.textContent = (a.current >= 0 ? "+" : "") + a.current.toFixed(3);
      const x1 = ((a.min_val + 1) / 2) * 100;
      const x2 = ((a.max_val + 1) / 2) * 100;
      fEl.style.left = `${x1}%`;
      fEl.style.width = `${Math.max(1, x2 - x1)}%`;
      fEl.className = "bar-fill" + (a.full_hit ? " full" : "");
      nEl.style.left = `${((a.current + 1) / 2) * 100}%`;
      dEl.textContent = `Drf: ${a.drift_pct.toFixed(1)}%`;
      sEl.textContent = a.status;
      sEl.className = "pill " + a.status.toLowerCase();
    }

    const testedCnt = s.buttons.filter(b => b.count > 0).length;
    document.getElementById("btnCardTitle").textContent =
      `Digital Buttons & Mechanical Switch Chatter (${testedCnt}/${s.buttons.length} Tested)`;

    for (const b of s.buttons) {
      const cell = document.getElementById(`bcell-${b.index}`);
      const meta = document.getElementById(`bmeta-${b.index}`);
      if (!cell) continue;
      let cls = "pad-cell";
      if (b.pressed) cls += " pressed";
      else if (b.stuck || b.dead || b.chatter >= 2) cls += " fail";
      else if (b.chatter === 1) cls += " warn";
      else if (b.count > 0) cls += " tested";
      cell.className = cls;
      meta.textContent = `Hits: ${b.count} • ` + (b.chatter > 0 ? `Chat:${b.chatter} (${b.fastest_gap})` : b.fastest_gap);
    }
  } else if (currentTab === 1) {
    const m = s.motion;
    document.getElementById("imuSourceBadge").textContent = m.source;
    drawHorizonCanvas(m);
    document.getElementById("imuStatsList").innerHTML = `
      <div><b>Gyro (rad/s):</b> X=${m.gx} &nbsp; Y=${m.gy} &nbsp; Z=${m.gz}</div>
      <div><b>Accel (m/s²):</b> X=${m.ax} &nbsp; Y=${m.ay} &nbsp; Z=${m.az}</div>
      <div><b>Attitude:</b> Pitch=${m.pitch}° &nbsp;|&nbsp; Roll=${m.roll}°</div>
      <div><b>Rest Drift:</b> ${m.drift_dps} deg/s &nbsp;|&nbsp; <b>Peak:</b> ${m.peak_dps} deg/s</div>
      <div><b>Sensor Grade:</b> <span class="pill ${m.status.toLowerCase()}">${m.status}</span></div>`;

    const p = s.polling;
    document.getElementById("pollHzBig").textContent = `${p.avg_hz || p.peak_hz} Hz`;
    document.getElementById("kpiAvgHz").textContent = `${p.avg_hz} Hz`;
    document.getElementById("kpiPeakHz").textContent = `${p.peak_hz} Hz`;
    document.getElementById("kpiJitter").textContent = `${p.mean_ms} / ±${p.jitter_ms} ms`;
    document.getElementById("kpiOutliers").textContent = String(p.outliers);
    drawPollingCanvas(p.intervals);

    for (const a of s.axes) {
      const st = document.getElementById(`bd-steps-${a.index}`);
      const br = document.getElementById(`bd-bar-${a.index}`);
      const bt = document.getElementById(`bd-bits-${a.index}`);
      if (!st) continue;
      st.textContent = `${a.unique_steps} unique steps`;
      br.style.width = `${Math.min(100, (a.bits / 11) * 100)}%`;
      bt.textContent = `${a.bits.toFixed(2)}-bit (${a.span_pct.toFixed(0)}%)`;
    }
  } else if (currentTab === 2) {
    document.getElementById("ps5TrigStatus").textContent = s.ps5.trigger_status;
    snap.constants.ds5_triggers.forEach(m => {
      const lb = document.getElementById(`l2p-${m}`);
      const rb = document.getElementById(`r2p-${m}`);
      if (lb) lb.classList.toggle("active-choice", s.ps5.l2_effect === m);
      if (rb) rb.classList.toggle("active-choice", s.ps5.r2_effect === m);
    });
    const l2p = s.axes.length > 4 ? Math.round(((s.axes[4].current + 1) / 2) * 100) : 0;
    const r2p = s.axes.length > 5 ? Math.round(((s.axes[5].current + 1) / 2) * 100) : 0;
    document.getElementById("ps5L2Bar").style.width = `${l2p}%`;
    document.getElementById("ps5L2Pct").textContent = `${l2p}%`;
    document.getElementById("ps5R2Bar").style.width = `${r2p}%`;
    document.getElementById("ps5R2Pct").textContent = `${r2p}%`;

    const mb = document.getElementById("hwMicBtnBadge");
    mb.textContent = s.ps5.hw_mic_muted ? "HW MicMute: PRESSED" : "HW MicMute: Released";
    mb.className = "pill " + (s.ps5.hw_mic_muted ? "warn" : "");

    const ab = document.getElementById("authBadge");
    ab.textContent = s.auth_status;
    ab.className = "pill " + s.auth_status.toLowerCase();
    document.getElementById("inspectorTable").innerHTML = `
      <tr><td><b>Verdict</b></td><td>${escapeHtml(s.auth_verdict)}</td></tr>
      <tr><td><b>Board Revision</b></td><td>${escapeHtml(s.board_revision)} &nbsp;(${escapeHtml(s.bus)})</td></tr>
      <tr><td><b>VID : PID</b></td><td>${escapeHtml(s.vid_pid)}</td></tr>
      <tr><td><b>Firmware</b></td><td>${escapeHtml(s.firmware)} ${s.fw_build_date ? '(' + escapeHtml(s.fw_build_date) + ')' : ''}</td></tr>
      <tr><td><b>Serial / MAC</b></td><td>${escapeHtml(s.serial)}</td></tr>
      <tr><td><b>SDL2 GUID</b></td><td style="font-family:Consolas,monospace;font-size:11.5px">${escapeHtml(s.guid)}</td></tr>`;

    const au = snap.audio;
    document.getElementById("audioBusNotice").textContent = s.bus === "BT" ? "Bluetooth (USB Needed for Pad Audio)" : "USB Audio Ready";
    document.getElementById("speakerStatusText").textContent = au.speaker_status;
    const mBtn = document.getElementById("micToggleBtn");
    mBtn.textContent = au.mic_running ? "Stop Mic Meter" : "Start Live Mic Meter";
    mBtn.className = "btn " + (au.mic_running ? "danger" : "success");
    document.getElementById("micStatusText").textContent = `${au.mic_device} ${au.mic_format ? '(' + au.mic_format + ')' : ''}`;
    document.getElementById("micLevelBar").style.width = `${Math.round(au.mic_level * 100)}%`;
  } else if (currentTab === 3) {
    const tm = document.getElementById("btnTouchMouse");
    tm.textContent = s.tools.touch_mouse ? "Enabled (M)" : "Disabled (M)";
    tm.className = "btn sm " + (s.tools.touch_mouse ? "success" : "");
    document.getElementById("valTouchSens").textContent = `${s.tools.touch_sens.toFixed(1)}x`;
    if (canSyncInputs()) document.getElementById("rngTouchSens").value = s.tools.touch_sens;

    const th = document.getElementById("btnTrigHaptics");
    th.textContent = s.tools.trigger_haptics ? "Enabled" : "Disabled";
    th.className = "btn sm " + (s.tools.trigger_haptics ? "success" : "");
    document.getElementById("hapModeBalanced").classList.toggle("active-choice", s.tools.haptics_mode === "Balanced");
    document.getElementById("hapModeSplit").classList.toggle("active-choice", s.tools.haptics_mode === "Split");

    const hist = snap.qc_history || [];
    document.getElementById("qcHistoryWrap").innerHTML = hist.length === 0
      ? `<p style="color:var(--text-muted)">No QC runs saved for this controller yet. Click <b>Export Report</b> to record Baseline #1.</p>`
      : `<table><tr><th>Timestamp</th><th>Mode</th><th>Verdict</th><th>Max Drift</th><th>Rec DZ</th><th>L-Circ</th><th>R-Circ</th><th>Avg Hz</th><th>Buttons</th></tr>` +
        hist.slice().reverse().map(h => `<tr>
          <td>${escapeHtml(h.timestamp)}</td><td>${escapeHtml(h.mode)}</td>
          <td><span class="pill ${String(h.verdict).toLowerCase()}">${escapeHtml(h.verdict)}</span></td>
          <td>${Number(h.max_drift_pct).toFixed(2)}%</td><td>${h.deadzone_pct}%</td>
          <td>${h.left_circ_err != null ? h.left_circ_err + '%' : 'N/A'}</td>
          <td>${h.right_circ_err != null ? h.right_circ_err + '%' : 'N/A'}</td>
          <td>${h.avg_hz} Hz</td><td>${escapeHtml(h.buttons)}</td></tr>`).join("") + `</table>`;
  } else if (currentTab === 4) {
    const d = s.ds4;
    const p = d.profile;

    const runB = document.getElementById("ds4RunBadge");
    runB.textContent = d.output_type;
    runB.className = "pill " + (d.active ? "pass" : "");
    const stBtn = document.getElementById("ds4StartBtn");
    stBtn.textContent = d.active ? "Stop DS4Windows Service" : "Start DS4Windows Service";
    stBtn.className = "btn " + (d.active ? "danger" : "success");

    document.getElementById("ds4OutX360").classList.toggle("active-choice", p.output_mode === "Xbox 360");
    document.getElementById("ds4OutDS4").classList.toggle("active-choice", p.output_mode === "DualShock 4");
    document.getElementById("ds4DriverInfo").innerHTML =
      `<b>ViGEmBus Status:</b> ${escapeHtml(d.driver_status)}<br><b>HidHide Cloaking:</b> ${escapeHtml(snap.system.hidhide_status)}<br><b>DSX Coexistence:</b> Atomic DualSense Compositor Active (Zero Trigger/LED Collisions)`;
    document.getElementById("ds4StatusMsg").textContent = d.status_msg;

    if (canSyncInputs()) {
      const pSel = document.getElementById("ds4ProfileSelect");
      pSel.innerHTML = d.profile_names.map((nm, i) => `<option value="${i}">${escapeHtml(nm)}</option>`).join("");
      pSel.value = String(d.prof_idx);

      document.getElementById("lsCurveSelect").value = p.ls_curve;
      document.getElementById("rsCurveSelect").value = p.rs_curve;
      document.getElementById("rngLsDz").value = p.ls_deadzone;
      document.getElementById("rngLsAdz").value = p.ls_anti_deadzone;
      document.getElementById("rngLsMax").value = p.ls_max_zone;
      document.getElementById("rngLsSens").value = p.ls_sensitivity;
      document.getElementById("rngRsDz").value = p.rs_deadzone;
      document.getElementById("rngRsAdz").value = p.rs_anti_deadzone;
      document.getElementById("rngRsMax").value = p.rs_max_zone;
      document.getElementById("rngRsSens").value = p.rs_sensitivity;
      document.getElementById("rngL2Dz").value = p.l2_deadzone;
      document.getElementById("rngR2Dz").value = p.r2_deadzone;
      document.getElementById("rngTrigSens").value = p.trigger_sensitivity;

      document.getElementById("ds4GyroMode").value = p.gyro_mode;
      document.getElementById("rngGyroSens").value = p.gyro_sensitivity;
      document.getElementById("chkGyroInv").checked = p.gyro_invert_y;
      document.getElementById("ds4TouchMode").value = p.touchpad_mode;
      document.getElementById("rngDs4TpSens").value = p.touchpad_sens;
      document.getElementById("ds4LedMode").value = p.lightbar_mode;
      document.getElementById("rngRumbleBoost").value = p.rumble_boost;
      document.getElementById("chkShiftMedia").checked = p.shift_share_media;
      document.getElementById("ds4IdleMin").value = String(p.idle_disconnect_min);
    }

    document.getElementById("valLsDz").textContent = `${Math.round(p.ls_deadzone * 100)}%`;
    document.getElementById("valLsAdz").textContent = `${Math.round(p.ls_anti_deadzone * 100)}%`;
    document.getElementById("valLsMax").textContent = `${Math.round(p.ls_max_zone * 100)}%`;
    document.getElementById("valLsSens").textContent = `${p.ls_sensitivity.toFixed(2)}x`;
    document.getElementById("valRsDz").textContent = `${Math.round(p.rs_deadzone * 100)}%`;
    document.getElementById("valRsAdz").textContent = `${Math.round(p.rs_anti_deadzone * 100)}%`;
    document.getElementById("valRsMax").textContent = `${Math.round(p.rs_max_zone * 100)}%`;
    document.getElementById("valRsSens").textContent = `${p.rs_sensitivity.toFixed(2)}x`;
    document.getElementById("valL2Dz").textContent = `${Math.round(p.l2_deadzone * 100)}%`;
    document.getElementById("valR2Dz").textContent = `${Math.round(p.r2_deadzone * 100)}%`;
    document.getElementById("valTrigSens").textContent = `${p.trigger_sensitivity.toFixed(2)}x`;
    document.getElementById("valGyroSens").textContent = `${p.gyro_sensitivity.toFixed(1)}x`;
    document.getElementById("valDs4TpSens").textContent = `${p.touchpad_sens.toFixed(1)}x`;
    document.getElementById("valRumbleBoost").textContent = `${Math.round(p.rumble_boost * 100)}%`;

    document.getElementById("ds4OutLS").textContent = `${d.out_ls[0].toFixed(2)}, ${d.out_ls[1].toFixed(2)}`;
    document.getElementById("ds4OutRS").textContent = `${d.out_rs[0].toFixed(2)}, ${d.out_rs[1].toFixed(2)}`;
    document.getElementById("ds4OutL2").textContent = `${(d.out_l2 * 100).toFixed(1)}%`;
    document.getElementById("ds4OutR2").textContent = `${(d.out_r2 * 100).toFixed(1)}%`;
    document.getElementById("ds4OutBtns").textContent = d.out_buttons.length ? d.out_buttons.join(", ") : "None";
    document.getElementById("ds4GameRumbleBadge").textContent = `Game Rumble: L=${d.game_rumble[0]} R=${d.game_rumble[1]}`;

    if (currentDs4Sub === 1) {
      const lx = s.sticks[0] ? s.sticks[0].x : 0, ly = s.sticks[0] ? s.sticks[0].y : 0;
      const rx = s.sticks[1] ? s.sticks[1].x : 0, ry = s.sticks[1] ? s.sticks[1].y : 0;
      drawCurveCanvas("lsCurveCanvas", d.ls_curve_pts, p.ls_deadzone, p.ls_max_zone, lx, ly, d.out_ls[0], d.out_ls[1]);
      drawCurveCanvas("rsCurveCanvas", d.rs_curve_pts, p.rs_deadzone, p.rs_max_zone, rx, ry, d.out_rs[0], d.out_rs[1]);
    } else if (currentDs4Sub === 3) {
      document.getElementById("remapSelectedLbl").textContent = d.selected_btn;
      const curT = (p.remaps && p.remaps[d.selected_btn]) ? p.remaps[d.selected_btn] : "Default (1:1)";
      document.getElementById("remapCurrentTarget").textContent = curT;

      for (const spot of SVG_BUTTON_SPOTS) {
        const el = document.getElementById(`remap-btn-${spot.id}`);
        if (!el) continue;
        const isSel = d.selected_btn === spot.id;
        const isMapped = p.remaps && p.remaps[spot.id];
        el.setAttribute("fill", isSel ? "#d97706" : (isMapped ? "#15803d" : "#0f172a"));
        el.setAttribute("stroke", isSel ? "#fde047" : (isMapped ? "#4ade80" : "#64748b"));
      }
      document.querySelectorAll("#remapTargetsGrid button").forEach(btn => {
        btn.classList.toggle("active-choice", btn.getAttribute("data-target") === curT);
      });
      const entries = Object.entries(p.remaps || {});
      document.getElementById("activeRemapsSummary").textContent = entries.length
        ? "Active Remaps: " + entries.map(([k, v]) => `${k} → ${v}`).join("  |  ")
        : "No custom remaps active (all buttons 1:1).";
    }
  } else if (currentTab === 5 && canSyncInputs()) {
    const st = snap.settings;
    document.getElementById("setChatterGap").value = st.chatter_gap_ms;
    document.getElementById("valChatterGap").textContent = `${st.chatter_gap_ms.toFixed(1)} ms`;
    document.getElementById("setChatterHold").value = st.chatter_max_hold_ms;
    document.getElementById("valChatterHold").textContent = `${st.chatter_max_hold_ms} ms`;
    document.getElementById("setDriftWarn").value = st.stick_drift_warn_pct;
    document.getElementById("setDriftFail").value = st.stick_drift_fail_pct;
    document.getElementById("setGyroFail").value = st.gyro_drift_fail_dps;
    document.getElementById("setAutoCloak").checked = st.auto_cloak_hidhide;
    document.getElementById("setAutoOpenHtml").checked = st.auto_open_html_report;
    document.getElementById("setUiScale").value = String(st.ui_scale_pct);
  }
}

/* ---------- KEYBOARD SHORTCUTS & STARTUP ---------- */
window.addEventListener("keydown", (e) => {
  if (e.target && (e.target.tagName === "INPUT" || e.target.tagName === "SELECT")) return;
  if (e.key >= "1" && e.key <= "7") switchTab(parseInt(e.key) - 1);
  else if (e.key === "a" || e.key === "A") { switchTab(0); apiAction("auto_self"); }
  else if (e.key === "g" || e.key === "G") { switchTab(0); apiAction("guided_full"); }
  else if (e.key === "Escape") apiAction("stop_auto");
  else if (e.key === " ") { e.preventDefault(); apiAction("calib"); }
  else if (e.key === "v" || e.key === "V") apiAction("rumble");
  else if (e.key === "m" || e.key === "M") apiAction("toggle_mouse");
  else if (e.key === "r" || e.key === "R") apiAction("reset");
  else if (e.key === "Enter") apiAction("export_report");
});

window.addEventListener("DOMContentLoaded", () => {
  document.getElementById("liveSvgContainer").innerHTML = buildControllerSVG("live", false);
  document.getElementById("remapSvgContainer").innerHTML = buildControllerSVG("remap", true);
});

window.addEventListener("pywebviewready", async () => {
  await refreshSystemInfo();
  setInterval(async () => {
    if (pollInFlight || !window.pywebview || !window.pywebview.api) return;
    pollInFlight = true;
    try {
      const snap = await window.pywebview.api.get_state();
      if (snap) renderState(snap);
    } catch (err) {
      console.error(err);
    } finally {
      pollInFlight = false;
    }
  }, 16);
});
'''

# =============================================================================
# 5. main.py
# =============================================================================
FILES[ROOT / "main.py"] = r'''"""
ControllerLab Desktop Entry Point (pywebview + ~1000 Hz Hardware Backend).
"""

from __future__ import annotations

import os
import sys
from dataclasses import asdict
from pathlib import Path

from core import configure_sdl_environment

configure_sdl_environment()

import webview
from core.diagnostics import ControllerManager
from core.driver_setup import (
    check_hidhide_status,
    check_vigembus_status,
    check_webview2_status,
    install_or_download_driver,
)


def resolve_ui_index() -> Path:
    meipass = getattr(sys, "_MEIPASS", None)
    if meipass:
        cand = Path(meipass) / "ui" / "index.html"
        if cand.exists():
            return cand
    exe_cand = Path(sys.executable).parent / "ui" / "index.html"
    if getattr(sys, "frozen", False) and exe_cand.exists():
        return exe_cand
    return Path(__file__).resolve().parent / "ui" / "index.html"


class DesktopApi:
    """JS-to-Python Bridge exposed as window.pywebview.api (all private attrs prefixed with _)."""

    def __init__(self, mgr: ControllerManager) -> None:
        self._mgr = mgr

    def get_state(self) -> dict:
        return self._mgr.get_ui_snapshot()

    def get_system_info(self) -> dict:
        return {
            "audio_outputs": self._mgr.audio.list_output_devices(),
            "audio_inputs": [nm for _, nm in self._mgr.mic.list_input_devices()],
            "settings": asdict(self._mgr.settings),
            "drivers": {
                "vigembus": check_vigembus_status(),
                "hidhide": check_hidhide_status(),
                "webview2": check_webview2_status(),
            },
        }

    def install_driver(self, driver_key: str) -> dict:
        return install_or_download_driver(driver_key)

    def complete_first_run(self) -> bool:
        self._mgr.settings.update_from_dict({"first_run_completed": True})
        return True

    def select_controller(self, idx: int) -> bool:
        with self._mgr._lock:
            if 0 <= int(idx) < len(self._mgr.joysticks):
                self._mgr.active_idx = int(idx)
        return True

    def refresh_controllers(self) -> bool:
        self._mgr.refresh_devices()
        return True

    def update_settings(self, updates: dict) -> dict:
        if isinstance(updates, dict):
            self._mgr.settings.update_from_dict(updates)
            self._mgr.audio.selected_device = self._mgr.settings.preferred_speaker
            self._mgr.mic.preferred_device = self._mgr.settings.preferred_mic
        return asdict(self._mgr.settings)

    def open_reports_folder(self) -> bool:
        rep_dir = self._mgr.settings.resolve_reports_dir()
        if sys.platform == "win32":
            os.startfile(str(rep_dir))
        return True

    def export_debug_log(self) -> dict:
        path = self._mgr.export_system_debug_log()
        return {"ok": True, "path": path}

    def run_action(self, action: str, value=None) -> dict:
        with self._mgr._lock:
            sess = self._mgr.active_session
            if action == "audio_tone":
                fam = sess.family if sess else ""
                bus = sess.bus if sess else ""
                msg = self._mgr.audio.play_stereo_test(family=fam, bus=bus)
                return {"ok": True, "message": msg}
            if action == "mic_toggle":
                fam = sess.family if sess else ""
                bus = sess.bus if sess else ""
                self._mgr.mic.toggle(family=fam, bus=bus)
                return {"ok": True}

            if not sess:
                return {"ok": False, "message": "No controller connected"}

            if action == "auto_self":
                sess.start_auto_test(guided_full=False)
            elif action == "guided_full":
                sess.start_auto_test(guided_full=True)
            elif action == "stop_auto":
                sess.stop_auto_test()
            elif action == "skip_auto":
                sess.skip_or_mark_stage(mark_failed=False)
            elif action == "fail_auto":
                sess.skip_or_mark_stage(mark_failed=True)
            elif action == "calib" and not sess.auto_active:
                sess.start_calibration()
            elif action == "rumble":
                sess.trigger_rumble()
            elif action == "rumble_yes":
                sess.confirm_rumble(True)
            elif action == "rumble_no":
                sess.confirm_rumble(False)
            elif action == "reset":
                sess.reset_stats()
            elif action == "export_report":
                sess.export_reports()
            elif action == "ps5_l2":
                sess.apply_ps5_triggers(l2=str(value))
            elif action == "ps5_r2":
                sess.apply_ps5_triggers(r2=str(value))
            elif action == "led_mode":
                sess.set_led_mode(str(value))
            elif action == "custom_rgb" and isinstance(value, list) and len(value) == 3:
                sess.set_led_mode("Custom", custom_rgb=(int(value[0]), int(value[1]), int(value[2])))
            elif action == "player_leds":
                sess.apply_ps5_indicators(player_leds=int(value))
            elif action == "mic_led":
                sess.apply_ps5_indicators(mic_led=int(value))
            elif action == "toggle_mouse":
                sess.touch_mouse_enabled = not sess.touch_mouse_enabled
            elif action == "mouse_sens":
                sess.touch_mouse_sens = max(0.5, min(3.5, float(value)))
            elif action == "toggle_haptics":
                sess.trigger_haptics_enabled = not sess.trigger_haptics_enabled
                if not sess.trigger_haptics_enabled:
                    sess.stop_rumble_safe()
            elif action == "haptics_mode":
                self._mgr.settings.update_from_dict({"trigger_haptics_mode": str(value)})
            elif action == "ds4_toggle":
                sess.toggle_ds4_emulator()
            elif action == "ds4_select_profile":
                idx = int(value)
                if 0 <= idx < len(sess.ds4_profiles):
                    sess.ds4_prof_idx = idx
                    if sess.ds4_emu.active:
                        hid_p = sess.ds_comp.telemetry.device_path if sess.ds_comp.telemetry.connected else ""
                        sess.ds4_emu.start(sess.active_ds4_profile.output_mode, hid_p, self._mgr.settings.auto_cloak_hidhide)
                    sess._apply_ds4_lightbar(sess.active_ds4_profile)
            elif action == "ds4_new_profile":
                sess.create_ds4_profile(str(value or "Custom"))
            elif action == "ds4_dup_profile":
                sess.duplicate_ds4_profile()
            elif action == "ds4_del_profile":
                sess.delete_ds4_profile()
            elif action == "ds4_save_profiles":
                sess.save_ds4_profiles()
            elif action == "ds4_reset_profiles":
                sess.reset_ds4_profiles()
            elif action == "ds4_update_profile" and isinstance(value, dict):
                prof = sess.active_ds4_profile
                for k, v in value.items():
                    if hasattr(prof, k):
                        setattr(prof, k, v)
                if "output_mode" in value and sess.ds4_emu.active:
                    hid_p = sess.ds_comp.telemetry.device_path if sess.ds_comp.telemetry.connected else ""
                    sess.ds4_emu.start(prof.output_mode, hid_p, self._mgr.settings.auto_cloak_hidhide)
                if "lightbar_mode" in value:
                    sess._apply_ds4_lightbar(prof)
            elif action == "ds4_select_btn":
                sess.ds4_selected_btn = str(value)
            elif action == "ds4_set_remap":
                target = str(value)
                prof = sess.active_ds4_profile
                if target == "Default (1:1)":
                    prof.remaps.pop(sess.ds4_selected_btn, None)
                else:
                    prof.remaps[sess.ds4_selected_btn] = target
            elif action == "ds4_clear_remaps":
                sess.active_ds4_profile.remaps.clear()

        return {"ok": True}


def main() -> None:
    mgr = ControllerManager()
    mgr.start_background_loop()
    api = DesktopApi(mgr)
    ui_path = resolve_ui_index()

    try:
        webview.create_window(
            title="ControllerLab — Diagnostic Suite, PlayStation Lab & DS4Windows",
            url=str(ui_path),
            js_api=api,
            width=1360,
            height=880,
            min_size=(1080, 720),
            background_color="#0b1120",
        )
        webview.start(debug=False)
    finally:
        mgr.shutdown()


if __name__ == "__main__":
    main()
'''


def patch_direct_hid_polling() -> None:
    """Enables live resting polling-rate telemetry from Direct HID packets on DualSense."""
    diag_file = CORE / "diagnostics.py"
    if not diag_file.exists():
        return
    src = diag_file.read_text(encoding="utf-8")
    old_1 = (
        "        if t.connected:\n"
        "            if self.ds_comp.poll_input(now):\n"
        "                self.motion.update(t.gyro_rad_s, t.accel_m_s2, self.calibrating)"
    )
    new_1 = (
        "        if t.connected:\n"
        "            if self.ds_comp.poll_input(now):\n"
        "                self.polling.record(now)\n"
        "                self.motion.update(t.gyro_rad_s, t.accel_m_s2, self.calibrating)"
    )
    if old_1 in src:
        src = src.replace(old_1, new_1, 1)
        src = src.replace("if any_chg:\n                self.polling.record(now)", "if any_chg and not t.connected:\n                self.polling.record(now)", 1)
        src = src.replace("if any_axis_changed:\n            self.polling.record(now)", "if any_axis_changed and not t.connected:\n            self.polling.record(now)", 1)
        diag_file.write_text(src, encoding="utf-8")
        py_compile.compile(str(diag_file), doraise=True)
        print("  [OK] Patched core\\diagnostics.py for live resting Direct HID polling rate")


def main() -> None:
    print("Installing Stage 3 UI & Desktop App...")
    for path, content in FILES.items():
        path.write_text(content.lstrip("\n"), encoding="utf-8")
        if path.suffix == ".py":
            py_compile.compile(str(path), doraise=True)
        print(f"  [OK] Wrote: {path.relative_to(ROOT)}")
    patch_direct_hid_polling()
    print("\nStage 3 installed! Launch the desktop UI with: python main.py")


if __name__ == "__main__":
    main()