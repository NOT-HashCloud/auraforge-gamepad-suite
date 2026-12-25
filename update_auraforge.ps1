# update_auraforge.ps1 - AURAForge Bug Hunt #1 (Stage 5.1) - F1..F18
$ErrorActionPreference = "Continue"
$Root = "C:\Users\FK\Desktop\ControllerLab"
Set-Location $Root
Write-Host "=== AURAForge Bug Hunt #1 patch ===" -ForegroundColor Cyan

python --version
if ($LASTEXITCODE -ne 0) { Write-Host "python not found on PATH" -ForegroundColor Red; exit 1 }
git --version
if ($LASTEXITCODE -ne 0) { Write-Host "git not found on PATH" -ForegroundColor Red; exit 1 }

# 1) .gitignore (Handoff v2.2 section 3.1) - only if missing
if (-not (Test-Path ".gitignore")) {
    $gi = "build/`r`ndist/`r`ninstaller_out/`r`n__pycache__/`r`n*.pyc`r`ncontroller_reports/`r`n*.log`r`nauraforge_source_bundle.txt`r`nlint_report.txt`r`n"
    [System.IO.File]::WriteAllText((Join-Path $Root ".gitignore"), $gi, (New-Object System.Text.UTF8Encoding($false)))
    git rm -r --cached --quiet --ignore-unmatch -- build dist installer_out __pycache__ core/__pycache__ controller_reports
    git add .gitignore
    git commit -m "chore: add .gitignore, untrack build output"
    Write-Host "[OK] .gitignore added and committed" -ForegroundColor Green
}

# 2) Refuse to patch over uncommitted work
$dirty = git status --porcelain --untracked-files=no
if ($dirty) {
    Write-Host "Uncommitted changes found. Commit them first (git add . ; git commit -m ""...""):" -ForegroundColor Red
    git status --short --untracked-files=no
    exit 1
}

# 3) Atomic patcher
$py = @'
import sys
from pathlib import Path

ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.cwd()
EDITS = []


def E(rel, label, old, new):
    EDITS.append((rel, label, old, new))


# ---------------------------------------------------------------- core/settings.py
E("core/settings.py", "F1 reports dir safe default", r'''def get_default_reports_dir() -> Path:
    base = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    out = base / "controller_reports"
    out.mkdir(parents=True, exist_ok=True)
    return out
''', r'''def _windows_documents_dir() -> Path | None:
    if sys.platform != "win32":
        return None
    try:
        import ctypes
        buf = ctypes.create_unicode_buffer(1024)
        # CSIDL_PERSONAL (5): the user's real Documents folder (follows OneDrive redirection)
        if ctypes.windll.shell32.SHGetFolderPathW(None, 5, None, 0, buf) == 0 and buf.value:
            return Path(buf.value)
    except Exception:
        pass
    return None


def _is_writable_dir(p: Path) -> bool:
    try:
        p.mkdir(parents=True, exist_ok=True)
        probe = p / ".af_write_test"
        probe.write_text("ok", encoding="utf-8")
        probe.unlink()
        return True
    except Exception:
        return False


def get_default_reports_dir() -> Path:
    """
    Dev run (python main.py): <project>/controller_reports, exactly as before.
    Installed build: the .exe lives in Program Files, which normal users cannot write to.
    The old code did mkdir() there unguarded, so a fresh install crashed on first launch.
    """
    candidates: list[Path] = []
    if not getattr(sys, "frozen", False):
        candidates.append(Path(__file__).resolve().parent.parent / "controller_reports")
    docs = _windows_documents_dir()
    if docs is not None:
        candidates.append(docs / "AURAForge Reports")
    appdata = os.environ.get("APPDATA")
    if appdata:
        candidates.append(Path(appdata) / "AURAForge" / "reports")
    candidates.append(Path.home() / "AURAForge Reports")
    for cand in candidates:
        if _is_writable_dir(cand):
            return cand
    return candidates[-1]
''')

E("core/settings.py", "F1 resolve_reports_dir fallback", r'''    def resolve_reports_dir(self) -> Path:
        if self.reports_dir:
            try:
                p = Path(self.reports_dir)
                p.mkdir(parents=True, exist_ok=True)
                return p
            except Exception:
                pass
        return get_default_reports_dir()
''', r'''    def resolve_reports_dir(self) -> Path:
        if self.reports_dir:
            p = Path(self.reports_dir)
            if p.is_dir() or _is_writable_dir(p):
                return p
        return get_default_reports_dir()
''')

# ---------------------------------------------------------------- core/reports.py
E("core/reports.py", "F3 import threading", r'''import sys
import webbrowser
''', r'''import sys
import threading
import webbrowser
''')

E("core/reports.py", "F3 open browser off the poll thread", r'''    if auto_open_html:
        try:
            webbrowser.open(html_path.resolve().as_uri())
        except Exception:
            pass
    return str(html_path)
''', r'''    if auto_open_html:
        uri = html_path.resolve().as_uri()

        def _open_async() -> None:
            try:
                webbrowser.open(uri)
            except Exception:
                pass

        # Launching a browser can block 100 ms - 1 s; never do it on the 1000 Hz polling thread.
        threading.Thread(target=_open_async, daemon=True).start()
    return str(html_path)
''')

# ---------------------------------------------------------------- core/hardware.py
E("core/hardware.py", "F14 import json", r'''import array
import ctypes
import math
''', r'''import array
import ctypes
import json
import math
''')

E("core/hardware.py", "F11 MOUSEEVENTF_MOVE", r'''class Win32InputBridge:
    MOUSEEVENTF_LEFTDOWN = 0x0002
''', r'''class Win32InputBridge:
    MOUSEEVENTF_MOVE = 0x0001
    MOUSEEVENTF_LEFTDOWN = 0x0002
''')

E("core/hardware.py", "F11/F17 signed mouse args + MapVirtualKeyW", r'''                self.u32.mouse_event.argtypes = [
                    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ctypes.c_int, ctypes.c_size_t
                ]
                self.u32.keybd_event.argtypes = [ctypes.c_uint8, ctypes.c_uint8, ctypes.c_uint, ctypes.c_size_t]
''', r'''                self.u32.mouse_event.argtypes = [
                    ctypes.c_uint, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_size_t
                ]
                self.u32.keybd_event.argtypes = [ctypes.c_uint8, ctypes.c_uint8, ctypes.c_uint, ctypes.c_size_t]
                self.u32.MapVirtualKeyW.argtypes = [ctypes.c_uint, ctypes.c_uint]
                self.u32.MapVirtualKeyW.restype = ctypes.c_uint
''')

E("core/hardware.py", "F11 relative mouse motion (Raw Input visible)", r'''        self._rem_x -= ix
        self._rem_y -= iy
        pt = self._POINT()
        if self.u32.GetCursorPos(ctypes.byref(pt)):
            self.u32.SetCursorPos(pt.x + ix, pt.y + iy)
''', r'''        self._rem_x -= ix
        self._rem_y -= iy
        # Relative injected motion is seen by games that read Raw Input.
        # SetCursorPos only moved the desktop cursor, so Gyro Aim did nothing in-game.
        self.u32.mouse_event(self.MOUSEEVENTF_MOVE, ix, iy, 0, 0)
''')

E("core/hardware.py", "F17 set_key scan codes", r'''        vk = self.VK_MAP[key_name]
        if down and vk not in self._held_vks:
            self._held_vks.add(vk)
            self.u32.keybd_event(vk, 0, 0, 0)
        elif not down and vk in self._held_vks:
            self._held_vks.discard(vk)
            self.u32.keybd_event(vk, 0, self.KEYEVENTF_KEYUP, 0)
''', r'''        vk = self.VK_MAP[key_name]
        if down and vk not in self._held_vks:
            self._held_vks.add(vk)
            self.u32.keybd_event(vk, self._scan(vk), 0, 0)
        elif not down and vk in self._held_vks:
            self._held_vks.discard(vk)
            self.u32.keybd_event(vk, self._scan(vk), self.KEYEVENTF_KEYUP, 0)
''')

E("core/hardware.py", "F17 tap_key/release_all scan codes", r'''    def tap_key(self, key_name: str) -> None:
        if self.available and key_name in self.VK_MAP:
            vk = self.VK_MAP[key_name]
            self.u32.keybd_event(vk, 0, 0, 0)
            self.u32.keybd_event(vk, 0, self.KEYEVENTF_KEYUP, 0)

    def release_all(self) -> None:
        for vk in list(self._held_vks):
            try:
                self.u32.keybd_event(vk, 0, self.KEYEVENTF_KEYUP, 0)
            except Exception:
                pass
        self._held_vks.clear()
''', r'''    _NO_SCAN_VKS = frozenset({0x25, 0x26, 0x27, 0x28, 0xAD, 0xAE, 0xAF, 0xB0, 0xB1, 0xB3})

    def _scan(self, vk: int) -> int:
        """Hardware scan code so scan-code / DirectInput games see remapped keys (was always 0).
        Arrow and media keys are 'extended' keys: keep 0 so they are not misread as letters."""
        if vk in self._NO_SCAN_VKS:
            return 0
        try:
            return int(self.u32.MapVirtualKeyW(vk, 0)) & 0xFF
        except Exception:
            return 0

    def tap_key(self, key_name: str) -> None:
        if self.available and key_name in self.VK_MAP:
            vk = self.VK_MAP[key_name]
            sc = self._scan(vk)
            self.u32.keybd_event(vk, sc, 0, 0)
            self.u32.keybd_event(vk, sc, self.KEYEVENTF_KEYUP, 0)

    def release_all(self) -> None:
        for vk in list(self._held_vks):
            try:
                self.u32.keybd_event(vk, self._scan(vk), self.KEYEVENTF_KEYUP, 0)
            except Exception:
                pass
        self._held_vks.clear()
''')

E("core/hardware.py", "F14 HidHide crash-safe state", r'''    def __init__(self) -> None:
        self.cli_path: Path | None = next((p for p in self.DEFAULT_PATHS if p.exists()), None)
        self.cloaked_instances: set[str] = set()
        self.last_status: str = "HidHide Installed" if self.cli_path else "HidHide Not Installed (Optional)"
''', r'''    def __init__(self) -> None:
        self.cli_path: Path | None = next((p for p in self.DEFAULT_PATHS if p.exists()), None)
        self.cloaked_instances: set[str] = set()
        self.last_status: str = "HidHide Installed" if self.cli_path else "HidHide Not Installed (Optional)"
        self._restore_after_crash()

    @staticmethod
    def _state_file() -> Path | None:
        try:
            from core.settings import get_appdata_dir
            return get_appdata_dir() / "hidhide_state.json"
        except Exception:
            return None

    def _persist_state(self) -> None:
        sf = self._state_file()
        if sf is None:
            return
        try:
            if self.cloaked_instances:
                sf.write_text(json.dumps(sorted(self.cloaked_instances)), encoding="utf-8")
            elif sf.exists():
                sf.unlink()
        except Exception:
            pass

    def _restore_after_crash(self) -> None:
        """A crash while cloaked left the physical pad hidden from EVERY game (even after reboot). Undo it."""
        sf = self._state_file()
        if sf is None or not sf.exists() or not self.available:
            return
        try:
            leftovers = json.loads(sf.read_text(encoding="utf-8"))
        except Exception:
            leftovers = []
        if isinstance(leftovers, list) and leftovers:
            self.cloaked_instances = {str(x) for x in leftovers}
            self.uncloak_all()
            self.last_status = "Restored controller visibility left hidden by a previous session"
        else:
            try:
                sf.unlink()
            except Exception:
                pass
''')

E("core/hardware.py", "F6 HidHide instance id for Bluetooth paths", r'''        if "#{" in p:
            p = p.split("#{", 1)[0]
''', r'''        # Strip ONLY the trailing interface-class GUID. Bluetooth paths contain an earlier
        # '#{00001124-...}' service GUID, so splitting on the FIRST '#{' produced just "HID".
        if "#{" in p:
            p = p.rsplit("#{", 1)[0]
''')

E("core/hardware.py", "F14 persist on cloak", r'''        if ok:
            self._run("--cloak-on")
            self.cloaked_instances.add(inst)
            self.last_status = f"Cloaked physical pad ({inst[:26]}..)"
            return True
''', r'''        if ok:
            self.cloaked_instances.add(inst)
            self._persist_state()
            self._run("--cloak-on")
            self.last_status = f"Cloaked physical pad ({inst[:26]}..)"
            return True
''')

E("core/hardware.py", "F14 persist on uncloak", r'''        for inst in list(self.cloaked_instances):
            self._run("--dev-unhide", inst)
        self._run("--cloak-off")
        self.cloaked_instances.clear()
        self.last_status = "Uncloaked all devices"
''', r'''        for inst in list(self.cloaked_instances):
            self._run("--dev-unhide", inst)
        self._run("--cloak-off")
        self.cloaked_instances.clear()
        self._persist_state()
        self.last_status = "Uncloaked all devices"
''')

# ---------------------------------------------------------------- core/dualsense_hid.py
E("core/dualsense_hid.py", "F5 hold game rumble when duration <= 0", r'''        self.state.game_rumble_until = now + max(0.05, duration_ms / 1000.0) if (l_byte or r_byte) else 0.0
''', r'''        # duration_ms <= 0 means "hold until the next update" (ViGEmBus game-rumble semantics).
        if (l_byte or r_byte) and duration_ms > 0:
            self.state.game_rumble_until = now + max(0.05, duration_ms / 1000.0)
        else:
            self.state.game_rumble_until = 0.0
''')

# ---------------------------------------------------------------- core/ds4_emulator.py
E("core/ds4_emulator.py", "F11 gyro constant", r'''DS4_IDLE_OPTIONS = [0, 5, 10, 15, 30]
''', r'''DS4_IDLE_OPTIONS = [0, 5, 10, 15, 30]

# Gyro Mouse / Gyro Aim: cursor pixels per radian of controller rotation at 1.0x sensitivity.
GYRO_PX_PER_RAD = 1500.0
''')

E("core/ds4_emulator.py", "F5/F11 emulator state fields", r'''        self._remap_mouse_l = False
        self._remap_mouse_r = False

    def start(self, output_mode: str, hid_device_path: str = "", auto_cloak: bool = True) -> None:
''', r'''        self._remap_mouse_l = False
        self._remap_mouse_r = False
        self._last_sess = None
        self._last_frame_ts: float = 0.0

    def start(self, output_mode: str, hid_device_path: str = "", auto_cloak: bool = True) -> None:
''')

E("core/ds4_emulator.py", "F5/F11 reset on start", r'''        self.started_at = time.perf_counter()
        self._idle_since = self.started_at
''', r'''        self.started_at = time.perf_counter()
        self._idle_since = self.started_at
        self._last_frame_ts = 0.0
        self._pending_rumble = None
''')

E("core/ds4_emulator.py", "F5 always stop held rumble on stop()", r'''        self.win_input.release_all()
        if sess is not None:
            sess.stop_rumble_safe()
        if self.pad is not None:
''', r'''        self.win_input.release_all()
        self._pending_rumble = None
        self.last_rumble_from_game = (0, 0)
        # Game rumble is now held until the game changes it, so ALWAYS stop it here,
        # even when stop() is called by start() (profile switch) without a session.
        target = sess if sess is not None else self._last_sess
        if target is not None:
            try:
                target.stop_rumble_safe()
            except Exception:
                pass
        if self.pad is not None:
''')

E("core/ds4_emulator.py", "F5 remember session", r'''    def process_frame(self, sess: "ControllerSession", profile: DS4Profile, now: float) -> None:
        if not self.active:
            return
''', r'''    def process_frame(self, sess: "ControllerSession", profile: DS4Profile, now: float) -> None:
        if not self.active:
            return
        self._last_sess = sess
''')

E("core/ds4_emulator.py", "F5 game rumble no longer cut at 250 ms", r'''            if low > 0.01 or high > 0.01:
                sess.send_rumble_pulse(min(1.0, low * boost), min(1.0, high * boost), 250)
''', r'''            if low > 0.01 or high > 0.01:
                # duration 0 = hold until the game sends a new value (games only notify on change)
                sess.send_rumble_pulse(min(1.0, low * boost), min(1.0, high * boost), 0)
''')

E("core/ds4_emulator.py", "F11 time-based gyro integration", r'''        if sess.motion.gyro_supported and profile.gyro_mode != "Off":
            gx, gy, _gz = sess.motion.gyro
            g_sens = profile.gyro_sensitivity
            if profile.gyro_mode == "Gyro Mouse" or (profile.gyro_mode == "Gyro Aim (L2)" and sl2 > 0.22):
                mdx = (-gy * 14.0) * g_sens
                mdy = (-gx * 14.0) * g_sens * (-1.0 if profile.gyro_invert_y else 1.0)
                self.win_input.move_relative_float(mdx, mdy)
''', r'''        frame_dt = 0.0 if self._last_frame_ts <= 0.0 else max(0.0, min(0.02, now - self._last_frame_ts))
        self._last_frame_ts = now
        if sess.motion.gyro_supported and profile.gyro_mode != "Off":
            gx, gy, _gz = sess.motion.gyro
            g_sens = profile.gyro_sensitivity
            if profile.gyro_mode == "Gyro Mouse" or (profile.gyro_mode == "Gyro Aim (L2)" and sl2 > 0.22):
                # Integrate angular velocity over real elapsed time. The old code added a fixed step
                # every loop (~1000/s) while the sensor updates ~250/s, so each sample was applied ~4x
                # and cursor speed depended on CPU load.
                gyro_dz = 0.02  # rad/s (~1.1 deg/s) resting-noise floor
                gx_f = 0.0 if abs(gx) < gyro_dz else gx
                gy_f = 0.0 if abs(gy) < gyro_dz else gy
                px_per_rad = GYRO_PX_PER_RAD * g_sens
                mdx = (-gy_f * px_per_rad) * frame_dt
                mdy = (-gx_f * px_per_rad) * frame_dt * (-1.0 if profile.gyro_invert_y else 1.0)
                if mdx or mdy:
                    self.win_input.move_relative_float(mdx, mdy)
''')

E("core/ds4_emulator.py", "F9 L2/R2 remap triggering", r'''            if hx == -1:
                pressed_labels.add("D-Left")
            elif hx == 1:
                pressed_labels.add("D-Right")

        any_activity = (
''', r'''            if hx == -1:
                pressed_labels.add("D-Left")
            elif hx == 1:
                pressed_labels.add("D-Right")

        # L2 / R2 remaps: a remapped trigger fires its action past 35% pull and stops driving the
        # analog virtual trigger (DS4Windows behaviour). Un-remapped triggers stay fully analog.
        trig_remapped: set[str] = set()
        for t_lbl, t_val in (("L2", sl2), ("R2", sr2)):
            t_rule = profile.remaps.get(t_lbl)
            if t_rule and t_rule != "Default (1:1)":
                trig_remapped.add(t_lbl)
                if t_val > 0.35:
                    pressed_labels.add(t_lbl)

        any_activity = (
''')

E("core/ds4_emulator.py", "F8 Create -> Share canonical", r'''            "Back": "Share", "Start": "Options", "Guide": "PS",
''', r'''            "Back": "Share", "Create": "Share", "Start": "Options", "Guide": "PS",
''')

E("core/ds4_emulator.py", "F9 remapped trigger analog output", r'''        self.out_ls = (slx, sly)
        self.out_rs = (srx, sry)
        self.out_l2 = sl2
        self.out_r2 = sr2
''', r'''        if "L2" in trig_remapped:
            sl2 = 1.0 if "L2" in virtual_btns else 0.0
        if "R2" in trig_remapped:
            sr2 = 1.0 if "R2" in virtual_btns else 0.0
        self.out_ls = (slx, sly)
        self.out_rs = (srx, sry)
        self.out_l2 = sl2
        self.out_r2 = sr2
''')

# ---------------------------------------------------------------- core/diagnostics.py
E("core/diagnostics.py", "F2 runtime error logger", r'''EV_BATTERY = getattr(pygame, "JOYBATTERYUPDATED", None)
''', r'''EV_BATTERY = getattr(pygame, "JOYBATTERYUPDATED", None)

_ERR_LAST: dict[str, float] = {}


def log_runtime_error(where: str) -> None:
    """
    Rate-limited traceback logger (max once per 5 s per unique error).
    Previously every exception in the polling loop was swallowed with 'pass', so bugs were invisible.
    Writes to the console AND to %APPDATA%/AURAForge/logs/runtime_errors.log.
    """
    import traceback
    tb = traceback.format_exc()
    last_line = tb.strip().splitlines()[-1] if tb.strip() else ""
    sig = where + "|" + last_line
    now = time.perf_counter()
    if now - _ERR_LAST.get(sig, -999.0) < 5.0:
        return
    _ERR_LAST[sig] = now
    stamp = datetime.datetime.now().isoformat(timespec="seconds")
    block = f"[{stamp}] ERROR in {where}\n{tb}\n"
    try:
        sys.stderr.write(block)
        sys.stderr.flush()
    except Exception:
        pass
    try:
        log_dir = get_appdata_dir() / "logs"
        log_dir.mkdir(parents=True, exist_ok=True)
        with open(log_dir / "runtime_errors.log", "a", encoding="utf-8") as fh:
            fh.write(block)
    except Exception:
        pass
''')

E("core/diagnostics.py", "F3/F16 session fields", r'''        self._last_usb_upgrade_check: float = 0.0
''', r'''        self._last_usb_upgrade_check: float = 0.0
        self._last_usb_scan_ts: float = 0.0
        self._usb_upgrade_pending: bool = False
        self._profiles_dirty_since: float = 0.0
''')

E("core/diagnostics.py", "F10 swipe gestures complete on lift", r'''    def on_touchpad_event(self, kind: str, finger: int, x: float, y: float, now: float) -> None:
        valid = self.touchpad.on_touch(kind, finger, x, y)
        if valid and kind == "motion":
            self.polling.record(now)

        if valid and self.ds4_emu.active:
            self.ds4_emu.handle_touch_gesture(kind, x, y, self.active_ds4_profile)
''', r'''    def on_touchpad_event(self, kind: str, finger: int, x: float, y: float, now: float) -> None:
        last_xy = self.touchpad.active_fingers.get(finger)
        valid = self.touchpad.on_touch(kind, finger, x, y)
        if valid and kind == "motion":
            self.polling.record(now)

        if self.ds4_emu.active and finger == 0:
            if valid:
                self.ds4_emu.handle_touch_gesture(kind, x, y, self.active_ds4_profile)
            elif kind == "up" and last_xy is not None:
                # 'up' is never "valid" and HID lift events carry (0, 0): use the last real position
                # so Swipe Shortcuts can actually complete.
                self.ds4_emu.handle_touch_gesture("up", last_xy[0], last_xy[1], self.active_ds4_profile)
''')

E("core/diagnostics.py", "F15 release before reset", r'''    def reset_stats(self) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        self._init_state(self.joy, self.joy_index, reopen_hid=False)
''', r'''    def _release_tool_mouse(self) -> None:
        if getattr(self, "_mouse_l_down", False):
            self._mouse_l_down = False
            self.win_input.set_left(False)
        if getattr(self, "_mouse_r_down", False):
            self._mouse_r_down = False
            self.win_input.set_right(False)

    def reset_stats(self) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        # _init_state() wipes flags without releasing anything -> stuck vibration / mouse button.
        self.stop_rumble_safe()
        self._generic_last_rumble = (0, 0)
        self._release_tool_mouse()
        self._init_state(self.joy, self.joy_index, reopen_hid=False)
''')

E("core/diagnostics.py", "F15 release before auto-test", r'''    def start_auto_test(self, guided_full: bool = False) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        self._init_state(self.joy, self.joy_index, reopen_hid=False)
''', r'''    def start_auto_test(self, guided_full: bool = False) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        self.stop_rumble_safe()
        self._generic_last_rumble = (0, 0)
        self._release_tool_mouse()
        self._init_state(self.joy, self.joy_index, reopen_hid=False)
''')

E("core/diagnostics.py", "F4 read HID first, then watchdog", r'''    def poll_hardware(self, now: float) -> None:
        t = self.ds_comp.telemetry

        # Task 1: Live USB / Bluetooth Transport Watchdog & Automatic USB Hot-Upgrade
        if self.family == "PS5":
            if t.connected and (now - t.last_packet_ts) > 0.75 and (now - self._last_hid_probe_ts) > 0.85:
                self._last_hid_probe_ts = now
                self.ds_comp.open(target_serial=self.serial)
                self._sync_dualsense_metadata()
            elif (not t.connected or t.is_bluetooth) and (now - self._last_usb_upgrade_check) >= 2.0:
                self._last_usb_upgrade_check = now
                if not t.connected:
                    self._last_hid_probe_ts = now
                    if self.ds_comp.open(target_serial=self.serial):
                        self._sync_dualsense_metadata()
                elif t.is_bluetooth and self.ds_comp.has_active_usb_candidate(self.serial):
                    self._last_hid_probe_ts = now
                    if self.ds_comp.open(target_serial=self.serial):
                        self._sync_dualsense_metadata()

        # Delayed SDL2 sensor retry for non-Direct-HID controllers
''', r'''    def poll_hardware(self, now: float) -> None:
        t = self.ds_comp.telemetry

        # 1) Direct DualSense HID polling FIRST (6-Axis IMU, Touchpad & Battery).
        #    The watchdog below must judge staleness only AFTER trying to read; otherwise any
        #    host-side stall (export, driver install, UAC prompt) looked like a dead controller
        #    and forced a needless HID close / re-open.
        got_hid_packet = False
        if t.connected:
            if self.ds_comp.poll_input(now):
                got_hid_packet = True
                self.polling.record(now)
                self.motion.update(t.gyro_rad_s, t.accel_m_s2, self.calibrating)
                cur_slots = set(t.touch_fingers.keys())
                for sl, (fx, fy) in t.touch_fingers.items():
                    kind = "down" if sl not in self._prev_hid_fingers else "motion"
                    self.on_touchpad_event(kind, sl, fx, fy, now)
                for sl in (self._prev_hid_fingers - cur_slots):
                    self.on_touchpad_event("up", sl, 0.0, 0.0, now)
                self._prev_hid_fingers = cur_slots

        # 2) Live USB / Bluetooth Transport Watchdog & USB Hot-Upgrade.
        #    The slow USB enumeration now runs on the housekeeping thread, which only raises
        #    _usb_upgrade_pending; the actual switch happens here.
        if self.family == "PS5":
            if t.connected and not got_hid_packet and (now - t.last_packet_ts) > 0.75 and (now - self._last_hid_probe_ts) > 0.85:
                self._last_hid_probe_ts = now
                self.ds_comp.open(target_serial=self.serial)
                self._sync_dualsense_metadata()
            elif t.connected and self._usb_upgrade_pending:
                self._usb_upgrade_pending = False
                self._last_hid_probe_ts = now
                if self.ds_comp.open(target_serial=self.serial):
                    self._sync_dualsense_metadata()
            elif not t.connected and (now - self._last_usb_upgrade_check) >= 2.0:
                self._last_usb_upgrade_check = now
                self._last_hid_probe_ts = now
                if self.ds_comp.open(target_serial=self.serial):
                    self._sync_dualsense_metadata()

        # Delayed SDL2 sensor retry for non-Direct-HID controllers
''')

E("core/diagnostics.py", "F4 remove old HID block (moved up)", r'''        # 1) Direct DualSense HID polling (6-Axis IMU, Touchpad & Battery)
        if t.connected:
            if self.ds_comp.poll_input(now):
                self.polling.record(now)
                self.motion.update(t.gyro_rad_s, t.accel_m_s2, self.calibrating)
                cur_slots = set(t.touch_fingers.keys())
                for sl, (fx, fy) in t.touch_fingers.items():
                    kind = "down" if sl not in self._prev_hid_fingers else "motion"
                    self.on_touchpad_event(kind, sl, fx, fy, now)
                for sl in (self._prev_hid_fingers - cur_slots):
                    self.on_touchpad_event("up", sl, 0.0, 0.0, now)
                self._prev_hid_fingers = cur_slots
        elif self.motion.gyro_supported or self.motion.accel_supported:
''', r'''        # SDL2 sensor path (non-Direct-HID controllers)
        if not t.connected and (self.motion.gyro_supported or self.motion.accel_supported):
''')

E("core/diagnostics.py", "F7 R1 right-click only for standalone tool", r'''            if mouse_on:
                if b.label == "TouchClk" and is_down != self._mouse_l_down:
                    self._mouse_l_down = is_down
                    self.win_input.set_left(is_down)
                elif b.label == "R1" and is_down != self._mouse_r_down:
                    self._mouse_r_down = is_down
                    self.win_input.set_right(is_down)
''', r'''            if mouse_on:
                if b.label == "TouchClk" and is_down != self._mouse_l_down:
                    self._mouse_l_down = is_down
                    self.win_input.set_left(is_down)
                elif b.label == "R1":
                    # R1-as-right-click belongs ONLY to the standalone Touchpad-to-Mouse tool.
                    # While Virtual Mapping runs, R1 is a game button and must not right-click.
                    want_r = is_down and self.touch_mouse_enabled and not self.ds4_emu.active
                    if want_r != self._mouse_r_down:
                        self._mouse_r_down = want_r
                        self.win_input.set_right(want_r)
''')

E("core/diagnostics.py", "F15 release mouse when mouse mode turns off", r'''        for h in self.hats:
            hx, hy = self.joy.get_hat(h.index)
''', r'''        if not mouse_on:
            self._release_tool_mouse()

        for h in self.hats:
            hx, hy = self.joy.get_hat(h.index)
''')

E("core/diagnostics.py", "F3 manager fields", r'''        self._thread: threading.Thread | None = None
''', r'''        self._thread: threading.Thread | None = None
        self._hk_thread: threading.Thread | None = None
        self._qc_cache: list[dict] = []
        self._qc_cache_key: str = ""
        self._qc_cache_stamp: str = ""
        self._qc_cache_ts: float = 0.0
''')

E("core/diagnostics.py", "F3 start housekeeping thread", r'''        self._stop_evt.clear()
        self._thread = threading.Thread(target=self._poll_loop, daemon=True)
        self._thread.start()
''', r'''        self._stop_evt.clear()
        self._thread = threading.Thread(target=self._poll_loop, daemon=True)
        self._thread.start()
        self._hk_thread = threading.Thread(target=self._housekeeping_loop, daemon=True)
        self._hk_thread.start()
''')

E("core/diagnostics.py", "F3 join housekeeping on shutdown", r'''        self._stop_evt.set()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=1.0)
''', r'''        self._stop_evt.set()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=1.0)
        if self._hk_thread and self._hk_thread.is_alive():
            self._hk_thread.join(timeout=1.0)
''')

E("core/diagnostics.py", "F13 stop virtual pad on disconnect", r'''                if disconnected_iid in self.sessions_by_iid:
                    s_disc = self.sessions_by_iid[disconnected_iid]
                    s_disc.disconnect_events += 1
                    s_disc.ds_comp.close()
''', r'''                if disconnected_iid in self.sessions_by_iid:
                    s_disc = self.sessions_by_iid[disconnected_iid]
                    s_disc.disconnect_events += 1
                    if s_disc.ds4_emu.active:
                        # Never leave a ghost virtual pad (and a cloaked physical pad) behind.
                        try:
                            s_disc.ds4_emu.stop(sess=s_disc)
                        except Exception:
                            log_runtime_error("ds4_emu.stop on disconnect")
                        s_disc.ds4_status_msg = "Stopped: controller disconnected"
                    s_disc._release_tool_mouse()
                    s_disc.ds_comp.close()
''')

E("core/diagnostics.py", "F12 virtual pad filter by VID/PID", r'''                if any_emu_starting and iid not in self.sessions_by_iid and len(self.sessions_by_key) > 0:
                    nm_low = j.get_name().lower()
                    guid_low = j.get_guid().lower()
                    if "xbox 360" in nm_low or guid_low.startswith("030000005e0400008e02") or (
                        "wireless controller" in nm_low and guid_low.startswith("030000004c050000c405")
                    ):
                        self.ignored_virtual_iids.add(iid)
                        continue
''', r'''                if any_emu_starting and iid not in self.sessions_by_iid and len(self.sessions_by_key) > 0:
                    nm_low = j.get_name().lower()
                    # SDL 2.26+ GUIDs embed a name CRC in bytes 2-3, so "03000000..." prefix
                    # matching never matched. Compare the VID/PID fields instead.
                    v_vid, v_pid = parse_vid_pid_from_guid(j.get_guid())
                    if "xbox 360" in nm_low or (v_vid, v_pid) in ((0x045E, 0x028E), (0x054C, 0x05C4)):
                        self.ignored_virtual_iids.add(iid)
                        continue
''')

E("core/diagnostics.py", "F3 housekeeping loop", r'''    def _match_event_session(self, ev, fallback: ControllerSession | None) -> ControllerSession | None:
''', r'''    def _housekeeping_loop(self) -> None:
        """Slow / blocking work that must never run inside the 1000 Hz polling lock."""
        while not self._stop_evt.wait(0.25):
            now = time.perf_counter()
            try:
                if now - self._last_conflict_scan >= 4.0:
                    self._last_conflict_scan = now
                    self._conflicts_cache = scan_conflicting_processes()
                    self._vigem_cache = check_vigembus_status()
            except Exception:
                log_runtime_error("housekeeping: conflict / ViGEmBus scan")

            with self._lock:
                sessions = list(self.sessions_by_iid.values())
            for s in sessions:
                try:
                    tel = s.ds_comp.telemetry
                    if (
                        s.family == "PS5" and tel.connected and tel.is_bluetooth
                        and not s._usb_upgrade_pending and (now - s._last_usb_scan_ts) >= 2.0
                    ):
                        s._last_usb_scan_ts = now
                        if s.ds_comp.has_active_usb_candidate(s.serial):
                            s._usb_upgrade_pending = True
                except Exception:
                    log_runtime_error("housekeeping: USB upgrade probe")
                try:
                    if s._profiles_dirty_since > 0.0 and (now - s._profiles_dirty_since) >= 0.8:
                        with self._lock:
                            s._profiles_dirty_since = 0.0
                            save_profiles_to_disk(s.ds4_profiles, s._profiles_path)
                except Exception:
                    log_runtime_error("housekeeping: profile autosave")

    def _match_event_session(self, ev, fallback: ControllerSession | None) -> ControllerSession | None:
''')

E("core/diagnostics.py", "F3 remove subprocess scan from poll loop", r'''        with self._lock:
            if now - self._last_conflict_scan >= 4.0:
                self._conflicts_cache = scan_conflicting_processes()
                self._vigem_cache = check_vigembus_status()
                self._last_conflict_scan = now

            sess = self.active_session
''', r'''        with self._lock:
            # Process scan + 'sc query' moved to _housekeeping_loop: they spawned a subprocess
            # inside this 1000 Hz loop every 4 s and caused polling / virtual-pad hitches.
            sess = self.active_session
''')

E("core/diagnostics.py", "F2 per-session error isolation", r'''            for active_s in list(self.sessions_by_iid.values()):
                active_s.poll_hardware(now)
''', r'''            for active_s in list(self.sessions_by_iid.values()):
                try:
                    active_s.poll_hardware(now)
                except Exception:
                    log_runtime_error(f"poll_hardware [{active_s.name}]")
''')

E("core/diagnostics.py", "F2 log poll loop errors", r'''    def _poll_loop(self) -> None:
        while not self._stop_evt.is_set():
            try:
                self.poll_once()
            except Exception:
                pass
            time.sleep(0.001)
''', r'''    def _poll_loop(self) -> None:
        while not self._stop_evt.is_set():
            try:
                self.poll_once()
            except Exception:
                log_runtime_error("poll_once")
            time.sleep(0.001)
''')

E("core/diagnostics.py", "F3 cached QC history method", r'''    def get_ui_snapshot(self) -> dict:
''', r'''    def _cached_qc_history(self, sess: ControllerSession | None, now: float) -> list[dict]:
        """qc_history.json used to be re-read and parsed on EVERY 16 ms UI frame while holding the poll lock."""
        if sess is None:
            return []
        key = sess.device_qc_key()
        stamp = sess.last_report_path
        if key != self._qc_cache_key or stamp != self._qc_cache_stamp or (now - self._qc_cache_ts) > 5.0:
            try:
                self._qc_cache = load_qc_history_for_device(self.settings.resolve_reports_dir(), key)[-15:]
            except Exception:
                self._qc_cache = []
            self._qc_cache_key = key
            self._qc_cache_stamp = stamp
            self._qc_cache_ts = now
        return self._qc_cache

    def get_ui_snapshot(self) -> dict:
''')

E("core/diagnostics.py", "F3 use cached QC history", r'''                "qc_history": load_qc_history_for_device(
                    self.settings.resolve_reports_dir(), sess.device_qc_key()
                )[-15:] if sess else [],
''', r'''                "qc_history": self._cached_qc_history(sess, now),
''')

# ---------------------------------------------------------------- main.py
E("main.py", "F16 import time", r'''import os
import sys
from dataclasses import asdict
''', r'''import os
import sys
import time
from dataclasses import asdict
''')

E("main.py", "F2 import logger", r'''from core.diagnostics import ControllerManager
''', r'''from core.diagnostics import ControllerManager, log_runtime_error
''')

E("main.py", "F16 profile edit action set", r'''def resolve_ui_index() -> Path:
''', r'''PROFILE_EDIT_ACTIONS = {"ds4_update_profile", "ds4_set_remap", "ds4_remove_remap", "ds4_clear_remaps"}


def resolve_ui_index() -> Path:
''')

E("main.py", "F2/F3 run_action wrapper + audio outside lock", r'''    def run_action(self, action: str, value=None) -> dict:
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
''', r'''    def run_action(self, action: str, value=None) -> dict:
        """Exceptions used to vanish inside the WebView (debug=False); now they are logged and returned."""
        try:
            return self._run_action(action, value)
        except Exception as exc:
            log_runtime_error(f"run_action({action!r})")
            return {"ok": False, "message": f"{type(exc).__name__}: {exc}"}

    def _run_action(self, action: str, value=None) -> dict:
        # Audio work (mixer init, tone synthesis, mic thread join) takes 50-600 ms:
        # read what we need under the lock, then do the slow part WITHOUT stalling 1000 Hz polling.
        if action in ("audio_tone", "mic_toggle"):
            with self._mgr._lock:
                a_sess = self._mgr.active_session
                fam = a_sess.family if a_sess else ""
                bus = a_sess.bus if a_sess else ""
            if action == "audio_tone":
                msg = self._mgr.audio.play_stereo_test(family=fam, bus=bus)
                return {"ok": True, "message": msg}
            self._mgr.mic.toggle(family=fam, bus=bus)
            return {"ok": True}

        with self._mgr._lock:
            sess = self._mgr.active_session

            if not sess:
''')

E("main.py", "F16 mark profiles dirty for autosave", r'''            elif action == "ds4_clear_remaps":
                sess.active_ds4_profile.remaps.clear()

        return {"ok": True}
''', r'''            elif action == "ds4_clear_remaps":
                sess.active_ds4_profile.remaps.clear()

            if action in PROFILE_EDIT_ACTIONS:
                # Debounced autosave: the housekeeping thread writes ~0.8 s after the last edit.
                sess._profiles_dirty_since = time.perf_counter()

        return {"ok": True}
''')

E("main.py", "F2 optional devtools via AURAFORGE_DEBUG=1", r'''        webview.start(debug=False, http_server=True)
''', r'''        webview.start(debug=os.environ.get("AURAFORGE_DEBUG") == "1", http_server=True)
''')

# ---------------------------------------------------------------- ui/app.js
E("ui/app.js", "F17 safer keyboard shortcuts", r'''window.addEventListener("keydown", (e) => {
  if (e.target && (e.target.tagName === "INPUT" || e.target.tagName === "SELECT")) return;
''', r'''window.addEventListener("keydown", (e) => {
  if (e.target && (e.target.tagName === "INPUT" || e.target.tagName === "SELECT")) return;
  // Ctrl/Alt combos (Ctrl+R reload, Ctrl+A select-all) must not fire Reset / Auto-Test.
  if (e.ctrlKey || e.altKey || e.metaKey || e.repeat) return;
  // Space/Enter on a focused button already clicks it; don't ALSO calibrate / export.
  if ((e.key === " " || e.key === "Enter") && e.target && e.target.tagName === "BUTTON") return;
''')

E("ui/app.js", "F17 hide stale status banner on disconnect", r'''    document.getElementById("transportBanner").classList.add("hidden");
    return;
  }
''', r'''    document.getElementById("transportBanner").classList.add("hidden");
    document.getElementById("statusBanner").classList.add("hidden");
    return;
  }
''')

# ---------------------------------------------------------------- build_release.bat / installer.iss
E("build_release.bat", "F18 run from script folder", r'''@echo off
''', r'''@echo off
cd /d "%~dp0"
''')

E("build_release.bat", "F18 verify bundled files", r'''echo [OK] Standalone build ready at: dist\AURAForge\AURAForge.exe''', r'''echo.
echo Verifying bundled runtime files...
set "AF_MISSING=0"
for %%F in ("ui\index.html" "assets\auraforge.ico" "drivers\ViGEmBus_Setup.exe" "drivers\HidHide_Setup.exe" "pygame\SDL2.dll" "vgamepad\win\vigem\client\x64\ViGEmClient.dll") do (
    if not exist "dist\AURAForge\_internal\%%~F" (
        echo [CHECK] Not found at expected path: _internal\%%~F
        set "AF_MISSING=1"
    )
)
if "%AF_MISSING%"=="1" echo [WARN] Some expected files were not found - inspect dist\AURAForge\_internal manually.
echo [OK] Standalone build ready at: dist\AURAForge\AURAForge.exe''')

E("installer.iss", "F18 uninstall icon", r'''SetupIconFile=assets\auraforge.ico
''', r'''SetupIconFile=assets\auraforge.ico
UninstallDisplayIcon={app}\AURAForge.exe
''')


def load(rel):
    p = ROOT / rel
    raw = p.read_bytes().decode("utf-8")
    bom = raw.startswith("\ufeff")
    if bom:
        raw = raw[1:]
    crlf = "\r\n" in raw
    return {"path": p, "text": raw.replace("\r\n", "\n"), "bom": bom, "crlf": crlf}


def main():
    probe = load("core/diagnostics.py")
    if "def log_runtime_error" in probe["text"]:
        print("[SKIP] Bug Hunt #1 is already applied (log_runtime_error found). Nothing changed.")
        return 0

    files = {}
    errors = []
    for rel, label, old, new in EDITS:
        if rel not in files:
            try:
                files[rel] = load(rel)
            except Exception as exc:
                errors.append(f"{rel}: cannot read ({exc})")
                files[rel] = None
        f = files[rel]
        if f is None:
            continue
        n = f["text"].count(old)
        if n != 1:
            errors.append(f"{rel} :: {label} :: anchor found {n} time(s), expected 1")
            continue
        f["text"] = f["text"].replace(old, new, 1)
        print(f"  [OK] {rel:<24} {label}")

    if errors:
        print("\n[ABORT] These edits did not match the files on disk. NOTHING was written:")
        for e in errors:
            print("   - " + e)
        return 2

    for rel, f in files.items():
        if rel.endswith(".py"):
            try:
                compile(f["text"], rel, "exec")
            except SyntaxError as exc:
                print(f"\n[ABORT] Patched {rel} would not compile: {exc}. NOTHING was written.")
                return 3

    for rel, f in files.items():
        out = f["text"]
        if f["crlf"]:
            out = out.replace("\n", "\r\n")
        if f["bom"]:
            out = "\ufeff" + out
        f["path"].write_bytes(out.encode("utf-8"))
    print(f"\n[DONE] {len(EDITS)} edits applied to {len(files)} files.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
'@

$tmp = Join-Path $env:TEMP "auraforge_bughunt1.py"
[System.IO.File]::WriteAllText($tmp, $py, (New-Object System.Text.UTF8Encoding($false)))
python $tmp $Root
if ($LASTEXITCODE -ne 0) { Write-Host "Patch did not apply - your files are unchanged." -ForegroundColor Red; exit 1 }

# 4) Compile every module
$pyFiles = @("main.py") + (Get-ChildItem core\*.py | ForEach-Object { "core\" + $_.Name })
python -m py_compile @pyFiles
if ($LASTEXITCODE -ne 0) {
    Write-Host "py_compile FAILED. Roll back with:  git checkout -- ." -ForegroundColor Red
    exit 1
}
Write-Host "[OK] All modules compile" -ForegroundColor Green

# 5) Summary + launch
git --no-pager diff --stat
Write-Host ""
Write-Host "Runtime errors now print here AND go to: $env:APPDATA\AURAForge\logs\runtime_errors.log" -ForegroundColor Yellow
Write-Host "Optional WebView devtools:  set AURAFORGE_DEBUG=1 before running python main.py" -ForegroundColor Yellow
Write-Host "If it works:   git add . ; git commit -m ""fix(5.1): bug hunt 1 (F1-F18)""" -ForegroundColor Cyan
Write-Host "If it breaks:  git checkout -- ." -ForegroundColor Cyan
Write-Host "Launching AURAForge..." -ForegroundColor Cyan
python main.py