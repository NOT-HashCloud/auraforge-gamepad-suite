# AURAFORGE GAMEPAD SUITE v3.0 -- LIVING RUST ENGINEERING HANDOFF

* **Branch:** `v3-rust` (Python v2.1 frozen on `main` as golden baseline; bundled `drivers/` & `assets/` shared at repo root)
* **Target Platform:** Windows 11 x64 (`22H2+`, primary dev build `10.0.26300`)
* **UI & UX Contract:** Native Rust (`winit 0.30` + `egui 0.38.1` + `egui_glow 0.38.1` + `tray-icon 0.22.0`), governed by `.unslop-anything/chart.md` (no WebView2, no SDL2, no `timeBeginPeriod(1)`)
* **Toolchain Floor:** `rustc >= 1.95.0` (verified on `rustc 1.100.1`)

---

## 1. Sprint Progress Log

| Sprint | Scope | Gate Command | Status |
| --- | --- | --- | --- |
| **Bootstrap** | `v3-rust` branch, `.unslop-anything/chart.md`, golden fixtures, 6-crate workspace | `python tools/export_golden_vectors.py` | **DONE (`97fa29b`)** |
| **Day 1 - 1A** | `auraforge-protocol`: DualSense/Edge/DS4 codecs, byte-38 `valid_flag2`, BT `0x31`, 17 DSX trigger modes, `0x05/0x09/0x20`, `0.33us` sensor clock, `0x82/0x83/0x80/0x81` stick calibration, curves & chatter | `cargo test -p auraforge-protocol` | **DONE (`4e129e3` - 5/5 tests, 0 warnings)** |
| **Day 1 - 1B** | `auraforge-drivers`: blocking `hidapi`, USB-first probe, direct `\\.\HidHide` IOCTLs (64KB Win11-safe buffer), direct `ViGEmBus` IOCTLs (`X360` + 71B packed `DS4_REPORT_EX`), `SendInput` scan codes | `cargo run -p auraforge-cli -- --emulate x360` | **DONE (`5a7fb94` + Fixes `#4`-`#7`)** |
| **Day 2 - 2A** | `auraforge-engine` core: 4-pad supervisor, `WM_DEVICECHANGE` USB/BT hot-swap, `ArcSwap<EngineUiSnapshot>`, Honest `Untested` grades, Touchpad-Touch Gyro Ratchet, Natural Gyro + Flick Stick, Edge paddles, profile migrator | `cargo test -p auraforge-engine` | **DONE (15/15 workspace tests, 0 warnings)** |
| **Day 2 - 2B** | `auraforge-audio` + DSX UDP `:6969` Mod Server + `EVENT_SYSTEM_FOREGROUND` auto-profiles + Win11 Process-Loopback WASAPI -> USB 4ch VCM / BT envelope + Audio Doctor + SVG HTML QC reports | `cargo run -p auraforge-cli -- --diag-report` | **NEXT** |
| **Day 3 - 3A** | `auraforge-app` shell: custom `winit` + `egui_glow` loop, user-customizable Surface + Single-Accent theme engine (`>=4.5:1` clamp), **Window-Destroy Tray Mode** (`0 MB` VRAM while gaming) | `cargo run -p auraforge-app` | Pending |
| **Day 3 - 3B** | Custom `egui::Painter` instruments (360 Polar Radars, 10x Center Lens, Drift/Clock-Jitter Oscilloscopes, Vector Remapper, 17-Mode Trigger Lab, 2-Stage Stick Calibrator), Unslop audit & LTO installer | `cargo build --release` + `ISCC installer_v3.iss` | Pending |

---

## 2. Locked Architectural & Protocol Specifications

1. **DualSense 47-Byte Output Common (`0..=46`):**
   - `common[0] = 0x0F`, `common[1] = 0x15`, `common[2] = right_motor`, `common[3] = left_motor`, `common[8] = mic_led`.
   - `common[10..21]` = R2 11-byte effect (`common[19]` = trigger byte `9` frequency); `common[21..32]` = L2 11-byte effect (`common[30]` = trigger byte `9` frequency).
   - **`common[38] = valid_flag2`** (`// FIX #1`): set `0x02` (`LIGHTBAR_SETUP_CONTROL_ENABLE`) `| 0x04` (`COMPATIBLE_VIBRATION2` when `fw_version >= 0x0224`). Fixes Python's off-by-one write to index `39`.
   - `common[41] = 0x02`, `common[42] = brightness`, `common[43] = player_leds`, `common[44..47] = [R, G, B]`.
   - **USB `0x02` (64B):** `rep[0] = 0x02`, `rep[1..48] = common`.
   - **BT `0x31` (78B):** `rep[0] = 0x31`, `rep[1] = (seq << 4) & 0xF0`, `rep[2] = 0x10`, `rep[3..50] = common`, `rep[74..78] = crc32_le([0xA2] + rep[0..74])`.
2. **DualSense & DualSense Edge (`0x0DF2`) Input Offsets (`data = &pkt[1..]` USB / `&pkt[2..]` BT):**
   - `data[9]` (`buttons[2]`): `0x01` PS, `0x02` TouchClk, `0x04` MicMute, `0x10` `Fn-L`, `0x20` `Fn-R`, `0x40` `Paddle-L`, `0x80` `Paddle-R`.
   - `data[15..27]`: `<6i16` gyro/accel calibrated with Feature Report `0x05` (reading `0x05` wakes full `0x31` reports on BT).
   - `data[27..31]`: `<u32` `0.33 us` hardware sensor timestamp (separates radio jitter from Windows scheduling jitter).
   - `data[32..40]`: 2-finger capacitive touch (`contact & 0x80 == 0` active -> drives Touchpad-Touch Gyro Ratchet).
   - `data[52]`: battery nibble & charging state.
3. **Direct `\\.\HidHide` IOCTLs (`// FIX #3`, Bypassing `HidHideCLI.exe` v1.5.230 Win11 25H2+ Crash):**
   - Open `\\.\HidHide` unelevated (`GENERIC_READ`, `FILE_SHARE_READ|WRITE|DELETE`).
   - IOCTLs: `GET_WHITELIST=0x80016000`, `SET_WHITELIST=0x80016004`, `GET_BLACKLIST=0x80016008`, `SET_BLACKLIST=0x8001600C`, `GET_ACTIVE=0x80016010`, `SET_ACTIVE=0x80016014`.
   - Pass a pre-allocated `65,536`-byte output buffer on `GET_*` (passing `0` bytes triggers crash #215 on Win11 builds `26200+`/`26300`).
   - Convert `current_exe()` to DOS device path via `QueryDosDeviceW`; encode lists as double-null UTF-16; parse BT paths with `rsplit_once("#{")`; remove only AURAForge's instance IDs on stop/crash recovery.
4. **Direct `ViGEmBus` IOCTLs (`// FIX #5`, `#6`, `#7`, No `ViGEmClient.dll`, Full `DS4_REPORT_EX`):**
   - Open `{96E42B22-F5E9-42F8-B043-ED0F932F014F}` with `FILE_FLAG_OVERLAPPED`; `#[repr(C, packed)]` 71-byte `Ds4SubmitReportEx`; treat `ERROR_NO_MORE_ITEMS` (`259`) as normal idle state when no consumer polls `hidclass.sys`; unplug targets on `Drop`, `Ctrl-C`, and panic hook.
5. **2-Stage Hardware Thumbstick Calibration (`0x82`/`0x83` + `0x80`/`0x81`, USB Only):**
   - Stage 1 writes to Temporary RAM (`0x82`/`0x83` on DualSense, `0x90..0x92` on DS4) and checks live resting drift `< 5.0%` and circularity `< 15.0%`.
   - Stage 2 commits to Permanent NVS (`0x80`/`0x81`) behind double confirmation; disabled on DualSense Edge (`0x0DF2`) factory stick modules; flags `needs_power_cycle` if interrupted mid-sampling.
6. **Window-Destroy System Tray Mode & Unslop UI:**
   - Custom `winit` `ApplicationHandler` drops `GuiWindow` + OpenGL context (`None`) when minimized/closed to tray while gaming, recreating it on tray click.
   - User-selectable Surface Preset + Single Functional Accent Color in Settings, clamped to `>= 4.5:1` text contrast per `.unslop-anything/chart.md`.

---

## 3. Mandatory Sprint Closeout Workflow (Git Push + ProjectVault JSON)

1. **Zero Partial Snippets:** Deliver complete top-to-bottom files in 2-3 file batches via `next`. Tag bug fixes with `// FIX #<id>: <reason>` (next free ID: `#9`).
2. **Mandatory Final Step of Every Sprint:**
   - Update Section 1 of `HANDOFF_v3_0_RUST.md`.
   - Generate the updated ProjectVault single-project JSON via `python .\tools\export_projectvault_json.py --done <SPRINT_CODES>` (writes `C:\Users\FK\Desktop\ProjectVault\auraforge_vault_update.json` for 1-click import in **ProjectVault -> Backup / Sync -> Import Vault (.json)**).
   - Commit and push to GitHub:
     `git add -A ; git commit -m "feat(v3): complete sprint <ID>" ; git push origin v3-rust`
3. **Starting a New Chat:** Run `powershell -ExecutionPolicy Bypass -File .\tools\pack_rust_bundle.ps1` and attach `HANDOFF_v3_0_RUST.md` + `rust_bundle.txt`.