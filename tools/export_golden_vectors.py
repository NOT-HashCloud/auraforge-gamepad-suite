"""
Exports deterministic golden test vectors from Python v2.1 math so Rust crates
can verify byte-for-byte and float-for-float parity via `cargo test`.
"""
from __future__ import annotations

import binascii
import json
import math
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GRAVITY = 9.80665
DEG_TO_RAD = math.pi / 180.0


def shape_radial_stick_ref(raw_x: float, raw_y: float, dz: float, adz: float, max_z: float, sens: float, curve: str):
    r = math.hypot(raw_x, raw_y)
    if r <= dz or r < 1e-6:
        return [0.0, 0.0]
    span = max(0.05, max_z - dz)
    norm = min(1.0, (r - dz) / span)
    if curve == "Enhanced":
        shaped = 0.55 * norm + 0.45 * (norm ** 3)
    elif curve == "Quadratic":
        shaped = norm * norm
    elif curve == "Instant":
        shaped = math.sqrt(norm)
    else:
        shaped = norm
    shaped = min(1.0, shaped * sens)
    if adz > 0.0 and shaped > 0.0:
        shaped = adz + shaped * (1.0 - adz)
    shaped = min(1.0, max(0.0, shaped))
    return [round(max(-1.0, min(1.0, (raw_x / r) * shaped)), 6), round(max(-1.0, min(1.0, (raw_y / r) * shaped)), 6)]


def build_common_47_v3(r_motor: int, l_motor: int, rgb: tuple[int, int, int], fw_ge_0224: bool) -> bytearray:
    common = bytearray(47)
    common[0] = 0x0F
    common[1] = 0x15
    common[2] = r_motor & 0xFF
    common[3] = l_motor & 0xFF
    common[10] = 0x05  # R2 Off
    common[21] = 0x05  # L2 Off
    common[38] = 0x02 | (0x04 if fw_ge_0224 else 0x00)  # Fixed index 38 valid_flag2
    common[41] = 0x02
    common[43] = 0x04  # 1 Player LED
    common[44], common[45], common[46] = rgb[0] & 0xFF, rgb[1] & 0xFF, rgb[2] & 0xFF
    return common


def build_usb_0x02_packet_v3(r_motor: int, l_motor: int, rgb: tuple[int, int, int], fw_ge_0224: bool) -> list[int]:
    pkt = bytearray(64)
    pkt[0] = 0x02
    common = build_common_47_v3(r_motor, l_motor, rgb, fw_ge_0224)
    for i, b in enumerate(common):
        pkt[1 + i] = b
    return list(pkt)


def build_bt_0x31_packet_v3(seq: int, r_motor: int, l_motor: int, rgb: tuple[int, int, int], fw_ge_0224: bool) -> list[int]:
    pkt = bytearray(78)
    pkt[0] = 0x31
    pkt[1] = (seq & 0x0F) << 4
    pkt[2] = 0x10
    common = build_common_47_v3(r_motor, l_motor, rgb, fw_ge_0224)
    for i, b in enumerate(common):
        pkt[3 + i] = b
    prefix_74 = bytes(pkt[slice(0, 74)])
    crc = binascii.crc32(b"\xA2" + prefix_74) & 0xFFFFFFFF
    struct.pack_into("<I", pkt, 74, crc)
    return list(pkt)


def build_imu_0x05_fixture() -> dict:
    buf = bytearray(41)
    buf[0] = 0x05
    struct.pack_into("<hhh", buf, 1, -10, 5, -2)
    struct.pack_into("<hhhhhh", buf, 7, 8847, -8847, 8840, -8850, 8855, -8845)
    struct.pack_into("<hh", buf, 19, 540, 540)
    struct.pack_into("<hhhhhh", buf, 23, 8200, -8184, 8190, -8194, 8210, -8174)

    raw_gyro = [1500, -800, 300]
    raw_accel = [12, 8190, -40]
    speed_2x = 1080.0
    g_biases = [-10.0, 5.0, -2.0]
    g_denoms = [17694.0, 17690.0, 17700.0]
    exp_gyro = [round((raw_gyro[i] - g_biases[i]) * (speed_2x / g_denoms[i]) * DEG_TO_RAD, 6) for i in range(3)]

    a_pairs = [(8200, -8184), (8190, -8194), (8210, -8174)]
    exp_accel = []
    for i, (ap, am) in enumerate(a_pairs):
        bias = (ap + am) / 2.0
        span = float(abs(ap - am))
        exp_accel.append(round((raw_accel[i] - bias) * ((2.0 * GRAVITY) / span), 6))

    return {
        "report_0x05_41_bytes": list(buf),
        "raw_gyro": raw_gyro,
        "raw_accel": raw_accel,
        "expected_gyro_rad_s": exp_gyro,
        "expected_accel_m_s2": exp_accel,
    }


def main() -> None:
    usb_pkt = build_usb_0x02_packet_v3(r_motor=128, l_motor=200, rgb=(37, 99, 235), fw_ge_0224=True)
    bt_pkt = build_bt_0x31_packet_v3(seq=3, r_motor=128, l_motor=200, rgb=(37, 99, 235), fw_ge_0224=True)
    assert len(usb_pkt) == 64, f"Expected 64B USB packet, got {len(usb_pkt)}"
    assert len(bt_pkt) == 78, f"Expected 78B BT packet, got {len(bt_pkt)}"
    crc_le = struct.unpack_from("<I", bytes(bt_pkt), 74)[0]

    curves = {}
    for c in ("Linear", "Enhanced", "Quadratic", "Instant"):
        curves[c] = [
            {"in": [0.04, 0.03], "out": shape_radial_stick_ref(0.04, 0.03, 0.08, 0.05, 0.95, 1.15, c)},
            {"in": [0.35, -0.40], "out": shape_radial_stick_ref(0.35, -0.40, 0.08, 0.05, 0.95, 1.15, c)},
            {"in": [0.70, 0.70], "out": shape_radial_stick_ref(0.70, 0.70, 0.08, 0.05, 0.95, 1.15, c)},
        ]

    payload = {
        "schema_version": "3.0.0",
        "dualsense_usb_0x02_v3": {
            "r_motor": 128,
            "l_motor": 200,
            "rgb": [37, 99, 235],
            "expected_64_bytes": usb_pkt,
        },
        "dualsense_bt_0x31_v3": {
            "seq": 3,
            "r_motor": 128,
            "l_motor": 200,
            "rgb": [37, 99, 235],
            "valid_flag2_offset_in_common": 38,
            "valid_flag2_value": 6,
            "expected_crc32_u32": crc_le,
            "expected_78_bytes": bt_pkt,
        },
        "imu_0x05_calibration": build_imu_0x05_fixture(),
        "stick_shaping": {
            "params": {"dz": 0.08, "adz": 0.05, "max_z": 0.95, "sens": 1.15},
            "curves": curves,
        },
        "chatter_filter": {
            "gap_thresh_ms": 5.0,
            "hold_thresh_ms": 18.0,
            "cases": [
                {"gap_ms": 3.2, "prev_hold_ms": 9.5, "deflected_stick_click": False, "expect_chatter": True},
                {"gap_ms": 9.0, "prev_hold_ms": 45.0, "deflected_stick_click": False, "expect_chatter": False},
                {"gap_ms": 2.8, "prev_hold_ms": 8.0, "deflected_stick_click": True, "expect_chatter": False},
            ],
        },
        "hidhide_path_parsing": [
            {
                "input": r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&0ce6#8&1a2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}",
                "expected_instance_id": r"HID\{00001124-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&0CE6\8&1A2B3C4D&0&0000",
            },
            {
                "input": r"\\?\hid#vid_054c&pid_0ce6&mi_03#7&2b3c4d5e&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}",
                "expected_instance_id": r"HID\VID_054C&PID_0CE6&MI_03\7&2B3C4D5E&0&0000",
            },
        ],
    }

    out_dir = ROOT / "rust" / "tests" / "fixtures"
    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / "golden_vectors.json"
    out_file.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"[OK] Exported golden test vectors ({out_file.stat().st_size} bytes) -> {out_file}")


if __name__ == "__main__":
    main()