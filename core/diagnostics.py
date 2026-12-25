"""
AURAForge Gamepad Suite - ~1000 Hz Hardware Polling Session & Multi-Controller Manager.
Includes Stage 4.5 Upgrades:
  - Live USB/BT Transport Watchdog (0.75s idle re-probe + automatic USB hot-upgrade)
  - Charge-only USB cable / dual-enumeration diagnostic telemetry
  - 100% Wireless Bluetooth DSX & ViGEmBus parity + Wireless Haptic Actuator Test
  - Custom Adaptive Trigger Tuners (Start Position & Force Strength)
  - 5-Second Rolling Resting Drift Sparkline (20 Hz oscilloscope buffer)
  - Physical Button Auto-Select for Guided Visual Button Remapper
  - 1-Click Apply Recommended Deadzone to Active Virtual Profile
"""

from __future__ import annotations

import colorsys
import ctypes
import datetime
import math
import statistics
import sys
import threading
import time
from collections import deque
from dataclasses import asdict, dataclass, field

from core import configure_sdl_environment

configure_sdl_environment()
import pygame

try:
    import pygame._sdl2.controller as sdl2_ctrl
    HAS_SDL2_CTRL = True
except Exception:
    sdl2_ctrl = None
    HAS_SDL2_CTRL = False

from core.driver_setup import check_vigembus_status
from core.ds4_emulator import (
    DS4_CURVE_TYPES,
    DS4_GYRO_MODES,
    DS4_IDLE_OPTIONS,
    DS4_LIGHTBAR_MODES,
    DS4_REMAP_TARGETS,
    DS4_TOUCH_MODES,
    DS4Profile,
    DS4WindowsEmulator,
    HAS_VGAMEPAD,
    build_builtin_ds4_profiles,
    load_profiles_from_disk,
    sample_stick_curve_points,
    save_profiles_to_disk,
)
from core.dualsense_hid import (
    DS5_TRIGGER_ORDER,
    DualSenseCompositor,
    HAS_HIDAPI,
)
from core.hardware import (
    AudioToneTester,
    HidHideManager,
    SDL2Bridge,
    SDL_SENSOR_ACCEL,
    SDL_SENSOR_GYRO,
    Win32InputBridge,
    WinMMMicMeter,
    detect_connection_bus,
    detect_controller_family,
    guess_axis_label,
    guess_button_label,
    inspect_authenticity,
    parse_vid_pid_from_guid,
    scan_conflicting_processes,
)
from core.reports import (
    append_qc_history,
    export_debug_log,
    load_qc_history_for_device,
    write_report_bundle,
)
from core.settings import AppSettings, get_appdata_dir

EV_TP_DOWN = getattr(pygame, "CONTROLLERTOUCHPADDOWN", None)
EV_TP_MOTION = getattr(pygame, "CONTROLLERTOUCHPADMOTION", None)
EV_TP_UP = getattr(pygame, "CONTROLLERTOUCHPADUP", None)
EV_BATTERY = getattr(pygame, "JOYBATTERYUPDATED", None)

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

REMAP_SVG_ALIAS = {
    "A": "Cross", "B": "Circle", "X": "Square", "Y": "Triangle",
    "LB": "L1", "RB": "R1", "LS": "L3", "RS": "R3",
    "Back": "Share", "Create": "Share", "Start": "Options", "Guide": "PS",
}


def format_power_level(raw: str, bus: str, ds_pct: int = -1, ds_state: str = "") -> str:
    if ds_pct >= 0:
        return f"{ds_pct}% ({ds_state})"
    low = raw.lower().strip()
    mapping = {
        "wired": "Wired (USB)",
        "max": "Full (100%)",
        "full": "Full (80-100%)",
        "medium": "Medium (40-75%)",
        "low": "Low (10-35%)",
    }
    if low in mapping:
        return mapping[low]
    return "USB Active" if bus == "USB" else ("BT Active" if bus == "BT" else "Active")


def format_rumble_short(code: str) -> str:
    return {
        "UNTESTED": "Untested",
        "AWAITING_CONFIRM": "Confirm Vibe?",
        "SUPPORTED_FELT": "OK (Confirmed)",
        "SUPPORTED_COMMAND_OK": "Cmd OK (Auto)",
        "NO_RESPONSE": "FAIL (No Vibe)",
        "UNSUPPORTED": "Unsupported",
    }.get(code, code[:16])


@dataclass
class AxisStats:
    index: int
    label: str = ""
    current: float = 0.0
    min_val: float = 0.0
    max_val: float = 0.0
    is_trigger: bool = False
    target_rest: float = 0.0
    rest_mean: float = 0.0
    rest_jitter: float = 0.0
    rest_stdev: float = 0.0
    calibrated: bool = False
    settled_offset: float = 0.0
    stationary_since: float = 0.0
    was_deflected: bool = False
    calib_samples: list[float] = field(default_factory=list)
    unique_values: set[int] = field(default_factory=set)

    @property
    def drift(self) -> float:
        base_drift = abs(self.rest_mean - self.target_rest) if self.calibrated else 0.0
        return max(base_drift, self.settled_offset)

    @property
    def span_pct(self) -> float:
        return min(100.0, max(0.0, ((self.max_val - self.min_val) / 2.0) * 100.0))

    @property
    def full_range_hit(self) -> bool:
        return self.min_val <= -0.95 and self.max_val >= 0.95

    @property
    def effective_bits(self) -> float:
        n = len(self.unique_values)
        return round(math.log2(n), 2) if n >= 2 else 0.0

    def status(self, warn_pct: float = 5.0, fail_pct: float = 10.0, hands_off_only: bool = False) -> str:
        d_pct = self.drift * 100.0
        if d_pct > fail_pct:
            return "FAIL"
        if d_pct > warn_pct:
            return "WARN"
        if not hands_off_only and not self.full_range_hit:
            return "WARN"
        return "PASS"


@dataclass
class ButtonStats:
    index: int
    label: str = ""
    pressed: bool = False
    press_count: int = 0
    chatter_count: int = 0
    stuck_at_idle: bool = False
    marked_dead: bool = False
    last_press_time: float = 0.0
    last_release_time: float = 0.0
    last_hold_ms: float = 0.0
    min_hold_ms: float = 0.0
    fastest_gap_ms: float = 0.0

    @property
    def display_name(self) -> str:
        return f"B{self.index} {self.label}".strip()

    @property
    def fastest_gap_ms_str(self) -> str:
        return f"{self.fastest_gap_ms:.1f} ms" if self.fastest_gap_ms > 0.0 else "Clean"

    def status(self, hands_off_only: bool = False) -> str:
        if self.stuck_at_idle or self.marked_dead or self.chatter_count >= 2:
            return "FAIL"
        if self.chatter_count == 1:
            return "WARN"
        if self.press_count == 0:
            return "PASS" if hands_off_only else "WARN"
        return "PASS"


@dataclass
class HatStats:
    index: int
    current: tuple[int, int] = (0, 0)
    hit_up: bool = False
    hit_down: bool = False
    hit_left: bool = False
    hit_right: bool = False
    stuck_at_idle: bool = False

    @property
    def covered_count(self) -> int:
        return sum([self.hit_up, self.hit_down, self.hit_left, self.hit_right])

    def status(self, hands_off_only: bool = False) -> str:
        if self.stuck_at_idle:
            return "FAIL"
        return "PASS" if (hands_off_only or self.covered_count == 4) else "WARN"


@dataclass
class TouchpadStats:
    supported: bool = False
    touch_downs: int = 0
    motion_events: int = 0
    max_fingers: int = 0
    active_fingers: dict[int, tuple[float, float]] = field(default_factory=dict)
    trail: list[tuple[float, float, int]] = field(default_factory=list)
    quadrants: set[str] = field(default_factory=set)
    min_x: float = 1.0
    max_x: float = 0.0
    min_y: float = 1.0
    max_y: float = 0.0

    def on_touch(self, kind: str, finger: int, x: float, y: float) -> bool:
        x = max(0.0, min(1.0, x))
        y = max(0.0, min(1.0, y))
        if kind == "up":
            self.active_fingers.pop(finger, None)
            return False
        if kind == "down" and x < 0.002 and y < 0.002 and self.motion_events == 0:
            return False

        self.supported = True
        if kind == "down":
            self.touch_downs += 1
        else:
            self.motion_events += 1

        self.active_fingers[finger] = (x, y)
        self.max_fingers = max(self.max_fingers, len(self.active_fingers))
        self.min_x = min(self.min_x, x)
        self.max_x = max(self.max_x, x)
        self.min_y = min(self.min_y, y)
        self.max_y = max(self.max_y, y)

        q_x = "L" if x < 0.5 else "R"
        q_y = "T" if y < 0.5 else "B"
        self.quadrants.add(q_y + q_x)

        if not self.trail or math.hypot(x - self.trail[-1][0], y - self.trail[-1][1]) > 0.02:
            self.trail.append((x, y, finger))
            if len(self.trail) > 160:
                self.trail.pop(0)
        return True

    @property
    def span_x_pct(self) -> float:
        return round((self.max_x - self.min_x) * 100.0, 1) if self.max_x >= self.min_x else 0.0

    @property
    def span_y_pct(self) -> float:
        return round((self.max_y - self.min_y) * 100.0, 1) if self.max_y >= self.min_y else 0.0

    def status(self, hands_off_only: bool = False) -> str:
        if not self.supported or hands_off_only:
            return "PASS"
        return "PASS" if len(self.quadrants) == 4 else "WARN"


@dataclass
class MotionSensorStats:
    gyro_supported: bool = False
    accel_supported: bool = False
    source: str = "None"
    gyro: tuple[float, float, float] = (0.0, 0.0, 0.0)
    accel: tuple[float, float, float] = (0.0, 9.81, 0.0)
    pitch_deg: float = 0.0
    roll_deg: float = 0.0
    peak_gyro_dps: float = 0.0
    rest_gyro_drift_dps: float = 0.0
    motion_verified: bool = False
    calib_samples: list[float] = field(default_factory=list)

    def update(self, gyro: tuple[float, float, float] | None, accel: tuple[float, float, float] | None, calibrating: bool) -> None:
        if gyro is not None:
            self.gyro = gyro
            mag_dps = math.degrees(math.sqrt(gyro[0] ** 2 + gyro[1] ** 2 + gyro[2] ** 2))
            if calibrating:
                self.calib_samples.append(mag_dps)
            else:
                self.peak_gyro_dps = max(self.peak_gyro_dps, mag_dps)
                if mag_dps > 35.0:
                    self.motion_verified = True
        if accel is not None:
            self.accel = accel
            ax, ay, az = accel
            self.roll_deg = math.degrees(math.atan2(ax, math.hypot(ay, az) + 1e-6))
            self.pitch_deg = math.degrees(math.atan2(-az, math.hypot(ax, ay) + 1e-6))

    def finish_calibration(self) -> None:
        if self.calib_samples:
            self.rest_gyro_drift_dps = round(statistics.fmean(self.calib_samples), 2)

    def status(self, warn_dps: float = 1.5, fail_dps: float = 4.0, hands_off_only: bool = False) -> str:
        if not (self.gyro_supported or self.accel_supported):
            return "N/A"
        if self.rest_gyro_drift_dps > fail_dps:
            return "FAIL"
        if self.rest_gyro_drift_dps > warn_dps:
            return "WARN"
        if not hands_off_only and self.gyro_supported and not self.motion_verified:
            return "WARN"
        return "PASS"


@dataclass
class PollingAnalyzer:
    last_ts: float = 0.0
    intervals_ms: deque = field(default_factory=lambda: deque(maxlen=600))
    peak_hz: float = 0.0
    recent_ts: deque = field(default_factory=lambda: deque(maxlen=400))

    def record(self, now: float) -> None:
        if self.last_ts > 0.0:
            dt_ms = (now - self.last_ts) * 1000.0
            if dt_ms < 0.45:
                return
            if dt_ms <= 45.0:
                self.intervals_ms.append(round(dt_ms, 3))
        self.last_ts = now
        self.recent_ts.append(now)
        cutoff = now - 0.50
        while self.recent_ts and self.recent_ts[0] < cutoff:
            self.recent_ts.popleft()
        if len(self.recent_ts) >= 12:
            span = self.recent_ts[-1] - self.recent_ts[0]
            if span >= 0.05:
                hz = min(2000.0, (len(self.recent_ts) - 1) / span)
                if hz > self.peak_hz:
                    self.peak_hz = round(hz, 0)

    def summary(self) -> dict[str, float | int]:
        vals = list(self.intervals_ms)
        if len(vals) < 10:
            return {
                "samples": len(vals), "avg_hz": 0.0, "peak_hz": round(self.peak_hz, 0),
                "mean_ms": 0.0, "jitter_ms": 0.0, "outliers": 0,
            }
        mean_ms = statistics.fmean(vals)
        med_ms = statistics.median(vals)
        jitter_ms = statistics.pstdev(vals)
        thresh = max(med_ms * 2.0, med_ms + 4.0)
        outliers = sum(1 for x in vals if x > thresh)
        avg_hz = round(1000.0 / mean_ms, 1) if mean_ms > 0 else 0.0
        return {
            "samples": len(vals),
            "avg_hz": avg_hz,
            "peak_hz": round(self.peak_hz, 0),
            "mean_ms": round(mean_ms, 2),
            "jitter_ms": round(jitter_ms, 2),
            "outliers": outliers,
        }


@dataclass
class StickCircularity:
    name: str
    ax_x: int
    ax_y: int
    bins: list[float] = field(default_factory=lambda: [0.0] * 36)
    trace: list[tuple[float, float]] = field(default_factory=list)

    def record(self, x: float, y: float) -> None:
        r = math.hypot(x, y)
        if not self.trace or math.hypot(x - self.trace[-1][0], y - self.trace[-1][1]) > 0.04:
            self.trace.append((round(x, 3), round(y, 3)))
            if len(self.trace) > 180:
                self.trace.pop(0)
        if r >= 0.70:
            angle = (math.degrees(math.atan2(y, x)) + 360.0) % 360.0
            idx = int(angle // 10) % 36
            if r > self.bins[idx]:
                self.bins[idx] = round(r, 4)

    @property
    def sectors_filled(self) -> int:
        return sum(1 for b in self.bins if b > 0.0)

    @property
    def avg_error_pct(self) -> float | None:
        filled = [b for b in self.bins if b > 0.0]
        if len(filled) < 24:
            return None
        return (sum(abs(b - 1.0) for b in filled) / len(filled)) * 100.0

    @property
    def max_radius(self) -> float:
        return max(self.bins) if any(self.bins) else 0.0


@dataclass
class AutoStepRecord:
    stage: str
    status: str
    detail: str


class ControllerSession:
    def __init__(
        self,
        joy: pygame.joystick.JoystickType,
        joy_index: int,
        sdl: SDL2Bridge,
        win_input: Win32InputBridge,
        hidhide: HidHideManager,
        settings: AppSettings,
        claimed_hid_paths: set[str] | None = None,
    ) -> None:
        self.sdl = sdl
        self.win_input = win_input
        self.hidhide = hidhide
        self.settings = settings
        self.ds_comp = DualSenseCompositor(sdl_fallback=sdl)

        self._profiles_path = get_appdata_dir() / "ds4_profiles.json"
        self.ds4_profiles: list[DS4Profile] = load_profiles_from_disk(self._profiles_path)
        self.ds4_prof_idx: int = 0
        self.ds4_emu = DS4WindowsEmulator(win_input, hidhide=hidhide)
        self.ds4_selected_btn: str = "Cross"
        self.ds4_listen_physical_btn: bool = False
        self.ds4_status_msg: str = "Ready"
        self.wireless_haptic_status: str = ""

        self._generic_last_rumble: tuple[int, int] = (0, 0)
        self._generic_last_push: float = 0.0
        self._prev_hid_fingers: set[int] = set()
        self._last_hid_probe_ts: float = 0.0
        self._last_usb_upgrade_check: float = 0.0
        self._last_usb_scan_ts: float = 0.0
        self._usb_upgrade_pending: bool = False
        self._profiles_dirty_since: float = 0.0
        self._drift_history: deque = deque(maxlen=100)
        self._last_spark_ts: float = 0.0

        self._init_state(joy, joy_index, claimed_hid_paths=claimed_hid_paths)

    def _sync_dualsense_metadata(self) -> None:
        """Dynamically updates bus (USB vs BT), serial, BDM rev, auth, sensors, and battery after HID open/hot-swap."""
        t = self.ds_comp.telemetry
        if t.connected:
            self.bus = "BT" if t.is_bluetooth else "USB"
            if t.mac_address != "Unavailable":
                self.serial = t.mac_address
            if t.fw_version:
                self.firmware_ver = t.fw_version
            if t.board_revision and t.board_revision != "Unknown":
                self.board_revision = t.board_revision
            if t.build_date:
                self.fw_build_date = t.build_date
            self.motion.gyro_supported = True
            self.motion.accel_supported = True
            self.motion.source = f"Direct HID ({'BT 0x31' if t.is_bluetooth else 'USB 0x02'})"
            self.led_supported = True
            self.touchpad.supported = True
            self.trigger_effect_status = self.ds_comp.last_status
        else:
            self.bus = detect_connection_bus(self.guid, is_bt_hid=False)
        self.auth_status, self.auth_verdict = inspect_authenticity(
            self.vid, self.pid, self.serial, self.family,
            board_rev=self.board_revision, fw_ver=self.firmware_ver,
        )
        self.refresh_power()

    def reprobe_transport(self, claimed_paths: set[str] | None = None) -> bool:
        if self.family != "PS5":
            return False
        now = time.perf_counter()
        self._last_hid_probe_ts = now
        self._last_usb_upgrade_check = now
        ok = self.ds_comp.open(target_serial=self.serial, claimed_paths=claimed_paths)
        self._sync_dualsense_metadata()
        return ok

    def _init_state(
        self,
        joy: pygame.joystick.JoystickType,
        joy_index: int,
        claimed_hid_paths: set[str] | None = None,
        reopen_hid: bool = True,
    ) -> None:
        self.joy = joy
        self.joy_index = joy_index
        self.instance_id = joy.get_instance_id()
        self.name = joy.get_name()
        self.guid = self._safe_call(joy.get_guid, "Unknown")
        self.family = detect_controller_family(self.name, self.guid)

        self.sdl_ctrl = None
        if HAS_SDL2_CTRL:
            try:
                self.sdl_ctrl = sdl2_ctrl.Controller.from_joystick(joy)
            except Exception:
                self.sdl_ctrl = None
        self.sdl_ptr = self.sdl.open_or_get_controller(joy_index, self.instance_id)
        self.ds_comp.attach_sdl_fallback(self.sdl, self.sdl_ptr)

        hw = self.sdl.get_hardware_ids(self.sdl_ptr)
        g_vid, g_pid = parse_vid_pid_from_guid(self.guid)
        self.vid = int(hw["vid"]) or g_vid
        self.pid = int(hw["pid"]) or g_pid
        self.firmware_ver = int(hw["fw"])
        self.fw_build_date = ""
        self.board_revision = "N/A"
        self.serial = str(hw["serial"])

        self.raw_power = self._safe_call(joy.get_power_level, "unknown")
        self.power = "Active"
        self.motion = MotionSensorStats()

        if self.family == "PS5" and reopen_hid:
            self.ds_comp.open(target_serial=self.serial, claimed_paths=claimed_hid_paths)

        t = self.ds_comp.telemetry
        if not t.connected:
            self.motion.gyro_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_GYRO)
            self.motion.accel_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_ACCEL)
            self.motion.source = "SDL2 Sensor API" if (self.motion.gyro_supported or self.motion.accel_supported) else "None"

        self.led_supported = t.connected or self.sdl.has_led(self.sdl_ptr) or self.family in ("PS4", "PS5")
        self.touchpad = TouchpadStats(supported=(self.family in ("PS4", "PS5") or t.connected))
        self._sync_dualsense_metadata()

        self._attach_ts = time.perf_counter()
        self._last_hid_probe_ts = self._attach_ts
        self._last_usb_upgrade_check = self._attach_ts
        self._sensor_retries_done = 0
        self.started_at = datetime.datetime.now()
        self.disconnect_events = 0

        self.axes: list[AxisStats] = []
        for i in range(joy.get_numaxes()):
            v = joy.get_axis(i)
            is_trig = v < -0.75 or (self.family in ("PS4", "PS5", "XBOX") and i in (4, 5))
            self.axes.append(
                AxisStats(
                    index=i,
                    label=guess_axis_label(self.family, i, is_trig),
                    current=v,
                    min_val=v,
                    max_val=v,
                    is_trigger=is_trig,
                    target_rest=-1.0 if is_trig else 0.0,
                    rest_mean=v,
                )
            )

        num_hats = joy.get_numhats()
        self.buttons = [
            ButtonStats(i, label=guess_button_label(self.family, i, num_hats))
            for i in range(joy.get_numbuttons())
        ]
        self.hats = [HatStats(i) for i in range(num_hats)]
        self.sticks: list[StickCircularity] = []
        self._configure_stick_pairs()
        self._drift_history.clear()

        self.polling = PollingAnalyzer()
        self.calibrating = False
        self.calib_start = 0.0
        self.calib_duration = 3.0
        self.calibrated_once = False

        self.rumble_result = "UNTESTED"
        self.rumble_pending_since = 0.0
        self.last_power_check = 0.0
        self.last_report_path = ""

        self.l2_effect = self.ds_comp.state.l2_mode if t.connected else "Off"
        self.r2_effect = self.ds_comp.state.r2_mode if t.connected else "Off"
        self.trigger_effect_status = self.ds_comp.last_status if self.family == "PS5" else "PS5 DualSense Only"
        self.led_mode = "Default"
        self.custom_rgb: tuple[int, int, int] = (0, 80, 255)
        self.last_led_tick = 0.0
        self.ds5_player_leds = 1
        self.ds5_mic_led = 0

        self.touch_mouse_enabled = False
        self.touch_mouse_sens = 1.6
        self._mouse_prev_fingers: dict[int, tuple[float, float]] = {}
        self._mouse_l_down = False
        self._mouse_r_down = False
        self.trigger_haptics_enabled = False

        self.auto_active = False
        self.auto_completed = False
        self.auto_mode = "MANUAL"
        self.auto_queue: list[tuple[str, str]] = []
        self.auto_idx = 0
        self.auto_stage_start = 0.0
        self.auto_prompt = ""
        self.auto_records: list[AutoStepRecord] = []
        self._rumble_phase = 0
        self._led_phase = 0
        self._return_since = 0.0

    @staticmethod
    def _safe_call(fn, default: str = "") -> str:
        try:
            return str(fn())
        except Exception:
            return default

    def close(self) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        self.stop_rumble_safe()
        self.ds_comp.close()

    # ---------------- VIRTUAL MAPPING PROFILES & SERVICE ----------------

    @property
    def active_ds4_profile(self) -> DS4Profile:
        return self.ds4_profiles[self.ds4_prof_idx % len(self.ds4_profiles)]

    def save_ds4_profiles(self) -> None:
        save_profiles_to_disk(self.ds4_profiles, self._profiles_path)
        self.ds4_status_msg = f"Saved '{self.active_ds4_profile.name}'"

    def create_ds4_profile(self, name: str) -> None:
        clean = name.strip() or f"Custom Profile {len(self.ds4_profiles) + 1}"
        self.ds4_profiles.append(DS4Profile(name=clean))
        self.ds4_prof_idx = len(self.ds4_profiles) - 1
        self.save_ds4_profiles()

    def duplicate_ds4_profile(self) -> None:
        src = asdict(self.active_ds4_profile)
        src["name"] = f"{src['name']} (Copy)"
        src["remaps"] = dict(src.get("remaps", {}))
        self.ds4_profiles.append(DS4Profile(**src))
        self.ds4_prof_idx = len(self.ds4_profiles) - 1
        self.save_ds4_profiles()

    def delete_ds4_profile(self) -> None:
        if len(self.ds4_profiles) <= 1:
            self.ds4_status_msg = "Cannot delete the last profile"
            return
        removed = self.ds4_profiles.pop(self.ds4_prof_idx)
        self.ds4_prof_idx = max(0, self.ds4_prof_idx - 1)
        self.save_ds4_profiles()
        self.ds4_status_msg = f"Deleted '{removed.name}'"

    def reset_ds4_profiles(self) -> None:
        self.ds4_profiles = build_builtin_ds4_profiles()
        self.ds4_prof_idx = 0
        self.save_ds4_profiles()
        self.ds4_status_msg = "Reset profiles to defaults"

    def apply_recommended_deadzone_to_profile(self) -> int:
        rec_pct = self.recommended_deadzone_pct()
        dz = round(rec_pct / 100.0, 2)
        prof = self.active_ds4_profile
        prof.ls_deadzone = dz
        prof.rs_deadzone = dz
        self.save_ds4_profiles()
        self.ds4_status_msg = f"Applied {rec_pct}% Recommended Deadzone to '{prof.name}'"
        return rec_pct

    def toggle_ds4_emulator(self) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
            self.ds4_status_msg = "Virtual Mapping Service Stopped"
        else:
            prof = self.active_ds4_profile
            hid_path = self.ds_comp.telemetry.device_path if self.ds_comp.telemetry.connected else ""
            self.ds4_emu.start(
                prof.output_mode,
                hid_device_path=hid_path,
                auto_cloak=self.settings.auto_cloak_hidhide,
            )
            self._apply_ds4_lightbar(prof)
            self.ds4_status_msg = f"Active ({self.bus}): {prof.name}"

    def _apply_ds4_lightbar(self, prof: DS4Profile) -> None:
        if prof.lightbar_mode == "DSX Manual":
            return
        if prof.lightbar_mode == "Battery":
            self.set_led_mode("Battery")
        elif prof.lightbar_mode == "Profile Blue":
            self.set_led_mode("Blue")
        elif prof.lightbar_mode == "Rainbow":
            self.set_led_mode("Rainbow")
        elif prof.lightbar_mode == "Off":
            self.set_led_mode("Off")

    # ---------------- UNIFIED RUMBLE, ADAPTIVE TRIGGERS & LEDS ----------------

    def send_rumble_pulse(self, low: float, high: float, duration_ms: int = 1200) -> bool:
        if self.family == "PS5" and self.ds_comp.telemetry.connected:
            return self.ds_comp.set_game_rumble(low, high, duration_ms)
        ok = False
        try:
            ok = bool(self.joy.rumble(low, high, duration_ms))
        except Exception:
            ok = False
        if not ok and self.sdl_ctrl is not None:
            try:
                ok = bool(self.sdl_ctrl.rumble(low, high, duration_ms))
            except Exception:
                ok = False
        return ok

    def trigger_wireless_haptic_test(self) -> str:
        ok = self.send_rumble_pulse(0.92, 1.0, 700)
        mode_lbl = "Bluetooth 0x31" if self.bus == "BT" else f"{self.bus} HID"
        self.wireless_haptic_status = (
            f"Wireless Actuator Pulse Sent ({mode_lbl})" if ok else "Actuator command blocked"
        )
        return self.wireless_haptic_status

    def stop_rumble_safe(self) -> None:
        if self.family == "PS5" and self.ds_comp.telemetry.connected:
            self.ds_comp.stop_rumble()
            return
        try:
            self.joy.stop_rumble()
        except Exception:
            pass
        if self.sdl_ctrl is not None:
            try:
                self.sdl_ctrl.stop_rumble()
            except Exception:
                pass

    def apply_ps5_triggers(self, l2: str | None = None, r2: str | None = None) -> None:
        if l2 is not None:
            self.l2_effect = l2
        if r2 is not None:
            self.r2_effect = r2
        if self.family != "PS5":
            self.trigger_effect_status = "Requires PS5 DualSense"
            return
        ok = self.ds_comp.set_adaptive_triggers(l2_mode=self.l2_effect, r2_mode=self.r2_effect)
        bus_tag = f"Direct {self.bus}" if self.ds_comp.telemetry.connected else "SDL2"
        self.trigger_effect_status = (
            f"L2={self.l2_effect} / R2={self.r2_effect} ({bus_tag})"
            if ok else "Blocked (close Steam/DS4Windows)"
        )

    def apply_ps5_custom_trigger(self, side: str, start_pos: int, force: int) -> None:
        if self.family != "PS5":
            self.trigger_effect_status = "Requires PS5 DualSense"
            return
        ok = self.ds_comp.set_custom_trigger(side, start_pos, force)
        if side.upper() == "L2":
            self.l2_effect = "Custom"
        else:
            self.r2_effect = "Custom"
        bus_tag = f"Direct {self.bus}" if self.ds_comp.telemetry.connected else "SDL2"
        self.trigger_effect_status = (
            f"Custom {side.upper()} (Start {start_pos}, Force {force}) [{bus_tag}]"
            if ok else "Blocked (close Steam/DS4Windows)"
        )

    def apply_ps5_indicators(self, player_leds: int | None = None, mic_led: int | None = None) -> None:
        if player_leds is not None:
            self.ds5_player_leds = player_leds
        if mic_led is not None:
            self.ds5_mic_led = mic_led
        if self.family == "PS5":
            self.ds_comp.set_leds(player_leds=self.ds5_player_leds, mic_led=self.ds5_mic_led)

    def set_led_mode(self, mode: str, custom_rgb: tuple[int, int, int] | None = None) -> None:
        self.led_mode = mode
        if custom_rgb is not None:
            self.custom_rgb = custom_rgb
            self._push_rgb(*custom_rgb)
            return
        static_colors = {
            "Off": (0, 0, 0), "Red": (255, 0, 0), "Green": (0, 255, 0),
            "Blue": (0, 80, 255), "White": (255, 255, 255), "Default": (0, 80, 255),
            "Purple": (147, 51, 234), "Cyan": (6, 182, 212), "Orange": (249, 115, 22),
        }
        if mode in static_colors:
            self.custom_rgb = static_colors[mode]
            self._push_rgb(*self.custom_rgb)
        elif mode == "Battery":
            self._push_battery_led()

    def _push_rgb(self, r: int, g: int, b: int) -> bool:
        if self.family == "PS5":
            return self.ds_comp.set_leds(rgb=(r, g, b))
        return self.sdl.set_led(self.sdl_ptr, r, g, b)

    def _push_battery_led(self) -> None:
        t = self.ds_comp.telemetry
        if t.connected and t.battery_pct >= 0:
            if t.battery_pct >= 65:
                self._push_rgb(0, 220, 60)
            elif t.battery_pct >= 30:
                self._push_rgb(245, 165, 0)
            else:
                self._push_rgb(235, 30, 30)
            return
        low = self.raw_power.lower()
        if low in ("max", "full", "wired"):
            self._push_rgb(0, 220, 60)
        elif low == "medium":
            self._push_rgb(245, 165, 0)
        elif low == "low":
            self._push_rgb(235, 30, 30)
        else:
            self._push_rgb(56, 189, 248)

    # ---------------- HELPERS & CALIBRATION ----------------

    def refresh_power(self) -> None:
        raw = self._safe_call(self.joy.get_power_level, self.raw_power)
        if raw.lower() not in ("unknown", "empty") or self.raw_power.lower() in ("unknown", "empty"):
            self.raw_power = raw
        t = self.ds_comp.telemetry
        self.power = format_power_level(self.raw_power, self.bus, t.battery_pct if t.connected else -1, t.battery_state)

    def _configure_stick_pairs(self) -> None:
        centered = [a.index for a in self.axes if not a.is_trigger]
        self.sticks.clear()
        if len(centered) >= 2:
            self.sticks.append(StickCircularity("Left Stick", centered[0], centered[1]))
        if len(centered) >= 4:
            self.sticks.append(StickCircularity("Right Stick", centered[2], centered[3]))

    def stick_axis_indices(self) -> set[int]:
        return {idx for st in self.sticks for idx in (st.ax_x, st.ax_y)}

    def aux_axes(self) -> list[AxisStats]:
        s_idx = self.stick_axis_indices()
        return [a for a in self.axes if a.index not in s_idx]

    def _is_stick_click_deflected(self, btn_label: str) -> bool:
        if btn_label in ("L3", "LS") and len(self.sticks) >= 1:
            st = self.sticks[0]
            return math.hypot(self.axes[st.ax_x].current, self.axes[st.ax_y].current) > 0.70
        if btn_label in ("R3", "RS") and len(self.sticks) >= 2:
            st = self.sticks[1]
            return math.hypot(self.axes[st.ax_x].current, self.axes[st.ax_y].current) > 0.70
        return False

    def trigger_rumble(self) -> None:
        if self.send_rumble_pulse(1.0, 1.0, 1200):
            self.rumble_result = "AWAITING_CONFIRM"
            self.rumble_pending_since = time.perf_counter()
        else:
            self.rumble_result = "UNSUPPORTED"
            self.rumble_pending_since = 0.0

    def confirm_rumble(self, felt: bool) -> None:
        self.rumble_result = "SUPPORTED_FELT" if felt else "NO_RESPONSE"
        self.rumble_pending_since = 0.0
        self.stop_rumble_safe()
        if self.current_auto_stage_id() == "RUMBLE_CONFIRM":
            self._advance_auto_stage(
                "PASS" if felt else "FAIL",
                "Physical dual-motor vibration confirmed." if felt else "Rumble sent, but user felt NO vibration.",
            )

    def start_calibration(self) -> None:
        self.calibrating = True
        self.calib_start = time.perf_counter()
        self.motion.calib_samples.clear()
        for a in self.axes:
            a.calib_samples.clear()

    def finish_calibration(self) -> None:
        self.calibrating = False
        self.calibrated_once = True
        self.motion.finish_calibration()
        for a in self.axes:
            if not a.calib_samples:
                continue
            mean_val = statistics.fmean(a.calib_samples)
            a.rest_mean = mean_val
            a.rest_jitter = max(a.calib_samples) - min(a.calib_samples)
            a.rest_stdev = statistics.pstdev(a.calib_samples) if len(a.calib_samples) > 1 else 0.0
            if mean_val < -0.75 or (self.family in ("PS4", "PS5", "XBOX") and a.index in (4, 5)):
                a.is_trigger = True
                a.target_rest = -1.0
            else:
                a.is_trigger = False
                a.target_rest = 0.0
            a.label = guess_axis_label(self.family, a.index, a.is_trigger)
            a.calibrated = True
            a.settled_offset = 0.0
        self._configure_stick_pairs()

    def _release_tool_mouse(self) -> None:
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

    # ---------------- TOUCHPAD & TRIGGER HAPTICS ----------------

    def on_touchpad_event(self, kind: str, finger: int, x: float, y: float, now: float) -> None:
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

        ds4_mouse = self.ds4_emu.active and self.active_ds4_profile.touchpad_mode == "Mouse + Scroll"
        mouse_on = (self.touch_mouse_enabled or ds4_mouse) and not self.auto_active
        if not mouse_on:
            self._mouse_prev_fingers.clear()
            return

        if kind == "up":
            self._mouse_prev_fingers.pop(finger, None)
            return
        if not valid:
            return
        if kind == "down" or finger not in self._mouse_prev_fingers:
            self._mouse_prev_fingers[finger] = (x, y)
            return

        px, py = self._mouse_prev_fingers[finger]
        self._mouse_prev_fingers[finger] = (x, y)
        dx, dy = x - px, y - py
        sens = self.active_ds4_profile.touchpad_sens if ds4_mouse else self.touch_mouse_sens
        if len(self.touchpad.active_fingers) >= 2:
            if finger == 0 and abs(dy) > 0.006:
                self.win_input.scroll(int(-dy * 900))
        else:
            scale = 1150.0 * sens
            self.win_input.move_relative_float(dx * scale, dy * scale * 0.68)

    def _update_generic_trigger_haptics(self, l2_norm: float, r2_norm: float, now: float) -> None:
        def shape(v: float) -> int:
            if v < 0.04:
                return 0
            return int(min(1.0, 0.12 + 0.88 * (v ** 1.6)) * 255)

        lv, rv = shape(l2_norm), shape(r2_norm)
        if self.settings.trigger_haptics_mode == "Balanced":
            pk = max(lv, rv)
            nl, nr = int(pk * 0.85), pk
        else:
            nl, nr = lv, rv

        pl, pr = self._generic_last_rumble
        if nl == 0 and nr == 0:
            if pl != 0 or pr != 0:
                self._generic_last_rumble = (0, 0)
                self.stop_rumble_safe()
            return
        if abs(nl - pl) >= 8 or abs(nr - pr) >= 8 or (now - self._generic_last_push) >= 0.25:
            self._generic_last_rumble = (nl, nr)
            self._generic_last_push = now
            self.send_rumble_pulse(nl / 255.0, nr / 255.0, 360)

    # ---------------- ~1000 HZ HARDWARE POLLING ----------------

    def poll_hardware(self, now: float) -> None:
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
        if not t.connected and not self.motion.gyro_supported and self._sensor_retries_done < 2:
            age = now - self._attach_ts
            if (self._sensor_retries_done == 0 and age >= 0.5) or (self._sensor_retries_done == 1 and age >= 1.5):
                self._sensor_retries_done += 1
                self.sdl_ptr = self.sdl.open_or_get_controller(self.joy_index, self.instance_id)
                self.motion.gyro_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_GYRO)
                self.motion.accel_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_ACCEL)
                if self.motion.gyro_supported or self.motion.accel_supported:
                    self.motion.source = "SDL2 Sensor API"

        # SDL2 sensor path (non-Direct-HID controllers)
        if not t.connected and (self.motion.gyro_supported or self.motion.accel_supported):
            g = self.sdl.read_sensor(self.sdl_ptr, SDL_SENSOR_GYRO) if self.motion.gyro_supported else None
            ac = self.sdl.read_sensor(self.sdl_ptr, SDL_SENSOR_ACCEL) if self.motion.accel_supported else None
            self.motion.update(g, ac, self.calibrating)

        if now - self.last_power_check >= 1.0:
            self.refresh_power()
            self.last_power_check = now
            if self.led_mode == "Battery":
                self._push_battery_led()

        if self.led_mode == "Rainbow" and not self.auto_active and (now - self.last_led_tick) >= 0.066:
            self.last_led_tick = now
            r, g, b = colorsys.hsv_to_rgb((now * 0.25) % 1.0, 1.0, 1.0)
            self._push_rgb(int(r * 255), int(g * 255), int(b * 255))

        if self.rumble_result == "AWAITING_CONFIRM" and (now - self.rumble_pending_since) > 0.35:
            if len(self.buttons) >= 1 and self.joy.get_button(0):
                self.confirm_rumble(True)
            elif len(self.buttons) >= 2 and self.joy.get_button(1):
                self.confirm_rumble(False)

        if self.calibrating:
            any_chg = False
            for a in self.axes:
                v = self.joy.get_axis(a.index)
                if abs(v - a.current) > 0.0002:
                    any_chg = True
                a.current = v
                a.calib_samples.append(v)
            if any_chg and not t.connected:
                self.polling.record(now)
            if now - self.calib_start >= self.calib_duration:
                self.finish_calibration()
            self._record_drift_sparkline(now)
            self._update_auto_test(now)
            return

        any_axis_changed = False
        for a in self.axes:
            val = self.joy.get_axis(a.index)
            delta = abs(val - a.current)
            if delta > 0.0002:
                any_axis_changed = True
            a.current = val
            a.min_val = min(a.min_val, val)
            a.max_val = max(a.max_val, val)
            a.unique_values.add(int(round(val * 32767.0)))

            if abs(val - a.target_rest) > 0.50:
                a.was_deflected = True
                a.stationary_since = 0.0
            elif a.was_deflected:
                if delta < 0.002 and abs(val - a.target_rest) < 0.25:
                    if a.stationary_since == 0.0:
                        a.stationary_since = now
                    elif now - a.stationary_since >= 0.30:
                        a.settled_offset = max(a.settled_offset, abs(val - a.target_rest))
                        a.was_deflected = False
                else:
                    a.stationary_since = 0.0

        if any_axis_changed and not t.connected:
            self.polling.record(now)

        for st in self.sticks:
            st.record(self.axes[st.ax_x].current, self.axes[st.ax_y].current)

        self._record_drift_sparkline(now)

        if self.ds4_listen_physical_btn:
            if len(self.axes) > 4 and self.axes[4].current > 0.35:
                self.ds4_selected_btn = "L2"
            elif len(self.axes) > 5 and self.axes[5].current > 0.35:
                self.ds4_selected_btn = "R2"

        if self.trigger_haptics_enabled and not self.auto_active:
            aux = self.aux_axes()
            if len(aux) >= 2:
                l_norm = max(0.0, min(1.0, (aux[0].current + 1.0) / 2.0))
                r_norm = max(0.0, min(1.0, (aux[1].current + 1.0) / 2.0))
                if self.family == "PS5" and t.connected:
                    self.ds_comp.update_trigger_haptics(l_norm, r_norm, mode=self.settings.trigger_haptics_mode, now=now)
                else:
                    self._update_generic_trigger_haptics(l_norm, r_norm, now)

        ds4_mouse = self.ds4_emu.active and self.active_ds4_profile.touchpad_mode == "Mouse + Scroll"
        mouse_on = (self.touch_mouse_enabled or ds4_mouse) and not self.auto_active
        gap_thresh_ms = self.settings.chatter_gap_ms
        hold_thresh_ms = self.settings.chatter_max_hold_ms

        for b in self.buttons:
            is_down = bool(self.joy.get_button(b.index))
            if is_down and not b.pressed:
                b.press_count += 1
                if self.ds4_listen_physical_btn and b.label:
                    mapped_id = REMAP_SVG_ALIAS.get(b.label, b.label)
                    self.ds4_selected_btn = mapped_id
                if b.last_release_time > 0.0:
                    gap_ms = (now - b.last_release_time) * 1000.0
                    if gap_ms < 250.0:
                        b.fastest_gap_ms = gap_ms if b.fastest_gap_ms == 0.0 else min(b.fastest_gap_ms, gap_ms)
                    if gap_ms < gap_thresh_ms and b.last_hold_ms < hold_thresh_ms:
                        if not self._is_stick_click_deflected(b.label):
                            b.chatter_count += 1
                b.last_press_time = now
            elif not is_down and b.pressed:
                hold_ms = (now - b.last_press_time) * 1000.0
                b.last_hold_ms = hold_ms
                b.min_hold_ms = hold_ms if b.min_hold_ms == 0.0 else min(b.min_hold_ms, hold_ms)
                b.last_release_time = now
            b.pressed = is_down

            if mouse_on:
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

        if not mouse_on:
            self._release_tool_mouse()

        for h in self.hats:
            hx, hy = self.joy.get_hat(h.index)
            h.current = (hx, hy)
            if hy == 1:
                h.hit_up = True
                if self.ds4_listen_physical_btn:
                    self.ds4_selected_btn = "D-Up"
            if hy == -1:
                h.hit_down = True
                if self.ds4_listen_physical_btn:
                    self.ds4_selected_btn = "D-Down"
            if hx == -1:
                h.hit_left = True
                if self.ds4_listen_physical_btn:
                    self.ds4_selected_btn = "D-Left"
            if hx == 1:
                h.hit_right = True
                if self.ds4_listen_physical_btn:
                    self.ds4_selected_btn = "D-Right"

        if self.ds4_emu.active:
            self.ds4_emu.process_frame(self, self.active_ds4_profile, now)

        self._update_auto_test(now)

    def _record_drift_sparkline(self, now: float) -> None:
        if (now - self._last_spark_ts) < 0.05:
            return
        self._last_spark_ts = now
        lx = self.axes[0].current if len(self.axes) > 0 else 0.0
        ly = self.axes[1].current if len(self.axes) > 1 else 0.0
        rx = self.axes[2].current if len(self.axes) > 2 else 0.0
        ry = self.axes[3].current if len(self.axes) > 3 else 0.0
        self._drift_history.append([round(lx, 4), round(ly, 4), round(rx, 4), round(ry, 4)])

    # ---------------- AUTO SELF-TEST & GUIDED FULL TEST ----------------

    def current_auto_stage_id(self) -> str:
        return self.auto_queue[self.auto_idx][0] if (self.auto_active and 0 <= self.auto_idx < len(self.auto_queue)) else ""

    def current_auto_stage_title(self) -> str:
        return self.auto_queue[self.auto_idx][1] if (self.auto_active and 0 <= self.auto_idx < len(self.auto_queue)) else ""

    def start_auto_test(self, guided_full: bool = False) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        self.stop_rumble_safe()
        self._generic_last_rumble = (0, 0)
        self._release_tool_mouse()
        self._init_state(self.joy, self.joy_index, reopen_hid=False)
        self.auto_active = True
        self.auto_completed = False
        self.auto_mode = "GUIDED_FULL" if guided_full else "AUTO_SELF_TEST"
        self.auto_records.clear()

        self.auto_queue = [
            ("IDLE_CHECK", "Electronic Idle Short & Stuck-Switch Check"),
            ("CALIB_DRIFT", "Resting Stick Drift, Bleed & Gyro Drift Scan"),
            ("LED_CYCLE", "RGB Lightbar Channel Sweep (R -> G -> B -> W)"),
            ("RUMBLE_SWEEP", "Dual-Motor Haptic Rumble Auto-Sweep"),
            ("RUMBLE_CONFIRM", "Confirm Physical Rumble Vibration"),
        ]
        if not self.led_supported:
            self.auto_queue = [q for q in self.auto_queue if q[0] != "LED_CYCLE"]
        if guided_full:
            self._append_guided_stages()
        self._enter_auto_stage(0)

    def _append_guided_stages(self) -> None:
        base_ids = {"IDLE_CHECK", "CALIB_DRIFT", "LED_CYCLE", "RUMBLE_SWEEP", "RUMBLE_CONFIRM"}
        self.auto_queue = [q for q in self.auto_queue if q[0] in base_ids]
        for idx, st in enumerate(self.sticks):
            self.auto_queue.append((f"STICK:{idx}", f"{st.name} 360 deg Gate & Re-Center"))
        if self.aux_axes():
            self.auto_queue.append(("TRIGGERS", "Analog Triggers (L2/R2) Full Pull & Return"))
        if self.motion.gyro_supported:
            self.auto_queue.append(("GYRO", "6-Axis Gyroscope Tilt Verification"))
        if self.touchpad.supported:
            self.auto_queue.append(("TOUCHPAD", "Touchpad 4-Corner Capacitive Swipe"))
        if self.hats:
            self.auto_queue.append(("HATS", "D-Pad Hat Switch Directions"))
        if self.buttons:
            self.auto_queue.append(("BUTTONS", "All Digital Buttons & Switch Chatter"))

    def stop_auto_test(self) -> None:
        self.auto_active = False
        self.calibrating = False
        self.stop_rumble_safe()
        self.auto_prompt = "Test cancelled."

    def skip_or_mark_stage(self, mark_failed: bool = False) -> None:
        if not self.auto_active:
            return
        st_id = self.current_auto_stage_id()
        if st_id == "CALIB_DRIFT" and self.calibrating:
            self.calibrating = False
        if st_id in ("RUMBLE_SWEEP", "RUMBLE_CONFIRM"):
            self.stop_rumble_safe()
        if st_id == "BUTTONS":
            unpressed = [b for b in self.buttons if b.press_count == 0]
            if mark_failed:
                for b in unpressed:
                    b.marked_dead = True
                self._advance_auto_stage("FAIL", f"Marked unresponsive: {', '.join(b.display_name for b in unpressed)}")
            else:
                self._advance_auto_stage("WARN", f"Skipped remaining button(s): {', '.join(b.display_name for b in unpressed)}")
            return
        self._advance_auto_stage("FAIL" if mark_failed else "WARN", "Marked broken by user." if mark_failed else "Skipped by user.")

    def _enter_auto_stage(self, idx: int) -> None:
        now = time.perf_counter()
        self.auto_idx = idx
        if idx >= len(self.auto_queue):
            self.auto_active = False
            self.auto_completed = True
            try:
                self.export_reports()
            except Exception as exc:
                self.last_report_path = f"Export failed: {exc}"
            return

        st_id = self.auto_queue[idx][0]
        self.auto_stage_start = now
        self._return_since = 0.0
        self._rumble_phase = 0
        self._led_phase = 0

        if st_id == "IDLE_CHECK":
            self.auto_prompt = "HANDS OFF (1.5s) - Scanning for shorted/stuck switches..."
        elif st_id == "CALIB_DRIFT":
            self.start_calibration()
            self.auto_prompt = "HANDS OFF (3.0s) - Measuring stick drift, trigger bleed & gyro noise..."
        elif st_id == "LED_CYCLE":
            self.auto_prompt = "WATCH LIGHTBAR (1.6s) - Cycling Red -> Green -> Blue -> White..."
        elif st_id == "RUMBLE_SWEEP":
            self.auto_prompt = "HANDS OFF (2.7s) - Sweeping Heavy Left, Light Right, and Both Motors..."
        elif st_id == "RUMBLE_CONFIRM":
            self.rumble_result = "AWAITING_CONFIRM"
            self.rumble_pending_since = now
            self.auto_prompt = "DID IT VIBRATE? Click YES or NO (or press Cross / Circle)."
        elif st_id.startswith("STICK:"):
            s_i = int(st_id.split(":")[1])
            if s_i < len(self.sticks):
                st = self.sticks[s_i]
                st.bins = [0.0] * 36
                st.trace.clear()
                for ax_i in (st.ax_x, st.ax_y):
                    v = self.joy.get_axis(ax_i)
                    self.axes[ax_i].min_val = v
                    self.axes[ax_i].max_val = v
        elif st_id == "GYRO":
            self.motion.motion_verified = False
            self.auto_prompt = "YOUR TURN: Tilt or rotate the controller smoothly to verify 6-axis gyro..."
        elif st_id == "BUTTONS":
            for b in self.buttons:
                b.press_count = 0
                b.chatter_count = 0
                b.min_hold_ms = 0.0
                b.marked_dead = False

    def _advance_auto_stage(self, status: str, detail: str) -> None:
        self.auto_records.append(AutoStepRecord(stage=self.current_auto_stage_title(), status=status, detail=detail))
        self._enter_auto_stage(self.auto_idx + 1)

    def _update_auto_test(self, now: float) -> None:
        if not self.auto_active:
            return
        st_id = self.current_auto_stage_id()
        elapsed = now - self.auto_stage_start

        if st_id == "IDLE_CHECK":
            for b in self.buttons:
                if self.joy.get_button(b.index):
                    b.stuck_at_idle = True
            for h in self.hats:
                if self.joy.get_hat(h.index) != (0, 0):
                    h.stuck_at_idle = True
            if elapsed >= 1.5:
                stuck = [b.display_name for b in self.buttons if b.stuck_at_idle] + [f"Hat #{h.index}" for h in self.hats if h.stuck_at_idle]
                self._advance_auto_stage("FAIL" if stuck else "PASS", f"Stuck ON: {', '.join(stuck)}" if stuck else "0 stuck or shorted switches at rest.")
            return

        if st_id == "CALIB_DRIFT":
            if not self.calibrating:
                if self.auto_mode == "GUIDED_FULL":
                    self._append_guided_stages()
                worst_d = max((a.drift * 100.0 for a in self.axes), default=0.0)
                worst_j = max((a.rest_jitter * 100.0 for a in self.axes), default=0.0)
                g_note = f", Gyro drift {self.motion.rest_gyro_drift_dps:.2f} deg/s" if self.motion.gyro_supported else ""
                fail_d = self.settings.stick_drift_fail_pct
                warn_d = self.settings.stick_drift_warn_pct
                grade = "FAIL" if (worst_d > fail_d or self.motion.rest_gyro_drift_dps > self.settings.gyro_drift_fail_dps) else ("WARN" if worst_d > warn_d else "PASS")
                self._advance_auto_stage(grade, f"Max drift {worst_d:.2f}%, jitter {worst_j:.2f}%, deadzone {self.recommended_deadzone_pct()}%{g_note}.")
            return

        if st_id == "LED_CYCLE":
            colors = [(255, 0, 0, "Red"), (0, 255, 0, "Green"), (0, 80, 255, "Blue"), (255, 255, 255, "White")]
            idx = int(elapsed / 0.4)
            if idx < len(colors) and idx >= self._led_phase:
                r, g, b, cname = colors[idx]
                self._push_rgb(r, g, b)
                self._led_phase = idx + 1
                self.auto_prompt = f"WATCH LIGHTBAR - Testing {cname} LED channel..."
            elif elapsed >= 1.65:
                self._push_rgb(*self.custom_rgb)
                self._advance_auto_stage("PASS", "RGB Lightbar R/G/B/W cycle completed.")
            return

        if st_id == "RUMBLE_SWEEP":
            if self._rumble_phase == 0:
                if not self.send_rumble_pulse(1.0, 0.0, 950):
                    self.rumble_result = "UNSUPPORTED"
                    self.auto_queue = [q for q in self.auto_queue if q[0] != "RUMBLE_CONFIRM"]
                    self._advance_auto_stage("WARN", "Driver blocked rumble (close Steam/DS4Windows).")
                    return
                self._rumble_phase = 1
                self.auto_prompt = "Pulsing Heavy Low-Frequency Motor (Left)..."
            elif elapsed >= 0.9 and self._rumble_phase == 1:
                self.send_rumble_pulse(0.0, 1.0, 950)
                self._rumble_phase = 2
                self.auto_prompt = "Pulsing Light High-Frequency Motor (Right)..."
            elif elapsed >= 1.8 and self._rumble_phase == 2:
                self.send_rumble_pulse(1.0, 1.0, 1000)
                self._rumble_phase = 3
                self.auto_prompt = "Pulsing Combined Dual Rumble Motors..."
            elif elapsed >= 2.8:
                self._advance_auto_stage("PASS", "Low, High, and Combined dual-motor rumble sent.")
            return

        if st_id == "RUMBLE_CONFIRM":
            if self.auto_mode == "AUTO_SELF_TEST":
                rem = max(0.0, 7.0 - elapsed)
                self.auto_prompt = f"DID IT VIBRATE? Click YES or NO - Auto-finish in {rem:.1f}s"
                if elapsed >= 7.0:
                    self.rumble_result = "SUPPORTED_COMMAND_OK"
                    self.rumble_pending_since = 0.0
                    self._advance_auto_stage("PASS", "Rumble commands accepted (hands-off run).")
            return

        if st_id.startswith("STICK:"):
            s_i = int(st_id.split(":")[1])
            st = self.sticks[s_i]
            ax, ay = self.axes[st.ax_x], self.axes[st.ax_y]
            cardinals = ax.min_val <= -0.92 and ax.max_val >= 0.92 and ay.min_val <= -0.92 and ay.max_val >= 0.92
            if cardinals and st.sectors_filled >= 30:
                self.auto_prompt = f"{st.name} 360 deg done! Release stick to center..."
                if math.hypot(ax.current, ay.current) < 0.22:
                    if self._return_since == 0.0:
                        self._return_since = now
                    elif now - self._return_since >= 0.25:
                        err = f"{st.avg_error_pct:.1f}%" if st.avg_error_pct is not None else "N/A"
                        max_d = max(ax.drift, ay.drift) * 100.0
                        self._advance_auto_stage("FAIL" if max_d > self.settings.stick_drift_fail_pct else "PASS", f"360 deg ({st.sectors_filled}/36), Error {err}, Re-center {max_d:.1f}%.")
                else:
                    self._return_since = 0.0
            else:
                self.auto_prompt = f"YOUR TURN: Rotate {st.name} ({ax.label},{ay.label}) full 360 deg along rim ({st.sectors_filled}/30)"
            return

        if st_id == "TRIGGERS":
            aux = self.aux_axes()
            if all(a.full_range_hit for a in aux):
                self.auto_prompt = "Triggers reached 100%! Release completely..."
                if all(abs(a.current - a.target_rest) < 0.20 for a in aux):
                    if self._return_since == 0.0:
                        self._return_since = now
                    elif now - self._return_since >= 0.20:
                        self._advance_auto_stage("PASS", f"All {len(aux)} triggers reached full travel and returned cleanly.")
                else:
                    self._return_since = 0.0
            else:
                rem = [a.label for a in aux if not a.full_range_hit]
                self.auto_prompt = f"YOUR TURN: Pull highlighted triggers fully down & release: {', '.join(rem)}"
            return

        if st_id == "GYRO":
            if self.motion.motion_verified:
                self._advance_auto_stage("PASS", f"6-Axis motion active (Peak {self.motion.peak_gyro_dps:.0f} deg/s, Drift {self.motion.rest_gyro_drift_dps:.2f} deg/s).")
            return

        if st_id == "TOUCHPAD":
            q_cnt = len(self.touchpad.quadrants)
            if q_cnt >= 4 and not self.touchpad.active_fingers:
                self._advance_auto_stage("PASS", f"4/4 Touchpad corners verified ({self.touchpad.span_x_pct:.0f}%x{self.touchpad.span_y_pct:.0f}%, {self.touchpad.max_fingers}F).")
            elif q_cnt >= 4:
                self.auto_prompt = "All 4 corners hit! Lift finger off touchpad..."
            else:
                miss = [q for q in ("TL", "TR", "BL", "BR") if q not in self.touchpad.quadrants]
                self.auto_prompt = f"YOUR TURN: Swipe all 4 corners of Touchpad ({q_cnt}/4 - missing {', '.join(miss)})"
            return

        if st_id == "HATS":
            if all(h.covered_count == 4 for h in self.hats) and all(h.current == (0, 0) for h in self.hats):
                self._advance_auto_stage("PASS", f"All {len(self.hats) * 4} Hat directions verified.")
            else:
                self.auto_prompt = "YOUR TURN: Press Up, Down, Left, Right on the D-Pad..."
            return

        if st_id == "BUTTONS":
            untested = [b for b in self.buttons if b.press_count == 0]
            if not untested:
                if not any(b.pressed for b in self.buttons):
                    bad = [b.display_name for b in self.buttons if b.chatter_count >= 2]
                    self._advance_auto_stage("FAIL" if bad else "PASS", f"Repeated chatter: {', '.join(bad)}" if bad else f"All {len(self.buttons)}/{len(self.buttons)} buttons verified.")
                else:
                    self.auto_prompt = "All buttons detected! Release held button to open report..."
            else:
                preview = ", ".join(b.display_name for b in untested[:6])
                extra = f" (+{len(untested) - 6})" if len(untested) > 6 else ""
                hint = " [B16 MicMute is under PS logo]" if any(b.index == 16 for b in untested) and self.family == "PS5" else ""
                self.auto_prompt = f"Press every highlighted button ({len(untested)} left): {preview}{extra}{hint}"

    # ---------------- REPORTING & UI SNAPSHOT ----------------

    def recommended_deadzone_pct(self) -> int:
        stick_axes = [a for a in self.axes if not a.is_trigger]
        if not stick_axes:
            return 5
        worst = max(a.drift + a.rest_jitter for a in stick_axes)
        return int(min(30, max(3, math.ceil((worst + 0.02) * 100))))

    def device_qc_key(self) -> str:
        return f"{self.guid}_{self.serial}" if self.serial != "Unavailable" else self.guid

    def build_report_data(self) -> dict:
        hands_off_only = self.auto_mode == "AUTO_SELF_TEST" and self.auto_completed
        poll_sum = self.polling.summary()
        warn_d = self.settings.stick_drift_warn_pct
        fail_d = self.settings.stick_drift_fail_pct

        btn_tested = sum(1 for b in self.buttons if b.press_count > 0)
        hat_total = len(self.hats) * 4
        hat_tested = sum(h.covered_count for h in self.hats)
        ax_full = sum(1 for a in self.axes if a.full_range_hit)

        issues: list[str] = []
        warnings: list[str] = []

        if not self.calibrated_once:
            warnings.append("Resting drift calibration was skipped.")
        if self.auth_status == "WARN":
            warnings.append(f"Hardware Authenticity: {self.auth_verdict}")

        for a in self.axes:
            kind = "Trigger" if a.is_trigger else "Stick"
            d_pct = a.drift * 100.0
            if d_pct > fail_d:
                issues.append(f"Axis #{a.index} ({a.label} {kind}) severe resting drift/bleed ({d_pct:.1f}%).")
            elif d_pct > warn_d:
                warnings.append(f"Axis #{a.index} ({a.label} {kind}) moderate resting offset ({d_pct:.1f}%).")
            if not hands_off_only and not a.full_range_hit:
                warnings.append(f"Axis #{a.index} ({a.label}) did not reach full [-1, +1] travel ([{a.min_val:+.2f}, {a.max_val:+.2f}]).")

        if self.motion.gyro_supported and self.motion.rest_gyro_drift_dps > self.settings.gyro_drift_fail_dps:
            issues.append(f"Gyroscope excessive resting drift ({self.motion.rest_gyro_drift_dps:.2f} deg/s).")

        dead_btns = [b.display_name for b in self.buttons if b.marked_dead]
        if dead_btns:
            issues.append(f"Marked broken/unresponsive button(s): {', '.join(dead_btns)}.")

        unpressed_btns = []
        for b in self.buttons:
            if b.stuck_at_idle:
                issues.append(f"{b.display_name} stuck ON at idle.")
            if b.chatter_count >= 2:
                issues.append(f"{b.display_name} repeated mechanical switch chatter ({b.chatter_count} bounces, fastest {b.fastest_gap_ms_str}).")
            elif b.chatter_count == 1:
                warnings.append(f"{b.display_name} had 1 mechanical contact bounce ({b.fastest_gap_ms_str}).")
            if b.press_count == 0 and not b.marked_dead and not hands_off_only:
                unpressed_btns.append(b.display_name)
        if unpressed_btns:
            warnings.append(f"Untested button(s): {', '.join(unpressed_btns)}.")

        if self.touchpad.supported and not hands_off_only and len(self.touchpad.quadrants) < 4:
            warnings.append(f"Touchpad surface swiped {len(self.touchpad.quadrants)}/4 corners.")

        for h in self.hats:
            if h.stuck_at_idle:
                issues.append(f"Hat/D-Pad #{h.index} stuck ON at idle.")
            elif h.covered_count < 4 and not hands_off_only:
                warnings.append(f"Hat/D-Pad #{h.index} tested {h.covered_count}/4 directions.")

        if self.disconnect_events > 0:
            issues.append(f"Controller disconnected {self.disconnect_events} time(s) during testing.")
        if self.rumble_result == "NO_RESPONSE":
            issues.append("Rumble command sent, but user reported NO physical vibration.")
        elif self.rumble_result == "AWAITING_CONFIRM":
            warnings.append("Rumble triggered, but Yes/No confirmation was not clicked.")

        overall = "FAIL" if issues else ("WARN" if warnings else "PASS")
        tp_cov = f"{len(self.touchpad.quadrants)}/4 ({self.touchpad.max_fingers}F)" if self.touchpad.supported else (
            f"{hat_tested}/{hat_total} Hat" if hat_total > 0 else "D-Pad on Buttons"
        )

        return {
            "timestamp": datetime.datetime.now().isoformat(timespec="seconds"),
            "duration_sec": round((datetime.datetime.now() - self.started_at).total_seconds(), 1),
            "test_mode": self.auto_mode,
            "controller": {
                "name": self.name,
                "family": self.family,
                "bus": self.bus,
                "guid": self.guid,
                "vid_pid": f"{self.vid:04X}:{self.pid:04X}",
                "board_revision": self.board_revision,
                "firmware": f"0x{self.firmware_ver:08X}" if self.firmware_ver > 0xFFFF else (f"0x{self.firmware_ver:04X}" if self.firmware_ver else "N/A"),
                "fw_build_date": self.fw_build_date,
                "serial": self.serial,
                "authenticity": self.auth_verdict,
                "power_level": self.power,
                "rumble_test": format_rumble_short(self.rumble_result),
                "disconnect_events": self.disconnect_events,
            },
            "verdict": overall,
            "recommended_inner_deadzone_pct": self.recommended_deadzone_pct(),
            "coverage": {
                "buttons": f"{btn_tested}/{len(self.buttons)}",
                "touchpad_or_hat": tp_cov,
                "axes_full_travel": f"{ax_full}/{len(self.axes)}",
            },
            "polling": poll_sum,
            "polling_intervals_sample": list(self.polling.intervals_ms)[-120:],
            "motion": {
                "gyro_supported": self.motion.gyro_supported,
                "accel_supported": self.motion.accel_supported,
                "source": self.motion.source,
                "rest_gyro_drift_dps": self.motion.rest_gyro_drift_dps,
                "peak_gyro_dps": round(self.motion.peak_gyro_dps, 1),
                "motion_verified": self.motion.motion_verified,
                "status": self.motion.status(
                    warn_dps=self.settings.gyro_drift_warn_dps,
                    fail_dps=self.settings.gyro_drift_fail_dps,
                    hands_off_only=hands_off_only,
                ),
            },
            "touchpad": {
                "supported": self.touchpad.supported,
                "quadrants_hit": sorted(self.touchpad.quadrants),
                "zones_covered": f"{len(self.touchpad.quadrants)}/4",
                "touch_downs": self.touchpad.touch_downs,
                "motion_events": self.touchpad.motion_events,
                "max_fingers": self.touchpad.max_fingers,
                "span_x_pct": self.touchpad.span_x_pct,
                "span_y_pct": self.touchpad.span_y_pct,
                "status": self.touchpad.status(hands_off_only=hands_off_only),
            },
            "auto_test_steps": [{"stage": r.stage, "status": r.status, "detail": r.detail} for r in self.auto_records],
            "issues": issues,
            "warnings": warnings,
            "axes": [
                {
                    "index": a.index,
                    "label": a.label,
                    "type": "Trigger" if a.is_trigger else "Stick",
                    "rest_mean": round(a.rest_mean, 4),
                    "drift_pct": round(a.drift * 100, 2),
                    "jitter_pct": round(a.rest_jitter * 100, 2),
                    "min_reached": round(a.min_val, 4),
                    "max_reached": round(a.max_val, 4),
                    "travel_pct": round(a.span_pct, 1),
                    "unique_steps": len(a.unique_values),
                    "effective_bits": a.effective_bits,
                    "status": a.status(warn_pct=warn_d, fail_pct=fail_d, hands_off_only=hands_off_only),
                }
                for a in self.axes
            ],
            "sticks_circularity": [
                {
                    "name": st.name,
                    "axes": f"{st.ax_x},{st.ax_y}",
                    "sectors_sampled": f"{st.sectors_filled}/36",
                    "avg_circularity_error_pct": round(st.avg_error_pct, 2) if st.avg_error_pct is not None else None,
                    "max_outer_radius": round(st.max_radius, 3),
                    "bins": [round(b, 3) for b in st.bins],
                }
                for st in self.sticks
            ],
            "buttons": [
                {
                    "index": b.index,
                    "name": b.display_name,
                    "presses": b.press_count,
                    "min_hold_ms": round(b.min_hold_ms, 1),
                    "fastest_gap_ms_str": b.fastest_gap_ms_str,
                    "chatter_events": b.chatter_count,
                    "stuck_at_idle": b.stuck_at_idle,
                    "status": b.status(hands_off_only=hands_off_only),
                }
                for b in self.buttons
            ],
            "qc_diff": None,
        }

    def export_reports(self) -> str:
        rep_dir = self.settings.resolve_reports_dir()
        data = self.build_report_data()
        data["qc_diff"] = append_qc_history(rep_dir, self.device_qc_key(), self.name, data)
        path = write_report_bundle(
            rep_dir,
            data,
            export_json=self.settings.export_json,
            export_txt=self.settings.export_txt,
            auto_open_html=self.settings.auto_open_html_report,
        )
        self.last_report_path = path
        return path

    def to_ui_dict(self, now: float) -> dict:
        ho = self.auto_mode == "AUTO_SELF_TEST" and self.auto_completed
        warn_d = self.settings.stick_drift_warn_pct
        fail_d = self.settings.stick_drift_fail_pct
        prof = self.active_ds4_profile
        emu = self.ds4_emu
        t = self.ds_comp.telemetry

        return {
            "name": self.name,
            "family": self.family,
            "bus": self.bus,
            "guid": self.guid,
            "vid_pid": f"{self.vid:04X}:{self.pid:04X}",
            "board_revision": self.board_revision,
            "firmware": f"0x{self.firmware_ver:08X}" if self.firmware_ver > 0xFFFF else (f"0x{self.firmware_ver:04X}" if self.firmware_ver else "Hidden"),
            "fw_build_date": self.fw_build_date,
            "serial": self.serial,
            "auth_status": self.auth_status,
            "auth_verdict": self.auth_verdict,
            "direct_hid": t.connected,
            "hid_status": self.ds_comp.last_status,
            "transport_hint": t.transport_hint,
            "usb_endpoints_seen": t.usb_endpoints_seen,
            "power": self.power,
            "rumble_code": self.rumble_result,
            "rumble_short": format_rumble_short(self.rumble_result),
            "wireless_haptic_status": self.wireless_haptic_status,
            "recommended_deadzone_pct": self.recommended_deadzone_pct(),
            "disconnect_events": self.disconnect_events,
            "calibrating": self.calibrating,
            "calib_remaining": round(max(0.0, self.calib_duration - (now - self.calib_start)), 1) if self.calibrating else 0.0,
            "last_report_path": self.last_report_path,
            "drift_sparkline": list(self._drift_history),
            "auto": {
                "active": self.auto_active,
                "completed": self.auto_completed,
                "mode": self.auto_mode,
                "stage_id": self.current_auto_stage_id(),
                "stage_title": self.current_auto_stage_title(),
                "step_num": self.auto_idx + 1,
                "total_steps": len(self.auto_queue),
                "prompt": self.auto_prompt,
            },
            "axes": [
                {
                    "index": a.index,
                    "label": a.label,
                    "is_trigger": a.is_trigger,
                    "current": round(a.current, 4),
                    "min_val": round(a.min_val, 3),
                    "max_val": round(a.max_val, 3),
                    "drift_pct": round(a.drift * 100.0, 2),
                    "jitter_pct": round(a.rest_jitter * 100.0, 2),
                    "span_pct": round(a.span_pct, 1),
                    "full_hit": a.full_range_hit,
                    "unique_steps": len(a.unique_values),
                    "bits": a.effective_bits,
                    "status": a.status(warn_pct=warn_d, fail_pct=fail_d, hands_off_only=ho),
                }
                for a in self.axes
            ],
            "sticks": [
                {
                    "name": st.name,
                    "x": round(self.axes[st.ax_x].current, 4),
                    "y": round(self.axes[st.ax_y].current, 4),
                    "sectors": st.sectors_filled,
                    "err_pct": round(st.avg_error_pct, 2) if st.avg_error_pct is not None else None,
                    "bins": st.bins,
                    "trace": st.trace[-90:],
                }
                for st in self.sticks
            ],
            "buttons": [
                {
                    "index": b.index,
                    "label": b.label,
                    "display": b.display_name,
                    "pressed": b.pressed,
                    "count": b.press_count,
                    "chatter": b.chatter_count,
                    "min_hold_ms": round(b.min_hold_ms, 1),
                    "fastest_gap": b.fastest_gap_ms_str,
                    "stuck": b.stuck_at_idle,
                    "dead": b.marked_dead,
                    "status": b.status(hands_off_only=ho),
                }
                for b in self.buttons
            ],
            "hats": [
                {
                    "index": h.index,
                    "hx": h.current[0],
                    "hy": h.current[1],
                    "u": h.hit_up, "d": h.hit_down, "l": h.hit_left, "r": h.hit_right,
                }
                for h in self.hats
            ],
            "touchpad": {
                "supported": self.touchpad.supported,
                "quadrants": sorted(self.touchpad.quadrants),
                "max_fingers": self.touchpad.max_fingers,
                "downs": self.touchpad.touch_downs,
                "moves": self.touchpad.motion_events,
                "span_x": self.touchpad.span_x_pct,
                "span_y": self.touchpad.span_y_pct,
                "fingers": [
                    {"id": fid, "x": round(xy[0], 4), "y": round(xy[1], 4)}
                    for fid, xy in self.touchpad.active_fingers.items()
                ],
                "trail": self.touchpad.trail[-80:],
            },
            "motion": {
                "gyro_ok": self.motion.gyro_supported,
                "accel_ok": self.motion.accel_supported,
                "source": self.motion.source,
                "gx": round(self.motion.gyro[0], 3),
                "gy": round(self.motion.gyro[1], 3),
                "gz": round(self.motion.gyro[2], 3),
                "ax": round(self.motion.accel[0], 2),
                "ay": round(self.motion.accel[1], 2),
                "az": round(self.motion.accel[2], 2),
                "pitch": round(self.motion.pitch_deg, 1),
                "roll": round(self.motion.roll_deg, 1),
                "drift_dps": self.motion.rest_gyro_drift_dps,
                "peak_dps": round(self.motion.peak_gyro_dps, 1),
                "verified": self.motion.motion_verified,
                "status": self.motion.status(
                    warn_dps=self.settings.gyro_drift_warn_dps,
                    fail_dps=self.settings.gyro_drift_fail_dps,
                    hands_off_only=ho,
                ),
            },
            "polling": {
                **self.polling.summary(),
                "intervals": list(self.polling.intervals_ms)[-110:],
            },
            "ps5": {
                "l2_effect": self.l2_effect,
                "r2_effect": self.r2_effect,
                "l2_custom": list(self.ds_comp.state.l2_custom),
                "r2_custom": list(self.ds_comp.state.r2_custom),
                "trigger_status": self.trigger_effect_status,
                "led_mode": self.led_mode,
                "custom_rgb": list(self.custom_rgb),
                "player_leds": self.ds5_player_leds,
                "mic_led": self.ds5_mic_led,
                "hw_mic_muted": t.mic_muted_hw_btn,
            },
            "tools": {
                "touch_mouse": self.touch_mouse_enabled,
                "touch_sens": self.touch_mouse_sens,
                "trigger_haptics": self.trigger_haptics_enabled,
                "haptics_mode": self.settings.trigger_haptics_mode,
            },
            "ds4": {
                "active": emu.active,
                "output_type": emu.active_output_type,
                "driver_status": emu.driver_status,
                "status_msg": self.ds4_status_msg,
                "prof_idx": self.ds4_prof_idx,
                "profile_names": [p.name for p in self.ds4_profiles],
                "profile": asdict(prof),
                "selected_btn": self.ds4_selected_btn,
                "listen_btn": self.ds4_listen_physical_btn,
                "ls_curve_pts": sample_stick_curve_points(
                    prof.ls_deadzone, prof.ls_anti_deadzone, prof.ls_max_zone, prof.ls_sensitivity, prof.ls_curve, 32
                ),
                "rs_curve_pts": sample_stick_curve_points(
                    prof.rs_deadzone, prof.rs_anti_deadzone, prof.rs_max_zone, prof.rs_sensitivity, prof.rs_curve, 32
                ),
                "out_ls": [round(emu.out_ls[0], 3), round(emu.out_ls[1], 3)],
                "out_rs": [round(emu.out_rs[0], 3), round(emu.out_rs[1], 3)],
                "out_l2": round(emu.out_l2, 3),
                "out_r2": round(emu.out_r2, 3),
                "out_buttons": sorted(emu.out_buttons),
                "game_rumble": list(emu.last_rumble_from_game),
            },
        }


class ControllerManager:
    def __init__(self) -> None:
        self.settings = AppSettings.load()
        self._win_timer_set = False
        if sys.platform == "win32":
            try:
                ctypes.windll.winmm.timeBeginPeriod(1)
                self._win_timer_set = True
            except Exception:
                pass

        pygame.init()
        pygame.joystick.init()
        if HAS_SDL2_CTRL:
            try:
                sdl2_ctrl.init()
                sdl2_ctrl.set_eventstate(True)
            except Exception:
                pass

        self.sdl = SDL2Bridge()
        self.win_input = Win32InputBridge()
        self.hidhide = HidHideManager()
        self.audio = AudioToneTester()
        self.audio.selected_device = self.settings.preferred_speaker
        self.mic = WinMMMicMeter()
        self.mic.preferred_device = self.settings.preferred_mic

        self.joysticks: list[pygame.joystick.JoystickType] = []
        self.sessions_by_key: dict[str, ControllerSession] = {}
        self.sessions_by_iid: dict[int, ControllerSession] = {}
        self.ignored_virtual_iids: set[int] = set()
        self.active_idx: int = 0

        self._lock = threading.RLock()
        self._stop_evt = threading.Event()
        self._thread: threading.Thread | None = None
        self._hk_thread: threading.Thread | None = None
        self._qc_cache: list[dict] = []
        self._qc_cache_key: str = ""
        self._qc_cache_stamp: str = ""
        self._qc_cache_ts: float = 0.0
        self._conflicts_cache: list[str] = []
        self._vigem_cache: dict = check_vigembus_status()
        self._last_conflict_scan: float = 0.0

        self.refresh_devices()

    def start_background_loop(self) -> None:
        if self._thread and self._thread.is_alive():
            return
        self._stop_evt.clear()
        self._thread = threading.Thread(target=self._poll_loop, daemon=True)
        self._thread.start()
        self._hk_thread = threading.Thread(target=self._housekeeping_loop, daemon=True)
        self._hk_thread.start()

    def shutdown(self) -> None:
        self._stop_evt.set()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=1.0)
        if self._hk_thread and self._hk_thread.is_alive():
            self._hk_thread.join(timeout=1.0)
        self.mic.stop()
        self.win_input.release_all()
        with self._lock:
            for s in self.sessions_by_key.values():
                s.close()
            self.hidhide.uncloak_all()
        pygame.quit()
        if self._win_timer_set:
            try:
                ctypes.windll.winmm.timeEndPeriod(1)
            except Exception:
                pass

    @property
    def active_session(self) -> ControllerSession | None:
        with self._lock:
            if not self.joysticks:
                return None
            idx = min(self.active_idx, len(self.joysticks) - 1)
            return self.sessions_by_iid.get(self.joysticks[idx].get_instance_id())

    def refresh_devices(self, disconnected_iid: int | None = None, force_reprobe: bool = False) -> None:
        with self._lock:
            now = time.perf_counter()
            if disconnected_iid is not None:
                self.ignored_virtual_iids.discard(disconnected_iid)
                if disconnected_iid in self.sessions_by_iid:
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

            raw_joys = [pygame.joystick.Joystick(i) for i in range(pygame.joystick.get_count())]
            any_emu_starting = any(
                s.ds4_emu.active and (now - s.ds4_emu.started_at) < 3.5
                for s in self.sessions_by_key.values()
            )

            physical_joys: list[tuple[int, pygame.joystick.JoystickType]] = []
            for raw_idx, j in enumerate(raw_joys):
                iid = j.get_instance_id()
                if iid in self.ignored_virtual_iids:
                    continue
                if any_emu_starting and iid not in self.sessions_by_iid and len(self.sessions_by_key) > 0:
                    nm_low = j.get_name().lower()
                    # SDL 2.26+ GUIDs embed a name CRC in bytes 2-3, so "03000000..." prefix
                    # matching never matched. Compare the VID/PID fields instead.
                    v_vid, v_pid = parse_vid_pid_from_guid(j.get_guid())
                    if "xbox 360" in nm_low or (v_vid, v_pid) in ((0x045E, 0x028E), (0x054C, 0x05C4)):
                        self.ignored_virtual_iids.add(iid)
                        continue
                physical_joys.append((raw_idx, j))

            self.sessions_by_iid.clear()
            self.joysticks = [j for _, j in physical_joys]
            claimed_paths: set[str] = set()

            for list_idx, (raw_idx, j) in enumerate(physical_joys):
                key = f"{j.get_guid()}_{list_idx}"
                if key not in self.sessions_by_key:
                    sess = ControllerSession(
                        j, raw_idx, self.sdl, self.win_input, self.hidhide, self.settings,
                        claimed_hid_paths=claimed_paths,
                    )
                    self.sessions_by_key[key] = sess
                else:
                    sess = self.sessions_by_key[key]
                    sess.joy = j
                    sess.joy_index = raw_idx
                    sess.instance_id = j.get_instance_id()
                    sess.guid = sess._safe_call(j.get_guid, sess.guid)
                    if HAS_SDL2_CTRL:
                        try:
                            sess.sdl_ctrl = sdl2_ctrl.Controller.from_joystick(j)
                        except Exception:
                            sess.sdl_ctrl = None
                    sess.sdl_ptr = self.sdl.open_or_get_controller(raw_idx, sess.instance_id)
                    sess.ds_comp.attach_sdl_fallback(self.sdl, sess.sdl_ptr)

                    t = sess.ds_comp.telemetry
                    need_reprobe = (
                        force_reprobe
                        or (not t.connected)
                        or t.is_bluetooth
                        or ((now - t.last_packet_ts) > 0.75)
                    )
                    if sess.family == "PS5" and need_reprobe:
                        sess.reprobe_transport(claimed_paths=claimed_paths)
                    else:
                        sess._sync_dualsense_metadata()

                if sess.ds_comp.telemetry.connected and sess.ds_comp.telemetry.device_path:
                    claimed_paths.add(sess.ds_comp.telemetry.device_path)
                self.sessions_by_iid[j.get_instance_id()] = sess

            self.active_idx = min(self.active_idx, max(0, len(self.joysticks) - 1))

    def _housekeeping_loop(self) -> None:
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
        iid = getattr(ev, "instance_id", getattr(ev, "which", None))
        if iid is not None and iid in self.sessions_by_iid:
            return self.sessions_by_iid[iid]
        j_idx = getattr(ev, "joy", None)
        if j_idx is not None and 0 <= j_idx < len(self.joysticks):
            return self.sessions_by_iid.get(self.joysticks[j_idx].get_instance_id(), fallback)
        return fallback

    def poll_once(self) -> None:
        now = time.perf_counter()
        with self._lock:
            # Process scan + 'sc query' moved to _housekeeping_loop: they spawned a subprocess
            # inside this 1000 Hz loop every 4 s and caused polling / virtual-pad hitches.
            sess = self.active_session
            for event in pygame.event.get():
                if event.type == pygame.JOYDEVICEADDED:
                    self.refresh_devices(force_reprobe=True)
                    sess = self.active_session
                elif event.type == pygame.JOYDEVICEREMOVED:
                    self.refresh_devices(disconnected_iid=getattr(event, "instance_id", None), force_reprobe=True)
                    sess = self.active_session
                elif EV_BATTERY is not None and event.type == EV_BATTERY:
                    t = self._match_event_session(event, sess)
                    if t:
                        t.refresh_power()
                elif EV_TP_DOWN is not None and event.type in (EV_TP_DOWN, EV_TP_MOTION, EV_TP_UP):
                    t = self._match_event_session(event, sess)
                    if t and not t.ds_comp.telemetry.connected:
                        kind = "down" if event.type == EV_TP_DOWN else ("up" if event.type == EV_TP_UP else "motion")
                        t.on_touchpad_event(
                            kind,
                            int(getattr(event, "finger", 0)),
                            float(getattr(event, "x", 0.5)),
                            float(getattr(event, "y", 0.5)),
                            now,
                        )

            for active_s in list(self.sessions_by_iid.values()):
                try:
                    active_s.poll_hardware(now)
                except Exception:
                    log_runtime_error(f"poll_hardware [{active_s.name}]")

    def _poll_loop(self) -> None:
        while not self._stop_evt.is_set():
            try:
                self.poll_once()
            except Exception:
                log_runtime_error("poll_once")
            time.sleep(0.001)

    def _cached_qc_history(self, sess: ControllerSession | None, now: float) -> list[dict]:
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
        now = time.perf_counter()
        with self._lock:
            sess = self.active_session
            return {
                "connected": sess is not None,
                "controller_count": len(self.joysticks),
                "active_idx": self.active_idx,
                "controller_list": [
                    f"[{i + 1}] {j.get_name()}" for i, j in enumerate(self.joysticks)
                ],
                "session": sess.to_ui_dict(now) if sess else None,
                "audio": {
                    "speaker_status": self.audio.status,
                    "selected_speaker": self.audio.selected_device,
                    "mic_running": self.mic.running,
                    "mic_device": self.mic.device_name,
                    "mic_format": self.mic.active_format,
                    "mic_level": round(self.mic.level, 3),
                    "mic_peak": round(self.mic.peak, 3),
                },
                "system": {
                    "has_hidapi": HAS_HIDAPI,
                    "has_vgamepad": HAS_VGAMEPAD,
                    "vigembus_installed": bool(self._vigem_cache.get("installed", False)),
                    "vigembus_running": bool(self._vigem_cache.get("running", False)),
                    "vigembus_detail": str(self._vigem_cache.get("detail", "")),
                    "hidhide_available": self.hidhide.available,
                    "hidhide_status": self.hidhide.last_status,
                    "sdl2_path": self.sdl.loaded_path,
                    "conflicts": self._conflicts_cache,
                },
                "qc_history": self._cached_qc_history(sess, now),
                "settings": asdict(self.settings),
                "constants": {
                    "ds5_triggers": DS5_TRIGGER_ORDER,
                    "curves": DS4_CURVE_TYPES,
                    "gyro_modes": DS4_GYRO_MODES,
                    "touch_modes": DS4_TOUCH_MODES,
                    "lightbar_modes": DS4_LIGHTBAR_MODES,
                    "idle_options": DS4_IDLE_OPTIONS,
                    "remap_targets": DS4_REMAP_TARGETS,
                },
            }

    def export_system_debug_log(self) -> str:
        snap = self.get_ui_snapshot()
        snap["audio_outputs"] = self.audio.list_output_devices()
        snap["audio_inputs"] = [nm for _, nm in self.mic.list_input_devices()]
        return export_debug_log(self.settings.resolve_reports_dir(), snap)