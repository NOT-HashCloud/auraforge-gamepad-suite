"""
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

# Gyro Mouse / Gyro Aim: cursor pixels per radian of controller rotation at 1.0x sensitivity.
GYRO_PX_PER_RAD = 1500.0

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
        self._last_sess = None
        self._last_frame_ts: float = 0.0

    def start(self, output_mode: str, hid_device_path: str = "", auto_cloak: bool = True) -> None:
        self.stop()
        self.active = True
        self.started_at = time.perf_counter()
        self._idle_since = self.started_at
        self._last_frame_ts = 0.0
        self._pending_rumble = None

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
        self._last_sess = sess

        # 1) Forward game rumble atomically through ControllerSession -> DualSenseCompositor
        if self._pending_rumble is not None:
            low, high = self._pending_rumble
            self._pending_rumble = None
            boost = profile.rumble_boost
            if low > 0.01 or high > 0.01:
                # duration 0 = hold until the game sends a new value (games only notify on change)
                sess.send_rumble_pulse(min(1.0, low * boost), min(1.0, high * boost), 0)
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
        frame_dt = 0.0 if self._last_frame_ts <= 0.0 else max(0.0, min(0.02, now - self._last_frame_ts))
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
            "Back": "Share", "Create": "Share", "Start": "Options", "Guide": "PS",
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
            norm_lbl = canonical_map.get(lbl, lbl)
            rule = profile.remaps.get(lbl) or profile.remaps.get(norm_lbl, "Default (1:1)")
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

        if "L2" in trig_remapped:
            sl2 = 1.0 if "L2" in virtual_btns else 0.0
        if "R2" in trig_remapped:
            sr2 = 1.0 if "R2" in virtual_btns else 0.0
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
