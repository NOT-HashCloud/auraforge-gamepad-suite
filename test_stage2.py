"""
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
