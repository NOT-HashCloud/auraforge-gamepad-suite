# bootstrap_v3_rust.ps1 - Stages AURAForge v3.0 Rust Architecture, Unslop Chart, Golden Fixtures & Living Handoff
$ErrorActionPreference = "Stop"
$Root = "C:\Users\FK\Desktop\ControllerLab"
Set-Location $Root
Write-Host "=== AURAForge v3.0 Rust Bootstrap & Living Handoff Generator ===" -ForegroundColor Cyan

# 1. Verify Git repo and switch to v3-rust branch (preserving main untouched)
git --version | Out-Null
$dirty = git status --porcelain --untracked-files=no | Where-Object { $_ -notmatch "bootstrap_v3_rust\.ps1$" }
if ($dirty) {
    Write-Host "[STOP] Uncommitted tracked changes exist on current branch. Commit or stash them first:" -ForegroundColor Red
    git status --short --untracked-files=no
    exit 1
}

$curBranch = (git rev-parse --abbrev-ref HEAD).Trim()
if ($curBranch -ne "v3-rust") {
    $branchExists = git branch --list "v3-rust"
    if ($branchExists) {
        git checkout v3-rust
    } else {
        git checkout -b v3-rust
    }
}
Write-Host "[OK] Active Git branch: v3-rust (Python v2.1 preserved on main)" -ForegroundColor Green

# 2. Update .gitignore for Rust build artifacts & bundles
$giPath = Join-Path $Root ".gitignore"
$giEntries = @("rust/target/", "target/", "rust_bundle.txt", "auraforge_source_bundle*.txt")
$giContent = if (Test-Path $giPath) { Get-Content $giPath -Raw } else { "" }
foreach ($entry in $giEntries) {
    if ($giContent -notmatch [regex]::Escape($entry)) {
        $giContent = $giContent.TrimEnd() + "`r`n" + $entry + "`r`n"
    }
}
[System.IO.File]::WriteAllText($giPath, $giContent, (New-Object System.Text.UTF8Encoding($false)))

# 3. Create directories
$dirs = @(
    ".unslop-anything",
    "tools",
    "rust\tests\fixtures",
    "rust\crates\auraforge-protocol\src",
    "rust\crates\auraforge-drivers\src",
    "rust\crates\auraforge-audio\src",
    "rust\crates\auraforge-engine\src",
    "rust\crates\auraforge-cli\src",
    "rust\crates\auraforge-app\src"
)
foreach ($d in $dirs) {
    New-Item -ItemType Directory -Force -Path (Join-Path $Root $d) | Out-Null
}

# 4. Write .unslop-anything/chart.md and config.json
$chartMd = @'
# AURAForge Gamepad Suite - Unslop Design Chart

## Identity & Intent
- **Application Type:** Native Windows 11 desktop hardware diagnostic, DualSense/DSX actuator lab, and virtual controller mapping instrument (`winit` + `egui` + `egui_glow`).
- **Base Style:** `monochrome` (high-contrast neutral instrument surfaces, `1px` hairline dividers, tabular monospace telemetry, zero nested card-in-card containers).
- **Primary Task on Launch:** Live controller workspace immediately visible on frame 1. Do not block startup with a welcome modal or multi-step tutorial banner.

## Intentional Brand & Personalization Decisions (Keep)
- **User-Selectable Single Functional Accent:** Default functional accent is Cobalt Blue (`#2563EB`) on Obsidian Monochrome (`#0A0A0B` / `#121214`). Users may switch between 4 surface presets (*Obsidian Dark*, *OLED Pure Black*, *Slate Studio*, *Daylight High-Contrast*) and choose a custom single functional accent color in Settings.
- **Accent Restraint Rule:** Exactly ONE functional accent color is active at a time, reserved for active toggle states, focused input rings, and primary shaped output vectors. Avoid multi-stop neon gradients and decorative pills next to static labels.
- **Semantic Hardware Verdict Colors:** Reserved strictly for measured diagnostic states (`PASS` `#16A34A`, `WARN` `#D97706`, `FAIL` `#DC2626`). Uncalibrated or untouched hardware displays neutral `Untested` (`#71717A`), not pre-filled `PASS`.

## Non-Negotiable Quality Invariants
1. **Contrast:** Primary and secondary text maintain `>= 4.5:1` contrast against active surface presets; custom user accent colors are luminance-clamped for legibility.
2. **Focus & Keyboard Safety:** 60 Hz background telemetry refreshes (`ArcSwap`) do not steal keyboard focus, reset slider drags, or regenerate widget IDs. Interactive controls remain reachable via `Tab` with a visible `2px` focus ring.
3. **DPI & Zoom Scaling:** Layout reflows and scrolls cleanly from `100%` to `200%` Windows DPI scaling down to `1120x740` without clipped buttons.
4. **Vector Iconography:** Controller symbols (Cross, Circle, Square, Triangle, Paddles), bus indicators, and gauges use crisp vector geometry (`egui::Painter`) rather than emoji or Unicode text stand-ins.
5. **Actionable Error States:** Driver or transport notices state the specific cause and offer a direct recovery action (power-only USB cable notice, 1-click ViGEmBus install, or USB 4-channel audio fix).
'@
[System.IO.File]::WriteAllText((Join-Path $Root ".unslop-anything\chart.md"), $chartMd, (New-Object System.Text.UTF8Encoding($false)))

$unslopCfg = @'
{
  "platform": "windows-desktop-egui",
  "style": "monochrome",
  "chart": ".unslop-anything/chart.md",
  "min_contrast_ratio": 4.5
}
'@
[System.IO.File]::WriteAllText((Join-Path $Root ".unslop-anything\config.json"), $unslopCfg, (New-Object System.Text.UTF8Encoding($false)))

# 5. Write tools/export_golden_vectors.py & generate rust/tests/fixtures/golden_vectors.json
$goldenPy = @'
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
    pkt = build_common_47_v3(r_motor, l_motor, rgb, fw_ge_0224)
    return list(pkt)


def build_bt_0x31_packet_v3(seq: int, r_motor: int, l_motor: int, rgb: tuple[int, int, int], fw_ge_0224: bool) -> list[int]:
    pkt = bytearray(78)
    pkt[0] = 0x31
    pkt[1] = (seq & 0x0F) << 4
    pkt[2] = 0x10
    pkt = build_common_47_v3(r_motor, l_motor, rgb, fw_ge_0224)
    crc = binascii.crc32(b"\xA2" + bytes(pkt[:74])) & 0xFFFFFFFF
    pkt = struct.pack("<I", crc)
    return list(pkt)


def build_imu_0x05_fixture() -> dict:
    buf = bytearray(41)
    buf[0] = 0x05
    # biases: gx=-10, gy=5, gz=-2
    struct.pack_from("<hhh", buf, 1, -10, 5, -2)
    # gyro plus/minus pairs: +-8847
    struct.pack_from("<hhhhhh", buf, 7, 8847, -8847, 8840, -8850, 8855, -8845)
    # speed plus/minus: 540 deg/s each -> speed_2x = 1080
    struct.pack_from("<hh", buf, 19, 540, 540)
    # accel plus/minus pairs around +-8192
    struct.pack_from("<hhhhhh", buf, 23, 8200, -8184, 8190, -8194, 8210, -8174)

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

    out_file = ROOT / "rust" / "tests" / "fixtures" / "golden_vectors.json"
    out_file.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"[OK] Exported golden test vectors -> {out_file}")


if __name__ == "__main__":
    main()
'@
[System.IO.File]::WriteAllText((Join-Path $Root "tools\export_golden_vectors.py"), $goldenPy, (New-Object System.Text.UTF8Encoding($false)))
python (Join-Path $Root "tools\export_golden_vectors.py")

# 6. Write tools/pack_rust_bundle.ps1 (1-command context bundler for any future chat)
$packerPs1 = @'
# tools/pack_rust_bundle.ps1 - Packs git state, handoff, unslop chart & Rust sources for AI sessions
$ScriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Definition }
$Root = (Split-Path -Parent $ScriptDir).TrimEnd('\', '/')
Set-Location $Root
$out = Join-Path $Root "rust_bundle.txt"
Remove-Item $out -ErrorAction SilentlyContinue

"===== GIT BRANCH & LOG =====" | Out-File $out -Encoding utf8
git branch --show-current | Out-File $out -Append -Encoding utf8
git log --oneline -8 | Out-File $out -Append -Encoding utf8
"===== GIT STATUS =====" | Out-File $out -Append -Encoding utf8
git status --short | Out-File $out -Append -Encoding utf8

if (Get-Command cargo -ErrorAction SilentlyContinue) {
    "===== RUSTC & CARGO CHECK =====" | Out-File $out -Append -Encoding utf8
    rustc --version | Out-File $out -Append -Encoding utf8
    Push-Location (Join-Path $Root "rust")
    cargo check --workspace 2>&1 | Out-File $out -Append -Encoding utf8
    Pop-Location
}

$crateFiles = Get-ChildItem -Recurse (Join-Path $Root "rust\crates") -Include *.toml,*.rs |
              ForEach-Object { $_.FullName.Substring($Root.Length + 1) }
$files = @("HANDOFF_v3_0_RUST.md", ".unslop-anything\chart.md", "rust\Cargo.toml") + $crateFiles

foreach ($f in $files) {
    if (Test-Path $f) {
        "`n===== FILE: $f =====" | Out-File $out -Append -Encoding utf8
        Get-Content $f -Raw -Encoding utf8 | Out-File $out -Append -Encoding utf8
    }
}
Write-Host ("[OK] Packed {0:N1} KB -> {1}" -f ((Get-Item $out).Length / 1KB), $out) -ForegroundColor Green
'@
[System.IO.File]::WriteAllText((Join-Path $Root "tools\pack_rust_bundle.ps1"), $packerPs1, (New-Object System.Text.UTF8Encoding($false)))

# 7. Scaffold 6-crate Rust workspace (minimal offline stubs ready for Sprint 1A)
$workspaceToml = @'
[workspace]
resolver = "2"
members = [
    "crates/auraforge-protocol",
    "crates/auraforge-drivers",
    "crates/auraforge-audio",
    "crates/auraforge-engine",
    "crates/auraforge-cli",
    "crates/auraforge-app",
]

[workspace.package]
version = "3.0.0-alpha.1"
edition = "2021"
license = "MIT"
authors = ["AURAForge Engineering"]

# Target dependencies activated per Sprint (1A -> 3B); requires rustc >= 1.95.0 for egui 0.38.1
[workspace.dependencies]
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
crc32fast = "1.4"
arc-swap = "1.7"
hidapi = { version = "2.6.7", default-features = false, features = ["windows-native"] }
winit = "0.30"
egui = "0.38.1"
egui-winit = "0.38.1"
egui_glow = "0.38.1"
tray-icon = "0.22.0"

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = "symbols"
'@
[System.IO.File]::WriteAllText((Join-Path $Root "rust\Cargo.toml"), $workspaceToml, (New-Object System.Text.UTF8Encoding($false)))

$libCrates = @("auraforge-protocol", "auraforge-drivers", "auraforge-audio", "auraforge-engine")
foreach ($c in $libCrates) {
    $cToml = "[package]`r`nname = `"$c`"`r`nversion.workspace = true`r`nedition.workspace = true`r`n"
    [System.IO.File]::WriteAllText((Join-Path $Root "rust\crates\$c\Cargo.toml"), $cToml, (New-Object System.Text.UTF8Encoding($false)))
    [System.IO.File]::WriteAllText((Join-Path $Root "rust\crates\$c\src\lib.rs"), "//! $c -- scaffolded for Sprints 1A-2B.`r`n", (New-Object System.Text.UTF8Encoding($false)))
}

foreach ($b in @("auraforge-cli", "auraforge-app")) {
    $bToml = "[package]`r`nname = `"$b`"`r`nversion.workspace = true`r`nedition.workspace = true`r`n`r`n[dependencies]`r`nauraforge-protocol = { path = `"../auraforge-protocol`" }`r`nauraforge-engine = { path = `"../auraforge-engine`" }`r`n"
    [System.IO.File]::WriteAllText((Join-Path $Root "rust\crates\$b\Cargo.toml"), $bToml, (New-Object System.Text.UTF8Encoding($false)))
    [System.IO.File]::WriteAllText((Join-Path $Root "rust\crates\$b\src\main.rs"), "fn main() { println!(`"$b v3.0 scaffold ready`"); }`r`n", (New-Object System.Text.UTF8Encoding($false)))
}

# 8. Write Living Engineering Handoff (HANDOFF_v3_0_RUST.md) -- no triple backticks inside
$handoffMd = @'
# AURAFORGE GAMEPAD SUITE v3.0 -- LIVING RUST ENGINEERING HANDOFF

* **Branch:** `v3-rust` (Python v2.1 frozen on `main` as golden baseline; bundled `drivers/` & `assets/` shared at repo root)
* **Target Platform:** Windows 11 x64 (`22H2+`, primary dev build `10.0.26300`)
* **UI & UX Contract:** Native Rust (`winit 0.30` + `egui 0.38.1` + `egui_glow 0.38.1` + `tray-icon 0.22.0`), governed by `.unslop-anything/chart.md` (no WebView2, no SDL2, no `timeBeginPeriod(1)`)
* **Toolchain Floor:** `rustc >= 1.95.0` (`rustup update stable`)

---

## 1. Sprint Progress Log (Updated by Each Sprint Script)

| Sprint | Scope | Gate Command | Status |
| --- | --- | --- | --- |
| **Bootstrap** | `v3-rust` branch, `.unslop-anything/chart.md`, golden fixtures, 6-crate workspace | `python tools/export_golden_vectors.py` | **DONE** |
| **Day 1 - 1A** | `auraforge-protocol`: DualSense/Edge/DS4 codecs, byte-38 `valid_flag2`, BT `0x31`, 17 DSX trigger modes, `0x05/0x09/0x20`, `0.33us` sensor clock, `0x82/0x83/0x80/0x81` stick calibration, curves & chatter | `cargo test -p auraforge-protocol` | **NEXT** |
| **Day 1 - 1B** | `auraforge-drivers`: blocking `hidapi`, USB-first probe, direct `\\.\HidHide` IOCTLs (64KB Win11-safe buffer), direct `ViGEmBus` IOCTLs (`X360` + `DS4_REPORT_EX`), `SendInput` scan codes | `cargo run -p auraforge-cli -- --emulate x360` | Pending |
| **Day 2 - 2A** | `auraforge-engine` core: 4-pad supervisor, `WM_DEVICECHANGE` USB/BT hot-swap, `ArcSwap<UiSnapshot>`, Touchpad-Touch Gyro Ratchet, Natural Gyro + Flick Stick, Edge paddles, profile migrator | `cargo test -p auraforge-engine` | Pending |
| **Day 2 - 2B** | `auraforge-audio` + DSX UDP `:6969` Mod Server + `EVENT_SYSTEM_FOREGROUND` auto-profiles + Win11 Process-Loopback WASAPI -> USB 4ch VCM / BT envelope + Audio Doctor + SVG HTML QC reports | `cargo run -p auraforge-cli -- --diag-report` | Pending |
| **Day 3 - 3A** | `auraforge-app` shell: custom `winit` + `egui_glow` loop, user-customizable Surface + Single-Accent theme engine (`>=4.5:1` clamp), **Window-Destroy Tray Mode** (`0 MB` VRAM while gaming) | `cargo run -p auraforge-app` | Pending |
| **Day 3 - 3B** | Custom `egui::Painter` instruments (360 Polar Radars, 10x Center Lens, Drift/Clock-Jitter Oscilloscopes, Vector Remapper, 17-Mode Trigger Lab, 2-Stage Stick Calibrator), Unslop audit & LTO installer | `cargo build --release` + `ISCC installer_v3.iss` | Pending |

---

## 2. Locked Architectural & Protocol Specifications

1. **DualSense 47-Byte Output Common (`0..=46`):**
   - `common[0] = 0x0F`, `common[1] = 0x15`, `common[2] = right_motor`, `common[3] = left_motor`, `common[8] = mic_led`.
   - `common[10..21]` = R2 11-byte effect (`common[19]` = trigger byte `9` frequency); `common[21..32]` = L2 11-byte effect (`common[30]` = trigger byte `9` frequency).
   - **`common[38] = valid_flag2`**: set `0x02` (`LIGHTBAR_SETUP_CONTROL_ENABLE`) `| 0x04` (`COMPATIBLE_VIBRATION2` when `fw_version >= 0x0224`). Fixes Python's off-by-one write to index `39`.
   - `common[41] = 0x02`, `common[42] = brightness`, `common[43] = player_leds`, `common[44..47] = [R, G, B]`.
   - **USB `0x02` (64B):** `rep[0] = 0x02`, `rep[1..48] = common`.
   - **BT `0x31` (78B):** `rep[0] = 0x31`, `rep[1] = (seq << 4) & 0xF0`, `rep[2] = 0x10`, `rep[3..50] = common`, `rep[74..78] = crc32_le([0xA2] + rep[0..74])`.
2. **DualSense & DualSense Edge (`0x0DF2`) Input Offsets (`data = &pkt[1..]` USB / `&pkt[2..]` BT):**
   - `data[9]` (`buttons[2]`): `0x01` PS, `0x02` TouchClk, `0x04` MicMute, `0x10` `Fn-L`, `0x20` `Fn-R`, `0x40` `Paddle-L`, `0x80` `Paddle-R`.
   - `data[15..27]`: `<6i16` gyro/accel calibrated with Feature Report `0x05` (reading `0x05` wakes full `0x31` reports on BT).
   - `data[27..31]`: `<u32` `0.33 us` hardware sensor timestamp (separates radio jitter from Windows scheduling jitter).
   - `data[32..40]`: 2-finger capacitive touch (`contact & 0x80 == 0` active -> drives Touchpad-Touch Gyro Ratchet).
   - `data[52]`: battery nibble & charging state.
3. **Direct `\\.\HidHide` IOCTLs (Bypassing `HidHideCLI.exe` v1.5.230 Win11 25H2+ Crash):**
   - Open `\\.\HidHide` unelevated (`GENERIC_READ`, `FILE_SHARE_READ|WRITE|DELETE`).
   - IOCTLs: `GET_WHITELIST=0x80016000`, `SET_WHITELIST=0x80016004`, `GET_BLACKLIST=0x80016008`, `SET_BLACKLIST=0x8001600C`, `GET_ACTIVE=0x80016010`, `SET_ACTIVE=0x80016014`.
   - Pass a pre-allocated `65,536`-byte output buffer on `GET_*` (passing `0` bytes triggers crash #215 on Win11 builds `26200+`/`26300`).
   - Convert `current_exe()` to DOS device path via `QueryDosDeviceW`; encode lists as double-null UTF-16; parse BT paths with `rsplit_once("#{")`; remove only AURAForge's instance IDs on stop/crash recovery.
4. **Direct `ViGEmBus` IOCTLs (No `ViGEmClient.dll`, Full `DS4_REPORT_EX`):**
   - Open `{96E42B22-F5E9-42F8-B043-ED0F932F014F}` with `FILE_FLAG_OVERLAPPED`; unplug targets on `Drop`, `Ctrl-C`, and panic hook.
5. **2-Stage Hardware Thumbstick Calibration (`0x82`/`0x83` + `0x80`/`0x81`, USB Only):**
   - Stage 1 writes to Temporary RAM (`0x82`/`0x83` on DualSense, `0x90..0x92` on DS4) and checks live resting drift `< 0.05` and circularity.
   - Stage 2 commits to Permanent NVS (`0x80`/`0x81`) behind double confirmation; disabled on DualSense Edge (`0x0DF2`) factory stick modules; flags `needsPowerCycle` if interrupted between `calibBegin` and `calibEnd`.
6. **Window-Destroy System Tray Mode & Unslop UI:**
   - Custom `winit` `ApplicationHandler` drops `GuiWindow` + OpenGL context (`None`) when minimized/closed to tray while gaming, recreating it on tray click.
   - User-selectable Surface Preset + Single Functional Accent Color in Settings, clamped to `>= 4.5:1` text contrast per `.unslop-anything/chart.md`.

---

## 3. Session Workflow Rules (Across Chats & PCs)

1. **Automated Script Delivery:** Each sprint arrives as one PowerShell script (`sprint_dX_bY.ps1`) that writes files, runs `cargo test` / `cargo check`, and updates the Section 1 Progress Log in this file.
2. **Commit & Push After Every Sprint Gate:**

    git add .
    git commit -m "feat(v3): complete sprint <ID>"
    git push

3. **Starting a New Chat:** Run `powershell -ExecutionPolicy Bypass -File .\tools\pack_rust_bundle.ps1` and upload **`HANDOFF_v3_0_RUST.md`** + **`rust_bundle.txt`** (plus `rust\tests\fixtures\golden_vectors.json` during Sprint 1A).
'@
[System.IO.File]::WriteAllText((Join-Path $Root "HANDOFF_v3_0_RUST.md"), $handoffMd, (New-Object System.Text.UTF8Encoding($false)))

# 9. Verify Cargo if installed on this PC
if (Get-Command cargo -ErrorAction SilentlyContinue) {
    Write-Host "`n[INFO] Rust toolchain detected:" -ForegroundColor Cyan
    rustc --version
    Push-Location (Join-Path $Root "rust")
    cargo check --workspace
    Pop-Location
    Write-Host "[OK] 6-crate Rust workspace verified cleanly!" -ForegroundColor Green
} else {
    Write-Host "`n[NOTE] Rust is not installed on this PC yet. Before Day 1 Sprint 1A, run:" -ForegroundColor Yellow
    Write-Host "       winget install Rustlang.Rustup" -ForegroundColor Yellow
    Write-Host "       rustup update stable   # (egui 0.38.1 requires rustc >= 1.95.0)" -ForegroundColor Yellow
}

Write-Host "`n=== Bootstrap Complete! Run these commands to push v3-rust to GitHub ===" -ForegroundColor Cyan
Write-Host "git status --short" -ForegroundColor White
Write-Host "git add ." -ForegroundColor White
Write-Host 'git commit -m "chore(v3): bootstrap Rust workspace, unslop chart, golden vectors, and living handoff"' -ForegroundColor White
Write-Host "git push -u origin v3-rust" -ForegroundColor White