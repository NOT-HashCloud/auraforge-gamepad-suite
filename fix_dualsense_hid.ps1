# fix_dualsense_hid.ps1 - Restores Stage 4.5 + Bug Hunt #1 (F5) core/dualsense_hid.py
$ErrorActionPreference = "Continue"
$Root = "C:\Users\FK\Desktop\ControllerLab"
Set-Location $Root
Write-Host "=== AURAForge Stage 5.1 Repair: DualSenseCompositor + CRLF Cleanup ===" -ForegroundColor Cyan

if (Test-Path ".git") {
    Write-Host "[OK] Local Git repository found at: $(Join-Path $Root '.git')" -ForegroundColor Green
    git log --oneline -3
} else {
    Write-Host "[WARN] .git folder not found in $Root" -ForegroundColor Yellow
}

# Safety backup of current core\dualsense_hid.py before patching
$bak = Join-Path $env:TEMP "dualsense_hid_pre_repair.py"
Copy-Item "core\dualsense_hid.py" $bak -Force
Write-Host "[OK] Backup saved to: $bak" -ForegroundColor DarkGray

$py = @'
import sys
from pathlib import Path

ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.cwd()

OLD_HEAD_ANCHOR = '"""\nDirect DualSense / DualSense Edge HID Driver & Atomic Output Compositor.\nEliminates SDL2 sensor/trigger/LED bugs and prevents DS4Windows vs. DSX packet collisions.\n"""'
OLD_BODY_ANCHOR = 'class IMUAxisCalib:\n    bias: int = 0\n    numer: float = 1.0\n    denom: float = 1.0'
OLD_TAIL_ANCHOR = '        if self.sdl_fallback is not None and self.sdl_ptr:\n            ok = self.sdl_fallback.send_effect(self.sdl_ptr, bytes(common))\n            if ok:\n                return True\n        return False'

NEW_DUALSENSE_HID = r'''"""
core/dualsense_hid.py - Atomic DualSense USB (0x02) & Bluetooth (0x31 + CRC32) HID Engine.
Preserves full DualSenseCompositor contract while adding:
  - Strict Gamepad HID usage filtering (0x0001:0x0005)
  - USB-first prioritization + live packet-arrival probe
  - Charge-only cable / dual-enumeration diagnostic hints
  - Factory 6-Axis IMU calibration (0x05), MAC Serial (0x09), Firmware & BDM-010..050 (0x20)
  - Custom Adaptive Trigger tuner (build_custom_resistance) + 6 hardware presets
"""

from __future__ import annotations

import binascii
import struct
import time
from dataclasses import dataclass, field

try:
    import hid
    HAS_HIDAPI = True
except Exception:
    hid = None
    HAS_HIDAPI = False

SONY_VID = 0x054C
DUALSENSE_PIDS = (0x0CE6, 0x0DF2)

DS5_TRIGGER_ORDER = [
    "Off",
    "Resistance",
    "Weapon",
    "Bow",
    "MachineGun",
    "Gallop",
]

PLAYER_LED_MASKS = {
    0: 0x00,
    1: 0x04,
    2: 0x0A,
    3: 0x15,
    4: 0x1B,
    5: 0x1F,
}


def build_custom_resistance(start_pos: int, force: int) -> bytes:
    """Builds an 11-byte continuous resistance trigger payload (0..255 start & force)."""
    s = max(0, min(255, int(start_pos)))
    f = max(0, min(255, int(force)))
    if f == 0:
        return bytes([0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    return bytes([0x01, s, f, 0, 0, 0, 0, 0, 0, 0, 0])


def build_trigger_preset(mode: str, custom: tuple[int, int] = (40, 180)) -> bytes:
    """Returns an 11-byte DualSense Adaptive Trigger effect buffer."""
    if mode == "Custom":
        return build_custom_resistance(custom[0], custom[1])
    if mode == "Resistance":
        return build_custom_resistance(36, 210)
    if mode == "Weapon":
        z_mask = (1 << 2) | (1 << 6)
        return bytes([0x25, z_mask & 0xFF, (z_mask >> 8) & 0xFF, 0x07, 0, 0, 0, 0, 0, 0, 0])
    if mode == "Bow":
        z_mask = (1 << 1) | (1 << 7)
        forces = (7 & 0x07) | ((6 & 0x07) << 3)
        return bytes([0x22, z_mask & 0xFF, (z_mask >> 8) & 0xFF, forces, 0, 0, 0, 0, 0, 0, 0])
    if mode == "MachineGun":
        z_mask = 0x03F8
        packed = sum(7 << (3 * z) for z in range(3, 10))
        p_bytes = packed.to_bytes(4, "little")
        return bytes([0x26, z_mask & 0xFF, (z_mask >> 8) & 0xFF, *p_bytes, 0, 0, 24, 0])
    if mode == "Gallop":
        z_mask = 0x03FC
        packed = sum((7 if (z % 2) else 3) << (3 * z) for z in range(2, 10))
        p_bytes = packed.to_bytes(4, "little")
        return bytes([0x26, z_mask & 0xFF, (z_mask >> 8) & 0xFF, *p_bytes, 0, 0, 11, 0])
    return bytes([0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])


@dataclass
class DualSenseTelemetry:
    connected: bool = False
    is_bluetooth: bool = False
    device_path: str = ""
    mac_address: str = "Unavailable"
    fw_version: int = 0
    hw_info: int = 0
    board_revision: str = "Unknown"
    build_date: str = ""
    battery_pct: int = -1
    battery_state: str = ""
    gyro_rad_s: tuple[float, float, float] = (0.0, 0.0, 0.0)
    accel_m_s2: tuple[float, float, float] = (0.0, 9.81, 0.0)
    touch_fingers: dict[int, tuple[float, float]] = field(default_factory=dict)
    mic_muted_hw_btn: bool = False
    last_packet_ts: float = 0.0
    usb_endpoints_seen: int = 0
    bt_endpoints_seen: int = 0
    transport_hint: str = ""


@dataclass
class DualSenseOutputState:
    l2_mode: str = "Off"
    r2_mode: str = "Off"
    l2_custom: tuple[int, int] = (40, 180)
    r2_custom: tuple[int, int] = (40, 180)
    l2_bytes: bytes = field(default_factory=lambda: build_trigger_preset("Off"))
    r2_bytes: bytes = field(default_factory=lambda: build_trigger_preset("Off"))
    rgb: tuple[int, int, int] = (0, 80, 255)
    player_leds: int = 1
    mic_led: int = 0
    game_rumble: tuple[int, int] = (0, 0)
    game_rumble_until: float = 0.0
    haptic_rumble: tuple[int, int] = (0, 0)


class _IMUCalibration:
    """Applies Sony Feature Report 0x05 factory gyro/accel trim with nominal fallback."""

    DEG_TO_RAD = 0.017453292519943295
    GRAVITY = 9.80665

    def __init__(self) -> None:
        self.valid = False
        self.g_bias = [0.0, 0.0, 0.0]
        self.g_scale = [
            (2000.0 / 32768.0) * self.DEG_TO_RAD,
            (2000.0 / 32768.0) * self.DEG_TO_RAD,
            (2000.0 / 32768.0) * self.DEG_TO_RAD,
        ]
        self.a_bias = [0.0, 0.0, 0.0]
        self.a_scale = [
            self.GRAVITY / 8192.0,
            self.GRAVITY / 8192.0,
            self.GRAVITY / 8192.0,
        ]

    def load_from_report_0x05(self, buf: bytes) -> bool:
        if len(buf) < 35 or buf[0] != 0x05:
            return False
        try:
            gb0, gb1, gb2 = struct.unpack_from("<hhh", buf, 1)
            v = struct.unpack_from("<hhhhhh", buf, 7)
            spd_plus, spd_minus = struct.unpack_from("<hh", buf, 19)
            av = struct.unpack_from("<hhhhhh", buf, 23)

            if abs(v[0] + v[1]) <= abs(v[0] + v[3]):
                g_pairs = [(v[0], v[1]), (v[2], v[3]), (v[4], v[5])]
            else:
                g_pairs = [(v[0], v[3]), (v[1], v[4]), (v[2], v[5])]

            speed_2x = float(spd_plus + spd_minus)
            if speed_2x > 100.0:
                new_gs = []
                for plus_v, minus_v in g_pairs:
                    denom = float(abs(plus_v - minus_v))
                    if denom < 500.0:
                        return False
                    new_gs.append((speed_2x / denom) * self.DEG_TO_RAD)
                self.g_bias = [float(gb0), float(gb1), float(gb2)]
                self.g_scale = new_gs

            a_pairs = [(av[0], av[1]), (av[2], av[3]), (av[4], av[5])]
            new_ab, new_as = [], []
            for plus_v, minus_v in a_pairs:
                span = float(abs(plus_v - minus_v))
                if span < 1000.0:
                    return False
                new_ab.append((plus_v + minus_v) / 2.0)
                new_as.append((2.0 * self.GRAVITY) / span)
            self.a_bias = new_ab
            self.a_scale = new_as
            self.valid = True
            return True
        except Exception:
            return False

    def transform_gyro(self, gx: int, gy: int, gz: int) -> tuple[float, float, float]:
        return (
            (gx - self.g_bias[0]) * self.g_scale[0],
            (gy - self.g_bias[1]) * self.g_scale[1],
            (gz - self.g_bias[2]) * self.g_scale[2],
        )

    def transform_accel(self, ax: int, ay: int, az: int) -> tuple[float, float, float]:
        return (
            (ax - self.a_bias[0]) * self.a_scale[0],
            (ay - self.a_bias[1]) * self.a_scale[1],
            (az - self.a_bias[2]) * self.a_scale[2],
        )


def _decode_bdm_revision(hw_info: int) -> str:
    if hw_info == 0:
        return "Unknown"
    rev_byte = (hw_info >> 8) & 0xFF
    mapping = {
        0x03: "BDM-010",
        0x04: "BDM-020",
        0x05: "BDM-030",
        0x06: "BDM-040",
        0x07: "BDM-050",
        0x08: "BDM-050",
    }
    if rev_byte in mapping:
        return mapping[rev_byte]
    low_nib = hw_info & 0xFF
    if rev_byte > 0x08:
        return f"BDM-060 (HW 0x{hw_info:04X})"
    return f"BDM (0x{hw_info:04X})" if low_nib else "Unknown"


class DualSenseCompositor:
    """
    Single-owner atomic HID compositor for Sony DualSense / DualSense Edge.
    Combines ViGEmBus game rumble, perceptual Trigger-to-Haptics, DSX Adaptive Triggers,
    RGB Lightbar, 5 white Player LEDs, and Mic Mute LED into ONE atomic HID write.
    """

    def __init__(self, sdl_fallback=None) -> None:
        self._dev = None
        self._sdl = sdl_fallback
        self._sdl_ptr = None
        self._imu = _IMUCalibration()
        self.telemetry = DualSenseTelemetry()
        self.state = DualSenseOutputState()
        self.last_status: str = "Direct HID Ready" if HAS_HIDAPI else "HIDAPI Missing (SDL2 Fallback)"
        self._last_haptic_push: float = 0.0

    def attach_sdl_fallback(self, sdl, sdl_ptr) -> None:
        self._sdl = sdl
        self._sdl_ptr = sdl_ptr

    @staticmethod
    def _is_bt_path(path_low: str) -> bool:
        return ("bthenum" in path_low) or ("00001124" in path_low)

    @staticmethod
    def _normalize_serial(s: str) -> str:
        return "".join(ch for ch in (s or "").upper() if ch.isalnum())

    def _enumerate_candidates(self, target_serial: str, claimed_paths: set[str] | None) -> tuple[list[dict], int, int]:
        if not HAS_HIDAPI:
            return [], 0, 0
        raw_all: list[dict] = []
        for pid in DUALSENSE_PIDS:
            try:
                raw_all.extend(hid.enumerate(SONY_VID, pid) or [])
            except Exception:
                pass

        want_ser = self._normalize_serial(target_serial) if target_serial and target_serial != "Unavailable" else ""
        claimed_low = {p.lower() for p in (claimed_paths or set())}

        filtered: list[dict] = []
        usb_cnt = 0
        bt_cnt = 0

        for d in raw_all:
            raw_path = d.get("path")
            if not raw_path:
                continue
            path_str = raw_path.decode("utf-8", errors="ignore") if isinstance(raw_path, bytes) else str(raw_path)
            path_low = path_str.lower()

            up = int(d.get("usage_page", 0) or 0)
            us = int(d.get("usage", 0) or 0)
            iface = int(d.get("interface_number", -1) if d.get("interface_number") is not None else -1)

            if up != 0 or us != 0:
                if not (up == 0x0001 and us == 0x0005):
                    continue
            else:
                if iface not in (-1, 0) or "mi_01" in path_low or "mi_02" in path_low or "mi_03" in path_low:
                    continue

            is_bt = self._is_bt_path(path_low)
            if is_bt:
                bt_cnt += 1
            else:
                usb_cnt += 1

            if path_low in claimed_low:
                continue

            d_ser = self._normalize_serial(str(d.get("serial_number") or ""))
            ser_match = bool(want_ser and d_ser and want_ser == d_ser)

            filtered.append({
                "raw_path": raw_path,
                "path_str": path_str,
                "path_low": path_low,
                "is_bt": is_bt,
                "ser_match": ser_match,
                "serial_str": str(d.get("serial_number") or ""),
            })

        filtered.sort(key=lambda c: (1 if c["is_bt"] else 0, 0 if c["ser_match"] else 1))
        return filtered, usb_cnt, bt_cnt

    def has_active_usb_candidate(self, target_serial: str = "Unavailable") -> bool:
        """Checks if a wired USB DualSense HID endpoint is currently producing packets while on BT."""
        if not HAS_HIDAPI or not self.telemetry.is_bluetooth:
            return False
        cands, usb_cnt, bt_cnt = self._enumerate_candidates(target_serial, None)
        self.telemetry.usb_endpoints_seen = usb_cnt
        self.telemetry.bt_endpoints_seen = bt_cnt
        self._update_transport_hint()
        for c in cands:
            if c["is_bt"]:
                continue
            d = None
            try:
                d = hid.device()
                d.open_path(c["raw_path"])
                d.set_nonblocking(True)
                for _ in range(5):
                    raw = d.read(128)
                    if raw and len(raw) >= 32:
                        d.close()
                        d = None
                        return True
                    time.sleep(0.004)
            except Exception:
                pass
            finally:
                if d is not None:
                    try:
                        d.close()
                    except Exception:
                        pass
        return False

    def _read_device_metadata(self, dev, is_bt: bool) -> None:
        try:
            rep05 = bytes(dev.get_feature_report(0x05, 41))
            self._imu.load_from_report_0x05(rep05)
        except Exception:
            pass

        try:
            rep09 = bytes(dev.get_feature_report(0x09, 20))
            if len(rep09) >= 7 and rep09[0] == 0x09:
                mac_bytes = rep09[6:0:-1]
                if any(mac_bytes):
                    self.telemetry.mac_address = ":".join(f"{b:02X}" for b in mac_bytes)
        except Exception:
            pass

        try:
            rep20 = bytes(dev.get_feature_report(0x20, 64))
            if len(rep20) >= 32 and rep20[0] == 0x20:
                b_date = rep20[1:12].decode("ascii", errors="ignore").strip()
                b_time = rep20[12:20].decode("ascii", errors="ignore").strip()
                b_date = " ".join(b_date.split())
                self.telemetry.build_date = f"{b_date} {b_time}".strip()
                hw_info, fw_ver = struct.unpack_from("<II", rep20, 24)
                self.telemetry.hw_info = int(hw_info)
                self.telemetry.fw_version = int(fw_ver)
                self.telemetry.board_revision = _decode_bdm_revision(int(hw_info))
        except Exception:
            pass

    def _update_transport_hint(self) -> None:
        t = self.telemetry
        if not t.connected:
            t.transport_hint = ""
            return
        if t.is_bluetooth and t.usb_endpoints_seen == 0 and t.battery_state in ("Charging", "Full"):
            t.transport_hint = (
                "USB Power Only (No USB Data): Controller is charging via USB while communicating over Bluetooth. "
                "Use a data-capable USB-C cable or turn off Bluetooth and press PS for wired USB + Audio."
            )
        elif t.is_bluetooth and t.usb_endpoints_seen > 0:
            t.transport_hint = (
                "USB & Bluetooth Both Enumerated: DualSense firmware is still routing HID over Bluetooth. "
                "Toggle PC Bluetooth off briefly or reconnect USB while controller is off to force wired USB."
            )
        else:
            t.transport_hint = ""

    def open(self, target_serial: str = "Unavailable", claimed_paths: set[str] | None = None) -> bool:
        self.close()
        if not HAS_HIDAPI:
            self.last_status = "hidapi not installed (SDL2 Fallback)"
            return False

        candidates, usb_cnt, bt_cnt = self._enumerate_candidates(target_serial, claimed_paths)
        self.telemetry.usb_endpoints_seen = usb_cnt
        self.telemetry.bt_endpoints_seen = bt_cnt

        if not candidates:
            self.last_status = "No DualSense HID endpoint found"
            return False

        opened_list: list[tuple[object, dict, bytes | None]] = []
        chosen_tuple: tuple[object, dict, bytes | None] | None = None

        for cand in candidates:
            try:
                d = hid.device()
                d.open_path(cand["raw_path"])
                d.set_nonblocking(True)
            except Exception:
                continue

            try:
                d.get_feature_report(0x05, 41)
            except Exception:
                pass

            got_pkt: bytes | None = None
            probe_loops = 9 if len(candidates) > 1 else 4
            for _ in range(probe_loops):
                try:
                    raw = d.read(128)
                    if raw and len(raw) >= 10:
                        got_pkt = bytes(raw)
                        break
                except Exception:
                    break
                time.sleep(0.005)

            if got_pkt is not None:
                chosen_tuple = (d, cand, got_pkt)
                break
            opened_list.append((d, cand, None))

        if chosen_tuple is None and opened_list:
            chosen_tuple = opened_list.pop(0)

        for unused_dev, _, _ in opened_list:
            if chosen_tuple is None or unused_dev is not chosen_tuple[0]:
                try:
                    unused_dev.close()
                except Exception:
                    pass

        if chosen_tuple is None:
            self.last_status = "DualSense HID busy or blocked"
            return False

        dev, cand, first_pkt = chosen_tuple
        self._dev = dev
        now = time.perf_counter()
        self.telemetry.connected = True
        self.telemetry.is_bluetooth = bool(cand["is_bt"])
        self.telemetry.device_path = cand["path_low"]
        self.telemetry.last_packet_ts = now

        if cand["serial_str"] and len(self._normalize_serial(cand["serial_str"])) == 12:
            s_clean = self._normalize_serial(cand["serial_str"])
            self.telemetry.mac_address = ":".join(s_clean[i:i + 2] for i in range(0, 12, 2))

        self._read_device_metadata(dev, self.telemetry.is_bluetooth)
        if first_pkt:
            self._parse_input_packet(first_pkt, now)

        self._update_transport_hint()
        bus_lbl = "Bluetooth 0x31" if self.telemetry.is_bluetooth else "USB 0x02"
        self.last_status = f"Direct HID Active ({bus_lbl})"
        self._flush_output(now)
        return True

    def close(self) -> None:
        if self._dev is not None:
            try:
                self._dev.close()
            except Exception:
                pass
            self._dev = None
        self.telemetry.connected = False
        self.telemetry.device_path = ""
        self.telemetry.touch_fingers.clear()

    def _parse_input_packet(self, pkt: bytes, now: float) -> bool:
        n = len(pkt)
        rep_id = pkt[0]

        if rep_id == 0x01 and not self.telemetry.is_bluetooth and n >= 63:
            off = 0
        elif rep_id == 0x31 and n >= 77:
            off = 1
            self.telemetry.is_bluetooth = True
        elif rep_id == 0x01 and self.telemetry.is_bluetooth and n >= 10:
            self.telemetry.last_packet_ts = now
            self._flush_output(now)
            return True
        else:
            return False

        self.telemetry.last_packet_ts = now

        if n > 10 + off:
            self.telemetry.mic_muted_hw_btn = bool(pkt[10 + off] & 0x04)

        if n >= 28 + off:
            gx, gy, gz, ax, ay, az = struct.unpack_from("<hhhhhh", pkt, 16 + off)
            self.telemetry.gyro_rad_s = self._imu.transform_gyro(gx, gy, gz)
            self.telemetry.accel_m_s2 = self._imu.transform_accel(ax, ay, az)

        if n >= 41 + off:
            fingers: dict[int, tuple[float, float]] = {}
            for slot, base in ((0, 33 + off), (1, 37 + off)):
                c_byte = pkt[base]
                if (c_byte & 0x80) == 0:
                    b1, b2, b3 = pkt[base + 1], pkt[base + 2], pkt[base + 3]
                    raw_x = ((b2 & 0x0F) << 8) | b1
                    raw_y = (b3 << 4) | ((b2 & 0xF0) >> 4)
                    fingers[slot] = (
                        max(0.0, min(1.0, raw_x / 1919.0)),
                        max(0.0, min(1.0, raw_y / 1079.0)),
                    )
            self.telemetry.touch_fingers = fingers

        if n > 53 + off:
            b_byte = pkt[53 + off]
            b_raw = b_byte & 0x0F
            b_st = (b_byte >> 4) & 0x0F
            if b_st == 0x0:
                self.telemetry.battery_pct = min(100, b_raw * 10 + 5)
                self.telemetry.battery_state = "Discharging"
            elif b_st == 0x1:
                self.telemetry.battery_pct = min(100, b_raw * 10 + 5)
                self.telemetry.battery_state = "Charging"
            elif b_st == 0x2:
                self.telemetry.battery_pct = 100
                self.telemetry.battery_state = "Full"
            else:
                self.telemetry.battery_pct = min(100, b_raw * 10 + 5)
                self.telemetry.battery_state = "USB Active"
            self._update_transport_hint()

        return True

    def poll_input(self, now: float) -> bool:
        if self.state.game_rumble != (0, 0) and self.state.game_rumble_until > 0.0 and now >= self.state.game_rumble_until:
            self.state.game_rumble = (0, 0)
            self.state.game_rumble_until = 0.0
            self._flush_output(now)

        if not self.telemetry.connected or self._dev is None:
            return False

        latest_pkt: bytes | None = None
        try:
            for _ in range(16):
                buf = self._dev.read(128)
                if not buf:
                    break
                latest_pkt = bytes(buf)
        except Exception:
            self.close()
            return False

        if latest_pkt is None:
            return False
        return self._parse_input_packet(latest_pkt, now)

    def _build_common_47_payload(self) -> bytearray:
        st = self.state
        low_l = max(st.game_rumble[0], st.haptic_rumble[0]) & 0xFF
        high_r = max(st.game_rumble[1], st.haptic_rumble[1]) & 0xFF

        p = bytearray(47)
        p[0] = 0x0F
        p[1] = 0x15
        p[2] = high_r
        p[3] = low_l
        p[8] = max(0, min(2, int(st.mic_led)))
        p[10:21] = st.r2_bytes[:11]
        p[21:32] = st.l2_bytes[:11]
        p[39] = 0x02
        p[41] = 0x02
        p[43] = PLAYER_LED_MASKS.get(int(st.player_leds), 0x04)
        p[44] = st.rgb[0] & 0xFF
        p[45] = st.rgb[1] & 0xFF
        p[46] = st.rgb[2] & 0xFF
        return p

    def _flush_output(self, now: float | None = None) -> bool:
        payload = self._build_common_47_payload()
        if self.telemetry.connected and self._dev is not None:
            try:
                if not self.telemetry.is_bluetooth:
                    rep = bytearray(64)
                    rep[0] = 0x02
                    rep[1:48] = payload
                    self._dev.write(bytes(rep))
                else:
                    rep = bytearray(78)
                    rep[0] = 0x31
                    rep[1] = 0x02
                    rep[2:49] = payload
                    crc = binascii.crc32(b"\xA2" + bytes(rep[:74])) & 0xFFFFFFFF
                    rep[74:78] = crc.to_bytes(4, "little")
                    self._dev.write(bytes(rep))
                return True
            except Exception:
                self.close()

        if self._sdl is not None and self._sdl_ptr:
            return bool(self._sdl.send_effect(self._sdl_ptr, bytes(payload)))
        return False

    def set_game_rumble(self, low: float, high: float, duration_ms: int = 1200) -> bool:
        l_byte = max(0, min(255, int(round(low * 255.0))))
        r_byte = max(0, min(255, int(round(high * 255.0))))
        now = time.perf_counter()
        self.state.game_rumble = (l_byte, r_byte)
        # duration_ms <= 0 means "hold until the next update" (ViGEmBus game-rumble semantics).
        if (l_byte or r_byte) and duration_ms > 0:
            self.state.game_rumble_until = now + max(0.05, duration_ms / 1000.0)
        else:
            self.state.game_rumble_until = 0.0
        return self._flush_output(now)

    def stop_rumble(self) -> None:
        if self.state.game_rumble != (0, 0) or self.state.haptic_rumble != (0, 0):
            self.state.game_rumble = (0, 0)
            self.state.game_rumble_until = 0.0
            self.state.haptic_rumble = (0, 0)
            self._flush_output()

    def update_trigger_haptics(self, l2_norm: float, r2_norm: float, mode: str = "Balanced", now: float = 0.0) -> None:
        if now <= 0.0:
            now = time.perf_counter()

        def shape(v: float) -> int:
            if v < 0.04:
                return 0
            return int(min(1.0, 0.12 + 0.88 * (v ** 1.6)) * 255)

        lv, rv = shape(l2_norm), shape(r2_norm)
        if mode == "Balanced":
            pk = max(lv, rv)
            nl, nr = int(pk * 0.85), pk
        else:
            nl, nr = lv, rv

        pl, pr = self.state.haptic_rumble
        if nl == 0 and nr == 0:
            if pl != 0 or pr != 0:
                self.state.haptic_rumble = (0, 0)
                self._flush_output(now)
            return

        if abs(nl - pl) >= 8 or abs(nr - pr) >= 8 or (now - self._last_haptic_push) >= 0.25:
            self.state.haptic_rumble = (nl, nr)
            self._last_haptic_push = now
            self._flush_output(now)

    def set_adaptive_triggers(self, l2_mode: str | None = None, r2_mode: str | None = None) -> bool:
        if l2_mode is not None:
            self.state.l2_mode = l2_mode
            self.state.l2_bytes = build_trigger_preset(l2_mode, self.state.l2_custom)
        if r2_mode is not None:
            self.state.r2_mode = r2_mode
            self.state.r2_bytes = build_trigger_preset(r2_mode, self.state.r2_custom)
        return self._flush_output()

    def set_custom_trigger(self, side: str, start_pos: int, force: int) -> bool:
        s = max(0, min(255, int(start_pos)))
        f = max(0, min(255, int(force)))
        if side.upper() == "L2":
            self.state.l2_custom = (s, f)
            self.state.l2_mode = "Custom"
            self.state.l2_bytes = build_custom_resistance(s, f)
        else:
            self.state.r2_custom = (s, f)
            self.state.r2_mode = "Custom"
            self.state.r2_bytes = build_custom_resistance(s, f)
        return self._flush_output()

    def set_leds(
        self,
        rgb: tuple[int, int, int] | None = None,
        player_leds: int | None = None,
        mic_led: int | None = None,
    ) -> bool:
        if rgb is not None:
            self.state.rgb = (int(rgb[0]) & 0xFF, int(rgb[1]) & 0xFF, int(rgb[2]) & 0xFF)
        if player_leds is not None:
            self.state.player_leds = max(0, min(5, int(player_leds)))
        if mic_led is not None:
            self.state.mic_led = max(0, min(2, int(mic_led)))
        return self._flush_output()
'''


def read_normalized(p: Path):
    raw_bytes = p.read_bytes()
    had_double_cr = b"\r\r\n" in raw_bytes
    text_raw = raw_bytes.decode("utf-8")
    bom = text_raw.startswith("\ufeff")
    if bom:
        text_raw = text_raw[1:]
    crlf = "\r\n" in text_raw
    lf_text = text_raw.replace("\r\n", "\n").replace("\r", "\n")
    return lf_text, bom, crlf, had_double_cr


def write_normalized(p: Path, lf_text: str, bom: bool, crlf: bool) -> None:
    out = lf_text.replace("\n", "\r\n") if crlf else lf_text
    if bom:
        out = "\ufeff" + out
    p.write_bytes(out.encode("utf-8"))


def main() -> int:
    ds_path = ROOT / "core" / "dualsense_hid.py"
    if not ds_path.exists():
        print(f"[ABORT] Missing {ds_path}")
        return 1

    ds_text, ds_bom, ds_crlf, _ = read_normalized(ds_path)

    already_fixed = (
        "transport_hint: str" in ds_text
        and "def has_active_usb_candidate" in ds_text
        and "def set_custom_trigger" in ds_text
        and "duration_ms <= 0" in ds_text
    )

    pending_writes = []

    if already_fixed:
        print("  [SKIP] core/dualsense_hid.py already has Stage 4.5 + Bug Hunt #1 (F5).")
    else:
        stripped = ds_text.strip()
        errors = []
        if not stripped.startswith(OLD_HEAD_ANCHOR):
            errors.append("HEAD anchor mismatch in core/dualsense_hid.py")
        if ds_text.count(OLD_BODY_ANCHOR) != 1:
            errors.append(f"BODY anchor found {ds_text.count(OLD_BODY_ANCHOR)} time(s), expected 1")
        if not stripped.endswith(OLD_TAIL_ANCHOR):
            errors.append("TAIL anchor mismatch in core/dualsense_hid.py")

        if errors:
            print("[ABORT] Anchor verification failed - NOTHING was written:")
            for e in errors:
                print("  - " + e)
            return 2

        try:
            compile(NEW_DUALSENSE_HID, "core/dualsense_hid.py", "exec")
        except SyntaxError as exc:
            print(f"[ABORT] Replacement dualsense_hid.py failed compile: {exc}")
            return 3

        pending_writes.append((ds_path, NEW_DUALSENSE_HID, ds_bom, ds_crlf or True))
        print("  [OK] core/dualsense_hid.py :: restored Stage 4.5 DualSenseCompositor + F5 rumble hold")

    # Also clean any accidental \r\r\n double-CRLF sequences in main.py / core/*.py
    py_targets = [ROOT / "main.py"] + sorted((ROOT / "core").glob("*.py"))
    for pt in py_targets:
        if pt == ds_path and not already_fixed:
            continue
        lf_t, bom_t, crlf_t, had_dbl = read_normalized(pt)
        try:
            compile(lf_t, str(pt.relative_to(ROOT)), "exec")
        except SyntaxError as exc:
            print(f"[ABORT] {pt} failed compile check: {exc}")
            return 3
        if had_dbl:
            pending_writes.append((pt, lf_t, bom_t, True))
            print(f"  [OK] {pt.relative_to(ROOT)} :: normalized doubled CR-CR-LF line endings")

    for p, lf_t, bom_t, crlf_t in pending_writes:
        write_normalized(p, lf_t, bom_t, crlf_t)

    print(f"\n[DONE] Wrote {len(pending_writes)} file(s) cleanly.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
'@

$tmpPy = Join-Path $env:TEMP "auraforge_repair_ds_hid.py"
[System.IO.File]::WriteAllText($tmpPy, $py, (New-Object System.Text.UTF8Encoding($false)))
python $tmpPy $Root
if ($LASTEXITCODE -ne 0) {
    Write-Host "Repair aborted - your files were not modified." -ForegroundColor Red
    exit 1
}

# Clear stale bytecode caches and compile-check every Python module
Remove-Item -Recurse -Force "__pycache__", "core\__pycache__" -ErrorAction SilentlyContinue
$pyFiles = @("main.py") + (Get-ChildItem "core\*.py" | ForEach-Object { "core\" + $_.Name })
python -m py_compile @pyFiles
if ($LASTEXITCODE -ne 0) {
    Write-Host "py_compile FAILED!" -ForegroundColor Red
    exit 1
}
Write-Host "[OK] All Python modules compiled cleanly." -ForegroundColor Green

# Optional pyflakes lint check
python -c "import pyflakes" 2>$null
if ($LASTEXITCODE -eq 0) {
    python -m pyflakes main.py core
    Write-Host "[OK] pyflakes check complete." -ForegroundColor Green
}

# Ensure .gitignore ignores numbered source bundles too
if (Test-Path ".gitignore") {
    $giText = Get-Content ".gitignore" -Raw
    if ($giText -notmatch "auraforge_source_bundle\*\.txt") {
        Add-Content -Path ".gitignore" -Value "auraforge_source_bundle*.txt" -Encoding utf8
    }
}

Write-Host "`n--- Git Diff Stat vs HEAD (00bbb14) ---" -ForegroundColor Cyan
git --no-pager diff --stat
Write-Host "`nLaunching AURAForge Gamepad Suite for Stage 5.1 Smoke Test..." -ForegroundColor Cyan
python main.py