"""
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
import threading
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
        f"AURAFORGE GAMEPAD SUITE - DIAGNOSTIC REPORT | MODE: {d['test_mode']} | VERDICT: {d['verdict']}",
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
<html lang="en"><head><meta charset="utf-8"><title>AURAForge Diagnostic Report - {html.escape(c['name'])}</title>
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
      <div style='font-size:11px;letter-spacing:1.2px;color:#38bdf8;font-weight:700;text-transform:uppercase;margin-bottom:2px'>AURAForge Gamepad Suite &bull; Hardware QC Certificate</div><h1>{html.escape(c['name'])}</h1>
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
        uri = html_path.resolve().as_uri()

        def _open_async() -> None:
            try:
                webbrowser.open(uri)
            except Exception:
                pass

        # Launching a browser can block 100 ms - 1 s; never do it on the 1000 Hz polling thread.
        threading.Thread(target=_open_async, daemon=True).start()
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
