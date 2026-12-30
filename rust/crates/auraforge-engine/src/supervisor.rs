//! Lock-Free 4-Controller Supervisor (`auraforge-engine::supervisor`):
//! - Manages up to 4 concurrent Sony controllers (`DualSense`, `DualSense Edge`, `DualShock 4`).
//! - Event-driven `notify_device_change()` hook for Win32 `WM_DEVICECHANGE` + automatic 2.0s
//!   Bluetooth -> wired USB hot-promotion (`has_active_usb_candidate`).
//! - Publishes immutable `EngineUiSnapshot` frames via `Arc<ArcSwap<EngineUiSnapshot>>` so the
//!   60 FPS UI reads telemetry with **zero mutex locking** and never stalls 1000 Hz HID I/O.
//! - Enforces `.unslop-anything/chart.md` **Honest Telemetry**: every axis, 2D circularity radar,
//!   switch chatter counter, and IMU drift metric starts as `DiagnosticGrade::Untested` until measured.
//! - Persists offline `"My Controllers"` registry (`%APPDATA%\AURAForge\known_controllers.json`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;
use auraforge_drivers::hid_worker::{
    enumerate_sony_gamepads, has_active_usb_candidate, GamepadReadOutcome, SonyGamepadDevice,
};
use auraforge_drivers::hidhide_ioctl::HidHideController;
use auraforge_drivers::send_input::{MouseButton, Win32SendInput};
use auraforge_drivers::vigem_ioctl::{
    find_vigembus_device_path, GameFeedbackEvent, VigemBusConnection, VigemTargetKind,
    VigemVirtualTarget,
};
use auraforge_drivers::DriverHealthReport;
use auraforge_protocol::calibration::{CalibrationStage, StickCalibrationSession};
use auraforge_protocol::ds4::Ds4OutputState;
use auraforge_protocol::dualsense::{DualSenseOutputState, LedBrightness, MicLedMode};
use auraforge_protocol::math::{ButtonBounceTracker, ChatterConfig, SensorClockSample};
use auraforge_protocol::triggers::{
    rumble_to_trigger_effect, TriggerEffect, TriggerIntensity, TRIGGER_OFF_BYTES,
};
use hidapi::HidApi;
use serde::{Deserialize, Serialize};

use crate::mapper::{EngineChordEvent, MappedFrameOutput, ProfileMapper, UnifiedPadInput};
use crate::profiles::{
    get_appdata_auraforge_dir, load_or_migrate_profiles, save_v3_profiles, ControllerProfile,
    LightbarMode, PhysicalButton,
};

pub const MAX_CONTROLLER_SLOTS: usize = 4;

/// Honest hardware verdict grade (`.unslop-anything/chart.md` invariant: never default to `Pass`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DiagnosticGrade {
    #[default]
    Untested,
    Pass,
    Warn,
    Fail,
}

impl DiagnosticGrade {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Untested => "Untested",
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

/// Persistent `"My Controllers"` record remembered across sessions even when offline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownControllerRecord {
    pub id_key: String,
    pub nickname: String,
    pub model_name: String,
    pub board_revision: String,
    pub firmware_str: String,
    pub preferred_usb_profile: Option<String>,
    pub preferred_bt_profile: Option<String>,
    pub last_transport: String,
    pub last_battery_pct: u8,
    pub last_seen_unix_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AxisSnapshot {
    pub label: String,
    pub is_trigger: bool,
    pub current: f32,
    pub min_val: f32,
    pub max_val: f32,
    pub resting_drift_pct: f32,
    pub resting_jitter_pct: f32,
    pub full_range_hit: bool,
    pub grade: DiagnosticGrade,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StickRadarSnapshot {
    pub name: String,
    pub raw_x: f32,
    pub raw_y: f32,
    pub shaped_x: f32,
    pub shaped_y: f32,
    pub sectors_filled: u8,
    pub avg_circularity_err_pct: Option<f32>,
    pub bins_36: Vec<f32>,
    pub trace_points: Vec<[f32; 2]>,
    pub grade: DiagnosticGrade,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonDiagnosticSnapshot {
    pub button: PhysicalButton,
    pub label: String,
    pub pressed: bool,
    pub press_count: u64,
    pub chatter_count: u32,
    pub min_hold_ms: f32,
    pub fastest_gap_ms: f32,
    pub grade: DiagnosticGrade,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PollingJitterSnapshot {
    pub samples: usize,
    pub avg_hz: f32,
    pub peak_hz: f32,
    pub mean_host_ms: f32,
    pub host_jitter_ms: f32,
    pub sensor_clock_mean_ms: f32,
    pub radio_transport_jitter_ms: f32,
    pub lag_spikes: u32,
}

/// Immutable per-controller UI snapshot for lock-free 60 FPS rendering.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlotSnapshot {
    pub slot_index: usize,
    pub id_key: String,
    pub display_name: String,
    pub model_name: String,
    pub pid: u16,
    pub is_bluetooth: bool,
    pub mac_address: String,
    pub board_revision: String,
    pub firmware_str: String,
    pub battery_pct: u8,
    pub battery_state: String,
    pub transport_hint: String,
    pub calibrating_remaining_sec: f32,
    pub calibrated_once: bool,
    pub recommended_deadzone_pct: u8,
    pub axes: Vec<AxisSnapshot>,
    pub left_radar: StickRadarSnapshot,
    pub right_radar: StickRadarSnapshot,
    pub drift_oscilloscope_5s: Vec<[f32; 4]>,
    pub buttons: Vec<ButtonDiagnosticSnapshot>,
    pub gyro_rad_s: [f32; 3],
    pub accel_m_s2: [f32; 3],
    pub roll_deg: f32,
    pub pitch_deg: f32,
    pub rest_gyro_drift_dps: f32,
    pub gyro_grade: DiagnosticGrade,
    pub touch_points: Vec<(u8, f32, f32)>,
    pub polling: PollingJitterSnapshot,
    pub host_intervals_ms: Vec<f32>,
    pub virtual_pad_active: bool,
    pub virtual_target_label: String,
    pub active_profile_idx: usize,
    pub active_profile_name: String,
    pub gyro_ratchet_engaged: bool,
    pub game_rumble_motors: [u8; 2],
    pub stick_calibration_stage: CalibrationStage,
    pub status_message: String,
}

/// Top-level immutable UI snapshot stored inside `ArcSwap<EngineUiSnapshot>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineUiSnapshot {
    pub active_slot: usize,
    pub connected_slots: Vec<SlotSnapshot>,
    pub profiles: Vec<ControllerProfile>,
    pub known_controllers: Vec<KnownControllerRecord>,
    pub driver_health: DriverHealthReport,
    pub chatter_config: ChatterConfig,
    pub foreground_exe: String,
    pub dsx_udp_override_active: bool,
}

impl Default for EngineUiSnapshot {
    fn default() -> Self {
        Self {
            active_slot: 0,
            connected_slots: Vec::new(),
            profiles: Vec::new(),
            known_controllers: Vec::new(),
            driver_health: DriverHealthReport {
                vigembus_ready: false,
                vigembus_device_path: None,
                hidhide_installed: false,
                hidhide_status: "Initializing...".to_string(),
                usb_endpoints_seen: 0,
                bt_endpoints_seen: 0,
                candidates: Vec::new(),
            },
            chatter_config: ChatterConfig::default(),
            foreground_exe: String::new(),
            dsx_udp_override_active: false,
        }
    }
}

/// Non-blocking commands sent from UI, CLI, DSX UDP Server, or Foreground Game Watcher.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    SelectActiveSlot(usize),
    ForceReprobeTransports,
    StartHandsOffCalibration { slot: usize },
    ResetDiagnostics { slot: usize },
    ApplyRecommendedDeadzoneToProfile { slot: usize },
    PulseWirelessHaptics { slot: usize, duration_ms: u64 },
    SetVirtualPadActive { slot: usize, active: bool },
    SelectProfile { slot: usize, profile_idx: usize },
    UpdateProfile { profile_idx: usize, profile: ControllerProfile },
    CreateProfile { name: String },
    DeleteProfile { profile_idx: usize },
    RenameKnownController { id_key: String, nickname: String },
    SetAdaptiveTriggers {
        slot: usize,
        l2: Option<TriggerEffect>,
        r2: Option<TriggerEffect>,
        intensity: Option<TriggerIntensity>,
    },
    SetLeds {
        slot: usize,
        rgb: Option<[u8; 3]>,
        player_leds: Option<u8>,
        mic_led: Option<MicLedMode>,
    },
    NotifyForegroundExecutable(String),
    StepHardwareStickCalibration { slot: usize, action: StickCalibCommand },
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickCalibCommand {
    StartUsbSession,
    BeginCenterSampling,
    RecordCenterSample,
    ApplyCenterToTempRam,
    BeginRangeSampling,
    ApplyRangeToTempRam,
    ArmFirstNvsConfirmation,
    CommitPermanentNvs { second_confirm_checked: bool },
    AbortSession,
}

// ---------------- INTERNAL PER-SLOT DIAGNOSTICS & COMPOSITOR STATE ----------------

#[derive(Debug, Clone)]
struct AxisTracker {
    label: &'static str,
    is_trigger: bool,
    target_rest: f64,
    current: f64,
    min_val: f64,
    max_val: f64,
    rest_mean: f64,
    rest_jitter: f64,
    calibrated: bool,
    calib_samples: Vec<f64>,
}

impl AxisTracker {
    fn new(label: &'static str, is_trigger: bool) -> Self {
        Self {
            label,
            is_trigger,
            target_rest: 0.0,
            current: 0.0,
            min_val: 0.0,
            max_val: 0.0,
            rest_mean: 0.0,
            rest_jitter: 0.0,
            calibrated: false,
            calib_samples: Vec::new(),
        }
    }

    fn drift_pct(&self) -> f64 {
        if !self.calibrated {
            return 0.0;
        }
        (self.rest_mean - self.target_rest).abs() * 100.0
    }

    fn full_range_hit(&self) -> bool {
        if self.is_trigger {
            self.max_val >= 0.96
        } else {
            self.min_val <= -0.94 && self.max_val >= 0.94
        }
    }

    fn grade(&self, warn_pct: f64, fail_pct: f64) -> DiagnosticGrade {
        let moved = (self.max_val - self.min_val).abs() > 0.08;
        if !self.calibrated && !moved {
            return DiagnosticGrade::Untested;
        }
        let d = self.drift_pct();
        if d > fail_pct {
            DiagnosticGrade::Fail
        } else if d > warn_pct {
            DiagnosticGrade::Warn
        } else if self.calibrated {
            DiagnosticGrade::Pass
        } else {
            DiagnosticGrade::Untested
        }
    }
}

#[derive(Debug, Clone)]
struct CircularityTracker {
    name: &'static str,
    bins: [f32; 36],
    trace: VecDeque<[f32; 2]>,
}

impl CircularityTracker {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            bins: [0.0; 36],
            trace: VecDeque::with_capacity(64),
        }
    }

    fn record(&mut self, x: f64, y: f64) {
        let xf = x as f32;
        let yf = y as f32;
        let push_pt = match self.trace.back() {
            Some(&[px, py]) => (xf - px).hypot(yf - py) > 0.035,
            None => true,
        };
        if push_pt {
            if self.trace.len() >= 64 {
                self.trace.pop_front();
            }
            self.trace.push_back([xf, yf]);
        }

        let r = x.hypot(y);
        if r >= 0.70 {
            let deg = (y.atan2(x).to_degrees() + 360.0) % 360.0;
            let idx = ((deg / 10.0).floor() as usize) % 36;
            if (r as f32) > self.bins[idx] {
                self.bins[idx] = r as f32;
            }
        }
    }

    fn summary(&self) -> (u8, Option<f32>, DiagnosticGrade) {
        let filled: Vec<f32> = self.bins.iter().copied().filter(|&b| b > 0.0).collect();
        let count = filled.len() as u8;
        if filled.len() < 24 {
            return (count, None, DiagnosticGrade::Untested);
        }
        let err = (filled.iter().map(|&b| (b - 1.0).abs()).sum::<f32>() / (filled.len() as f32))
            * 100.0;
        let grade = if err > 18.0 {
            DiagnosticGrade::Fail
        } else if err > 13.5 {
            DiagnosticGrade::Warn
        } else {
            DiagnosticGrade::Pass
        };
        (count, Some(err), grade)
    }
}

struct ActiveSlot {
    slot_index: usize,
    id_key: String,
    device: Option<SonyGamepadDevice>,
    is_bluetooth: bool,
    pid: u16,
    model_name: String,
    display_name: String,
    mac_address: String,
    board_revision: String,
    firmware_str: String,
    battery_pct: u8,
    battery_state: String,
    transport_hint: String,
    profile_idx: usize,
    mapper: ProfileMapper,
    last_mapped: Option<MappedFrameOutput>,
    virtual_pad: Option<VigemVirtualTarget>,
    feedback_inbox: Arc<Mutex<Option<GameFeedbackEvent>>>,
    held_game_rumble: (u8, u8),
    pulse_rumble: (u8, u8),
    pulse_until: Option<Instant>,
    triggers_muted_by_chord: bool,
    gyro_muted_by_chord: bool,
    mic_led_override: MicLedMode,
    last_sent_common47: Option<[u8; 47]>,
    last_output_push: Instant,
    last_usb_upgrade_probe: Instant,
    calibrating_until_sec: Option<f64>,
    calibrated_once: bool,
    axes: [AxisTracker; 6],
    left_circ: CircularityTracker,
    right_circ: CircularityTracker,
    drift_osc: VecDeque<[f32; 4]>,
    last_osc_sec: f64,
    buttons: Vec<(PhysicalButton, ButtonBounceTracker)>,
    gyro_rad_s: [f32; 3],
    accel_m_s2: [f32; 3],
    roll_deg: f32,
    pitch_deg: f32,
    gyro_calib_samples_dps: Vec<f64>,
    rest_gyro_drift_dps: f32,
    gyro_motion_seen: bool,
    touch_points: Vec<(u8, f32, f32)>,
    host_intervals_ms: VecDeque<f32>,
    sensor_clock_samples: VecDeque<SensorClockSample>,
    last_packet_sec: Option<f64>,
    peak_hz: f32,
    calib_session: Option<StickCalibrationSession>,
    status_message: String,
}

impl ActiveSlot {
    #[allow(clippy::too_many_arguments)]
    fn new_synthetic_or_hw(
        slot_index: usize,
        id_key: String,
        device: Option<SonyGamepadDevice>,
        pid: u16,
        model_name: String,
        display_name: String,
        is_bluetooth: bool,
        mac_address: String,
        board_revision: String,
        firmware_str: String,
        profile_idx: usize,
    ) -> Self {
        let now = Instant::now();
        Self {
            slot_index,
            id_key,
            device,
            is_bluetooth,
            pid,
            model_name,
            display_name,
            mac_address,
            board_revision,
            firmware_str,
            battery_pct: 0,
            battery_state: "Untested".to_string(),
            transport_hint: String::new(),
            profile_idx,
            mapper: ProfileMapper::new(),
            last_mapped: None,
            virtual_pad: None,
            feedback_inbox: Arc::new(Mutex::new(None)),
            held_game_rumble: (0, 0),
            pulse_rumble: (0, 0),
            pulse_until: None,
            triggers_muted_by_chord: false,
            gyro_muted_by_chord: false,
            mic_led_override: MicLedMode::Off,
            last_sent_common47: None,
            last_output_push: now,
            last_usb_upgrade_probe: now,
            calibrating_until_sec: None,
            calibrated_once: false,
            axes: [
                AxisTracker::new("LX", false),
                AxisTracker::new("LY", false),
                AxisTracker::new("RX", false),
                AxisTracker::new("RY", false),
                AxisTracker::new("L2", true),
                AxisTracker::new("R2", true),
            ],
            left_circ: CircularityTracker::new("Left Stick"),
            right_circ: CircularityTracker::new("Right Stick"),
            drift_osc: VecDeque::with_capacity(100),
            last_osc_sec: 0.0,
            buttons: PhysicalButton::ALL
                .iter()
                .map(|&b| (b, ButtonBounceTracker::default()))
                .collect(),
            gyro_rad_s: [0.0; 3],
            accel_m_s2: [0.0, 9.81, 0.0],
            roll_deg: 0.0,
            pitch_deg: 0.0,
            gyro_calib_samples_dps: Vec::new(),
            rest_gyro_drift_dps: 0.0,
            gyro_motion_seen: false,
            touch_points: Vec::new(),
            host_intervals_ms: VecDeque::with_capacity(120),
            sensor_clock_samples: VecDeque::with_capacity(120),
            last_packet_sec: None,
            peak_hz: 0.0,
            calib_session: None,
            status_message: "Ready".to_string(),
        }
    }

    fn reset_diagnostics(&mut self) {
        self.calibrating_until_sec = None;
        self.calibrated_once = false;
        for ax in &mut self.axes {
            *ax = AxisTracker::new(ax.label, ax.is_trigger);
        }
        self.left_circ = CircularityTracker::new("Left Stick");
        self.right_circ = CircularityTracker::new("Right Stick");
        self.drift_osc.clear();
        for (_, bt) in &mut self.buttons {
            *bt = ButtonBounceTracker::default();
        }
        self.gyro_calib_samples_dps.clear();
        self.rest_gyro_drift_dps = 0.0;
        self.gyro_motion_seen = false;
        self.host_intervals_ms.clear();
        self.sensor_clock_samples.clear();
        self.last_packet_sec = None;
        self.peak_hz = 0.0;
        self.held_game_rumble = (0, 0);
        self.pulse_rumble = (0, 0);
        self.pulse_until = None;
    }

    fn recommended_deadzone_pct(&self) -> u8 {
        if !self.calibrated_once {
            return 5;
        }
        let worst = self.axes[0..4]
            .iter()
            .map(|a| (a.drift_pct() / 100.0) + a.rest_jitter)
            .fold(0.0f64, f64::max);
        (((worst + 0.02) * 100.0).ceil() as u8).clamp(3, 30)
    }

    fn ingest_unified_frame(
        &mut self,
        input: &UnifiedPadInput,
        clock_sample: Option<SensorClockSample>,
        profiles: &[ControllerProfile],
        chatter_cfg: &ChatterConfig,
        send_input: &mut Win32SendInput,
    ) {
        let now_sec = input.host_time_sec;

        if let Some(prev_sec) = self.last_packet_sec {
            let dt_ms = ((now_sec - prev_sec) * 1000.0) as f32;
            if (0.35..=50.0).contains(&dt_ms) {
                if self.host_intervals_ms.len() >= 120 {
                    self.host_intervals_ms.pop_front();
                }
                self.host_intervals_ms.push_back(dt_ms);
                let inst_hz = (1000.0 / dt_ms).min(2000.0);
                if inst_hz > self.peak_hz {
                    self.peak_hz = inst_hz;
                }
            }
        }
        self.last_packet_sec = Some(now_sec);

        if let Some(cs) = clock_sample {
            if self.sensor_clock_samples.len() >= 120 {
                self.sensor_clock_samples.pop_front();
            }
            self.sensor_clock_samples.push_back(cs);
        }

        let raw_vals = [input.lx, input.ly, input.rx, input.ry, input.l2, input.r2];
        let is_calibrating = match self.calibrating_until_sec {
            Some(end_sec) if now_sec < end_sec => true,
            Some(_) => {
                self.finish_hands_off_calibration();
                false
            }
            None => false,
        };

        for (ax, &v) in self.axes.iter_mut().zip(raw_vals.iter()) {
            ax.current = v;
            ax.min_val = ax.min_val.min(v);
            ax.max_val = ax.max_val.max(v);
            if is_calibrating {
                ax.calib_samples.push(v);
            }
        }

        self.left_circ.record(input.lx, input.ly);
        self.right_circ.record(input.rx, input.ry);

        if (now_sec - self.last_osc_sec) >= 0.05 {
            self.last_osc_sec = now_sec;
            if self.drift_osc.len() >= 100 {
                self.drift_osc.pop_front();
            }
            self.drift_osc.push_back([
                input.lx as f32,
                input.ly as f32,
                input.rx as f32,
                input.ry as f32,
            ]);
        }

        self.gyro_rad_s = [
            input.gyro_rad_s[0] as f32,
            input.gyro_rad_s[1] as f32,
            input.gyro_rad_s[2] as f32,
        ];
        self.accel_m_s2 = [
            input.accel_m_s2[0] as f32,
            input.accel_m_s2[1] as f32,
            input.accel_m_s2[2] as f32,
        ];
        self.roll_deg = input.roll_deg as f32;
        self.pitch_deg = input.pitch_deg as f32;

        let mag_dps = (input.gyro_rad_s[0].powi(2)
            + input.gyro_rad_s[1].powi(2)
            + input.gyro_rad_s[2].powi(2))
        .sqrt()
        .to_degrees();
        if is_calibrating {
            self.gyro_calib_samples_dps.push(mag_dps);
        } else if mag_dps > 30.0 {
            self.gyro_motion_seen = true;
        }

        self.touch_points.clear();
        for tf in &input.touch {
            if tf.active {
                self.touch_points.push((tf.tracking_id, tf.norm_x, tf.norm_y));
            }
        }

        let l_deflected = input.lx.hypot(input.ly) > 0.70;
        let r_deflected = input.rx.hypot(input.ry) > 0.70;
        for (btn, tracker) in &mut self.buttons {
            let deflected_stick = (*btn == PhysicalButton::L3 && l_deflected)
                || (*btn == PhysicalButton::R3 && r_deflected);
            tracker.update(input.is_pressed(*btn), now_sec, deflected_stick, chatter_cfg);
        }

        if profiles.is_empty() {
            return;
        }
        let prof_idx = self.profile_idx.min(profiles.len() - 1);
        let mut active_prof = profiles[prof_idx].clone();
        if self.gyro_muted_by_chord {
            active_prof.gyro.mode = crate::profiles::GyroMode::Off;
        }

        let mapped = self.mapper.process_frame(input, &active_prof);

        for ev in &mapped.chord_events {
            match ev {
                EngineChordEvent::NextProfile => {
                    self.profile_idx = (self.profile_idx + 1) % profiles.len();
                    self.status_message =
                        format!("Chord -> Profile '{}'", profiles[self.profile_idx].name);
                }
                EngineChordEvent::PreviousProfile => {
                    self.profile_idx = (self.profile_idx + profiles.len() - 1) % profiles.len();
                    self.status_message =
                        format!("Chord -> Profile '{}'", profiles[self.profile_idx].name);
                }
                EngineChordEvent::ToggleAdaptiveTriggers => {
                    self.triggers_muted_by_chord = !self.triggers_muted_by_chord;
                    self.status_message = if self.triggers_muted_by_chord {
                        "Chord -> Adaptive Triggers Muted".to_string()
                    } else {
                        "Chord -> Adaptive Triggers Active".to_string()
                    };
                }
                EngineChordEvent::ToggleGyroAim => {
                    self.gyro_muted_by_chord = !self.gyro_muted_by_chord;
                    self.status_message = if self.gyro_muted_by_chord {
                        "Chord -> Gyro Muted".to_string()
                    } else {
                        "Chord -> Gyro Active".to_string()
                    };
                }
                EngineChordEvent::ToggleWindowsDefaultMicMute => {
                    self.status_message = "B16 -> Toggled Windows Mic Mute".to_string();
                }
            }
        }

        if let Some(vpad) = &self.virtual_pad {
            let _ = match vpad.kind {
                VigemTargetKind::Xbox360Wired => vpad.submit_x360(&mapped.x360_report),
                VigemTargetKind::DualShock4Wired => vpad.submit_ds4_ex(&mapped.ds4_ex_report),
            };
        }

        if self.virtual_pad.is_some() {
            if mapped.mouse_dx != 0.0 || mapped.mouse_dy != 0.0 {
                send_input.move_relative_float(mapped.mouse_dx, mapped.mouse_dy);
            }
            if mapped.mouse_scroll_delta != 0 {
                send_input.scroll_vertical(mapped.mouse_scroll_delta);
            }
            send_input.set_mouse_button(MouseButton::Left, mapped.mouse_left_down);
            send_input.set_mouse_button(MouseButton::Right, mapped.mouse_right_down);
            send_input.set_mouse_button(MouseButton::Middle, mapped.mouse_middle_down);
            send_input.sync_active_keys(&mapped.desired_held_keys);
            for tap in &mapped.tapped_keys {
                send_input.tap_key(*tap);
            }
        }

        self.flush_physical_outputs(&active_prof, &mapped);
        self.last_mapped = Some(mapped);
    }

    fn finish_hands_off_calibration(&mut self) {
        self.calibrating_until_sec = None;
        self.calibrated_once = true;
        for ax in &mut self.axes {
            if !ax.calib_samples.is_empty() {
                let sum: f64 = ax.calib_samples.iter().sum();
                ax.rest_mean = sum / (ax.calib_samples.len() as f64);
                let min_s = ax
                    .calib_samples
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min);
                let max_s = ax
                    .calib_samples
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max);
                ax.rest_jitter = (max_s - min_s).max(0.0);
                ax.calibrated = true;
                ax.calib_samples.clear();
            }
        }
        if !self.gyro_calib_samples_dps.is_empty() {
            let sum: f64 = self.gyro_calib_samples_dps.iter().sum();
            self.rest_gyro_drift_dps = (sum / (self.gyro_calib_samples_dps.len() as f64)) as f32;
            self.gyro_calib_samples_dps.clear();
        }
        self.status_message = format!(
            "Calibration complete (Rec DZ: {}%)",
            self.recommended_deadzone_pct()
        );
    }

    fn flush_physical_outputs(&mut self, prof: &ControllerProfile, mapped: &MappedFrameOutput) {
        if let Ok(mut inbox) = self.feedback_inbox.lock() {
            if let Some(ev) = inbox.take() {
                let l = ((ev.large_motor as f64) * prof.rumble_boost)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let r = ((ev.small_motor as f64) * prof.rumble_boost)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                self.held_game_rumble = (l, r);
            }
        }

        let now = Instant::now();
        if let Some(until) = self.pulse_until {
            if now >= until {
                self.pulse_until = None;
                self.pulse_rumble = (0, 0);
            }
        }

        let game_l = self.held_game_rumble.0.max(self.pulse_rumble.0);
        let game_r = self.held_game_rumble.1.max(self.pulse_rumble.1);

        let rgb = match prof.lightbar_mode {
            LightbarMode::ManualRgb => prof.lightbar_rgb,
            LightbarMode::ProfileBlue => [0, 80, 255],
            LightbarMode::Off => [0, 0, 0],
            LightbarMode::BatteryGradient => {
                if self.battery_pct >= 65 {
                    [0, 220, 60]
                } else if self.battery_pct >= 30 {
                    [245, 165, 0]
                } else {
                    [235, 30, 30]
                }
            }
            LightbarMode::RainbowCycle => {
                let hue = ((mapped.x360_report.left_trigger as f32) * 0.001
                    + (now.elapsed().as_secs_f32() * 0.25))
                    .fract();
                hsv_to_rgb(hue.abs(), 1.0, 1.0)
            }
        };

        let Some(dev) = self.device.as_mut() else {
            return;
        };

        if dev.candidate.model.is_dualsense_family() {
            let (l2_bytes, r2_bytes) = if self.triggers_muted_by_chord {
                (TRIGGER_OFF_BYTES, TRIGGER_OFF_BYTES)
            } else if prof.mirror_rumble_to_triggers && (game_l > 12 || game_r > 12) {
                (
                    rumble_to_trigger_effect(game_l, 2).encode(prof.trigger_intensity),
                    rumble_to_trigger_effect(game_r, 2).encode(prof.trigger_intensity),
                )
            } else {
                (
                    prof.l2_effect.encode(prof.trigger_intensity),
                    prof.r2_effect.encode(prof.trigger_intensity),
                )
            };

            let state = DualSenseOutputState {
                game_rumble_left: game_l,
                game_rumble_right: game_r,
                haptic_rumble_left: mapped.trigger_haptic_motors.0,
                haptic_rumble_right: mapped.trigger_haptic_motors.1,
                l2_bytes,
                r2_bytes,
                rgb,
                player_leds_count: prof.player_leds,
                player_led_brightness: LedBrightness::High,
                mic_led: self.mic_led_override,
                compat_vibration2: true,
            };

            let common47 = state.build_common_47();
            let dirty = self.last_sent_common47 != Some(common47)
                || now.duration_since(self.last_output_push) >= Duration::from_millis(250);
            if dirty && dev.write_dualsense_output(&state).is_ok() {
                self.last_sent_common47 = Some(common47);
                self.last_output_push = now;
            }
        } else if now.duration_since(self.last_output_push) >= Duration::from_millis(32) {
            let ds4_out = Ds4OutputState {
                rumble_left_heavy: game_l.max(mapped.trigger_haptic_motors.0),
                rumble_right_light: game_r.max(mapped.trigger_haptic_motors.1),
                rgb,
                flash_on: 0,
                flash_off: 0,
            };
            if dev.write_ds4_output(&ds4_out).is_ok() {
                self.last_output_push = now;
            }
        }
    }

    fn build_snapshot(&self, profiles: &[ControllerProfile], now_sec: f64) -> SlotSnapshot {
        let calib_rem = self
            .calibrating_until_sec
            .map(|end| ((end - now_sec).max(0.0)) as f32)
            .unwrap_or(0.0);

        let (ls_sec, ls_err, ls_grade) = self.left_circ.summary();
        let (rs_sec, rs_err, rs_grade) = self.right_circ.summary();
        let (shaped_ls, shaped_rs, gyro_engaged) = match &self.last_mapped {
            Some(m) => (
                (m.shaped_ls.0 as f32, m.shaped_ls.1 as f32),
                (m.shaped_rs.0 as f32, m.shaped_rs.1 as f32),
                m.gyro_ratchet_engaged,
            ),
            None => ((0.0, 0.0), (0.0, 0.0), false),
        };

        let gyro_grade = if !self.calibrated_once && !self.gyro_motion_seen {
            DiagnosticGrade::Untested
        } else if self.rest_gyro_drift_dps > 4.0 {
            DiagnosticGrade::Fail
        } else if self.rest_gyro_drift_dps > 1.5 {
            DiagnosticGrade::Warn
        } else {
            DiagnosticGrade::Pass
        };

        let polling = compute_polling_summary(
            &self.host_intervals_ms,
            &self.sensor_clock_samples,
            self.peak_hz,
        );

        let prof_name = profiles
            .get(self.profile_idx)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Default".to_string());

        let v_label = match &self.virtual_pad {
            Some(vp) => match vp.kind {
                VigemTargetKind::Xbox360Wired => "Virtual Xbox 360".to_string(),
                VigemTargetKind::DualShock4Wired => "Virtual DualShock 4".to_string(),
            },
            None => "Stopped".to_string(),
        };

        SlotSnapshot {
            slot_index: self.slot_index,
            id_key: self.id_key.clone(),
            display_name: self.display_name.clone(),
            model_name: self.model_name.clone(),
            pid: self.pid,
            is_bluetooth: self.is_bluetooth,
            mac_address: self.mac_address.clone(),
            board_revision: self.board_revision.clone(),
            firmware_str: self.firmware_str.clone(),
            battery_pct: self.battery_pct,
            battery_state: self.battery_state.clone(),
            transport_hint: self.transport_hint.clone(),
            calibrating_remaining_sec: calib_rem,
            calibrated_once: self.calibrated_once,
            recommended_deadzone_pct: self.recommended_deadzone_pct(),
            axes: self
                .axes
                .iter()
                .map(|a| AxisSnapshot {
                    label: a.label.to_string(),
                    is_trigger: a.is_trigger,
                    current: a.current as f32,
                    min_val: a.min_val as f32,
                    max_val: a.max_val as f32,
                    resting_drift_pct: a.drift_pct() as f32,
                    resting_jitter_pct: (a.rest_jitter * 100.0) as f32,
                    full_range_hit: a.full_range_hit(),
                    grade: a.grade(5.0, 10.0),
                })
                .collect(),
            left_radar: StickRadarSnapshot {
                name: self.left_circ.name.to_string(),
                raw_x: self.axes[0].current as f32,
                raw_y: self.axes[1].current as f32,
                shaped_x: shaped_ls.0,
                shaped_y: shaped_ls.1,
                sectors_filled: ls_sec,
                avg_circularity_err_pct: ls_err,
                bins_36: self.left_circ.bins.to_vec(),
                trace_points: self.left_circ.trace.iter().copied().collect(),
                grade: ls_grade,
            },
            right_radar: StickRadarSnapshot {
                name: self.right_circ.name.to_string(),
                raw_x: self.axes[2].current as f32,
                raw_y: self.axes[3].current as f32,
                shaped_x: shaped_rs.0,
                shaped_y: shaped_rs.1,
                sectors_filled: rs_sec,
                avg_circularity_err_pct: rs_err,
                bins_36: self.right_circ.bins.to_vec(),
                trace_points: self.right_circ.trace.iter().copied().collect(),
                grade: rs_grade,
            },
            drift_oscilloscope_5s: self.drift_osc.iter().copied().collect(),
            buttons: self
                .buttons
                .iter()
                .map(|(btn, tr)| {
                    let grade = if tr.chatter_count >= 2 || tr.stuck_at_idle {
                        DiagnosticGrade::Fail
                    } else if tr.chatter_count == 1 {
                        DiagnosticGrade::Warn
                    } else if tr.press_count > 0 {
                        DiagnosticGrade::Pass
                    } else {
                        DiagnosticGrade::Untested
                    };
                    ButtonDiagnosticSnapshot {
                        button: *btn,
                        label: btn.id_str().to_string(),
                        pressed: tr.pressed,
                        press_count: tr.press_count,
                        chatter_count: tr.chatter_count,
                        min_hold_ms: tr.min_hold_ms as f32,
                        fastest_gap_ms: tr.fastest_gap_ms as f32,
                        grade,
                    }
                })
                .collect(),
            gyro_rad_s: self.gyro_rad_s,
            accel_m_s2: self.accel_m_s2,
            roll_deg: self.roll_deg,
            pitch_deg: self.pitch_deg,
            rest_gyro_drift_dps: self.rest_gyro_drift_dps,
            gyro_grade,
            touch_points: self.touch_points.clone(),
            polling,
            host_intervals_ms: self.host_intervals_ms.iter().copied().collect(),
            virtual_pad_active: self.virtual_pad.is_some(),
            virtual_target_label: v_label,
            active_profile_idx: self.profile_idx,
            active_profile_name: prof_name,
            gyro_ratchet_engaged: gyro_engaged,
            game_rumble_motors: [self.held_game_rumble.0, self.held_game_rumble.1],
            stick_calibration_stage: self
                .calib_session
                .as_ref()
                .map(|s| s.stage)
                .unwrap_or(CalibrationStage::Idle),
            status_message: self.status_message.clone(),
        }
    }
}

/// Public Lock-Free Multi-Controller Engine Handle owned by `auraforge-app` or `auraforge-cli`.
pub struct EngineSupervisor {
    snapshot: Arc<ArcSwap<EngineUiSnapshot>>,
    cmd_tx: mpsc::Sender<EngineCommand>,
    rescan_requested: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl EngineSupervisor {
    pub fn start_default() -> Self {
        Self::start_with_appdata_dir(get_appdata_auraforge_dir())
    }

    pub fn start_with_appdata_dir(appdata_dir: PathBuf) -> Self {
        let profiles = load_or_migrate_profiles(&appdata_dir);
        let known_map = load_known_controllers(&appdata_dir);

        // FIX #9: Create ONE single-owner HidHideController for the engine's lifetime and move it
        // into the worker thread so periodic health checks never trigger crash-recovery uncloaking.
        let hidhide = HidHideController::new(appdata_dir.join("hidhide_state.json"));
        let health = build_driver_health(&hidhide, None);

        let initial = EngineUiSnapshot {
            profiles: profiles.clone(),
            known_controllers: known_map.values().cloned().collect(),
            driver_health: health.clone(),
            ..EngineUiSnapshot::default()
        };

        let snapshot = Arc::new(ArcSwap::from_pointee(initial));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let rescan_requested = Arc::new(AtomicBool::new(true));
        let running = Arc::new(AtomicBool::new(true));

        let snap_clone = Arc::clone(&snapshot);
        let rescan_clone = Arc::clone(&rescan_requested);
        let run_clone = Arc::clone(&running);

        let worker = thread::spawn(move || {
            run_supervisor_worker(
                appdata_dir,
                profiles,
                known_map,
                hidhide,
                health,
                cmd_rx,
                snap_clone,
                rescan_clone,
                run_clone,
            );
        });

        Self {
            snapshot,
            cmd_tx,
            rescan_requested,
            running,
            worker: Some(worker),
        }
    }

    /// Zero-lock snapshot read safe to call at 60+ FPS on the UI thread.
    pub fn snapshot(&self) -> Arc<EngineUiSnapshot> {
        self.snapshot.load_full()
    }

    /// Sends a non-blocking command to the background engine thread.
    pub fn send_command(&self, cmd: EngineCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// Invoked by Win32 `WM_DEVICECHANGE` (or UI Re-Probe button) to trigger immediate USB/BT discovery.
    pub fn notify_device_change(&self) {
        self.rescan_requested.store(true, Ordering::SeqCst);
    }

    pub fn shutdown(&mut self) {
        if self.running.swap(false, Ordering::SeqCst) {
            let _ = self.cmd_tx.send(EngineCommand::Shutdown);
            if let Some(jh) = self.worker.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for EngineSupervisor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---------------- BACKGROUND WORKER LOOP ----------------

fn build_driver_health(hidhide: &HidHideController, api_opt: Option<&HidApi>) -> DriverHealthReport {
    let vigembus_device_path = find_vigembus_device_path();
    let vigembus_ready = vigembus_device_path.is_some();
    let hidhide_installed = hidhide.is_installed();
    let hidhide_status = hidhide.last_status.clone();

    let (usb_endpoints_seen, bt_endpoints_seen, candidates) = match api_opt {
        Some(api) => {
            let scan = enumerate_sony_gamepads(api, None, &BTreeSet::new());
            (scan.usb_endpoints_seen, scan.bt_endpoints_seen, scan.candidates)
        }
        None => (0, 0, Vec::new()),
    };

    DriverHealthReport {
        vigembus_ready,
        vigembus_device_path,
        hidhide_installed,
        hidhide_status,
        usb_endpoints_seen,
        bt_endpoints_seen,
        candidates,
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_ui_snapshot(
    snapshot_swap: &ArcSwap<EngineUiSnapshot>,
    active_slot_idx: usize,
    slots: &[ActiveSlot],
    profiles: &[ControllerProfile],
    known_map: &BTreeMap<String, KnownControllerRecord>,
    driver_health: &DriverHealthReport,
    chatter_cfg: ChatterConfig,
    foreground_exe: &str,
    now_sec: f64,
) {
    let clamped_active = if slots.is_empty() {
        0
    } else {
        active_slot_idx.min(slots.len() - 1)
    };
    let snap = EngineUiSnapshot {
        active_slot: clamped_active,
        connected_slots: slots
            .iter()
            .map(|s| s.build_snapshot(profiles, now_sec))
            .collect(),
        profiles: profiles.to_vec(),
        known_controllers: known_map.values().cloned().collect(),
        driver_health: driver_health.clone(),
        chatter_config: chatter_cfg,
        foreground_exe: foreground_exe.to_string(),
        dsx_udp_override_active: false,
    };
    snapshot_swap.store(Arc::new(snap));
}

#[allow(clippy::too_many_arguments)]
fn run_supervisor_worker(
    appdata_dir: PathBuf,
    mut profiles: Vec<ControllerProfile>,
    mut known_map: BTreeMap<String, KnownControllerRecord>,
    mut hidhide: HidHideController,
    mut driver_health: DriverHealthReport,
    cmd_rx: mpsc::Receiver<EngineCommand>,
    snapshot_swap: Arc<ArcSwap<EngineUiSnapshot>>,
    rescan_requested: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
) {
    let start_clock = Instant::now();
    let mut active_slot_idx: usize = 0;
    let mut slots: Vec<ActiveSlot> = Vec::new();
    let mut vigem_bus = VigemBusConnection::connect().ok();
    let mut send_input = Win32SendInput::new();
    let chatter_cfg = ChatterConfig::default();
    let mut foreground_exe = String::new();

    let mut last_scan = Instant::now() - Duration::from_secs(10);
    let mut last_ui_publish = Instant::now() - Duration::from_secs(1);

    while running.load(Ordering::Relaxed) {
        let now = Instant::now();
        let now_sec = start_clock.elapsed().as_secs_f64();

        let first_cmd = if slots.is_empty() && !rescan_requested.load(Ordering::Relaxed) {
            cmd_rx.recv_timeout(Duration::from_millis(120)).ok()
        } else {
            cmd_rx.try_recv().ok()
        };

        let mut cmds = Vec::new();
        if let Some(c) = first_cmd {
            cmds.push(c);
        }
        while let Ok(c) = cmd_rx.try_recv() {
            cmds.push(c);
        }

        let mut commands_processed = false;
        for cmd in cmds {
            commands_processed = true;
            match cmd {
                EngineCommand::Shutdown => {
                    running.store(false, Ordering::SeqCst);
                    break;
                }
                EngineCommand::SelectActiveSlot(idx) => {
                    active_slot_idx = idx;
                }
                EngineCommand::ForceReprobeTransports => {
                    rescan_requested.store(true, Ordering::SeqCst);
                }
                EngineCommand::StartHandsOffCalibration { slot } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        for ax in &mut s.axes {
                            ax.calib_samples.clear();
                        }
                        s.gyro_calib_samples_dps.clear();
                        s.calibrating_until_sec = Some(now_sec + 3.0);
                        s.status_message = "Calibrating hands-off (3.0s)...".to_string();
                    }
                }
                EngineCommand::ResetDiagnostics { slot } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        s.reset_diagnostics();
                        send_input.release_all();
                        s.status_message = "Session diagnostics reset".to_string();
                    }
                }
                EngineCommand::ApplyRecommendedDeadzoneToProfile { slot } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        let rec = (s.recommended_deadzone_pct() as f64) / 100.0;
                        // FIX #8: Clone `p.name` and end mutable borrow of `profiles` before calling `save_v3_profiles`.
                        let updated_name = if let Some(p) = profiles.get_mut(s.profile_idx) {
                            p.left_stick.deadzone = rec;
                            p.right_stick.deadzone = rec;
                            Some(p.name.clone())
                        } else {
                            None
                        };
                        if let Some(pname) = updated_name {
                            let _ = save_v3_profiles(&appdata_dir, &profiles);
                            s.status_message =
                                format!("Applied {:.0}% deadzone to '{}'", rec * 100.0, pname);
                        }
                    }
                }
                EngineCommand::PulseWirelessHaptics { slot, duration_ms } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        s.pulse_rumble = (235, 255);
                        s.pulse_until =
                            Some(now + Duration::from_millis(duration_ms.clamp(80, 3000)));
                        s.status_message = "Actuator haptic pulse active".to_string();
                    }
                }
                EngineCommand::SetVirtualPadActive { slot, active } => {
                    if vigem_bus.is_none() && active {
                        vigem_bus = VigemBusConnection::connect().ok();
                    }
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        if !active {
                            if let Some(mut vp) = s.virtual_pad.take() {
                                vp.unplug();
                            }
                            let _ = hidhide.uncloak_owned();
                            send_input.release_all();
                            s.held_game_rumble = (0, 0);
                            s.status_message = "Virtual controller stopped".to_string();
                        } else if let Some(bus) = &vigem_bus {
                            if let Some(mut vp) = s.virtual_pad.take() {
                                vp.unplug();
                            }
                            let prof = profiles.get(s.profile_idx).cloned().unwrap_or_default();
                            if prof.auto_cloak_hidhide {
                                if let Some(dev) = &s.device {
                                    let _ = hidhide.cloak_hid_path(&dev.candidate.device_path);
                                }
                            }
                            let inbox = Arc::clone(&s.feedback_inbox);
                            match bus.plugin_target(
                                prof.output_target,
                                Some(move |ev: GameFeedbackEvent| {
                                    if let Ok(mut slot_box) = inbox.lock() {
                                        *slot_box = Some(ev);
                                    }
                                }),
                            ) {
                                Ok(vp) => {
                                    s.virtual_pad = Some(vp);
                                    s.status_message = format!("Running '{}'", prof.name);
                                }
                                Err(e) => {
                                    s.status_message = format!("ViGEm error: {e}");
                                }
                            }
                        } else {
                            s.status_message =
                                "ViGEmBus not installed (install from Settings)".to_string();
                        }
                    }
                }
                EngineCommand::SelectProfile { slot, profile_idx } => {
                    if profile_idx < profiles.len() {
                        if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                            s.profile_idx = profile_idx;
                            s.status_message =
                                format!("Selected '{}'", profiles[profile_idx].name);
                        }
                    }
                }
                EngineCommand::UpdateProfile {
                    profile_idx,
                    profile,
                } => {
                    if let Some(dst) = profiles.get_mut(profile_idx) {
                        *dst = profile;
                        let _ = save_v3_profiles(&appdata_dir, &profiles);
                    }
                }
                EngineCommand::CreateProfile { name } => {
                    let mut p = ControllerProfile::default();
                    if !name.trim().is_empty() {
                        p.name = name.trim().to_string();
                    }
                    profiles.push(p);
                    let _ = save_v3_profiles(&appdata_dir, &profiles);
                }
                EngineCommand::DeleteProfile { profile_idx } => {
                    if profiles.len() > 1 && profile_idx < profiles.len() {
                        profiles.remove(profile_idx);
                        for s in &mut slots {
                            if s.profile_idx >= profiles.len() {
                                s.profile_idx = profiles.len() - 1;
                            }
                        }
                        let _ = save_v3_profiles(&appdata_dir, &profiles);
                    }
                }
                EngineCommand::RenameKnownController { id_key, nickname } => {
                    let mut changed = false;
                    if let Some(rec) = known_map.get_mut(&id_key) {
                        rec.nickname = nickname.trim().to_string();
                        changed = true;
                    }
                    if changed {
                        save_known_controllers(&appdata_dir, &known_map);
                    }
                    for s in &mut slots {
                        if s.id_key == id_key && !nickname.trim().is_empty() {
                            s.display_name = nickname.trim().to_string();
                        }
                    }
                }
                EngineCommand::SetAdaptiveTriggers {
                    slot,
                    l2,
                    r2,
                    intensity,
                } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        if let Some(p) = profiles.get_mut(s.profile_idx) {
                            if let Some(l) = l2 {
                                p.l2_effect = l;
                            }
                            if let Some(r) = r2 {
                                p.r2_effect = r;
                            }
                            if let Some(iv) = intensity {
                                p.trigger_intensity = iv;
                            }
                            s.triggers_muted_by_chord = false;
                        }
                    }
                }
                EngineCommand::SetLeds {
                    slot,
                    rgb,
                    player_leds,
                    mic_led,
                } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        if let Some(ml) = mic_led {
                            s.mic_led_override = ml;
                        }
                        if let Some(p) = profiles.get_mut(s.profile_idx) {
                            if let Some(color) = rgb {
                                p.lightbar_mode = LightbarMode::ManualRgb;
                                p.lightbar_rgb = color;
                            }
                            if let Some(pl) = player_leds {
                                p.player_leds = pl.min(5);
                            }
                        }
                    }
                }
                EngineCommand::NotifyForegroundExecutable(exe_name) => {
                    foreground_exe = exe_name.clone();
                    if let Some(match_idx) =
                        profiles.iter().position(|p| p.matches_executable(&exe_name))
                    {
                        for s in &mut slots {
                            s.profile_idx = match_idx;
                            s.status_message = format!(
                                "Auto-switched to '{}' ({exe_name})",
                                profiles[match_idx].name
                            );
                        }
                    }
                }
                EngineCommand::StepHardwareStickCalibration { slot, action } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        handle_stick_calibration_step(s, action);
                    }
                }
            }
        }

        if !running.load(Ordering::Relaxed) {
            break;
        }

        // FIX #9: Publish snapshot immediately on command mutations (< 1 ms latency) before any SetupDi scan.
        if commands_processed {
            last_ui_publish = Instant::now();
            publish_ui_snapshot(
                &snapshot_swap,
                active_slot_idx,
                &slots,
                &profiles,
                &known_map,
                &driver_health,
                chatter_cfg,
                &foreground_exe,
                now_sec,
            );
        }

        let should_scan = rescan_requested.swap(false, Ordering::Relaxed)
            || now.duration_since(last_scan) >= Duration::from_millis(2500);

        if should_scan {
            last_scan = Instant::now();
            // FIX #9: Share ONE HidApi instance across health + slot discovery instead of double SetupDi scans.
            let api_opt = HidApi::new().ok();
            driver_health = build_driver_health(&hidhide, api_opt.as_ref());
            if let Some(api) = api_opt.as_ref() {
                discover_and_promote_slots(api, &mut slots, &mut known_map, &appdata_dir);
            }
        }

        let per_slot_timeout_ms = if slots.len() <= 1 { 8 } else { 2 };
        let mut disconnected_indices = Vec::new();

        for (vec_idx, slot) in slots.iter_mut().enumerate() {
            if slot.is_bluetooth
                && Instant::now().duration_since(slot.last_usb_upgrade_probe)
                    >= Duration::from_secs(2)
            {
                slot.last_usb_upgrade_probe = Instant::now();
                if let Ok(api) = HidApi::new() {
                    if has_active_usb_candidate(&api, Some(&slot.mac_address)) {
                        rescan_requested.store(true, Ordering::SeqCst);
                    }
                }
            }

            let read_res = match slot.device.as_mut() {
                Some(dev) => dev.read_next_frame(per_slot_timeout_ms),
                None => continue,
            };

            match read_res {
                Ok(GamepadReadOutcome::Timeout)
                | Ok(GamepadReadOutcome::WokeBluetoothExtendedMode) => {}
                Ok(GamepadReadOutcome::DualSense {
                    frame,
                    clock_jitter,
                    transport_hint,
                }) => {
                    slot.is_bluetooth = frame.is_bluetooth;
                    slot.battery_pct = frame.battery_pct;
                    slot.battery_state = format!("{:?}", frame.battery_state);
                    slot.transport_hint = transport_hint;
                    let sensor_dt_sec = clock_jitter.map(|c| c.sensor_dt_ms / 1000.0);
                    let unified = UnifiedPadInput::from_dualsense(&frame, now_sec, sensor_dt_sec);
                    slot.ingest_unified_frame(
                        &unified,
                        clock_jitter,
                        &profiles,
                        &chatter_cfg,
                        &mut send_input,
                    );
                }
                Ok(GamepadReadOutcome::DualShock4 { frame }) => {
                    slot.is_bluetooth = frame.is_bluetooth;
                    slot.battery_pct = frame.battery_pct;
                    slot.battery_state = format!("{:?}", frame.battery_state);
                    let unified = UnifiedPadInput::from_ds4(&frame, now_sec, None);
                    slot.ingest_unified_frame(
                        &unified,
                        None,
                        &profiles,
                        &chatter_cfg,
                        &mut send_input,
                    );
                }
                Err(_) => {
                    disconnected_indices.push(vec_idx);
                }
            }
        }

        for idx in disconnected_indices.into_iter().rev() {
            let mut removed = slots.remove(idx);
            if let Some(mut vp) = removed.virtual_pad.take() {
                vp.unplug();
            }
            send_input.release_all();
            rescan_requested.store(true, Ordering::SeqCst);
        }
        if slots.is_empty() {
            let _ = hidhide.uncloak_owned();
        }

        if Instant::now().duration_since(last_ui_publish) >= Duration::from_millis(16) {
            last_ui_publish = Instant::now();
            publish_ui_snapshot(
                &snapshot_swap,
                active_slot_idx,
                &slots,
                &profiles,
                &known_map,
                &driver_health,
                chatter_cfg,
                &foreground_exe,
                now_sec,
            );
        }
    }

    send_input.release_all();
    for mut s in slots {
        if let Some(mut vp) = s.virtual_pad.take() {
            vp.unplug();
        }
    }
    let _ = hidhide.uncloak_owned();
}

fn discover_and_promote_slots(
    api: &HidApi,
    slots: &mut Vec<ActiveSlot>,
    known_map: &mut BTreeMap<String, KnownControllerRecord>,
    appdata_dir: &Path,
) {
    for slot in slots.iter_mut() {
        if slot.is_bluetooth && has_active_usb_candidate(api, Some(&slot.mac_address)) {
            let empty = BTreeSet::new();
            if let Ok(new_dev) =
                SonyGamepadDevice::open_best_candidate(api, Some(&slot.mac_address), &empty)
            {
                if !new_dev.candidate.is_bluetooth {
                    slot.is_bluetooth = false;
                    slot.device = Some(new_dev);
                    slot.transport_hint.clear();
                    slot.status_message = "Hot-upgraded from Bluetooth to wired USB".to_string();
                }
            }
        }
    }

    if slots.len() >= MAX_CONTROLLER_SLOTS {
        return;
    }

    let mut claimed_lower: BTreeSet<String> = slots
        .iter()
        .filter_map(|s| {
            s.device
                .as_ref()
                .map(|d| d.candidate.device_path.to_ascii_lowercase())
        })
        .collect();

    let scan = enumerate_sony_gamepads(api, None, &claimed_lower);
    if scan.candidates.is_empty() {
        return;
    }

    while slots.len() < MAX_CONTROLLER_SLOTS {
        let Ok(dev) = SonyGamepadDevice::open_best_candidate(api, None, &claimed_lower) else {
            break;
        };

        let id_key = if dev.mac_address != "Unavailable" {
            dev.mac_address.clone()
        } else if !dev.candidate.serial_normalized.is_empty() {
            dev.candidate.serial_normalized.clone()
        } else {
            dev.candidate.device_path.to_ascii_uppercase()
        };

        claimed_lower.insert(dev.candidate.device_path.to_ascii_lowercase());
        if slots.iter().any(|existing| existing.id_key == id_key) {
            continue;
        }

        let board_rev = dev
            .firmware_info
            .as_ref()
            .map(|f| f.board_revision.clone())
            .unwrap_or_else(|| "N/A".to_string());
        let fw_str = dev
            .firmware_info
            .as_ref()
            .map(|f| format!("0x{:08X}", f.fw_version))
            .unwrap_or_else(|| "Hidden".to_string());
        let model_name = dev.candidate.model.display_name().to_string();
        let is_bt = dev.candidate.is_bluetooth;
        let pid = dev.candidate.pid;
        let dev_mac = dev.mac_address.clone();

        let unix_now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let nickname = known_map
            .get(&id_key)
            .map(|r| r.nickname.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| model_name.clone());

        known_map.insert(
            id_key.clone(),
            KnownControllerRecord {
                id_key: id_key.clone(),
                nickname: nickname.clone(),
                model_name: model_name.clone(),
                board_revision: board_rev.clone(),
                firmware_str: fw_str.clone(),
                preferred_usb_profile: known_map
                    .get(&id_key)
                    .and_then(|r| r.preferred_usb_profile.clone()),
                preferred_bt_profile: known_map
                    .get(&id_key)
                    .and_then(|r| r.preferred_bt_profile.clone()),
                last_transport: if is_bt {
                    "BT".to_string()
                } else {
                    "USB".to_string()
                },
                last_battery_pct: 0,
                last_seen_unix_sec: unix_now,
            },
        );
        save_known_controllers(appdata_dir, known_map);

        let next_idx = slots.len();
        slots.push(ActiveSlot::new_synthetic_or_hw(
            next_idx,
            id_key,
            Some(dev),
            pid,
            model_name,
            nickname,
            is_bt,
            dev_mac,
            board_rev,
            fw_str,
            0,
        ));
    }
}

fn handle_stick_calibration_step(slot: &mut ActiveSlot, cmd: StickCalibCommand) {
    match cmd {
        StickCalibCommand::StartUsbSession => {
            match StickCalibrationSession::new_usb_checked(slot.pid, slot.is_bluetooth) {
                Ok(sess) => {
                    slot.calib_session = Some(sess);
                    slot.status_message =
                        "Safe Sandbox Stick Calibration armed (Temporary RAM first)".to_string();
                }
                Err(e) => {
                    slot.status_message = format!("Calibration blocked: {e:?}");
                }
            }
        }
        StickCalibCommand::AbortSession => {
            if let Some(sess) = &mut slot.calib_session {
                sess.abort_or_disconnect();
                slot.status_message = if sess.needs_power_cycle {
                    "Aborted mid-sampling: unplug and reconnect USB cable to reset sticks"
                        .to_string()
                } else {
                    "Stick calibration closed".to_string()
                };
            }
        }
        other => {
            let max_drift = slot.axes[0..4]
                .iter()
                .map(|a| a.drift_pct())
                .fold(0.0f64, f64::max);
            let l_err = slot.left_circ.summary().1.unwrap_or(99.0) as f64;
            let r_err = slot.right_circ.summary().1.unwrap_or(99.0) as f64;

            let Some(sess) = slot.calib_session.as_mut() else {
                slot.status_message = "Start USB calibration session first".to_string();
                return;
            };

            let ops_res = match other {
                StickCalibCommand::BeginCenterSampling => sess.begin_center_sampling(),
                StickCalibCommand::RecordCenterSample => {
                    sess.record_center_sample().map(|op| vec![op])
                }
                StickCalibCommand::ApplyCenterToTempRam => sess.apply_center_to_temp_ram(),
                StickCalibCommand::BeginRangeSampling => sess.begin_range_sampling(),
                StickCalibCommand::ApplyRangeToTempRam => sess.apply_range_to_temp_ram(),
                StickCalibCommand::ArmFirstNvsConfirmation => {
                    let _ = sess.verify_ram_sandbox_metrics(max_drift, l_err, r_err);
                    sess.arm_first_nvs_confirmation().map(|()| Vec::new())
                }
                StickCalibCommand::CommitPermanentNvs {
                    second_confirm_checked,
                } => sess.build_permanent_nvs_commit(second_confirm_checked),
                StickCalibCommand::StartUsbSession | StickCalibCommand::AbortSession => {
                    Ok(Vec::new())
                }
            };

            match ops_res {
                Ok(ops) => {
                    if !ops.is_empty() {
                        if let Some(dev) = &slot.device {
                            if let Err(e) = dev.execute_calibration_ops(&ops) {
                                slot.status_message = format!("HID feature error: {e}");
                                return;
                            }
                        }
                    }
                    slot.status_message = format!("Calibration stage -> {:?}", sess.stage);
                }
                Err(e) => {
                    slot.status_message = format!("Calibration gate: {e:?}");
                }
            }
        }
    }
}

fn compute_polling_summary(
    host_ms: &VecDeque<f32>,
    clock_samples: &VecDeque<SensorClockSample>,
    peak_hz: f32,
) -> PollingJitterSnapshot {
    if host_ms.len() < 8 {
        return PollingJitterSnapshot {
            samples: host_ms.len(),
            peak_hz,
            ..PollingJitterSnapshot::default()
        };
    }
    let n = host_ms.len() as f32;
    let mean = host_ms.iter().sum::<f32>() / n;
    let var = host_ms.iter().map(|&x| (x - mean) * (x - mean)).sum::<f32>() / n;
    let stdev = var.sqrt();
    let spike_thresh = (mean * 2.0).max(mean + 4.0);
    let lag_spikes = host_ms.iter().filter(|&&x| x > spike_thresh).count() as u32;
    let avg_hz = if mean > 0.0 { 1000.0 / mean } else { 0.0 };

    let (sensor_mean, radio_jitter) = if clock_samples.is_empty() {
        (0.0, 0.0)
    } else {
        let cn = clock_samples.len() as f64;
        let sm = clock_samples.iter().map(|c| c.sensor_dt_ms).sum::<f64>() / cn;
        let rj = clock_samples
            .iter()
            .map(|c| c.transport_jitter_ms.abs())
            .sum::<f64>()
            / cn;
        (sm as f32, rj as f32)
    };

    PollingJitterSnapshot {
        samples: host_ms.len(),
        avg_hz,
        peak_hz,
        mean_host_ms: mean,
        host_jitter_ms: stdev,
        sensor_clock_mean_ms: sensor_mean,
        radio_transport_jitter_ms: radio_jitter,
        lag_spikes,
    }
}

fn load_known_controllers(appdata_dir: &Path) -> BTreeMap<String, KnownControllerRecord> {
    let p = appdata_dir.join("known_controllers.json");
    let Ok(raw) = fs::read_to_string(p) else {
        return BTreeMap::new();
    };
    let Ok(list) = serde_json::from_str::<Vec<KnownControllerRecord>>(&raw) else {
        return BTreeMap::new();
    };
    list.into_iter().map(|r| (r.id_key.clone(), r)).collect()
}

fn save_known_controllers(appdata_dir: &Path, map: &BTreeMap<String, KnownControllerRecord>) {
    let _ = fs::create_dir_all(appdata_dir);
    let list: Vec<&KnownControllerRecord> = map.values().collect();
    if let Ok(txt) = serde_json::to_string_pretty(&list) {
        let _ = fs::write(appdata_dir.join("known_controllers.json"), txt);
    }
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match (i as i32) % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use auraforge_protocol::dualsense::{TouchFinger, DUALSENSE_PID};

    #[test]
    fn unslop_honest_untested_grades_and_chord_profile_switch() {
        let profiles = crate::profiles::build_builtin_v3_profiles();
        let mut slot = ActiveSlot::new_synthetic_or_hw(
            0,
            "14:3A:9A:AE:AD:A1".to_string(),
            None,
            DUALSENSE_PID,
            "Sony DualSense".to_string(),
            "My BDM-050".to_string(),
            true,
            "14:3A:9A:AE:AD:A1".to_string(),
            "BDM-050".to_string(),
            "0x0110002A".to_string(),
            0,
        );

        let snap0 = slot.build_snapshot(&profiles, 0.0);
        assert!(snap0.axes.iter().all(|a| a.grade == DiagnosticGrade::Untested));
        assert_eq!(snap0.left_radar.grade, DiagnosticGrade::Untested);
        assert_eq!(snap0.right_radar.grade, DiagnosticGrade::Untested);
        assert_eq!(snap0.gyro_grade, DiagnosticGrade::Untested);
        assert!(snap0.buttons.iter().all(|b| b.grade == DiagnosticGrade::Untested));

        let mut send_in = Win32SendInput::new();
        let chatter = ChatterConfig::default();
        let mut frame = UnifiedPadInput {
            host_time_sec: 0.010,
            sensor_dt_sec: Some(0.004),
            lx: 0.0,
            ly: 0.0,
            rx: 0.0,
            ry: 0.0,
            l2: 0.0,
            r2: 0.0,
            raw_gyro: [0; 3],
            raw_accel: [0, 8192, 0],
            gyro_rad_s: [0.0; 3],
            accel_m_s2: [0.0, 9.81, 0.0],
            roll_deg: 0.0,
            pitch_deg: 0.0,
            touch: [TouchFinger::default(); 2],
            pressed_mask: 0,
        };
        frame.set_pressed(PhysicalButton::Ps, true);
        frame.set_pressed(PhysicalButton::DRight, true);
        slot.ingest_unified_frame(&frame, None, &profiles, &chatter, &mut send_in);
        assert_eq!(slot.profile_idx, 1);
    }

    #[test]
    fn lock_free_supervisor_boots_publishes_snapshot_and_shuts_down() {
        let tmp_dir = std::env::temp_dir().join("auraforge_supervisor_unit_test");
        let _ = fs::remove_dir_all(&tmp_dir);

        let mut sup = EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
        let snap = sup.snapshot();
        assert!(snap.profiles.len() >= 4);

        sup.send_command(EngineCommand::CreateProfile {
            name: "Unit Test Profile".to_string(),
        });

        // Poll with deadline so initial Windows SetupDi HID enumeration never causes a flaky race.
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut found = false;
        while Instant::now() < deadline {
            if sup
                .snapshot()
                .profiles
                .iter()
                .any(|p| p.name == "Unit Test Profile")
            {
                found = true;
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        assert!(found, "Created profile did not appear in ArcSwap snapshot");

        sup.shutdown();
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}