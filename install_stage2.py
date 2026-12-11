"""
Stage 2 Installer & Syntax Verifier
Writes:
  - core/settings.py
  - core/ds4_emulator.py
  - core/reports.py
  - core/diagnostics.py
  - test_stage2.py
"""

from __future__ import annotations
import py_compile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CORE = ROOT / "core"
CORE.mkdir(exist_ok=True)

FILES: dict[Path, str] = {}

# =============================================================================
# 1. core/settings.py
# =============================================================================
FILES[CORE / "settings.py"] = r'''"""
Persistent Application Settings Manager.
Stores thresholds, audio device preferences, driver options, and UI config.
"""

from __future__ import annotations

import json
import os
import sys
from dataclasses import asdict, dataclass
from pathlib import Path


def get_appdata_dir() -> Path:
    if sys.platform == "win32":
        base = os.environ.get("APPDATA")
        if base:
            p = Path(base) / "ControllerLab"
            p.mkdir(parents=True, exist_ok=True)
            return p
    base_fallback = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    p = base_fallback / "controller_reports"
    p.mkdir(parents=True, exist_ok=True)
    return p


def get_default_reports_dir() -> Path:
    base = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    out = base / "controller_reports"
    out.mkdir(parents=True, exist_ok=True)
    return out


@dataclass
class AppSettings:
    # Bug #1: Configurable mechanical switch chatter thresholds
    chatter_gap_ms: float = 5.0
    chatter_max_hold_ms: float = 18.0
    # Stick & Gyro diagnostic tolerances
    stick_drift_warn_pct: float = 5.0
    stick_drift_fail_pct: float = 10.0
    gyro_drift_warn_dps: float = 1.5
    gyro_drift_fail_dps: float = 4.0
    # Audio preferences
    preferred_speaker: str = "Auto (Controller USB)"
    preferred_mic: str = "Auto (Controller USB)"
    # Haptics & DS4Windows driver integration
    trigger_haptics_mode: str = "Balanced"  # "Balanced" or "Split"
    auto_cloak_hidhide: bool = True
    # Report export options
    reports_dir: str = ""
    auto_open_html_report: bool = True
    export_json: bool = True
    export_txt: bool = True
    # UI & First-Run state
    ui_scale_pct: int = 100
    first_run_completed: bool = False

    def resolve_reports_dir(self) -> Path:
        if self.reports_dir:
            try:
                p = Path(self.reports_dir)
                p.mkdir(parents=True, exist_ok=True)
                return p
            except Exception:
                pass
        return get_default_reports_dir()

    @classmethod
    def load(cls) -> "AppSettings":
        cfg_file = get_appdata_dir() / "settings.json"
        if cfg_file.exists():
            try:
                raw = json.loads(cfg_file.read_text(encoding="utf-8"))
                if isinstance(raw, dict):
                    valid = set(cls.__dataclass_fields__.keys())
                    filtered = {k: v for k, v in raw.items() if k in valid}
                    inst = cls(**filtered)
                    if not inst.reports_dir:
                        inst.reports_dir = str(get_default_reports_dir())
                    return inst
            except Exception:
                pass
        inst = cls(reports_dir=str(get_default_reports_dir()))
        inst.save()
        return inst

    def save(self) -> None:
        try:
            cfg_file = get_appdata_dir() / "settings.json"
            cfg_file.write_text(json.dumps(asdict(self), indent=2), encoding="utf-8")
        except Exception:
            pass

    def update_from_dict(self, updates: dict) -> None:
        valid = set(self.__dataclass_fields__.keys())
        for k, v in updates.items():
            if k not in valid:
                continue
            cur = getattr(self, k)
            try:
                if isinstance(cur, bool):
                    setattr(self, k, bool(v))
                elif isinstance(cur, int):
                    setattr(self, k, int(v))
                elif isinstance(cur, float):
                    setattr(self, k, float(v))
                else:
                    setattr(self, k, str(v))
            except Exception:
                pass
        self.save()
'''

# =============================================================================
# 2. core/ds4_emulator.py
# =============================================================================
FILES[CORE / "ds4_emulator.py"] = r'''"""
DS4Windows Clone Engine:
  - Profile management (CRUD + JSON persistence)
  - Radial stick shaping & response curve sampler (for live UI Curve Graph)
  - Virtual Xbox 360 / DualShock 4 emulation via ViGEmBus (vgamepad)
  - Atomic rumble routing & HidHide cloaking (zero conflict with DSX features)
"""

from __future__ import annotations

import json
import math
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING

from core.hardware import HidHideManager, Win32InputBridge

if TYPE_CHECKING:
    from core.diagnostics import ControllerSession

try:
    import vgamepad as vg
    HAS_VGAMEPAD = True
except Exception:
    vg = None
    HAS_VGAMEPAD = False

DS4_CURVE_TYPES = ["Linear", "Enhanced", "Quadratic", "Instant"]
DS4_GYRO_MODES = ["Off", "Gyro Mouse", "Gyro Aim (L2)", "Gyro Steer (LX)"]
DS4_TOUCH_MODES = ["Mouse + Scroll", "DS4 Passthrough", "Swipe Shortcuts", "Disabled"]
DS4_LIGHTBAR_MODES = ["DSX Manual", "Battery", "Profile Blue", "Rainbow", "Off"]
DS4_IDLE_OPTIONS = [0, 5, 10, 15, 30]

DS4_REMAP_TARGETS = [
    "Default (1:1)",
    "Cross / A",
    "Circle / B",
    "Square / X",
    "Triangle / Y",
    "L1 / LB",
    "R1 / RB",
    "L3 / LS",
    "R3 / RS",
    "D-Up",
    "D-Down",
    "D-Left",
    "D-Right",
    "Turbo Rapid (15Hz)",
    "Mouse: Left Click",
    "Mouse: Right Click",
    "Key: Space",
    "Key: Esc",
    "Key: Enter",
    "Key: Tab",
    "Key: Shift",
    "Key: Ctrl",
    "Key: Alt",
    "Key: W",
    "Key: A",
    "Key: S",
    "Key: D",
    "Key: E",
    "Key: R",
    "Key: F12",
    "Media: Play/Pause",
    "Media: Vol+",
    "Media: Vol-",
    "Media: Mute",
    "Media: Next",
    "Media: Prev",
]


@dataclass
class DS4Profile:
    name: str = "Default (Xbox 360)"
    output_mode: str = "Xbox 360"  # "Xbox 360" or "DualShock 4"
    # Left Stick
    ls_deadzone: float = 0.08
    ls_anti_deadzone: float = 0.00
    ls_max_zone: float = 1.00
    ls_sensitivity: float = 1.00
    ls_curve: str = "Linear"
    # Right Stick
    rs_deadzone: float = 0.08
    rs_anti_deadzone: float = 0.00
    rs_max_zone: float = 1.00
    rs_sensitivity: float = 1.00
    rs_curve: str = "Linear"
    # Triggers & Rumble
    l2_deadzone: float = 0.02
    r2_deadzone: float = 0.02
    trigger_sensitivity: float = 1.00
    rumble_boost: float = 1.00
    # Gyro, Touchpad, Lightbar & Modifiers
    gyro_mode: str = "Off"
    gyro_sensitivity: float = 1.40
    gyro_invert_y: bool = False
    touchpad_mode: str = "Mouse + Scroll"
    touchpad_sens: float = 1.60
    lightbar_mode: str = "DSX Manual"
    shift_share_media: bool = True
    idle_disconnect_min: int = 0
    remaps: dict[str, str] = field(default_factory=dict)


def build_builtin_ds4_profiles() -> list[DS4Profile]:
    return [
        DS4Profile(
            name="Default (Xbox 360)",
            output_mode="Xbox 360",
            ls_deadzone=0.08, rs_deadzone=0.08,
            ls_curve="Linear", rs_curve="Linear",
            gyro_mode="Off", touchpad_mode="Mouse + Scroll",
            lightbar_mode="DSX Manual",
        ),
        DS4Profile(
            name="FPS Competitive",
            output_mode="Xbox 360",
            ls_deadzone=0.05, ls_anti_deadzone=0.10, ls_max_zone=0.95, ls_curve="Instant",
            rs_deadzone=0.04, rs_anti_deadzone=0.12, rs_sensitivity=1.15, rs_curve="Enhanced",
            l2_deadzone=0.00, r2_deadzone=0.00, trigger_sensitivity=1.60,
            rumble_boost=1.25, gyro_mode="Gyro Aim (L2)", gyro_sensitivity=1.60,
            touchpad_mode="Disabled", lightbar_mode="Profile Blue",
        ),
        DS4Profile(
            name="Racing / Gyro Wheel",
            output_mode="Xbox 360",
            ls_deadzone=0.03, ls_curve="Linear",
            rs_deadzone=0.08, rs_curve="Linear",
            l2_deadzone=0.00, r2_deadzone=0.00, trigger_sensitivity=1.20,
            rumble_boost=1.40, gyro_mode="Gyro Steer (LX)", gyro_sensitivity=1.50,
            touchpad_mode="Swipe Shortcuts", lightbar_mode="Rainbow",
        ),
        DS4Profile(
            name="Couch Desktop Media",
            output_mode="DualShock 4",
            ls_deadzone=0.10, rs_deadzone=0.10,
            gyro_mode="Gyro Mouse", gyro_sensitivity=1.40,
            touchpad_mode="Mouse + Scroll", touchpad_sens=1.80,
            lightbar_mode="Battery",
            remaps={"Cross": "Key: Space", "Circle": "Key: Esc", "Triangle": "Media: Play/Pause"},
        ),
    ]


def shape_radial_magnitude(
    r: float,
    deadzone: float,
    anti_deadzone: float,
    max_zone: float,
    sensitivity: float,
    curve: str,
) -> float:
    """Computes shaped radial output [0.0 .. 1.0] from input radius r [0.0 .. 1.0]."""
    if r <= deadzone or r < 1e-6:
        return 0.0
    span = max(0.05, max_zone - deadzone)
    norm = min(1.0, (r - deadzone) / span)

    if curve == "Enhanced":
        shaped = 0.55 * norm + 0.45 * (norm ** 3)
    elif curve == "Quadratic":
        shaped = norm * norm
    elif curve == "Instant":
        shaped = math.sqrt(norm)
    else:
        shaped = norm

    shaped = min(1.0, shaped * sensitivity)
    if anti_deadzone > 0.0 and shaped > 0.0:
        shaped = anti_deadzone + shaped * (1.0 - anti_deadzone)
    return min(1.0, max(0.0, shaped))


def shape_radial_stick(
    raw_x: float,
    raw_y: float,
    deadzone: float,
    anti_deadzone: float,
    max_zone: float,
    sensitivity: float,
    curve: str,
) -> tuple[float, float]:
    r = math.hypot(raw_x, raw_y)
    shaped = shape_radial_magnitude(r, deadzone, anti_deadzone, max_zone, sensitivity, curve)
    if shaped <= 0.0 or r < 1e-6:
        return 0.0, 0.0
    ux, uy = raw_x / r, raw_y / r
    return max(-1.0, min(1.0, ux * shaped)), max(-1.0, min(1.0, uy * shaped))


def sample_stick_curve_points(
    deadzone: float,
    anti_deadzone: float,
    max_zone: float,
    sensitivity: float,
    curve: str,
    steps: int = 40,
) -> list[tuple[float, float]]:
    """Returns (input_x, output_y) pairs across [0.0 .. 1.0] for the UI Curve Graph."""
    pts: list[tuple[float, float]] = []
    for i in range(steps + 1):
        x = round(i / steps, 3)
        y = round(shape_radial_magnitude(x, deadzone, anti_deadzone, max_zone, sensitivity, curve), 3)
        pts.append((x, y))
    return pts


def shape_trigger_value(raw_axis: float, deadzone: float, sensitivity: float) -> float:
    norm = max(0.0, min(1.0, (raw_axis + 1.0) / 2.0))
    if norm <= deadzone:
        return 0.0
    scaled = ((norm - deadzone) / max(0.05, 1.0 - deadzone)) * sensitivity
    return max(0.0, min(1.0, scaled))


def load_profiles_from_disk(profiles_path: Path) -> list[DS4Profile]:
    presets = build_builtin_ds4_profiles()
    if not profiles_path.exists():
        return presets
    try:
        raw_list = json.loads(profiles_path.read_text(encoding="utf-8"))
        if isinstance(raw_list, list) and raw_list:
            valid = set(DS4Profile.__dataclass_fields__.keys())
            loaded = [
                DS4Profile(**{k: v for k, v in item.items() if k in valid})
                for item in raw_list
                if isinstance(item, dict)
            ]
            if loaded:
                return loaded
    except Exception:
        pass
    return presets


def save_profiles_to_disk(profiles: list[DS4Profile], profiles_path: Path) -> None:
    profiles_path.parent.mkdir(parents=True, exist_ok=True)
    profiles_path.write_text(json.dumps([asdict(p) for p in profiles], indent=2), encoding="utf-8")


class DS4WindowsEmulator:
    """
    Virtual Xbox 360 / DualShock 4 translation engine.
    Routes physical feedback through ControllerSession's atomic compositor so
    ViGEmBus game vibration never overwrites DSX Adaptive Triggers or RGB LEDs.
    """

    def __init__(self, win_input: Win32InputBridge, hidhide: HidHideManager | None = None) -> None:
        self.win_input = win_input
        self.hidhide = hidhide
        self.active = False
        self.started_at = 0.0
        self.pad = None
        self.active_output_type = "Stopped"
        self.vigem_ready = False
        self.driver_status = (
            "ViGEmBus Ready" if HAS_VGAMEPAD else "Zero-Driver Mode (vgamepad not installed)"
        )

        self.out_ls: tuple[float, float] = (0.0, 0.0)
        self.out_rs: tuple[float, float] = (0.0, 0.0)
        self.out_l2: float = 0.0
        self.out_r2: float = 0.0
        self.out_buttons: set[str] = set()
        self.last_rumble_from_game: tuple[int, int] = (0, 0)
        self._pending_rumble: tuple[float, float] | None = None
        self._swipe_start: tuple[float, float] | None = None
        self._idle_since: float = time.perf_counter()
        self._remap_mouse_l = False
        self._remap_mouse_r = False

    def start(self, output_mode: str, hid_device_path: str = "", auto_cloak: bool = True) -> None:
        self.stop()
        self.active = True
        self.started_at = time.perf_counter()
        self._idle_since = self.started_at

        if auto_cloak and self.hidhide and self.hidhide.available and hid_device_path:
            self.hidhide.cloak_device(hid_device_path)

        if not HAS_VGAMEPAD:
            self.vigem_ready = False
            self.active_output_type = f"Desktop/Monitor ({output_mode})"
            return
        try:
            if output_mode == "DualShock 4":
                self.pad = vg.VDS4Gamepad()
                self.active_output_type = "Virtual DualShock 4"
            else:
                self.pad = vg.VX360Gamepad()
                self.active_output_type = "Virtual Xbox 360"
            self.pad.register_notification(callback_function=self._on_game_rumble)
            self.vigem_ready = True
            self.driver_status = f"Connected: {self.active_output_type}"
        except Exception as exc:
            self.pad = None
            self.vigem_ready = False
            self.active_output_type = "Desktop/Monitor (ViGEmBus Driver Missing)"
            self.driver_status = f"ViGEmBus missing ({str(exc)[:38]})"

    def stop(self, sess: "ControllerSession | None" = None) -> None:
        self.active = False
        self.vigem_ready = False
        self.out_ls = (0.0, 0.0)
        self.out_rs = (0.0, 0.0)
        self.out_l2 = 0.0
        self.out_r2 = 0.0
        self.out_buttons.clear()
        if self._remap_mouse_l:
            self.win_input.set_left(False)
            self._remap_mouse_l = False
        if self._remap_mouse_r:
            self.win_input.set_right(False)
            self._remap_mouse_r = False
        self.win_input.release_all()
        if sess is not None:
            sess.stop_rumble_safe()
        if self.pad is not None:
            try:
                self.pad.reset()
                self.pad.update()
            except Exception:
                pass
            self.pad = None
        if self.hidhide:
            self.hidhide.uncloak_all()
        self.active_output_type = "Stopped"

    def _on_game_rumble(self, client, target, large_motor, small_motor, led_number, user_data) -> None:
        self.last_rumble_from_game = (int(large_motor), int(small_motor))
        self._pending_rumble = (large_motor / 255.0, small_motor / 255.0)

    def handle_touch_gesture(self, kind: str, x: float, y: float, profile: DS4Profile) -> None:
        if not self.active or profile.touchpad_mode != "Swipe Shortcuts":
            return
        if kind == "down":
            self._swipe_start = (x, y)
        elif kind == "up" and self._swipe_start is not None:
            dx = x - self._swipe_start[0]
            dy = y - self._swipe_start[1]
            self._swipe_start = None
            if abs(dx) > 0.32 and abs(dx) > abs(dy):
                self.win_input.tap_key("MediaNext" if dx > 0 else "MediaPrev")
            elif abs(dy) > 0.32 and abs(dy) > abs(dx):
                self.win_input.tap_key("VolUp" if dy < 0 else "VolDown")

    def process_frame(self, sess: "ControllerSession", profile: DS4Profile, now: float) -> None:
        if not self.active:
            return

        # 1) Forward game rumble atomically through ControllerSession -> DualSenseCompositor
        if self._pending_rumble is not None:
            low, high = self._pending_rumble
            self._pending_rumble = None
            boost = profile.rumble_boost
            if low > 0.01 or high > 0.01:
                sess.send_rumble_pulse(min(1.0, low * boost), min(1.0, high * boost), 250)
            else:
                sess.stop_rumble_safe()

        # 2) Shape Left & Right Sticks
        raw_lx = sess.axes[0].current if len(sess.axes) > 0 else 0.0
        raw_ly = sess.axes[1].current if len(sess.axes) > 1 else 0.0
        raw_rx = sess.axes[2].current if len(sess.axes) > 2 else 0.0
        raw_ry = sess.axes[3].current if len(sess.axes) > 3 else 0.0

        slx, sly = shape_radial_stick(
            raw_lx, raw_ly, profile.ls_deadzone, profile.ls_anti_deadzone,
            profile.ls_max_zone, profile.ls_sensitivity, profile.ls_curve,
        )
        srx, sry = shape_radial_stick(
            raw_rx, raw_ry, profile.rs_deadzone, profile.rs_anti_deadzone,
            profile.rs_max_zone, profile.rs_sensitivity, profile.rs_curve,
        )

        # 3) Shape L2 / R2 Triggers
        raw_l2 = sess.axes[4].current if len(sess.axes) > 4 else -1.0
        raw_r2 = sess.axes[5].current if len(sess.axes) > 5 else -1.0
        sl2 = shape_trigger_value(raw_l2, profile.l2_deadzone, profile.trigger_sensitivity)
        sr2 = shape_trigger_value(raw_r2, profile.r2_deadzone, profile.trigger_sensitivity)

        # 4) 6-Axis Gyroscope Aiming / Mouse / Steering Wheel (with sub-pixel float smoothing)
        if sess.motion.gyro_supported and profile.gyro_mode != "Off":
            gx, gy, _gz = sess.motion.gyro
            g_sens = profile.gyro_sensitivity
            if profile.gyro_mode == "Gyro Mouse" or (profile.gyro_mode == "Gyro Aim (L2)" and sl2 > 0.22):
                mdx = (-gy * 14.0) * g_sens
                mdy = (-gx * 14.0) * g_sens * (-1.0 if profile.gyro_invert_y else 1.0)
                self.win_input.move_relative_float(mdx, mdy)
            elif profile.gyro_mode == "Gyro Steer (LX)":
                steer = max(-1.0, min(1.0, (sess.motion.roll_deg / 45.0) * g_sens))
                if abs(steer) > abs(slx):
                    slx = steer

        # 5) Buttons, Shift Modifiers, Turbo & Keyboard/Mouse Remaps
        pressed_labels = {b.label for b in sess.buttons if b.pressed and b.label}
        # Include hat directions if controller exposes D-Pad on Hats instead of buttons
        for h in sess.hats:
            hx, hy = h.current
            if hy == 1:
                pressed_labels.add("D-Up")
            elif hy == -1:
                pressed_labels.add("D-Down")
            if hx == -1:
                pressed_labels.add("D-Left")
            elif hx == 1:
                pressed_labels.add("D-Right")

        any_activity = (
            bool(pressed_labels) or abs(slx) > 0.05 or abs(sly) > 0.05
            or abs(srx) > 0.05 or abs(sry) > 0.05 or sl2 > 0.05 or sr2 > 0.05
        )
        if any_activity:
            self._idle_since = now

        if profile.idle_disconnect_min > 0 and (now - self._idle_since) > profile.idle_disconnect_min * 60.0:
            sess.set_led_mode("Off")
            self.stop(sess=sess)
            return

        shift_held = profile.shift_share_media and ("Share" in pressed_labels or "Create" in pressed_labels)
        if shift_held:
            for d_lbl, k_name in [
                ("D-Up", "VolUp"), ("D-Down", "VolDown"),
                ("D-Right", "MediaNext"), ("D-Left", "MediaPrev"),
            ]:
                if d_lbl in pressed_labels:
                    self.win_input.set_key(k_name, True)
                    pressed_labels.discard(d_lbl)
                else:
                    self.win_input.set_key(k_name, False)

        virtual_btns: set[str] = set()
        active_keys: set[str] = set()
        want_mouse_l = False
        want_mouse_r = False
        turbo_pulse = int(now * 30.0) % 2 == 0

        canonical_map = {
            "Cross / A": "Cross", "Circle / B": "Circle",
            "Square / X": "Square", "Triangle / Y": "Triangle",
            "L1 / LB": "L1", "R1 / RB": "R1",
            "L3 / LS": "L3", "R3 / RS": "R3",
            "D-Up": "D-Up", "D-Down": "D-Down",
            "D-Left": "D-Left", "D-Right": "D-Right",
            "A": "Cross", "B": "Circle", "X": "Square", "Y": "Triangle",
            "LB": "L1", "RB": "R1", "LS": "L3", "RS": "R3",
            "Back": "Share", "Start": "Options", "Guide": "PS",
        }
        media_map = {
            "Media: Play/Pause": "MediaPlay",
            "Media: Vol+": "VolUp",
            "Media: Vol-": "VolDown",
            "Media: Mute": "VolMute",
            "Media: Next": "MediaNext",
            "Media: Prev": "MediaPrev",
        }

        for lbl in pressed_labels:
            rule = profile.remaps.get(lbl, "Default (1:1)")
            norm_lbl = canonical_map.get(lbl, lbl)
            if rule == "Default (1:1)":
                virtual_btns.add(norm_lbl)
            elif rule in canonical_map:
                virtual_btns.add(canonical_map[rule])
            elif rule == "Turbo Rapid (15Hz)":
                if turbo_pulse:
                    virtual_btns.add(norm_lbl)
            elif rule == "Mouse: Left Click":
                want_mouse_l = True
            elif rule == "Mouse: Right Click":
                want_mouse_r = True
            elif rule.startswith("Key: "):
                active_keys.add(rule.split(": ", 1)[1])
            elif rule in media_map:
                active_keys.add(media_map[rule])

        if want_mouse_l != self._remap_mouse_l:
            self._remap_mouse_l = want_mouse_l
            self.win_input.set_left(want_mouse_l)
        if want_mouse_r != self._remap_mouse_r:
            self._remap_mouse_r = want_mouse_r
            self.win_input.set_right(want_mouse_r)

        for k_name in self.win_input.VK_MAP:
            if not shift_held or k_name not in ("VolUp", "VolDown", "MediaNext", "MediaPrev"):
                self.win_input.set_key(k_name, k_name in active_keys)

        self.out_ls = (slx, sly)
        self.out_rs = (srx, sry)
        self.out_l2 = sl2
        self.out_r2 = sr2
        self.out_buttons = virtual_btns

        # 6) Push report to ViGEmBus virtual gamepad
        if self.pad is not None:
            try:
                self.pad.reset()
                self.pad.left_joystick_float(x_value_float=slx, y_value_float=-sly)
                self.pad.right_joystick_float(x_value_float=srx, y_value_float=-sry)
                self.pad.left_trigger_float(value_float=sl2)
                self.pad.right_trigger_float(value_float=sr2)

                if profile.output_mode == "Xbox 360":
                    x_map = {
                        "Cross": vg.XUSB_BUTTON.XUSB_GAMEPAD_A,
                        "Circle": vg.XUSB_BUTTON.XUSB_GAMEPAD_B,
                        "Square": vg.XUSB_BUTTON.XUSB_GAMEPAD_X,
                        "Triangle": vg.XUSB_BUTTON.XUSB_GAMEPAD_Y,
                        "L1": vg.XUSB_BUTTON.XUSB_GAMEPAD_LEFT_SHOULDER,
                        "R1": vg.XUSB_BUTTON.XUSB_GAMEPAD_RIGHT_SHOULDER,
                        "Share": vg.XUSB_BUTTON.XUSB_GAMEPAD_BACK,
                        "Create": vg.XUSB_BUTTON.XUSB_GAMEPAD_BACK,
                        "Options": vg.XUSB_BUTTON.XUSB_GAMEPAD_START,
                        "L3": vg.XUSB_BUTTON.XUSB_GAMEPAD_LEFT_THUMB,
                        "R3": vg.XUSB_BUTTON.XUSB_GAMEPAD_RIGHT_THUMB,
                        "PS": vg.XUSB_BUTTON.XUSB_GAMEPAD_GUIDE,
                        "D-Up": vg.XUSB_BUTTON.XUSB_GAMEPAD_DPAD_UP,
                        "D-Down": vg.XUSB_BUTTON.XUSB_GAMEPAD_DPAD_DOWN,
                        "D-Left": vg.XUSB_BUTTON.XUSB_GAMEPAD_DPAD_LEFT,
                        "D-Right": vg.XUSB_BUTTON.XUSB_GAMEPAD_DPAD_RIGHT,
                    }
                    for vb in virtual_btns:
                        if vb in x_map:
                            self.pad.press_button(button=x_map[vb])
                else:
                    ds_map = {
                        "Cross": vg.DS4_BUTTONS.DS4_BUTTON_CROSS,
                        "Circle": vg.DS4_BUTTONS.DS4_BUTTON_CIRCLE,
                        "Square": vg.DS4_BUTTONS.DS4_BUTTON_SQUARE,
                        "Triangle": vg.DS4_BUTTONS.DS4_BUTTON_TRIANGLE,
                        "L1": vg.DS4_BUTTONS.DS4_BUTTON_SHOULDER_LEFT,
                        "R1": vg.DS4_BUTTONS.DS4_BUTTON_SHOULDER_RIGHT,
                        "Share": vg.DS4_BUTTONS.DS4_BUTTON_SHARE,
                        "Create": vg.DS4_BUTTONS.DS4_BUTTON_SHARE,
                        "Options": vg.DS4_BUTTONS.DS4_BUTTON_OPTIONS,
                        "L3": vg.DS4_BUTTONS.DS4_BUTTON_THUMB_LEFT,
                        "R3": vg.DS4_BUTTONS.DS4_BUTTON_THUMB_RIGHT,
                    }
                    for vb in virtual_btns:
                        if vb in ds_map:
                            self.pad.press_button(button=ds_map[vb])
                    if "PS" in virtual_btns:
                        self.pad.press_special_button(special_button=vg.DS4_SPECIAL_BUTTONS.DS4_SPECIAL_BUTTON_PS)
                    if "TouchClk" in virtual_btns:
                        self.pad.press_special_button(special_button=vg.DS4_SPECIAL_BUTTONS.DS4_SPECIAL_BUTTON_TOUCHPAD)

                    up = "D-Up" in virtual_btns
                    dn = "D-Down" in virtual_btns
                    lf = "D-Left" in virtual_btns
                    rt = "D-Right" in virtual_btns
                    if up and rt:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_NORTHEAST)
                    elif up and lf:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_NORTHWEST)
                    elif dn and rt:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_SOUTHEAST)
                    elif dn and lf:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_SOUTHWEST)
                    elif up:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_NORTH)
                    elif dn:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_SOUTH)
                    elif lf:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_WEST)
                    elif rt:
                        self.pad.directional_pad(direction=vg.DS4_DPAD_DIRECTIONS.DS4_BUTTON_DPAD_EAST)

                    if profile.touchpad_mode == "DS4 Passthrough" and sess.touchpad.active_fingers and hasattr(self.pad, "touchpad"):
                        f_items = list(sess.touchpad.active_fingers.values())
                        f1 = (int(f_items[0][0] * 1919), int(f_items[0][1] * 941))
                        f2 = (int(f_items[1][0] * 1919), int(f_items[1][1] * 941)) if len(f_items) >= 2 else None
                        self.pad.touchpad(finger1=f1, finger2=f2)

                self.pad.update()
            except Exception:
                pass
'''

# =============================================================================
# 3. core/reports.py
# =============================================================================
FILES[CORE / "reports.py"] = r'''"""
Offline SVG HTML, Text & JSON Diagnostic Report Exporters,
Before/After Repair Shop QC History, and System Debug Log Exporter.
"""

from __future__ import annotations

import datetime
import html
import json
import math
import platform
import sys
import webbrowser
from pathlib import Path


def append_qc_history(reports_dir: Path, device_key: str, controller_name: str, data: dict) -> dict | None:
    hist_path = reports_dir / "qc_history.json"
    all_items: list[dict] = []
    if hist_path.exists():
        try:
            loaded = json.loads(hist_path.read_text(encoding="utf-8"))
            if isinstance(loaded, list):
                all_items = loaded
        except Exception:
            all_items = []

    prev_runs = [x for x in all_items if x.get("device_key") == device_key]
    prev = prev_runs[-1] if prev_runs else None

    max_drift = max((a["drift_pct"] for a in data["axes"]), default=0.0)
    l_err = data["sticks_circularity"][0]["avg_circularity_error_pct"] if len(data["sticks_circularity"]) >= 1 else None
    r_err = data["sticks_circularity"][1]["avg_circularity_error_pct"] if len(data["sticks_circularity"]) >= 2 else None

    entry = {
        "device_key": device_key,
        "name": controller_name,
        "timestamp": data["timestamp"],
        "mode": data["test_mode"],
        "verdict": data["verdict"],
        "max_drift_pct": round(max_drift, 2),
        "deadzone_pct": data["recommended_inner_deadzone_pct"],
        "left_circ_err": l_err,
        "right_circ_err": r_err,
        "avg_hz": data["polling"]["avg_hz"],
        "buttons": data["coverage"]["buttons"],
    }
    all_items.append(entry)
    try:
        hist_path.write_text(json.dumps(all_items[-250:], indent=2), encoding="utf-8")
    except Exception:
        pass

    if not prev:
        return None
    return {
        "previous_timestamp": prev.get("timestamp", ""),
        "previous_verdict": prev.get("verdict", ""),
        "drift_before": prev.get("max_drift_pct", 0.0),
        "drift_after": entry["max_drift_pct"],
        "drift_delta": round(entry["max_drift_pct"] - float(prev.get("max_drift_pct", 0.0)), 2),
    }


def load_qc_history_for_device(reports_dir: Path, device_key: str) -> list[dict]:
    hist_path = reports_dir / "qc_history.json"
    if not hist_path.exists():
        return []
    try:
        all_items = json.loads(hist_path.read_text(encoding="utf-8"))
        if isinstance(all_items, list):
            return [x for x in all_items if x.get("device_key") == device_key]
    except Exception:
        pass
    return []


def _build_stick_svg(stick: dict) -> str:
    cx, cy, r_unit = 95, 95, 68
    pts = []
    for i, val in enumerate(stick.get("bins", [])):
        if val > 0.0:
            rad = math.radians(i * 10)
            r = min(1.30, val) * r_unit
            pts.append(f"{cx + math.cos(rad) * r:.1f},{cy + math.sin(rad) * r:.1f}")
    poly = (
        f'<polygon points="{" ".join(pts)}" fill="rgba(56,189,248,0.28)" stroke="#38bdf8" stroke-width="2"/>'
        if len(pts) >= 3 else ""
    )
    err = f"{stick['avg_circularity_error_pct']:.2f}%" if stick["avg_circularity_error_pct"] is not None else "Not swept"
    return (
        f'<div style="text-align:center"><svg width="190" height="190" style="background:#0f172a;border-radius:8px;border:1px solid #334155">'
        f'<line x1="10" y1="{cy}" x2="180" y2="{cy}" stroke="#334155"/>'
        f'<line x1="{cx}" y1="10" x2="{cx}" y2="180" stroke="#334155"/>'
        f'<circle cx="{cx}" cy="{cy}" r="{r_unit}" fill="none" stroke="#64748b" stroke-dasharray="4 3"/>'
        f"{poly}</svg>"
        f'<div style="font-size:12px;color:#cbd5e1;margin-top:6px"><b>{html.escape(stick["name"])}</b> &bull; Err: {err} &bull; {stick["sectors_sampled"]}</div></div>'
    )


def _build_polling_svg(intervals: list[float]) -> str:
    if len(intervals) < 5:
        return '<div style="color:#94a3b8;font-size:13px">Move a stick continuously to record polling interval stability.</div>'
    w, h = 520, 110
    max_v = max(12.0, min(30.0, max(intervals)))
    bar_w = max(2.0, (w - 16) / len(intervals))
    bars = []
    for i, dt in enumerate(intervals):
        bh = min(h - 16, (dt / max_v) * (h - 18))
        x = 8 + i * bar_w
        y = h - 8 - bh
        col = "#f87171" if dt > 12.0 else ("#fbbf24" if dt > 6.5 else "#38bdf8")
        bars.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{max(1.5, bar_w - 0.8):.1f}" height="{bh:.1f}" fill="{col}"/>')
    return f'<svg width="{w}" height="{h}" style="background:#0f172a;border-radius:8px;border:1px solid #334155;max-width:100%">{"".join(bars)}</svg>'


def format_text_report(d: dict) -> str:
    c, p, m = d["controller"], d["polling"], d["motion"]
    lines = [
        "=" * 84,
        f"CONTROLLER DIAGNOSTIC REPORT | MODE: {d['test_mode']} | VERDICT: {d['verdict']}",
        "=" * 84,
        f"Device       : {c['name']} ({c['family']}/{c['bus']}) | VID:PID {c['vid_pid']} | Board {c.get('board_revision', 'N/A')}",
        f"Firmware     : {c['firmware']} ({c.get('fw_build_date', '')})",
        f"Authenticity : {c['authenticity']}",
        f"Serial / GUID: {c['serial']} | {c['guid']}",
        f"Power/Rumble : {c['power_level']} | Rumble: {c['rumble_test']}",
        f"Polling Rate : Avg {p['avg_hz']} Hz | Peak {p['peak_hz']} Hz | Mean {p['mean_ms']} ms | Jitter {p['jitter_ms']} ms | Spikes {p['outliers']}",
        f"6-Axis Motion: Gyro={m['gyro_supported']} Drift={m['rest_gyro_drift_dps']} deg/s Peak={m['peak_gyro_dps']} deg/s [{m['status']}]",
        f"Deadzone Rec : {d['recommended_inner_deadzone_pct']}% | Coverage: Btn {d['coverage']['buttons']} | Axes {d['coverage']['axes_full_travel']}",
        "-" * 84,
        f"{'Axis':<9} {'Type':<8} {'Rest':>7} {'Drift%':>7} {'Jitter%':>7} {'Min':>7} {'Max':>7} {'Bits':>6} {'Status':>6}",
    ]
    for a in d["axes"]:
        lines.append(
            f"#{a['index']} {a['label']:<5} {a['type']:<8} {a['rest_mean']:>+7.3f} {a['drift_pct']:>6.2f}% "
            f"{a['jitter_pct']:>6.2f}% {a['min_reached']:>+7.2f} {a['max_reached']:>+7.2f} {a['effective_bits']:>5.1f}b {a['status']:>6}"
        )
    lines.extend(["-" * 84, "FINDINGS:"])
    for x in d["issues"]:
        lines.append(f"  [FAIL] {x}")
    for x in d["warnings"]:
        lines.append(f"  [WARN] {x}")
    if not d["issues"] and not d["warnings"]:
        lines.append("  [PASS] All tested inputs passed within hardware tolerances.")
    lines.append("=" * 84)
    return "\n".join(lines)


def format_html_report(d: dict) -> str:
    c, p, m, tp = d["controller"], d["polling"], d["motion"], d["touchpad"]
    badge_cls = {"PASS": "#16a34a", "WARN": "#d97706", "FAIL": "#dc2626"}[d["verdict"]]

    def pill(st: str) -> str:
        col = {"PASS": "#16a34a", "WARN": "#d97706", "FAIL": "#dc2626"}.get(st, "#475569")
        return f'<span style="background:{col};color:#fff;padding:2px 8px;border-radius:99px;font-size:12px;font-weight:700">{st}</span>'

    auto_card = ""
    if d["auto_test_steps"]:
        rows = "".join(
            f"<tr><td>{html.escape(r['stage'])}</td><td>{pill(r['status'])}</td><td>{html.escape(r['detail'])}</td></tr>"
            for r in d["auto_test_steps"]
        )
        auto_card = f'<div class="card"><h2>Automated Diagnostic Stages</h2><table><tr><th>Stage</th><th>Result</th><th>Details</th></tr>{rows}</table></div>'

    qc_card = ""
    if d.get("qc_diff"):
        q = d["qc_diff"]
        d_col = "#4ade80" if q["drift_delta"] <= 0 else "#f87171"
        qc_card = (
            '<div class="card"><h2>Repair QC Comparison (Before vs. After)</h2>'
            f'<table><tr><th>Previous ({html.escape(q["previous_timestamp"])})</th><th>Drift Before</th><th>Drift Now</th><th>Delta</th></tr>'
            f'<tr><td>{pill(q["previous_verdict"])} &rarr; {pill(d["verdict"])}</td><td>{q["drift_before"]:.2f}%</td>'
            f'<td>{q["drift_after"]:.2f}%</td><td style="color:{d_col};font-weight:700">{q["drift_delta"]:+.2f}%</td></tr></table></div>'
        )

    tp_card = ""
    if tp["supported"]:
        zones = ", ".join(tp["quadrants_hit"]) if tp["quadrants_hit"] else "None"
        tp_card = (
            '<div class="card"><h2>Capacitive Touchpad Surface</h2>'
            "<table><tr><th>Corners</th><th>Sensor Span</th><th>Max Fingers</th><th>Packets</th><th>Status</th></tr>"
            f"<tr><td>{tp['zones_covered']} ({html.escape(zones)})</td><td>{tp['span_x_pct']:.1f}% &times; {tp['span_y_pct']:.1f}%</td>"
            f"<td>{tp['max_fingers']}F</td><td>{tp['touch_downs']} down / {tp['motion_events']} move</td><td>{pill(tp['status'])}</td></tr></table></div>"
        )

    axis_rows = "".join(
        f"<tr><td>#{a['index']} ({html.escape(a['label'])})</td><td>{a['type']}</td><td>{a['rest_mean']:+.4f}</td>"
        f"<td>{a['drift_pct']:.2f}%</td><td>{a['jitter_pct']:.2f}%</td>"
        f"<td>{a['min_reached']:+.2f} to {a['max_reached']:+.2f} ({a['travel_pct']:.0f}%)</td>"
        f"<td>{a['unique_steps']} steps ({a['effective_bits']:.1f}-bit)</td><td>{pill(a['status'])}</td></tr>"
        for a in d["axes"]
    )
    stick_svgs = "".join(_build_stick_svg(s) for s in d["sticks_circularity"]) or "<p>No 2D sticks detected.</p>"
    poll_svg = _build_polling_svg(d.get("polling_intervals_sample", []))

    btn_rows = "".join(
        f"<tr><td>{html.escape(b['name'])}</td><td>{b['presses']}</td><td>{b['min_hold_ms']:.1f} ms</td>"
        f"<td>{b.get('fastest_gap_ms_str', 'N/A')}</td><td>{b['chatter_events']}</td>"
        f"<td>{'YES' if b['stuck_at_idle'] else 'No'}</td><td>{pill(b['status'])}</td></tr>"
        for b in d["buttons"]
    )
    findings = "".join(f"<li style='color:#f87171'><b>FAIL:</b> {html.escape(x)}</li>" for x in d["issues"]) + "".join(
        f"<li style='color:#fbbf24'><b>WARN:</b> {html.escape(x)}</li>" for x in d["warnings"]
    )
    if not findings:
        findings = "<li style='color:#4ade80'>All tested hardware passed within tolerance.</li>"

    return f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>Controller Report - {html.escape(c['name'])}</title>
<style>
  body {{ font-family: system-ui, sans-serif; background: #0f172a; color: #e2e8f0; margin: 0; padding: 26px; }}
  .wrap {{ max-width: 1120px; margin: 0 auto; }}
  .card {{ background: #1e293b; border: 1px solid #334155; border-radius: 12px; padding: 18px 22px; margin-bottom: 16px; }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(160px, 1fr)); gap: 12px; margin-bottom: 16px; }}
  .stat {{ background: #0f172a; padding: 12px 14px; border-radius: 8px; border: 1px solid #334155; }}
  .stat small {{ color: #94a3b8; display: block; font-size: 12px; margin-bottom: 4px; }}
  .stat strong {{ font-size: 17px; }}
  .flex {{ display: flex; gap: 22px; flex-wrap: wrap; align-items: center; }}
  table {{ width: 100%; border-collapse: collapse; font-size: 13.5px; }}
  th, td {{ text-align: left; padding: 7px 9px; border-bottom: 1px solid #334155; }}
  th {{ color: #94a3b8; }}
  h1, h2 {{ margin: 0 0 10px 0; }}
</style></head><body><div class="wrap">
  <div class="card" style="display:flex;justify-content:space-between;align-items:center">
    <div>
      <h1>{html.escape(c['name'])}</h1>
      <div style="color:#94a3b8;font-size:13px"><b>{html.escape(c['authenticity'])}</b> &bull; Bus: {html.escape(c['bus'])} &bull; Board: {html.escape(c.get('board_revision', 'N/A'))} &bull; FW: {html.escape(c['firmware'])} &bull; Serial: {html.escape(c['serial'])}</div>
      <div style="color:#64748b;font-size:12px">Mode: {html.escape(d['test_mode'])} &bull; GUID: {html.escape(c['guid'])} &bull; {d['timestamp']} ({d['duration_sec']}s)</div>
    </div>
    <div style="background:{badge_cls};padding:10px 22px;border-radius:10px;font-weight:800;font-size:20px">{d['verdict']}</div>
  </div>
  <div class="grid">
    <div class="stat"><small>Buttons</small><strong>{d['coverage']['buttons']}</strong></div>
    <div class="stat"><small>Axes Travel</small><strong>{d['coverage']['axes_full_travel']}</strong></div>
    <div class="stat"><small>Touch / D-Pad</small><strong>{html.escape(d['coverage']['touchpad_or_hat'])}</strong></div>
    <div class="stat"><small>Polling (Avg/Peak)</small><strong>{p['avg_hz']:.0f} / {p['peak_hz']:.0f} Hz</strong></div>
    <div class="stat"><small>Deadzone Rec</small><strong>{d['recommended_inner_deadzone_pct']}%</strong></div>
    <div class="stat"><small>Rumble &amp; Power</small><strong style="font-size:13px">{html.escape(c['rumble_test'])}<br>{html.escape(c['power_level'])}</strong></div>
  </div>
  {qc_card}
  {auto_card}
  <div class="card"><h2>Diagnostic Findings</h2><ul>{findings}</ul></div>
  <div class="card"><h2>2D Stick Circularity &amp; Polling Stability</h2>
    <div class="flex">
      {stick_svgs}
      <div style="flex:1;min-width:260px">
        <div style="font-size:13px;margin-bottom:6px"><b>Polling Interval Stability</b> (Mean: {p['mean_ms']} ms &bull; Jitter: {p['jitter_ms']} ms &bull; Lag Spikes: {p['outliers']})</div>
        {poll_svg}
        <div style="font-size:13px;margin-top:8px"><b>6-Axis Motion:</b> Gyro {m['rest_gyro_drift_dps']} deg/s rest drift &bull; Peak {m['peak_gyro_dps']} deg/s &bull; {pill(m['status'])}</div>
      </div>
    </div>
  </div>
  {tp_card}
  <div class="card"><h2>Axes, Drift, Travel &amp; Effective Bit-Depth</h2>
    <table><tr><th>Axis</th><th>Type</th><th>Rest</th><th>Drift</th><th>Jitter</th><th>Observed Range</th><th>Resolution</th><th>Status</th></tr>{axis_rows}</table>
  </div>
  <div class="card"><h2>Buttons, Idle Shorts &amp; Mechanical Switch Chatter</h2>
    <table><tr><th>Input</th><th>Presses</th><th>Shortest Hold</th><th>Fastest Gap</th><th>Chatter</th><th>Stuck Idle</th><th>Status</th></tr>{btn_rows}</table>
  </div>
</div></body></html>"""


def write_report_bundle(
    reports_dir: Path,
    data: dict,
    export_json: bool = True,
    export_txt: bool = True,
    auto_open_html: bool = True,
) -> str:
    reports_dir.mkdir(parents=True, exist_ok=True)
    stamp = datetime.datetime.now().strftime("%Y%m%d_%H%M%S")
    html_path = reports_dir / f"report_{stamp}.html"
    html_path.write_text(format_html_report(data), encoding="utf-8")

    if export_json:
        (reports_dir / f"report_{stamp}.json").write_text(json.dumps(data, indent=2), encoding="utf-8")
    if export_txt:
        txt_report = format_text_report(data)
        (reports_dir / f"report_{stamp}.txt").write_text(txt_report, encoding="utf-8")

    if auto_open_html:
        try:
            webbrowser.open(html_path.resolve().as_uri())
        except Exception:
            pass
    return str(html_path)


def export_debug_log(reports_dir: Path, diagnostic_snapshot: dict) -> str:
    reports_dir.mkdir(parents=True, exist_ok=True)
    stamp = datetime.datetime.now().strftime("%Y%m%d_%H%M%S")
    out_path = reports_dir / f"debug_log_{stamp}.json"
    payload = {
        "generated_at": datetime.datetime.now().isoformat(timespec="seconds"),
        "platform": platform.platform(),
        "python": sys.version,
        "frozen": bool(getattr(sys, "frozen", False)),
        "snapshot": diagnostic_snapshot,
    }
    out_path.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return str(out_path)
'''

# =============================================================================
# 4. core/diagnostics.py
# =============================================================================
FILES[CORE / "diagnostics.py"] = r'''"""
Diagnostic Data Models, ~1000 Hz Hardware Polling Session & Multi-Controller Manager.
Fixes:
  - Bug #1: True mechanical switch chatter filter (<5ms bounce gap + <18ms micro-pulse)
  - Bug #2: Direct DualSense 6-Axis IMU + delayed SDL2 Bluetooth sensor retry
  - Bug #3: Direct DualSense Adaptive Triggers, RGB/Player/Mic LEDs, MAC & BDM Board Rev
  - Bug #4: Perceptual x^1.6 Trigger-to-Haptics with dirty-state updates (zero 25Hz stutter)
  - Bug #6: Unified atomic DualSenseCompositor + HidHide cloaking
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


# =============================================================================
# DIAGNOSTIC DATA MODELS
# =============================================================================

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


# =============================================================================
# CONTROLLER SESSION
# =============================================================================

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
        self.ds4_status_msg: str = "Ready"

        # Non-PS5 dirty-state trigger haptics tracking
        self._generic_last_rumble: tuple[int, int] = (0, 0)
        self._generic_last_push: float = 0.0
        self._prev_hid_fingers: set[int] = set()

        self._init_state(joy, joy_index, claimed_hid_paths=claimed_hid_paths)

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

        # Open direct DualSense HID driver & atomic compositor for PS5 pads
        if self.family == "PS5" and reopen_hid:
            self.ds_comp.open(target_serial=self.serial, claimed_paths=claimed_hid_paths)

        t = self.ds_comp.telemetry
        self.bus = detect_connection_bus(self.guid, is_bt_hid=(t.connected and t.is_bluetooth))
        if t.connected:
            if t.mac_address != "Unavailable":
                self.serial = t.mac_address
            if t.fw_version:
                self.firmware_ver = t.fw_version
            if t.board_revision and t.board_revision != "Unknown":
                self.board_revision = t.board_revision
            self.fw_build_date = t.build_date

        self.auth_status, self.auth_verdict = inspect_authenticity(
            self.vid, self.pid, self.serial, self.family,
            board_rev=self.board_revision, fw_ver=self.firmware_ver,
        )

        self.motion = MotionSensorStats()
        if t.connected:
            self.motion.gyro_supported = True
            self.motion.accel_supported = True
            self.motion.source = "Direct HID (Calibrated)"
        else:
            self.motion.gyro_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_GYRO)
            self.motion.accel_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_ACCEL)
            self.motion.source = "SDL2 Sensor API" if (self.motion.gyro_supported or self.motion.accel_supported) else "None"

        self._attach_ts = time.perf_counter()
        self._sensor_retries_done = 0
        self.led_supported = t.connected or self.sdl.has_led(self.sdl_ptr) or self.family in ("PS4", "PS5")

        raw_pwr = self._safe_call(joy.get_power_level, "unknown")
        self.raw_power = raw_pwr
        self.power = format_power_level(raw_pwr, self.bus, t.battery_pct if t.connected else -1, t.battery_state)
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
        self.touchpad = TouchpadStats(supported=(self.family in ("PS4", "PS5") or t.connected))
        self.sticks: list[StickCircularity] = []
        self._configure_stick_pairs()

        self.polling = PollingAnalyzer()
        self.calibrating = False
        self.calib_start = 0.0
        self.calib_duration = 3.0
        self.calibrated_once = False

        self.rumble_result = "UNTESTED"
        self.rumble_pending_since = 0.0
        self.last_power_check = 0.0
        self.last_report_path = ""

        # PS5 Adaptive Trigger & LED state
        self.l2_effect = self.ds_comp.state.l2_mode if t.connected else "Off"
        self.r2_effect = self.ds_comp.state.r2_mode if t.connected else "Off"
        self.trigger_effect_status = self.ds_comp.last_status if self.family == "PS5" else "PS5 DualSense Only"
        self.led_mode = "Default"
        self.custom_rgb: tuple[int, int, int] = (0, 80, 255)
        self.last_led_tick = 0.0
        self.ds5_player_leds = 1
        self.ds5_mic_led = 0

        # Quick Tools state
        self.touch_mouse_enabled = False
        self.touch_mouse_sens = 1.6
        self._mouse_prev_fingers: dict[int, tuple[float, float]] = {}
        self._mouse_l_down = False
        self._mouse_r_down = False
        self.trigger_haptics_enabled = False

        # Auto-Test / Guided Wizard State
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

    # ---------------- DS4WINDOWS PROFILES & SERVICE ----------------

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

    def toggle_ds4_emulator(self) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
            self.ds4_status_msg = "DS4Windows Service Stopped"
        else:
            prof = self.active_ds4_profile
            hid_path = self.ds_comp.telemetry.device_path if self.ds_comp.telemetry.connected else ""
            self.ds4_emu.start(
                prof.output_mode,
                hid_device_path=hid_path,
                auto_cloak=self.settings.auto_cloak_hidhide,
            )
            self._apply_ds4_lightbar(prof)
            self.ds4_status_msg = f"Running Profile: {prof.name}"

    def _apply_ds4_lightbar(self, prof: DS4Profile) -> None:
        if prof.lightbar_mode == "DSX Manual":
            return  # Preserves Tab 3 custom RGB / Rainbow / DSX lightbar!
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
        """Routes rumble through DualSenseCompositor when active so DSX triggers/LEDs stay intact."""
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
        self.trigger_effect_status = (
            f"Applied L2={self.l2_effect} / R2={self.r2_effect} ({'Direct HID' if self.ds_comp.telemetry.connected else 'SDL2'})"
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

    def reset_stats(self) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
        self._init_state(self.joy, self.joy_index, reopen_hid=False)

    # ---------------- TOUCHPAD & TRIGGER HAPTICS ----------------

    def on_touchpad_event(self, kind: str, finger: int, x: float, y: float, now: float) -> None:
        valid = self.touchpad.on_touch(kind, finger, x, y)
        if valid and kind == "motion":
            self.polling.record(now)

        if valid and self.ds4_emu.active:
            self.ds4_emu.handle_touch_gesture(kind, x, y, self.active_ds4_profile)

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
        """Perceptual dirty-state Trigger-to-Haptics for non-PS5 pads (Xbox / PS4)."""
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

        # Delayed SDL2 sensor retry for Bluetooth non-PS5 controllers (Bug #2 fix)
        if not t.connected and not self.motion.gyro_supported and self._sensor_retries_done < 2:
            age = now - self._attach_ts
            if (self._sensor_retries_done == 0 and age >= 0.5) or (self._sensor_retries_done == 1 and age >= 1.5):
                self._sensor_retries_done += 1
                self.sdl_ptr = self.sdl.open_or_get_controller(self.joy_index, self.instance_id)
                self.motion.gyro_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_GYRO)
                self.motion.accel_supported = self.sdl.enable_sensor(self.sdl_ptr, SDL_SENSOR_ACCEL)
                if self.motion.gyro_supported or self.motion.accel_supported:
                    self.motion.source = "SDL2 Sensor API"

        # 1) Direct DualSense HID polling (6-Axis IMU, Touchpad & Battery)
        if t.connected:
            if self.ds_comp.poll_input(now):
                self.motion.update(t.gyro_rad_s, t.accel_m_s2, self.calibrating)
                cur_slots = set(t.touch_fingers.keys())
                for sl, (fx, fy) in t.touch_fingers.items():
                    kind = "down" if sl not in self._prev_hid_fingers else "motion"
                    self.on_touchpad_event(kind, sl, fx, fy, now)
                for sl in (self._prev_hid_fingers - cur_slots):
                    self.on_touchpad_event("up", sl, 0.0, 0.0, now)
                self._prev_hid_fingers = cur_slots
        elif self.motion.gyro_supported or self.motion.accel_supported:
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
            if any_chg:
                self.polling.record(now)
            if now - self.calib_start >= self.calib_duration:
                self.finish_calibration()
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

        if any_axis_changed:
            self.polling.record(now)

        for st in self.sticks:
            st.record(self.axes[st.ax_x].current, self.axes[st.ax_y].current)

        # Bug #4 Fix: Smooth perceptual dirty-state Trigger-to-Haptics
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
                if b.last_release_time > 0.0:
                    gap_ms = (now - b.last_release_time) * 1000.0
                    if gap_ms < 250.0:
                        b.fastest_gap_ms = gap_ms if b.fastest_gap_ms == 0.0 else min(b.fastest_gap_ms, gap_ms)
                    # Bug #1 Fix: True mechanical switch chatter requires ultra-fast bounce gap AND micro-hold pulse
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
                elif b.label == "R1" and is_down != self._mouse_r_down:
                    self._mouse_r_down = is_down
                    self.win_input.set_right(is_down)

        for h in self.hats:
            hx, hy = self.joy.get_hat(h.index)
            h.current = (hx, hy)
            if hy == 1:
                h.hit_up = True
            if hy == -1:
                h.hit_down = True
            if hx == -1:
                h.hit_left = True
            if hx == 1:
                h.hit_right = True

        if self.ds4_emu.active:
            self.ds4_emu.process_frame(self, self.active_ds4_profile, now)

        self._update_auto_test(now)

    # ---------------- AUTO SELF-TEST & GUIDED FULL TEST ----------------

    def current_auto_stage_id(self) -> str:
        return self.auto_queue[self.auto_idx][0] if (self.auto_active and 0 <= self.auto_idx < len(self.auto_queue)) else ""

    def current_auto_stage_title(self) -> str:
        return self.auto_queue[self.auto_idx][1] if (self.auto_active and 0 <= self.auto_idx < len(self.auto_queue)) else ""

    def start_auto_test(self, guided_full: bool = False) -> None:
        if self.ds4_emu.active:
            self.ds4_emu.stop(sess=self)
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
                self.auto_prompt = f"DID IT VIBRATE? Click YES or NO — Auto-finish in {rem:.1f}s"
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
        """Serializes live controller telemetry at 60 FPS for the pywebview frontend."""
        ho = self.auto_mode == "AUTO_SELF_TEST" and self.auto_completed
        warn_d = self.settings.stick_drift_warn_pct
        fail_d = self.settings.stick_drift_fail_pct
        prof = self.active_ds4_profile
        emu = self.ds4_emu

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
            "direct_hid": self.ds_comp.telemetry.connected,
            "hid_status": self.ds_comp.last_status,
            "power": self.power,
            "rumble_code": self.rumble_result,
            "rumble_short": format_rumble_short(self.rumble_result),
            "recommended_deadzone_pct": self.recommended_deadzone_pct(),
            "disconnect_events": self.disconnect_events,
            "calibrating": self.calibrating,
            "calib_remaining": round(max(0.0, self.calib_duration - (now - self.calib_start)), 1) if self.calibrating else 0.0,
            "last_report_path": self.last_report_path,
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
                "trigger_status": self.trigger_effect_status,
                "led_mode": self.led_mode,
                "custom_rgb": list(self.custom_rgb),
                "player_leds": self.ds5_player_leds,
                "mic_led": self.ds5_mic_led,
                "hw_mic_muted": self.ds_comp.telemetry.mic_muted_hw_btn,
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


# =============================================================================
# BACKGROUND ~1000 HZ CONTROLLER MANAGER (BACKEND ENGINE FOR PYWEBVIEW)
# =============================================================================

class ControllerManager:
    """
    Runs a dedicated ~1000 Hz hardware polling thread and exposes thread-safe
    actions and 60 FPS UI snapshots for the pywebview frontend.
    """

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
        self._conflicts_cache: list[str] = []
        self._last_conflict_scan: float = 0.0

        self.refresh_devices()

    def start_background_loop(self) -> None:
        if self._thread and self._thread.is_alive():
            return
        self._stop_evt.clear()
        self._thread = threading.Thread(target=self._poll_loop, daemon=True)
        self._thread.start()

    def shutdown(self) -> None:
        self._stop_evt.set()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=1.0)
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

    def refresh_devices(self, disconnected_iid: int | None = None) -> None:
        with self._lock:
            if disconnected_iid is not None:
                self.ignored_virtual_iids.discard(disconnected_iid)
                if disconnected_iid in self.sessions_by_iid:
                    s_disc = self.sessions_by_iid[disconnected_iid]
                    s_disc.disconnect_events += 1
                    s_disc.ds_comp.close()

            raw_joys = [pygame.joystick.Joystick(i) for i in range(pygame.joystick.get_count())]
            any_emu_starting = any(
                s.ds4_emu.active and (time.perf_counter() - s.ds4_emu.started_at) < 3.5
                for s in self.sessions_by_key.values()
            )

            physical_joys: list[tuple[int, pygame.joystick.JoystickType]] = []
            for raw_idx, j in enumerate(raw_joys):
                # Note: No deprecated j.init() call needed in pygame-ce 2.4+
                iid = j.get_instance_id()
                if iid in self.ignored_virtual_iids:
                    continue
                if any_emu_starting and iid not in self.sessions_by_iid and len(self.sessions_by_key) > 0:
                    nm_low = j.get_name().lower()
                    guid_low = j.get_guid().lower()
                    if "xbox 360" in nm_low or guid_low.startswith("030000005e0400008e02") or (
                        "wireless controller" in nm_low and guid_low.startswith("030000004c050000c405")
                    ):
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
                    if HAS_SDL2_CTRL:
                        try:
                            sess.sdl_ctrl = sdl2_ctrl.Controller.from_joystick(j)
                        except Exception:
                            sess.sdl_ctrl = None
                    sess.sdl_ptr = self.sdl.open_or_get_controller(raw_idx, sess.instance_id)
                    sess.ds_comp.attach_sdl_fallback(self.sdl, sess.sdl_ptr)
                    if sess.family == "PS5" and not sess.ds_comp.telemetry.connected:
                        sess.ds_comp.open(target_serial=sess.serial, claimed_paths=claimed_paths)
                    sess.refresh_power()

                if sess.ds_comp.telemetry.connected and sess.ds_comp.telemetry.device_path:
                    claimed_paths.add(sess.ds_comp.telemetry.device_path)
                self.sessions_by_iid[j.get_instance_id()] = sess

            self.active_idx = min(self.active_idx, max(0, len(self.joysticks) - 1))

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
            if now - self._last_conflict_scan >= 4.0:
                self._conflicts_cache = scan_conflicting_processes()
                self._last_conflict_scan = now

            sess = self.active_session
            for event in pygame.event.get():
                if event.type == pygame.JOYDEVICEADDED:
                    self.refresh_devices()
                    sess = self.active_session
                elif event.type == pygame.JOYDEVICEREMOVED:
                    self.refresh_devices(disconnected_iid=getattr(event, "instance_id", None))
                    sess = self.active_session
                elif EV_BATTERY is not None and event.type == EV_BATTERY:
                    t = self._match_event_session(event, sess)
                    if t:
                        t.refresh_power()
                elif EV_TP_DOWN is not None and event.type in (EV_TP_DOWN, EV_TP_MOTION, EV_TP_UP):
                    t = self._match_event_session(event, sess)
                    # Only use SDL2 touchpad events when direct DualSense HID is not already reading touch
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
                active_s.poll_hardware(now)

    def _poll_loop(self) -> None:
        while not self._stop_evt.is_set():
            try:
                self.poll_once()
            except Exception:
                pass
            time.sleep(0.001)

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
                    "hidhide_available": self.hidhide.available,
                    "hidhide_status": self.hidhide.last_status,
                    "sdl2_path": self.sdl.loaded_path,
                    "conflicts": self._conflicts_cache,
                },
                "qc_history": load_qc_history_for_device(
                    self.settings.resolve_reports_dir(), sess.device_qc_key()
                )[-15:] if sess else [],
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
'''

# =============================================================================
# 5. test_stage2.py
# =============================================================================
FILES[ROOT / "test_stage2.py"] = r'''"""
Stage 2 Verification Script
Tests ControllerManager ~1000 Hz loop, Bug #1 chatter filter, DS4Windows curve
sampler & profile persistence, UI 60 FPS JSON snapshot, and report generation.
"""

from __future__ import annotations
import json
import time

from core.diagnostics import ControllerManager


def main() -> None:
    print("=" * 72)
    print("STAGE 2 DIAGNOSTICS, DS4WINDOWS & REPORT ENGINE TEST")
    print("=" * 72)

    mgr = ControllerManager()
    mgr.start_background_loop()

    print("Running ~1000 Hz background hardware loop for 2.0 seconds...")
    print("  -> Press a few buttons rapidly and wiggle a stick if connected!")
    time.sleep(2.0)

    snap = mgr.get_ui_snapshot()
    # Verify snapshot is 100% JSON-serializable for pywebview JS bridge
    encoded = json.dumps(snap)
    print(f"UI Snapshot JSON : OK ({len(encoded):,} bytes)")
    print(f"Connected Pads   : {snap['controller_count']} | Conflicts: {snap['system']['conflicts'] or 'None'}")

    if snap["connected"]:
        s = snap["session"]
        print("-" * 72)
        print(f"Active Pad       : {s['name']} ({s['family']}/{s['bus']})")
        print(f"Authenticity     : {s['auth_verdict']}")
        print(f"Serial / FW      : {s['serial']} | {s['firmware']} ({s['fw_build_date']})")
        print(f"Power / HID      : {s['power']} | DirectHID={s['direct_hid']}")
        print(f"6-Axis Motion    : Source={s['motion']['source']} | Pitch={s['motion']['pitch']} deg | Roll={s['motion']['roll']} deg")
        print(f"Polling          : Avg={s['polling']['avg_hz']} Hz | Peak={s['polling']['peak_hz']} Hz | Samples={s['polling']['samples']}")

        pressed_any = [b for b in s["buttons"] if b["count"] > 0]
        chatter_any = [b for b in s["buttons"] if b["chatter"] > 0]
        print(f"Buttons Pressed  : {len(pressed_any)} | False Chatter Flagged: {len(chatter_any)}")
        for b in pressed_any[:5]:
            print(f"  - {b['display']}: {b['count']} hits, min_hold={b['min_hold_ms']}ms, fastest_gap={b['fastest_gap']}, status={b['status']}")

        print(f"DS4 Profiles     : {s['ds4']['profile_names']} | CurvePts={len(s['ds4']['ls_curve_pts'])}")

        # Test report generation without opening browser window
        sess = mgr.active_session
        if sess:
            old_open = mgr.settings.auto_open_html_report
            mgr.settings.auto_open_html_report = False
            rep_path = sess.export_reports()
            mgr.settings.auto_open_html_report = old_open
            print(f"Report Exported  : {rep_path}")

    dbg_path = mgr.export_system_debug_log()
    print(f"Debug Log Saved  : {dbg_path}")

    mgr.shutdown()
    print("=" * 72)
    print("STAGE 2 TEST PASSED CLEANLY")


if __name__ == "__main__":
    main()
'''


def main() -> None:
    print("Installing Stage 2 modules...")
    for path, content in FILES.items():
        path.write_text(content.lstrip("\n"), encoding="utf-8")
        py_compile.compile(str(path), doraise=True)
        print(f"  [OK] Wrote & syntax-verified: {path.relative_to(ROOT)}")
    print("\nAll Stage 2 files installed with zero syntax errors!")


if __name__ == "__main__":
    main()