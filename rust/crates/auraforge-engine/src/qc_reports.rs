//! Repair-Grade Guided Test Bench & Offline SVG QC Certificate Exporter (`auraforge-engine::qc_reports`):
//! - Enforces `.unslop-anything/chart.md` **Honest Verdicts**: never issues a `PASS` certificate
//!   on an uncalibrated or untested controller (`OverallVerdict::Incomplete`).
//! - Self-contained, 100% offline HTML5 Certificate with Monochrome Tool styling (`#0A0A0B`/`#121214`),
//!   inline vector **Dual 360° Polar Stick Circularity Radars**, 0.33µs hardware sensor-clock vs.
//!   host arrival jitter table, switch chatter matrix, and optional **Before / After Repair Delta**.
//! - Exports matching `.html`, `.json`, and `.txt` certificates + `%APPDATA%\AURAForge\qc_history_v3.json`.

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::supervisor::{DiagnosticGrade, SlotSnapshot, StickRadarSnapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverallVerdict {
    Incomplete,
    Pass,
    Warn,
    Fail,
}

impl OverallVerdict {
    pub fn badge_text(self) -> &'static str {
        match self {
            Self::Incomplete => "INCOMPLETE (UNTESTED)",
            Self::Pass => "QC PASS",
            Self::Warn => "QC WARN",
            Self::Fail => "QC FAIL",
        }
    }

    pub fn css_color(self) -> &'static str {
        match self {
            Self::Incomplete => "#71717A",
            Self::Pass => "#16A34A",
            Self::Warn => "#D97706",
            Self::Fail => "#DC2626",
        }
    }
}

fn default_mask_identifier() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairShopMetadata {
    pub shop_name: String,
    pub technician: String,
    pub ticket_or_customer: String,
    pub notes: String,
    #[serde(default = "default_mask_identifier")]
    pub mask_identifier: bool,
}

impl Default for RepairShopMetadata {
    fn default() -> Self {
        Self {
            shop_name: String::new(),
            technician: String::new(),
            ticket_or_customer: String::new(),
            notes: String::new(),
            mask_identifier: true,
        }
    }
}

/// Optional Before-vs-After repair comparison (e.g. Stock Potentiometer Drift -> Hall Effect / TMR Install).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeforeAfterDelta {
    pub before_timestamp_unix: u64,
    pub before_verdict: OverallVerdict,
    pub before_worst_drift_pct: f32,
    pub after_worst_drift_pct: f32,
    pub before_left_circ_err_pct: Option<f32>,
    pub after_left_circ_err_pct: Option<f32>,
    pub before_right_circ_err_pct: Option<f32>,
    pub after_right_circ_err_pct: Option<f32>,
    pub before_total_chatter: u32,
    pub after_total_chatter: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QcCertificate {
    pub certificate_id: String,
    pub generated_unix_sec: u64,
    pub overall_verdict: OverallVerdict,
    pub verdict_reason: String,
    pub metadata: RepairShopMetadata,
    pub slot: SlotSnapshot,
    pub before_after: Option<BeforeAfterDelta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QcExportPaths {
    pub html_path: PathBuf,
    pub json_path: PathBuf,
    pub txt_path: PathBuf,
}

/// 6-step interactive Guided Test Bench progress evaluated live from `SlotSnapshot`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuidedStepStatus {
    pub step_number: u8,
    pub title: &'static str,
    pub instruction: &'static str,
    pub completed: bool,
    pub grade: DiagnosticGrade,
}

pub fn evaluate_guided_test_steps(slot: &SlotSnapshot) -> Vec<GuidedStepStatus> {
    let step1_done = slot.calibrated_once;
    let step1_grade = if !step1_done {
        DiagnosticGrade::Untested
    } else if slot.axes[0..4].iter().any(|a| a.grade == DiagnosticGrade::Fail) {
        DiagnosticGrade::Fail
    } else if slot.axes[0..4].iter().any(|a| a.grade == DiagnosticGrade::Warn) {
        DiagnosticGrade::Warn
    } else {
        DiagnosticGrade::Pass
    };

    let step2_done = slot.left_radar.sectors_filled >= 24;
    let step3_done = slot.right_radar.sectors_filled >= 24;

    let l2_ok = slot.axes.get(4).map(|a| a.full_range_hit).unwrap_or(false);
    let r2_ok = slot.axes.get(5).map(|a| a.full_range_hit).unwrap_or(false);
    let step4_done = l2_ok && r2_ok;
    let step4_grade = if step4_done {
        DiagnosticGrade::Pass
    } else {
        DiagnosticGrade::Untested
    };

    let pressed_buttons = slot.buttons.iter().filter(|b| b.press_count > 0).count();
    let any_btn_fail = slot
        .buttons
        .iter()
        .any(|b| b.grade == DiagnosticGrade::Fail);
    let step5_done = pressed_buttons >= 12;
    let step5_grade = if any_btn_fail {
        DiagnosticGrade::Fail
    } else if step5_done {
        DiagnosticGrade::Pass
    } else {
        DiagnosticGrade::Untested
    };

    let step6_done = slot.gyro_grade != DiagnosticGrade::Untested;

    vec![
        GuidedStepStatus {
            step_number: 1,
            title: "Hands-Off Resting Drift & IMU Zero",
            instruction: "Place controller on a flat desk and run the 3.0s Hands-Off Calibration.",
            completed: step1_done,
            grade: step1_grade,
        },
        GuidedStepStatus {
            step_number: 2,
            title: "Left Stick 360° Outer-Ring Circularity",
            instruction: "Rotate Left Stick slowly along the full outer rim (>= 24 of 36 sectors).",
            completed: step2_done,
            grade: slot.left_radar.grade,
        },
        GuidedStepStatus {
            step_number: 3,
            title: "Right Stick 360° Outer-Ring Circularity",
            instruction: "Rotate Right Stick slowly along the full outer rim (>= 24 of 36 sectors).",
            completed: step3_done,
            grade: slot.right_radar.grade,
        },
        GuidedStepStatus {
            step_number: 4,
            title: "L2 & R2 Analog Trigger Full Travel",
            instruction: "Pull both L2 and R2 smoothly to 100% saturation.",
            completed: step4_done,
            grade: step4_grade,
        },
        GuidedStepStatus {
            step_number: 5,
            title: "Switch Matrix & Chatter Verification",
            instruction: "Actuate face buttons, D-Pad, shoulders, and stick clicks (>= 12 switches).",
            completed: step5_done,
            grade: step5_grade,
        },
        GuidedStepStatus {
            step_number: 6,
            title: "6-Axis Gyroscope & Accelerometer Response",
            instruction: "Tilt and rotate the controller in air to verify live IMU response.",
            completed: step6_done,
            grade: slot.gyro_grade,
        },
    ]
}

fn worst_stick_drift_pct(slot: &SlotSnapshot) -> f32 {
    slot.axes
        .iter()
        .take(4)
        .map(|a| a.resting_drift_pct)
        .fold(0.0f32, f32::max)
}

fn total_chatter_bounces(slot: &SlotSnapshot) -> u32 {
    slot.buttons.iter().map(|b| b.chatter_count).sum()
}

pub fn compute_overall_verdict(slot: &SlotSnapshot) -> (OverallVerdict, String) {
    let mut fails: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();

    for ax in &slot.axes {
        match ax.grade {
            DiagnosticGrade::Fail => {
                fails.push(format!("{} drift {:.1}%", ax.label, ax.resting_drift_pct))
            }
            DiagnosticGrade::Warn => {
                warns.push(format!("{} drift {:.1}%", ax.label, ax.resting_drift_pct))
            }
            _ => {}
        }
    }

    for radar in [&slot.left_radar, &slot.right_radar] {
        match radar.grade {
            DiagnosticGrade::Fail => fails.push(format!(
                "{} circularity {:.1}%",
                radar.name,
                radar.avg_circularity_err_pct.unwrap_or(0.0)
            )),
            DiagnosticGrade::Warn => warns.push(format!(
                "{} circularity {:.1}%",
                radar.name,
                radar.avg_circularity_err_pct.unwrap_or(0.0)
            )),
            _ => {}
        }
    }

    for btn in &slot.buttons {
        if btn.grade == DiagnosticGrade::Fail {
            fails.push(format!("{} switch chatter ({})", btn.label, btn.chatter_count));
        } else if btn.grade == DiagnosticGrade::Warn {
            warns.push(format!("{} switch bounce ({})", btn.label, btn.chatter_count));
        }
    }

    if slot.gyro_grade == DiagnosticGrade::Fail {
        fails.push(format!("IMU drift {:.2} dps", slot.rest_gyro_drift_dps));
    } else if slot.gyro_grade == DiagnosticGrade::Warn {
        warns.push(format!("IMU drift {:.2} dps", slot.rest_gyro_drift_dps));
    }

    if !fails.is_empty() {
        return (OverallVerdict::Fail, format!("Failed: {}", fails.join(", ")));
    }
    if !warns.is_empty() {
        return (
            OverallVerdict::Warn,
            format!("Warnings: {}", warns.join(", ")),
        );
    }

    let sticks_swept =
        slot.left_radar.sectors_filled >= 24 && slot.right_radar.sectors_filled >= 24;
    let buttons_tested = slot.buttons.iter().any(|b| b.press_count > 0);

    if slot.calibrated_once && sticks_swept && buttons_tested {
        (
            OverallVerdict::Pass,
            "All calibrated stick drift, 360° circularity, and switch chatter thresholds passed."
                .to_string(),
        )
    } else {
        (
            OverallVerdict::Incomplete,
            "Diagnostic suite incomplete — run 3s calibration, 360° stick sweeps, and button actuations for a full PASS verdict.".to_string(),
        )
    }
}

impl QcCertificate {
    pub fn from_slot(
        slot: SlotSnapshot,
        metadata: RepairShopMetadata,
        before_cert: Option<&QcCertificate>,
    ) -> Self {
        let unix_now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let short_id = format!("AF-{:08X}", (unix_now & 0xFFFF_FFFF) as u32);
        let (overall_verdict, verdict_reason) = compute_overall_verdict(&slot);

        let before_after = before_cert.map(|prev| BeforeAfterDelta {
            before_timestamp_unix: prev.generated_unix_sec,
            before_verdict: prev.overall_verdict,
            before_worst_drift_pct: worst_stick_drift_pct(&prev.slot),
            after_worst_drift_pct: worst_stick_drift_pct(&slot),
            before_left_circ_err_pct: prev.slot.left_radar.avg_circularity_err_pct,
            after_left_circ_err_pct: slot.left_radar.avg_circularity_err_pct,
            before_right_circ_err_pct: prev.slot.right_radar.avg_circularity_err_pct,
            after_right_circ_err_pct: slot.right_radar.avg_circularity_err_pct,
            before_total_chatter: total_chatter_bounces(&prev.slot),
            after_total_chatter: total_chatter_bounces(&slot),
        });

        Self {
            certificate_id: short_id,
            generated_unix_sec: unix_now,
            overall_verdict,
            verdict_reason,
            metadata,
            slot,
            before_after,
        }
    }

    /// Synthesizes an explicitly `INCOMPLETE (UNTESTED)` offline diagnostic template when no pad is attached.
    pub fn build_untested_placeholder(metadata: RepairShopMetadata) -> Self {
        use auraforge_protocol::calibration::CalibrationStage;
        use crate::profiles::PhysicalButton;
        use crate::supervisor::{
            AxisSnapshot, ButtonDiagnosticSnapshot, PollingJitterSnapshot,
        };

        let empty_radar = |name: &str| StickRadarSnapshot {
            name: name.to_string(),
            raw_x: 0.0,
            raw_y: 0.0,
            shaped_x: 0.0,
            shaped_y: 0.0,
            sectors_filled: 0,
            avg_circularity_err_pct: None,
            bins_36: vec![0.0; 36],
            trace_points: Vec::new(),
            grade: DiagnosticGrade::Untested,
        };

        let axes = ["LX", "LY", "RX", "RY", "L2", "R2"]
            .iter()
            .enumerate()
            .map(|(i, lbl)| AxisSnapshot {
                label: (*lbl).to_string(),
                is_trigger: i >= 4,
                current: 0.0,
                min_val: 0.0,
                max_val: 0.0,
                resting_drift_pct: 0.0,
                resting_jitter_pct: 0.0,
                full_range_hit: false,
                grade: DiagnosticGrade::Untested,
            })
            .collect();

        let buttons = PhysicalButton::ALL
            .iter()
            .map(|&b| ButtonDiagnosticSnapshot {
                button: b,
                label: b.id_str().to_string(),
                pressed: false,
                press_count: 0,
                chatter_count: 0,
                min_hold_ms: 0.0,
                fastest_gap_ms: 0.0,
                grade: DiagnosticGrade::Untested,
            })
            .collect();

        let slot = SlotSnapshot {
            slot_index: 0,
            id_key: "OFFLINE-BENCH".to_string(),
            display_name: "No Controller Connected".to_string(),
            model_name: "Offline Diagnostic Template".to_string(),
            pid: 0,
            is_bluetooth: false,
            mac_address: "Unavailable".to_string(),
            board_revision: "Untested".to_string(),
            firmware_str: "Untested".to_string(),
            battery_pct: 0,
            battery_state: "Untested".to_string(),
            transport_hint: String::new(),
            calibrating_remaining_sec: 0.0,
            calibrated_once: false,
            recommended_deadzone_pct: 5,
            axes,
            left_radar: empty_radar("Left Stick"),
            right_radar: empty_radar("Right Stick"),
            drift_oscilloscope_5s: Vec::new(),
            buttons,
            gyro_rad_s: [0.0; 3],
            accel_m_s2: [0.0; 3],
            roll_deg: 0.0,
            pitch_deg: 0.0,
            rest_gyro_drift_dps: 0.0,
            gyro_grade: DiagnosticGrade::Untested,
            touch_points: Vec::new(),
            polling: PollingJitterSnapshot::default(),
            host_intervals_ms: Vec::new(),
            virtual_pad_active: false,
            virtual_target_label: "Stopped".to_string(),
            active_profile_idx: 0,
            active_profile_name: "Default (Xbox 360)".to_string(),
            gyro_ratchet_engaged: false,
            game_rumble_motors: [0, 0],
            game_ds4_lightbar_rgb: None,
            stick_calibration_stage: CalibrationStage::Idle,
            status_message: "Waiting for Sony DualSense / Edge / DS4 hardware".to_string(),
        };

        Self::from_slot(slot, metadata, None)
    }
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn grade_css(g: DiagnosticGrade) -> &'static str {
    match g {
        DiagnosticGrade::Untested => "#71717A",
        DiagnosticGrade::Pass => "#16A34A",
        DiagnosticGrade::Warn => "#D97706",
        DiagnosticGrade::Fail => "#DC2626",
    }
}

fn render_stick_radar_svg(radar: &StickRadarSnapshot) -> String {
    let cx = 110.0f32;
    let cy = 110.0f32;
    let r_unit = 82.0f32;

    let mut poly_pts = String::new();
    if radar.bins_36.len() == 36 && radar.sectors_filled > 0 {
        for (i, &mag) in radar.bins_36.iter().enumerate() {
            let m = if mag > 0.01 { mag.min(1.22) } else { 0.0 };
            let angle = ((i as f32) * 10.0 + 5.0) * (TAU / 360.0);
            let px = cx + angle.cos() * (r_unit * m);
            let py = cy + angle.sin() * (r_unit * m);
            let _ = write!(poly_pts, "{px:.1},{py:.1} ");
        }
    }

    let err_txt = match radar.avg_circularity_err_pct {
        Some(e) => format!("{e:.1}% err ({}/36 sectors)", radar.sectors_filled),
        None => format!("Untested ({}/36 sectors)", radar.sectors_filled),
    };
    let dot_x = cx + radar.raw_x.clamp(-1.15, 1.15) * r_unit;
    let dot_y = cy + radar.raw_y.clamp(-1.15, 1.15) * r_unit;
    let g_col = grade_css(radar.grade);

    format!(
        r##"<div class="radar-panel">
  <div class="row-between">
    <strong>{title}</strong>
    <span style="color:{g_col};font-weight:600">{grade}</span>
  </div>
  <svg viewBox="0 0 220 220" width="210" height="210" aria-label="{title} Polar Radar">
    <rect x="0" y="0" width="220" height="220" fill="#0A0A0B"/>
    <line x1="110" y1="14" x2="110" y2="206" stroke="#242429" stroke-width="1"/>
    <line x1="14" y1="110" x2="206" y2="110" stroke="#242429" stroke-width="1"/>
    <circle cx="110" cy="110" r="41" fill="none" stroke="#1E1E24" stroke-width="1" stroke-dasharray="3,3"/>
    <circle cx="110" cy="110" r="{r_unit}" fill="none" stroke="#52525B" stroke-width="1.25"/>
    {polygon}
    <circle cx="{dot_x:.1}" cy="{dot_y:.1}" r="3.5" fill="#2563EB"/>
  </svg>
  <div class="mono-sub">{err_txt}</div>
</div>"##,
        title = escape_html(&radar.name),
        grade = radar.grade.as_str(),
        polygon = if poly_pts.is_empty() {
            String::new()
        } else {
            format!(
                r##"<polygon points="{poly_pts}" fill="rgba(37,99,235,0.20)" stroke="#2563EB" stroke-width="1.5"/>"##
            )
        },
    )
}

/// Renders a 100% offline, self-contained HTML5 + inline Vector SVG QC Certificate.
pub fn render_qc_html(cert: &QcCertificate) -> String {
    let s = &cert.slot;
    let v_col = cert.overall_verdict.css_color();
    let bus_str = if s.pid == 0 {
        "Offline"
    } else if s.is_bluetooth {
        "Bluetooth 0x31"
    } else {
        "Wired USB 0x02"
    };

    let mut axes_rows = String::new();
    for a in &s.axes {
        let gc = grade_css(a.grade);
        let _ = writeln!(
            axes_rows,
            "<tr><td>{}</td><td class=\"num\">{:+.3}</td><td class=\"num\">[{:+.3}, {:+.3}]</td><td class=\"num\">{:.2}%</td><td class=\"num\">{:.2}%</td><td>{}</td><td style=\"color:{gc};font-weight:600\">{}</td></tr>",
            escape_html(&a.label),
            a.current,
            a.min_val,
            a.max_val,
            a.resting_drift_pct,
            a.resting_jitter_pct,
            if a.full_range_hit { "Yes" } else { "No" },
            a.grade.as_str()
        );
    }

    let mut btn_rows = String::new();
    for b in &s.buttons {
        let gc = grade_css(b.grade);
        let _ = writeln!(
            btn_rows,
            "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{:.1} ms</td><td class=\"num\">{:.1} ms</td><td style=\"color:{gc};font-weight:600\">{}</td></tr>",
            escape_html(&b.label),
            b.press_count,
            b.chatter_count,
            b.min_hold_ms,
            b.fastest_gap_ms,
            b.grade.as_str()
        );
    }

    let before_after_block = if let Some(ba) = &cert.before_after {
        format!(
            r#"<section class="panel">
  <h2>Before vs. After Repair Comparison</h2>
  <table>
    <thead><tr><th>Metric</th><th>Before Repair</th><th>After Repair</th></tr></thead>
    <tbody>
      <tr><td>Overall Verdict</td><td>{}</td><td>{}</td></tr>
      <tr><td>Worst Resting Stick Drift</td><td class="num">{:.2}%</td><td class="num">{:.2}%</td></tr>
      <tr><td>Left Circularity Error</td><td class="num">{}</td><td class="num">{}</td></tr>
      <tr><td>Right Circularity Error</td><td class="num">{}</td><td class="num">{}</td></tr>
      <tr><td>Total Mechanical Chatter Bounces</td><td class="num">{}</td><td class="num">{}</td></tr>
    </tbody>
  </table>
</section>"#,
            ba.before_verdict.badge_text(),
            cert.overall_verdict.badge_text(),
            ba.before_worst_drift_pct,
            ba.after_worst_drift_pct,
            ba.before_left_circ_err_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "Untested".to_string()),
            ba.after_left_circ_err_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "Untested".to_string()),
            ba.before_right_circ_err_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "Untested".to_string()),
            ba.after_right_circ_err_pct
                .map(|v| format!("{v:.1}%"))
                .unwrap_or_else(|| "Untested".to_string()),
            ba.before_total_chatter,
            ba.after_total_chatter
        )
    } else {
        String::new()
    };

    let left_svg = render_stick_radar_svg(&s.left_radar);
    let right_svg = render_stick_radar_svg(&s.right_radar);

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>AURAForge QC Certificate {cert_id}</title>
<style>
  :root {{ color-scheme: dark; }}
  body {{ margin: 0; padding: 28px; background: #0A0A0B; color: #F4F4F6; font-family: "Segoe UI", system-ui, sans-serif; font-size: 14px; line-height: 1.45; }}
  .wrap {{ max-width: 960px; margin: 0 auto; }}
  header {{ display: flex; justify-content: space-between; align-items: flex-start; padding-bottom: 16px; border-bottom: 1px solid #242429; margin-bottom: 20px; }}
  h1 {{ margin: 0; font-size: 20px; font-weight: 600; }}
  h2 {{ margin: 0 0 12px 0; font-size: 15px; font-weight: 600; color: #F4F4F6; }}
  .sub {{ color: #9A9AA2; font-size: 13px; margin-top: 4px; }}
  .verdict {{ border: 1px solid {v_col}; color: {v_col}; padding: 6px 12px; font-weight: 700; font-family: Consolas, monospace; }}
  .panel {{ background: #121214; border: 1px solid #242429; padding: 16px; margin-bottom: 16px; }}
  .meta-grid {{ display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px; }}
  .meta-item span {{ display: block; color: #9A9AA2; font-size: 12px; }}
  .meta-item strong {{ font-family: Consolas, monospace; font-size: 13px; }}
  .radars {{ display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }}
  .radar-panel {{ border: 1px solid #242429; padding: 12px; text-align: center; background: #0E0E10; }}
  .row-between {{ display: flex; justify-content: space-between; margin-bottom: 8px; font-size: 13px; }}
  .mono-sub {{ font-family: Consolas, monospace; font-size: 12px; color: #9A9AA2; margin-top: 6px; }}
  table {{ width: 100%; border-collapse: collapse; font-size: 13px; }}
  th, td {{ text-align: left; padding: 7px 8px; border-bottom: 1px solid #242429; }}
  th {{ color: #9A9AA2; font-weight: 500; }}
  .num {{ font-family: Consolas, monospace; font-variant-numeric: tabular-nums; }}
  @media print {{ body {{ background: #FFFFFF; color: #111111; }} .panel, .radar-panel {{ background: #FFFFFF; border-color: #CCCCCC; }} }}
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div>
      <h1>AURAForge Gamepad Suite v3.0 — Hardware QC Certificate</h1>
      <div class="sub">Certificate ID: {cert_id} | Timestamp (UTC Unix): {ts} | Reason: {reason}</div>
    </div>
    <div class="verdict">{verdict}</div>
  </header>

  <section class="panel">
    <div class="meta-grid">
      <div class="meta-item"><span>Controller Model</span><strong>{model}</strong></div>
      <div class="meta-item"><span>Board &amp; Firmware</span><strong>{board} / {fw}</strong></div>
      <div class="meta-item"><span>MAC / Serial</span><strong>{mac}</strong></div>
      <div class="meta-item"><span>Transport &amp; Battery</span><strong>{bus} ({bat}%)</strong></div>
      <div class="meta-item"><span>Host Polling Rate</span><strong>{hz:.1} Hz (Peak {peak:.0} Hz)</strong></div>
      <div class="meta-item"><span>Host Arrival Jitter</span><strong>{hj:.2} ms ({spikes} spikes)</strong></div>
      <div class="meta-item"><span>0.33us Sensor Clock Delta</span><strong>{sc:.2} ms (Radio Jitter {rj:.2} ms)</strong></div>
      <div class="meta-item"><span>Shop / Technician</span><strong>{shop} / {tech}</strong></div>
    </div>
  </section>

  {before_after_block}

  <section class="panel">
    <h2>360° Polar Stick Circularity &amp; Outer-Ring Symmetry</h2>
    <div class="radars">
      {left_svg}
      {right_svg}
    </div>
  </section>

  <section class="panel">
    <h2>Analog Stick &amp; Trigger Drift Telemetry (Recommended Deadzone: {rec_dz}%)</h2>
    <table>
      <thead><tr><th>Axis</th><th>Current</th><th>Observed [Min, Max]</th><th>Resting Drift</th><th>Resting Jitter</th><th>Full Range</th><th>Verdict</th></tr></thead>
      <tbody>{axes_rows}</tbody>
    </table>
  </section>

  <section class="panel">
    <h2>Switch Actuation &amp; Mechanical Contact Chatter Matrix</h2>
    <table>
      <thead><tr><th>Switch</th><th>Presses</th><th>Chatter Bounces</th><th>Shortest Pulse</th><th>Fastest Gap</th><th>Verdict</th></tr></thead>
      <tbody>{btn_rows}</tbody>
    </table>
  </section>
</div>
</body>
</html>"#,
        cert_id = escape_html(&cert.certificate_id),
        ts = cert.generated_unix_sec,
        reason = escape_html(&cert.verdict_reason),
        verdict = cert.overall_verdict.badge_text(),
        model = escape_html(&s.model_name),
        board = escape_html(&s.board_revision),
        fw = escape_html(&s.firmware_str),
        mac = escape_html(&display_cert_identifier(&s.mac_address, cert.metadata.mask_identifier)),
        bus = bus_str,
        bat = s.battery_pct,
        hz = s.polling.avg_hz,
        peak = s.polling.peak_hz,
        hj = s.polling.host_jitter_ms,
        spikes = s.polling.lag_spikes,
        sc = s.polling.sensor_clock_mean_ms,
        rj = s.polling.radio_transport_jitter_ms,
        shop = if cert.metadata.shop_name.is_empty() {
            "AURAForge Bench".to_string()
        } else {
            escape_html(&cert.metadata.shop_name)
        },
        tech = if cert.metadata.technician.is_empty() {
            "N/A".to_string()
        } else {
            escape_html(&cert.metadata.technician)
        },
        rec_dz = s.recommended_deadzone_pct,
    )
}

/// Renders a plain-text repair ticket summary.
pub fn render_qc_txt(cert: &QcCertificate) -> String {
    let s = &cert.slot;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "AURAFORGE v3.0 HARDWARE QC CERTIFICATE [{}]",
        cert.certificate_id
    );
    let _ = writeln!(out, "Verdict   : {} ({})", cert.overall_verdict.badge_text(), cert.verdict_reason);
    let _ = writeln!(
        out,
        "Hardware  : {} | Board={} | FW={} | MAC={}",
        s.model_name,
        s.board_revision,
        s.firmware_str,
        display_cert_identifier(&s.mac_address, cert.metadata.mask_identifier)
    );
    let _ = writeln!(
        out,
        "Polling   : {:.1} Hz avg | Host Jitter={:.2} ms | Sensor Clock={:.2} ms | Radio Jitter={:.2} ms",
        s.polling.avg_hz,
        s.polling.host_jitter_ms,
        s.polling.sensor_clock_mean_ms,
        s.polling.radio_transport_jitter_ms
    );
    let _ = writeln!(out, "\n--- AXES (Rec Deadzone: {}%) ---", s.recommended_deadzone_pct);
    for a in &s.axes {
        let _ = writeln!(
            out,
            "  {:<4} Drift={:>5.2}%  Jitter={:>5.2}%  Range=[{:+.2}, {:+.2}]  [{}]",
            a.label,
            a.resting_drift_pct,
            a.resting_jitter_pct,
            a.min_val,
            a.max_val,
            a.grade.as_str()
        );
    }
    let _ = writeln!(out, "\n--- SWITCH CHATTER ---");
    for b in &s.buttons {
        if b.press_count > 0 || b.chatter_count > 0 {
            let _ = writeln!(
                out,
                "  {:<10} Presses={:<4} Chatter={:<2} MinHold={:.1}ms [{}]",
                b.label,
                b.press_count,
                b.chatter_count,
                b.min_hold_ms,
                b.grade.as_str()
            );
        }
    }
    out
}

/// Default user-accessible QC report folder (`%USERPROFILE%\Documents\AURAForge\QC_Reports`).
pub fn default_qc_reports_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let docs = PathBuf::from(profile).join("Documents");
        if docs.exists() {
            return docs.join("AURAForge").join("QC_Reports");
        }
    }
    crate::profiles::get_appdata_auraforge_dir().join("QC_Reports")
}

/// Masks middle octets/characters of a hardware MAC or serial unless masking is turned off.
pub fn display_cert_identifier(raw: &str, mask: bool) -> String {
    let trimmed = raw.trim();
    if !mask
        || trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("Unavailable")
        || trimmed.eq_ignore_ascii_case("Untested")
        || trimmed.eq_ignore_ascii_case("OFFLINE-BENCH")
    {
        return trimmed.to_string();
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() == 6 && parts.iter().all(|p| p.len() == 2) {
        return format!("{}:{}:**:**:{}:{}", parts[0], parts[1], parts[4], parts[5]);
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let prefix: String = chars[..2].iter().collect();
    let suffix: String = chars[chars.len() - 2..].iter().collect();
    format!("{prefix}****{suffix}")
}

/// Writes JSON atomically via `.tmp` rename after backing up any valid existing file to `.bak`.
pub fn atomic_write_str_with_backup(path: &Path, json_text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating {}: {e}", parent.display()))?;
    }
    if path.exists() {
        if let Ok(existing) = fs::read_to_string(path) {
            if serde_json::from_str::<serde_json::Value>(&existing).is_ok() {
                let bak = PathBuf::from(format!("{}.bak", path.display()));
                let _ = fs::write(bak, existing);
            }
        }
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    fs::write(&tmp, json_text)
        .map_err(|e| format!("Failed writing temp file {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("Failed committing {}: {e}", path.display()))
}

/// Reads JSON from `path`; if corrupted, preserves the damaged file as `.corrupt` and falls back to `.bak`.
pub fn read_json_with_backup<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bak = PathBuf::from(format!("{}.bak", path.display()));
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(parsed) = serde_json::from_str::<T>(&raw) {
            return Some(parsed);
        }
        let corrupt = PathBuf::from(format!("{}.corrupt", path.display()));
        let _ = fs::write(corrupt, raw);
    }
    fs::read_to_string(bak)
        .ok()
        .and_then(|s| serde_json::from_str::<T>(&s).ok())
}

pub fn load_before_repair_baselines(appdata_dir: &Path) -> BTreeMap<String, QcCertificate> {
    read_json_with_backup(&appdata_dir.join("qc_baselines_v3.json")).unwrap_or_default()
}

pub fn save_before_repair_baselines(appdata_dir: &Path, map: &BTreeMap<String, QcCertificate>) {
    if let Ok(json) = serde_json::to_string_pretty(map) {
        let _ = atomic_write_str_with_backup(&appdata_dir.join("qc_baselines_v3.json"), &json);
    }
}

/// Exports `.html`, `.json`, and `.txt` QC Certificate files into `out_dir`.
pub fn export_qc_bundle(cert: &QcCertificate, out_dir: &Path) -> Result<QcExportPaths, String> {
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("Could not create report directory {}: {e}", out_dir.display()))?;

    let stem = format!("{}_{}", cert.certificate_id, cert.generated_unix_sec);
    let html_path = out_dir.join(format!("{stem}.html"));
    let json_path = out_dir.join(format!("{stem}.json"));
    let txt_path = out_dir.join(format!("{stem}.txt"));

    let html = render_qc_html(cert);
    let mut exported_cert = cert.clone();
    if exported_cert.metadata.mask_identifier {
        exported_cert.slot.mac_address =
            display_cert_identifier(&exported_cert.slot.mac_address, true);
        exported_cert.slot.id_key = display_cert_identifier(&exported_cert.slot.id_key, true);
    }
    let json = serde_json::to_string_pretty(&exported_cert)
        .map_err(|e| format!("Failed to serialize QC JSON: {e}"))?;
    let txt = render_qc_txt(cert);

    fs::write(&html_path, html).map_err(|e| format!("Failed writing HTML report: {e}"))?;
    fs::write(&json_path, json).map_err(|e| format!("Failed writing JSON report: {e}"))?;
    fs::write(&txt_path, txt).map_err(|e| format!("Failed writing TXT report: {e}"))?;

    Ok(QcExportPaths {
        html_path,
        json_path,
        txt_path,
    })
}

pub fn append_qc_history(appdata_dir: &Path, cert: &QcCertificate) {
    let path = appdata_dir.join("qc_history_v3.json");
    let mut history: Vec<QcCertificate> = read_json_with_backup(&path).unwrap_or_default();
    history.push(cert.clone());
    if history.len() > 100 {
        let drop_n = history.len() - 100;
        history.drain(0..drop_n);
    }
    if let Ok(json) = serde_json::to_string_pretty(&history) {
        let _ = atomic_write_str_with_backup(&path, &json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untested_placeholder_certificate_never_claims_pass_and_exports_svg_html() {
        let cert = QcCertificate::build_untested_placeholder(RepairShopMetadata {
            shop_name: "AURAForge Repair Lab".to_string(),
            technician: "Tech-01".to_string(),
            ticket_or_customer: "TKT-101".to_string(),
            notes: "Pre-bench check".to_string(),
            mask_identifier: true,
        });
        assert_eq!(cert.overall_verdict, OverallVerdict::Incomplete);

        let steps = evaluate_guided_test_steps(&cert.slot);
        assert_eq!(steps.len(), 6);
        assert!(steps.iter().all(|s| !s.completed));

        let tmp = std::env::temp_dir().join("auraforge_qc_export_test");
        let _ = fs::remove_dir_all(&tmp);
        let paths = export_qc_bundle(&cert, &tmp).expect("export QC bundle");
        let html = fs::read_to_string(&paths.html_path).unwrap();
        assert!(html.contains("<svg viewBox="));
        assert!(html.contains("INCOMPLETE (UNTESTED)"));
        assert!(paths.json_path.exists());
        assert!(paths.txt_path.exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mac_masking_per_id_baselines_and_corrupt_history_backup_recovery_work() {
        assert_eq!(
            display_cert_identifier("02:00:11:22:33:01", true),
            "02:00:**:**:33:01"
        );
        assert_eq!(
            display_cert_identifier("02:00:11:22:33:01", false),
            "02:00:11:22:33:01"
        );

        let tmp = std::env::temp_dir().join("auraforge_qc_backup_recovery_test");
        let _ = fs::remove_dir_all(&tmp);

        let mut c1 = QcCertificate::build_untested_placeholder(RepairShopMetadata::default());
        c1.slot.id_key = "02:00:00:00:00:01".to_string();
        c1.slot.mac_address = "02:00:00:00:00:01".to_string();
        append_qc_history(&tmp, &c1);

        let mut c2 = c1.clone();
        c2.certificate_id = "AF-SECOND".to_string();
        append_qc_history(&tmp, &c2);

        // Corrupt primary qc_history_v3.json and verify append_qc_history recovers from .bak
        let hist_path = tmp.join("qc_history_v3.json");
        fs::write(&hist_path, "{broken json").unwrap();
        let mut c3 = c1.clone();
        c3.certificate_id = "AF-THIRD".to_string();
        append_qc_history(&tmp, &c3);

        let recovered: Vec<QcCertificate> = read_json_with_backup(&hist_path).unwrap();
        assert!(recovered.len() >= 2);
        assert!(tmp.join("qc_history_v3.json.corrupt").exists());

        let mut baselines = BTreeMap::new();
        baselines.insert(c1.slot.id_key.clone(), c1.clone());
        save_before_repair_baselines(&tmp, &baselines);
        let loaded = load_before_repair_baselines(&tmp);
        assert!(loaded.contains_key("02:00:00:00:00:01"));
        assert!(!loaded.contains_key("02:00:00:00:00:02"));

        let _ = fs::remove_dir_all(&tmp);
    }
}