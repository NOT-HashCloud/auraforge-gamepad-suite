"""
Generates a ProjectVault `schema: 1` single-project update JSON for AURAForge Gamepad Suite.
Automatically reuses existing project/note/item IDs from C:\\Users\\FK\\Desktop\\ProjectVault\\*.json
if present on disk so importing updates cards & note tabs in place with zero duplicates, and stamps
current real UTC epoch milliseconds so Firebase Realtime Database sync accepts changes immediately.

Usage:
    python .\\tools\\export_projectvault_json.py --done 1A,1B,2A
"""
from __future__ import annotations

import argparse
import json
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PV_DIR = Path(r"C:\Users\FK\Desktop\ProjectVault")


def discover_existing_ids() -> tuple[str, dict[str, str], dict[str, str], int]:
    """Scans Desktop\\ProjectVault\\*.json to preserve exact project, note, and item IDs."""
    proj_id = "proj_02_auraforge"
    note_ids: dict[str, str] = {}
    item_ids: dict[str, str] = {}
    created_base = 1766900000000

    if not PV_DIR.exists():
        return proj_id, note_ids, item_ids, created_base

    candidates = sorted(PV_DIR.glob("*.json"), key=lambda p: p.stat().st_mtime, reverse=True)
    for jf in candidates:
        try:
            raw = json.loads(jf.read_text(encoding="utf-8"))
        except Exception:
            continue
        projects = raw.get("projects") if isinstance(raw, dict) else None
        if not isinstance(projects, dict):
            continue
        for pid, pdata in projects.items():
            if not isinstance(pdata, dict):
                continue
            pname = str(pdata.get("name", "")).strip().lower()
            if "auraforge" in pname:
                proj_id = pid
                created_base = int(pdata.get("createdAt") or created_base)
                for nid, ndata in (pdata.get("notes") or {}).items():
                    if isinstance(ndata, dict) and ndata.get("title"):
                        note_ids[str(ndata["title"]).strip()] = nid
                for iid, idata in (pdata.get("items") or {}).items():
                    if isinstance(idata, dict) and idata.get("title"):
                        item_ids[str(idata["title"]).strip()] = iid
                return proj_id, note_ids, item_ids, created_base
    return proj_id, note_ids, item_ids, created_base


def build_vault_payload(done_sprints: set[str]) -> dict:
    now_ms = int(time.time() * 1000)
    proj_id, existing_notes, existing_items, created_base = discover_existing_ids()

    sprint_order = ["1A", "1B", "2A", "2B", "3A", "3B"]
    next_sprint = next((s for s in sprint_order if s not in done_sprints), "COMPLETE")
    tag = lambda code: " [DONE]" if code in done_sprints else ""

    note_defs = [
        (
            "note_af_01",
            "Branches & v3.0 Rust Architecture",
            (
                "AURAForge Gamepad Suite - Repair-Grade Diagnostics, DualSense/DSX Lab & Virtual Mapper\n"
                "- Local Path : C:\\Users\\FK\\Desktop\\ControllerLab\n"
                "- GitHub Repo: https://github.com/NOT-HashCloud/auraforge-gamepad-suite (Private)\n"
                "- Branch main   : Frozen Python v2.1 golden reference (pygame-ce, pywebview, hidapi, vgamepad)\n"
                f"- Branch v3-rust: Native Rust v3.0 6-crate workspace (Done: {', '.join(sorted(done_sprints)) or 'Bootstrap'} | Next: {next_sprint})\n\n"
                "6-Crate Workspace (rust\\Cargo.toml - verified on rustc 1.100.1):\n"
                f"1. auraforge-protocol : Pure codecs (0x02/0x31, byte-38 valid_flag2, CRC32, 0x05 IMU, 17 DSX triggers, 0x82/0x83 calib){tag('1A')}\n"
                f"2. auraforge-drivers  : Direct Win32 IOCTLs for \\\\.\\HidHide (64KB buffer), ViGEmBus (X360 + 71B DS4_REPORT_EX), SendInput, blocking hidapi{tag('1B')}\n"
                f"3. auraforge-audio    : Win11 Process-Loopback WASAPI -> USB 4ch VCM haptics + BT biquad envelope + Audio Doctor{tag('2B')}\n"
                f"4. auraforge-engine   : 4-pad supervisor, USB/BT hot-swap, ArcSwap<EngineUiSnapshot>, Pro Gyro Ratchet, Edge paddles, profile migrator{tag('2A')}\n"
                f"5. auraforge-cli      : Headless test runner, ViGEm X360/DS4 harness & golden-vector verifier{tag('1B')}\n"
                f"6. auraforge-app      : winit 0.30 + egui 0.38.1 + egui_glow + tray-icon 0.22.0 (0 MB VRAM when closed to tray){tag('3B')}"
            ),
        ),
        (
            "note_af_02",
            "Locked Wire Protocols & Workflows",
            (
                "Non-Negotiable Protocol Fixes Locked in v3-rust:\n"
                "- DualSense 47B common[38] = 0x02 | 0x04 (FIX #1: fixes Python index 39 off-by-one valid_flag2 bug).\n"
                "- BT 0x31 (78B): [0x31, (seq<<4)&0xF0, 0x10, common[0..47], ..., crc32_le(0xA2 + pkt[0..74])].\n"
                "- DualSense Edge (0x0DF2): data[9] bits 0x10 Fn-L, 0x20 Fn-R, 0x40 Paddle-L, 0x80 Paddle-R.\n"
                "- Sensor Timestamp: data[27..31] u32 0.33us clock vs Windows QPC for radio vs host jitter split.\n"
                "- HidHide Direct IOCTL (FIX #3): Pre-allocate 65,536-byte buffer on GET_* to bypass HidHideCLI.exe Win11 26200+/26300 crash.\n"
                "- ViGEmBus DS4_SUBMIT_REPORT_EX (FIX #5/#6/#7): #[repr(C, packed)] 71-byte struct + ERROR_NO_MORE_ITEMS (259) idle handling + wrapping 16-bit clock.\n"
                "- Stick Calibration: 2-Stage Sandbox (0x82/0x83 RAM preview -> double-confirmed 0x80/0x81 NVS flash; blocked on Edge).\n\n"
                "Mandatory Closeout Step After Every Sprint:\n"
                "1. python .\\tools\\export_projectvault_json.py --done <SPRINT_LIST>\n"
                "2. git add -A ; git commit -m \"feat(v3): complete sprint <ID>\" ; git push origin v3-rust\n"
                "3. Import C:\\Users\\FK\\Desktop\\ProjectVault\\auraforge_vault_update.json in ProjectVault -> Backup / Sync -> Import Vault (.json)\n\n"
                "Context Packer for New Chats:\n"
                "powershell -ExecutionPolicy Bypass -File .\\tools\\pack_rust_bundle.ps1"
            ),
        ),
    ]

    def sprint_bucket(code: str) -> str:
        return "done" if code in done_sprints else "todo"

    item_defs = [
        (
            "item_af_01",
            "Python v2.1 Baseline (Stages 1-4.5 + Bug Hunt #1 F1-F18)",
            "done",
            "fix_dualsense_hid.ps1 applied and committed on main branch.",
        ),
        (
            "item_af_02",
            "v3-rust Bootstrap, Unslop Monochrome Chart & Golden Test Vectors",
            "done",
            "golden_vectors.json exported and 6-crate workspace checks with 0 warnings.",
        ),
        (
            "item_af_03",
            "Python v2.1 Stage 5.1 Live DualSense Hardware Check",
            "test",
            "Run live USB/BT check once DualSense controller is physically on hand.",
        ),
        (
            "item_af_04",
            "Day 1 - Sprint 1A: auraforge-protocol crate",
            sprint_bucket("1A"),
            "Completed (commit 4e129e3): DualSense/Edge/DS4 codecs, byte-38 valid_flag2, 17 DSX trigger modes, 0x05 IMU, 0.33us clock, 0x82/0x83 calib, curves & 5/5 cargo tests passing."
            if "1A" in done_sprints
            else "DualSense/Edge/DS4 codecs, 17 DSX trigger modes, 0x05 IMU, 0.33us clock, 0x82/0x83 calib, curves & cargo test against golden_vectors.json.",
        ),
        (
            "item_af_05",
            "Day 1 - Sprint 1B: auraforge-drivers crate",
            sprint_bucket("1B"),
            "Completed (commit 5a7fb94 + Fixes #4-#7): Blocking hidapi, direct \\\\.\\HidHide 64KB IOCTLs, direct ViGEmBus X360 + 71B packed DS4_REPORT_EX verified with live kernel rumble callbacks, SendInput."
            if "1B" in done_sprints
            else "Blocking hidapi, USB-first probe, direct \\\\.\\HidHide 64KB IOCTLs, direct ViGEmBus X360 + DS4_REPORT_EX, SendInput.",
        ),
        (
            "item_af_06",
            "Day 2 - Sprint 2A: auraforge-engine core",
            sprint_bucket("2A"),
            "Completed: 4-pad supervisor, USB/BT hot-swap, lock-free ArcSwap<EngineUiSnapshot>, Honest Untested grades, Touchpad-Touch Gyro Ratchet, Natural Gyro + Flick Stick, Edge paddles, Python/DS4W/DSX profile migrator."
            if "2A" in done_sprints
            else "4-pad supervisor, USB/BT hot-swap, ArcSwap<UiSnapshot>, Touchpad-Touch Gyro Ratchet, Natural Gyro + Flick Stick, Edge paddles, profile migrator.",
        ),
        (
            "item_af_07",
            "Day 2 - Sprint 2B: auraforge-audio + DSX UDP :6969 + QC reports",
            sprint_bucket("2B"),
            "Win11 Process-Loopback WASAPI -> USB 4ch VCM / BT envelope, USB Audio Topology Doctor, EVENT_SYSTEM_FOREGROUND auto-profiles.",
        ),
        (
            "item_af_08",
            "Day 3 - Sprint 3A: auraforge-app shell & 0-VRAM Tray Mode",
            sprint_bucket("3A"),
            "Custom winit + egui_glow loop, >=4.5:1 single-accent theme engine, HWND/GL drop on close-to-tray.",
        ),
        (
            "item_af_09",
            "Day 3 - Sprint 3B: egui::Painter Instruments & LTO Release Installer",
            sprint_bucket("3B"),
            "360 Polar Radars, 10x Center Lens, Jitter Oscilloscopes, Vector Remapper, 17-Mode Trigger Lab, 2-Stage Stick Calibrator, installer_v3.iss.",
        ),
        (
            "item_af_10",
            "v3.1: VIIPER (usbip-win2) Virtual DualSense USB/IP Emulation",
            "todo",
            "Implement behind VirtualPadBackend trait after v3.0 ships.",
        ),
        (
            "item_af_11",
            "v3.1: Bluetooth 0x32-0x39 Wireless Compressed-Audio Haptics",
            "idea",
            "Deferred from 3-day v3.0 sprint.",
        ),
        (
            "item_af_12",
            "v3.1: Multi-Track Macro Timeline Editor",
            "idea",
            "Deferred beyond simple chord/key bindings.",
        ),
    ]

    notes_obj = {}
    for idx, (fallback_id, title, content) in enumerate(note_defs):
        nid = existing_notes.get(title, fallback_id)
        notes_obj[nid] = {
            "id": nid,
            "title": title,
            "content": content,
            "createdAt": created_base + 100 + idx,
            "updatedAt": now_ms,
            "deletedAt": 0,
        }

    items_obj = {}
    for idx, (fallback_id, title, bucket, desc) in enumerate(item_defs):
        iid = existing_items.get(title, fallback_id)
        items_obj[iid] = {
            "id": iid,
            "title": title,
            "bucket": bucket,
            "notes": desc,
            "createdAt": created_base + 1000 + idx * 10,
            "updatedAt": now_ms,
            "deletedAt": 0,
        }

    return {
        "schema": 1,
        "updatedAt": now_ms,
        "projects": {
            proj_id: {
                "id": proj_id,
                "name": "AURAForge Gamepad Suite",
                "subtitle": r"C:\Users\FK\Desktop\ControllerLab  |  NOT-HashCloud/auraforge-gamepad-suite",
                "createdAt": created_base,
                "updatedAt": now_ms,
                "deletedAt": 0,
                "notes": notes_obj,
                "items": items_obj,
            }
        },
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--done", default="1A", help="Comma-separated completed sprint codes, e.g. 1A,1B,2A")
    args = parser.parse_args()
    done_set = {s.strip().upper() for s in args.done.split(",") if s.strip()}

    payload = build_vault_payload(done_set)
    json_text = json.dumps(payload, indent=2)

    local_out = ROOT / "auraforge_vault_update.json"
    local_out.write_text(json_text, encoding="utf-8")

    targets = [str(local_out)]
    if PV_DIR.exists():
        pv_out = PV_DIR / "auraforge_vault_update.json"
        pv_out.write_text(json_text, encoding="utf-8")
        targets.append(str(pv_out))

    proj = next(iter(payload["projects"].values()))
    counts = {"done": 0, "test": 0, "todo": 0, "idea": 0}
    for it in proj["items"].values():
        counts[it["bucket"]] = counts.get(it["bucket"], 0) + 1

    print(
        f"[OK] ProjectVault JSON ready ({counts['done']} Done | {counts['test']} Test | "
        f"{counts['todo']} To Do | {counts['idea']} Ideas) -> {' & '.join(targets)}"
    )


if __name__ == "__main__":
    main()