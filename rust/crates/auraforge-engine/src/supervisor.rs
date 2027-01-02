//! Lock-Free 4-Controller Supervisor (`auraforge-engine::supervisor`):
//! - Dedicated blocking HID reader/writer thread per connected controller (`SlotIoHandle`, #54)
//!   so 2-4 pads never throttle a 1000 Hz USB controller.
//! - Isolated per-slot `Win32SendInput` key tables (#24) and lowest-free slot ID reuse (#23).
//! - Background FIFO disk-save worker & async COM workers so profile saves, Audio Doctor, and mic
//!   tests never stall controller input (#32).
//! - Event-driven `WM_DEVICECHANGE` USB/BT hot-plug & BT->USB promotion (#53), DSX UDP `:6969`,
//!   game-locked WASAPI Audio-to-Haptics, and persistent per-controller QC repair baselines.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;
use auraforge_audio::{
    apply_one_click_audio_doctor_fix, get_windows_default_mic_mute, inspect_usb_audio_topology,
    sample_default_microphone_level, toggle_windows_default_mic_mute, AudioHapticsConfig,
    AudioHapticsEngine, MicLevelReading, UsbAudioDoctorReport,
};
use auraforge_drivers::hid_worker::{
    compact_controller_id_from_path, enumerate_sony_gamepads, has_active_usb_candidate,
    has_virtual_pnp_ancestor, GamepadReadOutcome, SonyGamepadDevice,
};
use auraforge_drivers::hidhide_ioctl::HidHideController;
use auraforge_drivers::send_input::{MouseButton, Win32SendInput};
use auraforge_drivers::vigem_ioctl::{
    find_vigembus_device_path, GameFeedbackEvent, VigemBusConnection, VigemTargetKind,
    VigemVirtualTarget,
};
use auraforge_drivers::DriverHealthReport;
use auraforge_protocol::calibration::{
    CalibrationStage, FeatureReportOp, StickCalibrationSession,
};
use auraforge_protocol::ds4::Ds4OutputState;
use auraforge_protocol::dualsense::{DualSenseOutputState, LedBrightness, MicLedMode};
use auraforge_protocol::math::{ButtonBounceTracker, ChatterConfig, SensorClockSample};
use auraforge_protocol::triggers::{
    rumble_to_trigger_effect, TriggerEffect, TriggerIntensity, TRIGGER_OFF_BYTES,
};
use hidapi::HidApi;
use serde::{Deserialize, Serialize};

use crate::dsx_udp::{
    DsxSlotOverride, DsxUdpServer, DEFAULT_DSX_UDP_PORT, DEFAULT_MOD_WATCHDOG_TIMEOUT,
};
use crate::game_watcher::ForegroundGameWatcher;
use crate::mapper::{EngineChordEvent, MappedFrameOutput, ProfileMapper, UnifiedPadInput};
use crate::profiles::{
    get_appdata_auraforge_dir, import_ds4windows_xml, import_dsx_json,
    import_python_v2_profiles_json, load_or_migrate_profiles, save_v3_profiles,
    ControllerProfile, LightbarMode, PhysicalButton, TransportPreference,
};
use crate::qc_reports::{
    append_qc_history, atomic_write_str_with_backup, export_qc_bundle,
    load_before_repair_baselines, read_json_with_backup, save_before_repair_baselines,
    QcCertificate, RepairShopMetadata,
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
    #[serde(default)]
    pub game_ds4_lightbar_rgb: Option<[u8; 3]>,
    pub stick_calibration_stage: CalibrationStage,
    pub status_message: String,
}

/// Top-level immutable UI snapshot stored inside `ArcSwap<EngineUiSnapshot>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineUiSnapshot {
    pub active_slot: usize,
    pub standby_profile_idx: usize,
    pub connected_slots: Vec<SlotSnapshot>,
    pub profiles: Vec<ControllerProfile>,
    pub known_controllers: Vec<KnownControllerRecord>,
    pub driver_health: DriverHealthReport,
    pub chatter_config: ChatterConfig,
    pub foreground_exe: String,
    pub foreground_pid: u32,
    pub dsx_udp_port: u16,
    pub dsx_udp_packets: u64,
    pub dsx_udp_override_active: bool,
    pub audio_haptics: AudioHapticsConfig,
    pub audio_doctor: Option<UsbAudioDoctorReport>,
    pub mic_level: MicLevelReading,
    pub windows_mic_muted: Option<bool>,
    pub has_before_repair_baseline: bool,
    pub last_exported_qc_html: Option<String>,
    pub last_system_notice: String,
}

impl Default for EngineUiSnapshot {
    fn default() -> Self {
        Self {
            active_slot: 0,
            standby_profile_idx: 0,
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
            foreground_pid: 0,
            dsx_udp_port: 0,
            dsx_udp_packets: 0,
            dsx_udp_override_active: false,
            audio_haptics: AudioHapticsConfig::default(),
            audio_doctor: None,
            mic_level: MicLevelReading::default(),
            windows_mic_muted: None,
            has_before_repair_baseline: false,
            last_exported_qc_html: None,
            last_system_notice: String::new(),
        }
    }
}

/// Non-blocking commands sent from UI, CLI, DSX UDP Server, Foreground Watcher, or async workers.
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
    ImportProfileFromPath(PathBuf),
    ExportProfileToPath { profile_idx: usize, path: PathBuf },
    DeleteProfile { profile_idx: usize },
    RenameKnownController { id_key: String, nickname: String },
    ForgetKnownController { id_key: String },
    SetControllerPreferredProfiles {
        id_key: String,
        usb_profile: Option<String>,
        bt_profile: Option<String>,
    },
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
    NotifyForegroundProcess { pid: u32, exe_name: String },
    SetAudioHapticsConfig(AudioHapticsConfig),
    TriggerSpeakerTestChirp { duration_ms: u32 },
    RefreshAudioDoctor,
    RunAudioDoctorFix,
    SampleMicrophoneLevel { duration_ms: u64 },
    ToggleWindowsMicMute,
    CaptureBeforeRepairBaseline { slot: usize },
    ExportQcCertificate {
        slot: usize,
        metadata: RepairShopMetadata,
        out_dir: PathBuf,
    },
    StepHardwareStickCalibration { slot: usize, action: StickCalibCommand },
    TriggerGyro360TestSpin {
        counts: f64,
        delay_ms: u64,
        duration_ms: u64,
    },
    CancelGyro360TestSpin,
    InternalGyro360SpinNotice(String),
    InternalMicLevelSampled(MicLevelReading),
    InternalMicMuteResult(Result<bool, String>),
    InternalAudioDoctorUpdated {
        doctor: Option<UsbAudioDoctorReport>,
        mic_muted: Option<bool>,
        notice: Option<String>,
    },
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

// ---------------- DEDICATED PER-PAD HID WORKER & ASYNC DISK SAVER ----------------

enum SlotIoCommand {
    WriteDualSense(DualSenseOutputState),
    WriteDs4(Ds4OutputState),
    RunCalibrationOps(Vec<FeatureReportOp>),
    ResetOutputs,
    PowerOffOutputs,
    Shutdown,
}

enum SlotIoEvent {
    Frame {
        slot_index: usize,
        outcome: GamepadReadOutcome,
    },
    CalibrationError {
        slot_index: usize,
        message: String,
    },
    Disconnected {
        slot_index: usize,
    },
}

struct SlotIoHandle {
    cmd_tx: mpsc::Sender<SlotIoCommand>,
    worker: Option<JoinHandle<()>>,
}

impl SlotIoHandle {
    // FIX #54: Spawn one blocking HID reader/writer thread per controller so multiple pads never throttle 1000 Hz USB.
    fn spawn(
        slot_index: usize,
        mut dev: SonyGamepadDevice,
        event_tx: mpsc::Sender<SlotIoEvent>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<SlotIoCommand>();
        let worker = thread::spawn(move || {
            let mut running = true;
            while running {
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        SlotIoCommand::WriteDualSense(state) => {
                            let _ = dev.write_dualsense_output(&state);
                        }
                        SlotIoCommand::WriteDs4(state) => {
                            let _ = dev.write_ds4_output(&state);
                        }
                        SlotIoCommand::RunCalibrationOps(ops) => {
                            if let Err(e) = dev.execute_calibration_ops(&ops) {
                                let _ = event_tx.send(SlotIoEvent::CalibrationError {
                                    slot_index,
                                    message: format!("HID feature error: {e}"),
                                });
                            }
                        }
                        SlotIoCommand::ResetOutputs => {
                            if dev.candidate.model.is_dualsense_family() {
                                let reset_state = DualSenseOutputState {
                                    l2_bytes: TRIGGER_OFF_BYTES,
                                    r2_bytes: TRIGGER_OFF_BYTES,
                                    rgb: [0, 80, 255],
                                    player_leds_count: 1,
                                    player_led_brightness: LedBrightness::High,
                                    mic_led: MicLedMode::Off,
                                    compat_vibration2: true,
                                    ..DualSenseOutputState::default()
                                };
                                let _ = dev.write_dualsense_output(&reset_state);
                            } else {
                                let _ = dev.write_ds4_output(&Ds4OutputState::default());
                            }
                        }
                        SlotIoCommand::PowerOffOutputs => {
                            if dev.candidate.model.is_dualsense_family() {
                                let dark_state = DualSenseOutputState {
                                    l2_bytes: TRIGGER_OFF_BYTES,
                                    r2_bytes: TRIGGER_OFF_BYTES,
                                    rgb: [0, 0, 0],
                                    player_leds_count: 0,
                                    player_led_brightness: LedBrightness::Low,
                                    mic_led: MicLedMode::Off,
                                    compat_vibration2: true,
                                    ..DualSenseOutputState::default()
                                };
                                let _ = dev.write_dualsense_output(&dark_state);
                            } else {
                                let dark_ds4 = Ds4OutputState {
                                    rgb: [0, 0, 0],
                                    ..Ds4OutputState::default()
                                };
                                let _ = dev.write_ds4_output(&dark_ds4);
                            }
                        }
                        SlotIoCommand::Shutdown => {
                            running = false;
                            break;
                        }
                    }
                }
                if !running {
                    break;
                }

                match dev.read_next_frame(8) {
                    Ok(GamepadReadOutcome::Timeout)
                    | Ok(GamepadReadOutcome::WokeBluetoothExtendedMode)
                    | Ok(GamepadReadOutcome::DroppedCorruptPacket) => {}
                    Ok(outcome) => {
                        if event_tx
                            .send(SlotIoEvent::Frame {
                                slot_index,
                                outcome,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = event_tx.send(SlotIoEvent::Disconnected { slot_index });
                        break;
                    }
                }
            }
        });

        Self {
            cmd_tx,
            worker: Some(worker),
        }
    }

    fn send(&self, cmd: SlotIoCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    fn shutdown(&mut self, reset_outputs: bool) {
        if reset_outputs {
            let _ = self.cmd_tx.send(SlotIoCommand::ResetOutputs);
        }
        let _ = self.cmd_tx.send(SlotIoCommand::Shutdown);
        if let Some(jh) = self.worker.take() {
            let _ = jh.join();
        }
    }
}

impl Drop for SlotIoHandle {
    fn drop(&mut self) {
        self.shutdown(false);
    }
}

/// FIX #32: FIFO background disk-save queue so profile/history writes never stall the input loop,
/// while deterministically flushing all pending saves on `shutdown()`.
struct DiskSaveWorker {
    tx: Option<mpsc::Sender<Box<dyn FnOnce() + Send>>>,
    worker: Option<JoinHandle<()>>,
}

impl DiskSaveWorker {
    fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let worker = thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                job();
            }
        });
        Self {
            tx: Some(tx),
            worker: Some(worker),
        }
    }

    fn enqueue<F: FnOnce() + Send + 'static>(&self, f: F) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Box::new(f));
        }
    }

    fn flush_and_stop(&mut self) {
        self.tx = None;
        if let Some(jh) = self.worker.take() {
            let _ = jh.join();
        }
    }
}

impl Drop for DiskSaveWorker {
    fn drop(&mut self) {
        self.flush_and_stop();
    }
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
    io: Option<SlotIoHandle>,
    device_path: String,
    is_dualsense_family: bool,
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
    held_game_ds4_rgb: Option<[u8; 3]>,
    pulse_rumble: (u8, u8),
    pulse_until: Option<Instant>,
    triggers_muted_by_chord: bool,
    gyro_muted_by_chord: bool,
    mic_led_override: MicLedMode,
    last_sent_common47: Option<[u8; 47]>,
    last_output_push: Instant,
    effect_clock: Instant,
    last_activity_at: Instant,
    pre_game_profile_idx: Option<usize>,
    auto_started_virtual_pad_for_game: bool,
    calibrating_until_sec: Option<f64>,
    calibrated_once: bool,
    calibrated_since_ram_write: bool,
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
        io: Option<SlotIoHandle>,
        device_path: String,
        is_dualsense_family: bool,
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
            io,
            device_path,
            is_dualsense_family,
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
            held_game_ds4_rgb: None,
            pulse_rumble: (0, 0),
            pulse_until: None,
            triggers_muted_by_chord: false,
            gyro_muted_by_chord: false,
            mic_led_override: MicLedMode::Off,
            last_sent_common47: None,
            last_output_push: now,
            effect_clock: now,
            last_activity_at: now,
            pre_game_profile_idx: None,
            auto_started_virtual_pad_for_game: false,
            calibrating_until_sec: None,
            calibrated_once: false,
            calibrated_since_ram_write: false,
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
        self.calibrated_since_ram_write = false;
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
        self.last_activity_at = Instant::now();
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

    #[allow(clippy::too_many_arguments)]
    fn ingest_unified_frame(
        &mut self,
        input: &UnifiedPadInput,
        clock_sample: Option<SensorClockSample>,
        profiles: &[ControllerProfile],
        chatter_cfg: &ChatterConfig,
        send_input: &mut Win32SendInput,
        dsx_override: Option<&DsxSlotOverride>,
        bt_audio_haptics: (u8, u8),
    ) -> bool {
        let now_sec = input.host_time_sec;
        let mut wants_win_mic_toggle = false;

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
            return false;
        }
        let prof_idx = self.profile_idx.min(profiles.len() - 1);
        let mut active_prof = profiles[prof_idx].clone();
        if self.gyro_muted_by_chord {
            active_prof.gyro.mode = crate::profiles::GyroMode::Off;
        }

        // FIX #34: Apply live DSX UDP TriggerThreshold (0..255 short-stop actuation cap) before mapping.
        let mut adj_input = *input;
        if let Some(ov) = dsx_override {
            adj_input.l2 = apply_dsx_trigger_threshold(adj_input.l2, ov.l2_threshold_u8);
            adj_input.r2 = apply_dsx_trigger_threshold(adj_input.r2, ov.r2_threshold_u8);
        }

        let mapped = self.mapper.process_frame(&adj_input, &active_prof);
        if mapped.any_user_activity {
            self.last_activity_at = Instant::now();
        }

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
                    wants_win_mic_toggle = true;
                }
            }
        }

        // FIX #34: Enforce profile USB / Bluetooth TransportPreference on virtual pad & key injection.
        let transport_allowed =
            transport_matches_preference(self.is_bluetooth, active_prof.transport_preference);
        if !transport_allowed {
            send_input.release_all();
            self.status_message = match active_prof.transport_preference {
                TransportPreference::UsbOnly => {
                    "Paused: active profile requires Wired USB".to_string()
                }
                TransportPreference::BluetoothOnly => {
                    "Paused: active profile requires Bluetooth".to_string()
                }
                TransportPreference::Any => self.status_message.clone(),
            };
        } else {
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
        }

        self.flush_physical_outputs(&active_prof, &mapped, dsx_override, bt_audio_haptics);
        self.last_mapped = Some(mapped);
        wants_win_mic_toggle
    }

    fn finish_hands_off_calibration(&mut self) {
        self.calibrating_until_sec = None;
        self.calibrated_once = true;
        if self
            .calib_session
            .as_ref()
            .map(|s| {
                matches!(
                    s.stage,
                    CalibrationStage::CenterWrittenToRam | CalibrationStage::RamSandboxActive
                )
            })
            .unwrap_or(false)
        {
            self.calibrated_since_ram_write = true;
        }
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

    fn resolve_lightbar_rgb(
        &self,
        prof: &ControllerProfile,
        left_trigger_u8: u8,
        dsx_override: Option<&DsxSlotOverride>,
    ) -> [u8; 3] {
        let base_rgb = match prof.lightbar_mode {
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
                // FIX #30: Advance Rainbow hue from persistent slot effect_clock.
                let hue = ((left_trigger_u8 as f32) * 0.001
                    + (self.effect_clock.elapsed().as_secs_f32() * 0.25))
                    .fract();
                hsv_to_rgb(hue.abs(), 1.0, 1.0)
            }
            LightbarMode::Ds4GamePassthrough => {
                // FIX #53: Forward live Virtual DS4 game lightbar RGB when available.
                self.held_game_ds4_rgb.unwrap_or(prof.lightbar_rgb)
            }
        };
        dsx_override.and_then(|ov| ov.rgb).unwrap_or(base_rgb)
    }

    fn flush_physical_outputs(
        &mut self,
        prof: &ControllerProfile,
        mapped: &MappedFrameOutput,
        dsx_override: Option<&DsxSlotOverride>,
        bt_audio_haptics: (u8, u8),
    ) {
        if let Ok(mut inbox) = self.feedback_inbox.lock() {
            if let Some(ev) = inbox.take() {
                let l = ((ev.large_motor as f64) * prof.rumble_boost)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let r = ((ev.small_motor as f64) * prof.rumble_boost)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                self.held_game_rumble = (l, r);
                if let Some(ds4_rgb) = ev.ds4_lightbar_rgb {
                    self.held_game_ds4_rgb = Some(ds4_rgb);
                }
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

        let hap_l = if self.is_bluetooth {
            mapped.trigger_haptic_motors.0.max(bt_audio_haptics.0)
        } else {
            mapped.trigger_haptic_motors.0
        };
        let hap_r = if self.is_bluetooth {
            mapped.trigger_haptic_motors.1.max(bt_audio_haptics.1)
        } else {
            mapped.trigger_haptic_motors.1
        };

        let rgb = self.resolve_lightbar_rgb(prof, mapped.x360_report.left_trigger, dsx_override);
        let player_leds = dsx_override
            .and_then(|ov| ov.player_leds_count)
            .unwrap_or(prof.player_leds);
        let mic_led = dsx_override
            .and_then(|ov| ov.mic_led)
            .unwrap_or(self.mic_led_override);

        let Some(io) = self.io.as_ref() else {
            return;
        };

        if self.is_dualsense_family {
            let eff_l2 = dsx_override
                .and_then(|ov| ov.l2_effect)
                .unwrap_or(prof.l2_effect);
            let eff_r2 = dsx_override
                .and_then(|ov| ov.r2_effect)
                .unwrap_or(prof.r2_effect);

            let (l2_bytes, r2_bytes) = if self.triggers_muted_by_chord {
                (TRIGGER_OFF_BYTES, TRIGGER_OFF_BYTES)
            } else if dsx_override.is_none()
                && prof.mirror_rumble_to_triggers
                && (game_l > 12 || game_r > 12)
            {
                (
                    rumble_to_trigger_effect(game_l, 2).encode(prof.trigger_intensity),
                    rumble_to_trigger_effect(game_r, 2).encode(prof.trigger_intensity),
                )
            } else {
                (
                    eff_l2.encode(prof.trigger_intensity),
                    eff_r2.encode(prof.trigger_intensity),
                )
            };

            let state = DualSenseOutputState {
                game_rumble_left: game_l,
                game_rumble_right: game_r,
                haptic_rumble_left: hap_l,
                haptic_rumble_right: hap_r,
                l2_bytes,
                r2_bytes,
                rgb,
                player_leds_count: player_leds,
                player_led_brightness: LedBrightness::High,
                mic_led,
                compat_vibration2: true,
            };

            let common47 = state.build_common_47();
            let dirty = self.last_sent_common47 != Some(common47)
                || now.duration_since(self.last_output_push) >= Duration::from_millis(250);
            if dirty {
                io.send(SlotIoCommand::WriteDualSense(state));
                self.last_sent_common47 = Some(common47);
                self.last_output_push = now;
            }
        } else if now.duration_since(self.last_output_push) >= Duration::from_millis(32) {
            let ds4_out = Ds4OutputState {
                rumble_left_heavy: game_l.max(hap_l),
                rumble_right_light: game_r.max(hap_r),
                rgb,
                flash_on: 0,
                flash_off: 0,
            };
            io.send(SlotIoCommand::WriteDs4(ds4_out));
            self.last_output_push = now;
        }
    }

    // FIX #48: Release Adaptive Trigger resistance and zero rumble motors before stopping or quitting.
    fn reset_physical_outputs(&mut self) {
        self.held_game_rumble = (0, 0);
        self.held_game_ds4_rgb = None;
        self.pulse_rumble = (0, 0);
        self.pulse_until = None;
        self.last_sent_common47 = None;
        if let Some(io) = self.io.as_ref() {
            io.send(SlotIoCommand::ResetOutputs);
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

        // FIX #31: Keep Gyro grade Untested until 3.0s Hands-Off Check has measured resting drift.
        let gyro_grade = if !self.calibrated_once {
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
            game_ds4_lightbar_rgb: self.held_game_ds4_rgb,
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
    ui_visible: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    fg_watcher: Option<ForegroundGameWatcher>,
    worker: Option<JoinHandle<()>>,
}

impl EngineSupervisor {
    pub fn start_default() -> Self {
        Self::start_with_options(
            get_appdata_auraforge_dir(),
            DEFAULT_DSX_UDP_PORT,
            true,
            true,
        )
    }

    pub fn start_with_appdata_dir(appdata_dir: PathBuf) -> Self {
        Self::start_with_options(appdata_dir, 0, false, false)
    }

    pub fn start_with_options(
        appdata_dir: PathBuf,
        preferred_udp_port: u16,
        write_dsx_port_files: bool,
        enable_foreground_hook: bool,
    ) -> Self {
        let profiles = load_or_migrate_profiles(&appdata_dir);
        let known_map = load_known_controllers(&appdata_dir);

        let hidhide = HidHideController::new(appdata_dir.join("hidhide_state.json"));
        let health = build_driver_health(&hidhide, None);

        let dsx_server = DsxUdpServer::start(
            preferred_udp_port,
            write_dsx_port_files,
            DEFAULT_MOD_WATCHDOG_TIMEOUT,
        )
        .or_else(|_| DsxUdpServer::start(0, write_dsx_port_files, DEFAULT_MOD_WATCHDOG_TIMEOUT))
        .ok();
        let dsx_port = dsx_server.as_ref().map(|s| s.port()).unwrap_or(0);
        let startup_notice = if preferred_udp_port != 0
            && dsx_port != 0
            && dsx_port != preferred_udp_port
        {
            format!(
                "UDP port {preferred_udp_port} busy; DSX Mod Server bound fallback port {dsx_port}"
            )
        } else {
            String::new()
        };

        let audio_haptics: AudioHapticsConfig =
            read_json_with_backup(&appdata_dir.join("audio_haptics_v3.json")).unwrap_or_default();
        let audio_doctor = inspect_usb_audio_topology().ok();
        let windows_mic_muted = get_windows_default_mic_mute().ok();

        let initial = EngineUiSnapshot {
            profiles: profiles.clone(),
            known_controllers: known_map.values().cloned().collect(),
            driver_health: health.clone(),
            dsx_udp_port: dsx_port,
            audio_haptics,
            audio_doctor: audio_doctor.clone(),
            windows_mic_muted,
            last_system_notice: startup_notice.clone(),
            ..EngineUiSnapshot::default()
        };

        let snapshot = Arc::new(ArcSwap::from_pointee(initial));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let rescan_requested = Arc::new(AtomicBool::new(true));
        let ui_visible = Arc::new(AtomicBool::new(true));
        let running = Arc::new(AtomicBool::new(true));

        let fg_watcher = if enable_foreground_hook {
            let tx_fg = cmd_tx.clone();
            let rescan_dev = Arc::clone(&rescan_requested);
            let tx_dev = cmd_tx.clone();
            Some(ForegroundGameWatcher::start_with_device_change(
                move |ev| {
                    let _ = tx_fg.send(EngineCommand::NotifyForegroundProcess {
                        pid: ev.pid,
                        exe_name: ev.exe_name,
                    });
                },
                move || {
                    // FIX #53: WM_DEVICECHANGE wakes controller discovery immediately on USB/BT plug/unplug.
                    rescan_dev.store(true, Ordering::SeqCst);
                    let _ = tx_dev.send(EngineCommand::ForceReprobeTransports);
                },
            ))
        } else {
            None
        };

        let snap_clone = Arc::clone(&snapshot);
        let rescan_clone = Arc::clone(&rescan_requested);
        let ui_vis_clone = Arc::clone(&ui_visible);
        let run_clone = Arc::clone(&running);
        let cmd_tx_worker = cmd_tx.clone();

        let worker = thread::spawn(move || {
            run_supervisor_worker(
                appdata_dir,
                profiles,
                known_map,
                hidhide,
                health,
                dsx_server,
                audio_haptics,
                startup_notice,
                audio_doctor,
                windows_mic_muted,
                cmd_tx_worker,
                cmd_rx,
                snap_clone,
                rescan_clone,
                ui_vis_clone,
                run_clone,
            );
        });

        Self {
            snapshot,
            cmd_tx,
            rescan_requested,
            ui_visible,
            running,
            fg_watcher,
            worker: Some(worker),
        }
    }

    pub fn snapshot(&self) -> Arc<EngineUiSnapshot> {
        self.snapshot.load_full()
    }

    pub fn send_command(&self, cmd: EngineCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn command_sender(&self) -> mpsc::Sender<EngineCommand> {
        self.cmd_tx.clone()
    }

    pub fn notify_device_change(&self) {
        self.rescan_requested.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.send(EngineCommand::ForceReprobeTransports);
    }

    pub fn set_ui_visible(&self, visible: bool) {
        self.ui_visible.store(visible, Ordering::Relaxed);
    }

    pub fn shutdown(&mut self) {
        if let Some(mut fg) = self.fg_watcher.take() {
            fg.stop();
        }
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

struct ExtraUiState<'a> {
    standby_profile_idx: usize,
    foreground_exe: &'a str,
    foreground_pid: u32,
    dsx_udp_port: u16,
    dsx_udp_packets: u64,
    dsx_udp_override_active: bool,
    audio_haptics: AudioHapticsConfig,
    audio_doctor: &'a Option<UsbAudioDoctorReport>,
    mic_level: MicLevelReading,
    windows_mic_muted: Option<bool>,
    has_before_repair_baseline: bool,
    last_exported_qc_html: &'a Option<String>,
    last_system_notice: &'a str,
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
    extra: ExtraUiState<'_>,
    now_sec: f64,
) {
    let clamped_active = if slots.is_empty() {
        0
    } else if slots.iter().any(|s| s.slot_index == active_slot_idx) {
        active_slot_idx
    } else {
        slots[0].slot_index
    };
    let snap = EngineUiSnapshot {
        active_slot: clamped_active,
        standby_profile_idx: extra
            .standby_profile_idx
            .min(profiles.len().saturating_sub(1)),
        connected_slots: slots
            .iter()
            .map(|s| s.build_snapshot(profiles, now_sec))
            .collect(),
        profiles: profiles.to_vec(),
        known_controllers: known_map.values().cloned().collect(),
        driver_health: driver_health.clone(),
        chatter_config: chatter_cfg,
        foreground_exe: extra.foreground_exe.to_string(),
        foreground_pid: extra.foreground_pid,
        dsx_udp_port: extra.dsx_udp_port,
        dsx_udp_packets: extra.dsx_udp_packets,
        dsx_udp_override_active: extra.dsx_udp_override_active,
        audio_haptics: extra.audio_haptics,
        audio_doctor: extra.audio_doctor.clone(),
        mic_level: extra.mic_level,
        windows_mic_muted: extra.windows_mic_muted,
        has_before_repair_baseline: extra.has_before_repair_baseline,
        last_exported_qc_html: extra.last_exported_qc_html.clone(),
        last_system_notice: extra.last_system_notice.to_string(),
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
    mut dsx_server: Option<DsxUdpServer>,
    mut audio_haptics_cfg: AudioHapticsConfig,
    mut last_system_notice: String,
    mut audio_doctor: Option<UsbAudioDoctorReport>,
    mut windows_mic_muted: Option<bool>,
    cmd_tx: mpsc::Sender<EngineCommand>,
    cmd_rx: mpsc::Receiver<EngineCommand>,
    snapshot_swap: Arc<ArcSwap<EngineUiSnapshot>>,
    rescan_requested: Arc<AtomicBool>,
    ui_visible: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
) {
    let start_clock = Instant::now();
    let mut active_slot_idx: usize = 0;
    let mut standby_profile_idx: usize = 0;
    let mut reconnect_memory: BTreeMap<String, ReconnectSlotState> = BTreeMap::new();
    let mut idle_parked_bt_ids: BTreeSet<String> = BTreeSet::new();
    let mut standby_pre_game_profile_idx: Option<usize> = None;
    let mut active_game_pid: u32 = 0;
    let mut watched_live_game_pid: Option<u32> = None;
    let mut last_game_exit_probe = Instant::now();
    let mut slots: Vec<ActiveSlot> = Vec::new();
    let mut vigem_bus = VigemBusConnection::connect().ok();
    // FIX #24: One independent Win32SendInput held-key state per controller slot.
    let mut slot_send_inputs: [Win32SendInput; MAX_CONTROLLER_SLOTS] =
        std::array::from_fn(|_| Win32SendInput::new());
    let (io_event_tx, io_event_rx) = mpsc::channel::<SlotIoEvent>();
    let mut disk_saver = DiskSaveWorker::start();
    let mut audio_engine = AudioHapticsEngine::new();
    if audio_haptics_cfg.enabled {
        audio_engine.set_target_game_pid(0);
        audio_engine.update_config(audio_haptics_cfg);
    }
    let mut mic_level = MicLevelReading::default();
    let chatter_cfg = ChatterConfig::default();
    let mut foreground_exe = String::new();
    let mut foreground_pid: u32 = 0;
    let mut before_repair_baselines = load_before_repair_baselines(&appdata_dir);
    let mut last_exported_qc_html: Option<String> = None;
    let mut gyro_spin_cancel: Option<Arc<AtomicBool>> = None;

    let dsx_port = dsx_server.as_ref().map(|s| s.port()).unwrap_or(0);
    let dsx_timeout = dsx_server
        .as_ref()
        .map(|s| s.watchdog_timeout())
        .unwrap_or(DEFAULT_MOD_WATCHDOG_TIMEOUT);

    let mut last_scan = Instant::now() - Duration::from_secs(10);
    let mut last_ui_publish = Instant::now() - Duration::from_secs(1);

    while running.load(Ordering::Relaxed) {
        let now = Instant::now();
        let now_sec = start_clock.elapsed().as_secs_f64();

        let mut io_events: Vec<SlotIoEvent> = Vec::new();
        let mut cmds: Vec<EngineCommand> = Vec::new();

        if slots.is_empty() && !rescan_requested.load(Ordering::Relaxed) {
            if let Ok(c) = cmd_rx.recv_timeout(Duration::from_millis(50)) {
                cmds.push(c);
            }
        } else if !slots.is_empty() {
            if let Ok(ev) = io_event_rx.recv_timeout(Duration::from_millis(4)) {
                io_events.push(ev);
            }
        }

        while let Ok(c) = cmd_rx.try_recv() {
            cmds.push(c);
        }
        while let Ok(ev) = io_event_rx.try_recv() {
            io_events.push(ev);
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
                    idle_parked_bt_ids.clear();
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
                        if let Some(si) = slot_send_inputs.get_mut(s.slot_index) {
                            si.release_all();
                        }
                        s.status_message = "Session diagnostics reset".to_string();
                    }
                }
                EngineCommand::ApplyRecommendedDeadzoneToProfile { slot } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        let rec = (s.recommended_deadzone_pct() as f64) / 100.0;
                        let updated_name = if let Some(p) = profiles.get_mut(s.profile_idx) {
                            p.left_stick.deadzone = rec;
                            p.right_stick.deadzone = rec;
                            Some(p.name.clone())
                        } else {
                            None
                        };
                        if let Some(pname) = updated_name {
                            enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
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
                            if !s.device_path.is_empty() {
                                let _ = hidhide.uncloak_hid_path(&s.device_path);
                            }
                            if let Some(si) = slot_send_inputs.get_mut(s.slot_index) {
                                si.release_all();
                            }
                            s.auto_started_virtual_pad_for_game = false;
                            s.reset_physical_outputs();
                            reconnect_memory.insert(
                                s.id_key.clone(),
                                ReconnectSlotState {
                                    profile_idx: s.profile_idx,
                                    virtual_pad_active: false,
                                },
                            );
                            s.status_message = "Virtual controller stopped".to_string();
                        } else if let Some(bus) = &vigem_bus {
                            if let Some(mut vp) = s.virtual_pad.take() {
                                vp.unplug();
                            }
                            let prof = profiles.get(s.profile_idx).cloned().unwrap_or_default();
                            if prof.auto_cloak_hidhide && !s.device_path.is_empty() {
                                let _ = hidhide.cloak_hid_path(&s.device_path);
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
                                    s.auto_started_virtual_pad_for_game = false;
                                    reconnect_memory.insert(
                                        s.id_key.clone(),
                                        ReconnectSlotState {
                                            profile_idx: s.profile_idx,
                                            virtual_pad_active: true,
                                        },
                                    );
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
                        standby_profile_idx = profile_idx;
                        standby_pre_game_profile_idx = None;
                        if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                            s.profile_idx = profile_idx;
                            s.pre_game_profile_idx = None;
                            s.status_message =
                                format!("Selected '{}'", profiles[profile_idx].name);
                        }
                        last_system_notice =
                            format!("Selected profile '{}'", profiles[profile_idx].name);
                    }
                }
                EngineCommand::UpdateProfile {
                    profile_idx,
                    profile,
                } => {
                    let mut old_new_names: Option<(String, String)> = None;
                    if let Some(dst) = profiles.get_mut(profile_idx) {
                        if dst.name != profile.name {
                            old_new_names = Some((dst.name.clone(), profile.name.clone()));
                        }
                        *dst = profile;
                        enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
                    }
                    if let Some((old_n, new_n)) = old_new_names {
                        let mut k_dirty = false;
                        for rec in known_map.values_mut() {
                            if rec.preferred_usb_profile.as_deref() == Some(old_n.as_str()) {
                                rec.preferred_usb_profile = Some(new_n.clone());
                                k_dirty = true;
                            }
                            if rec.preferred_bt_profile.as_deref() == Some(old_n.as_str()) {
                                rec.preferred_bt_profile = Some(new_n.clone());
                                k_dirty = true;
                            }
                        }
                        if k_dirty {
                            enqueue_known_save(&disk_saver, &appdata_dir, &known_map);
                        }
                    }
                }
                EngineCommand::CreateProfile { name } => {
                    let mut p = ControllerProfile::default();
                    if !name.trim().is_empty() {
                        p.name = name.trim().to_string();
                    }
                    let created_name = p.name.clone();
                    profiles.push(p);
                    standby_profile_idx = profiles.len() - 1;
                    enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
                    last_system_notice = format!("Created profile '{created_name}'");
                }
                EngineCommand::ImportProfileFromPath(path) => {
                    // FIX #39: Import DS4Windows .xml, DSX .json, legacy v2 .json, or native v3 .json.
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Imported Profile".to_string());
                    let ext = path
                        .extension()
                        .map(|s| s.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default();
                    match fs::read_to_string(&path) {
                        Ok(raw) => match import_profiles_from_file_content(&stem, &ext, &raw) {
                            Ok(imported) if !imported.is_empty() => {
                                let count = imported.len();
                                let last_name = imported.last().unwrap().name.clone();
                                profiles.extend(imported);
                                let new_idx = profiles.len() - 1;
                                standby_profile_idx = new_idx;
                                if let Some(s) =
                                    slots.iter_mut().find(|s| s.slot_index == active_slot_idx)
                                {
                                    s.profile_idx = new_idx;
                                }
                                enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
                                last_system_notice = if count == 1 {
                                    format!("Imported profile '{last_name}'")
                                } else {
                                    format!("Imported {count} profiles (active: '{last_name}')")
                                };
                            }
                            Ok(_) => {
                                last_system_notice =
                                    "Profile import returned 0 profiles".to_string();
                            }
                            Err(e) => {
                                last_system_notice = format!("Profile import failed: {e}");
                            }
                        },
                        Err(e) => {
                            last_system_notice =
                                format!("Could not read {}: {e}", path.display());
                        }
                    }
                }
                EngineCommand::ExportProfileToPath { profile_idx, path } => {
                    // FIX #66: Export single shareable profile JSON file (one file per profile).
                    if let Some(prof) = profiles.get(profile_idx) {
                        let fname = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("profile.json")
                            .to_string();
                        match crate::profiles::export_single_profile_to_path(prof, &path) {
                            Ok(()) => {
                                last_system_notice =
                                    format!("Exported profile '{}' -> {fname}", prof.name);
                            }
                            Err(e) => {
                                last_system_notice = format!("Profile export failed: {e}");
                            }
                        }
                    }
                }
                EngineCommand::DeleteProfile { profile_idx } => {
                    if profiles.len() > 1 && profile_idx < profiles.len() {
                        let removed_name = profiles.remove(profile_idx).name;
                        let new_len = profiles.len();
                        standby_profile_idx =
                            adjust_index_after_delete(standby_profile_idx, profile_idx, new_len);
                        standby_pre_game_profile_idx = standby_pre_game_profile_idx
                            .map(|idx| adjust_index_after_delete(idx, profile_idx, new_len));
                        for s in &mut slots {
                            s.profile_idx =
                                adjust_index_after_delete(s.profile_idx, profile_idx, new_len);
                            s.pre_game_profile_idx = s
                                .pre_game_profile_idx
                                .map(|idx| adjust_index_after_delete(idx, profile_idx, new_len));
                        }
                        enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
                        last_system_notice = format!("Deleted profile '{removed_name}'");
                    }
                }
                EngineCommand::RenameKnownController { id_key, nickname } => {
                    let mut changed = false;
                    if let Some(rec) = known_map.get_mut(&id_key) {
                        rec.nickname = nickname.trim().to_string();
                        changed = true;
                    }
                    if changed {
                        enqueue_known_save(&disk_saver, &appdata_dir, &known_map);
                    }
                    for s in &mut slots {
                        if s.id_key == id_key && !nickname.trim().is_empty() {
                            s.display_name = nickname.trim().to_string();
                        }
                    }
                }
                EngineCommand::ForgetKnownController { id_key } => {
                    if known_map.remove(&id_key).is_some() {
                        reconnect_memory.remove(&id_key);
                        enqueue_known_save(&disk_saver, &appdata_dir, &known_map);
                        last_system_notice = format!("Removed remembered controller '{id_key}'");
                    }
                }
                EngineCommand::SetControllerPreferredProfiles {
                    id_key,
                    usb_profile,
                    bt_profile,
                } => {
                    // FIX #34: Remember distinct default profiles per controller for USB vs Bluetooth.
                    let clean_opt = |opt: Option<String>| -> Option<String> {
                        opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
                    };
                    if let Some(rec) = known_map.get_mut(&id_key) {
                        rec.preferred_usb_profile = clean_opt(usb_profile);
                        rec.preferred_bt_profile = clean_opt(bt_profile);
                        enqueue_known_save(&disk_saver, &appdata_dir, &known_map);
                        if let Some(s) = slots.iter_mut().find(|s| s.id_key == id_key) {
                            if s.pre_game_profile_idx.is_none() {
                                if let Some(p_idx) = resolve_preferred_profile_idx(
                                    &known_map,
                                    &id_key,
                                    s.is_bluetooth,
                                    &profiles,
                                ) {
                                    s.profile_idx = p_idx;
                                    s.status_message =
                                        format!("Applied default '{}'", profiles[p_idx].name);
                                }
                            }
                        }
                        last_system_notice =
                            format!("Saved USB/Bluetooth default profiles for {id_key}");
                    }
                }
                EngineCommand::SetAdaptiveTriggers {
                    slot,
                    l2,
                    r2,
                    intensity,
                } => {
                    let target_prof_idx =
                        if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                            s.triggers_muted_by_chord = false;
                            s.profile_idx
                        } else {
                            standby_profile_idx
                        };
                    if let Some(p) = profiles.get_mut(target_prof_idx) {
                        if let Some(l) = l2 {
                            p.l2_effect = l;
                        }
                        if let Some(r) = r2 {
                            p.r2_effect = r;
                        }
                        if let Some(iv) = intensity {
                            p.trigger_intensity = iv;
                        }
                        enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
                    }
                }
                EngineCommand::SetLeds {
                    slot,
                    rgb,
                    player_leds,
                    mic_led,
                } => {
                    let target_prof_idx =
                        if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                            if let Some(ml) = mic_led {
                                s.mic_led_override = ml;
                            }
                            s.profile_idx
                        } else {
                            standby_profile_idx
                        };
                    if let Some(p) = profiles.get_mut(target_prof_idx) {
                        let mut prof_changed = false;
                        if let Some(color) = rgb {
                            p.lightbar_mode = LightbarMode::ManualRgb;
                            p.lightbar_rgb = color;
                            prof_changed = true;
                        }
                        if let Some(pl) = player_leds {
                            p.player_leds = pl.min(5);
                            prof_changed = true;
                        }
                        if prof_changed {
                            enqueue_profiles_save(&disk_saver, &appdata_dir, &profiles);
                        }
                    }
                }
                EngineCommand::NotifyForegroundExecutable(exe_name) => {
                    foreground_exe = exe_name.clone();
                    apply_foreground_profile_transition(
                        &exe_name,
                        0,
                        &profiles,
                        &mut slots,
                        &mut standby_profile_idx,
                        &mut standby_pre_game_profile_idx,
                        &mut active_game_pid,
                        &mut watched_live_game_pid,
                        &mut last_system_notice,
                    );
                    sync_auto_virtual_pads_on_foreground_change(
                        &foreground_exe,
                        watched_live_game_pid.is_some(),
                        &profiles,
                        &mut slots,
                        &mut vigem_bus,
                        &mut hidhide,
                        &mut slot_send_inputs,
                        &mut reconnect_memory,
                        &mut last_system_notice,
                    );
                }
                EngineCommand::NotifyForegroundProcess { pid, exe_name } => {
                    foreground_pid = pid;
                    foreground_exe = exe_name.clone();
                    apply_foreground_profile_transition(
                        &exe_name,
                        pid,
                        &profiles,
                        &mut slots,
                        &mut standby_profile_idx,
                        &mut standby_pre_game_profile_idx,
                        &mut active_game_pid,
                        &mut watched_live_game_pid,
                        &mut last_system_notice,
                    );
                    sync_auto_virtual_pads_on_foreground_change(
                        &exe_name,
                        watched_live_game_pid.is_some(),
                        &profiles,
                        &mut slots,
                        &mut vigem_bus,
                        &mut hidhide,
                        &mut slot_send_inputs,
                        &mut reconnect_memory,
                        &mut last_system_notice,
                    );
                    let target_audio_pid = if audio_haptics_cfg.game_only_process_loopback {
                        active_game_pid
                    } else {
                        0
                    };
                    audio_engine.set_target_game_pid(target_audio_pid);
                }
                EngineCommand::SetAudioHapticsConfig(new_cfg) => {
                    audio_haptics_cfg = new_cfg;
                    let target_audio_pid = if new_cfg.game_only_process_loopback {
                        active_game_pid
                    } else {
                        0
                    };
                    audio_engine.set_target_game_pid(target_audio_pid);
                    audio_engine.update_config(new_cfg);
                    let cfg_path = appdata_dir.join("audio_haptics_v3.json");
                    disk_saver.enqueue(move || {
                        if let Ok(json) = serde_json::to_string_pretty(&new_cfg) {
                            let _ = atomic_write_str_with_backup(&cfg_path, &json);
                        }
                    });
                    last_system_notice = if new_cfg.enabled {
                        if new_cfg.game_only_process_loopback {
                            "Audio-to-Haptics enabled (Linked Game Audio mode)".to_string()
                        } else {
                            "Audio-to-Haptics enabled (Full PC System Audio mode)".to_string()
                        }
                    } else {
                        "Audio-to-Haptics saved (Off)".to_string()
                    };
                }
                EngineCommand::TriggerSpeakerTestChirp { duration_ms } => {
                    audio_engine.trigger_speaker_chirp(duration_ms);
                    last_system_notice =
                        "Playing 48 kHz DualSense USB Speaker sweep (140Hz -> 1.4kHz)".to_string();
                }
                EngineCommand::RefreshAudioDoctor => {
                    // FIX #32: Offload COM Audio Doctor inspection off the input loop.
                    let tx_async = cmd_tx.clone();
                    thread::spawn(move || {
                        let doc = inspect_usb_audio_topology().ok();
                        let muted = get_windows_default_mic_mute().ok();
                        let _ = tx_async.send(EngineCommand::InternalAudioDoctorUpdated {
                            doctor: doc,
                            mic_muted: muted,
                            notice: None,
                        });
                    });
                }
                EngineCommand::RunAudioDoctorFix => {
                    let tx_async = cmd_tx.clone();
                    thread::spawn(move || {
                        let notice = match apply_one_click_audio_doctor_fix() {
                            Ok(msg) => Some(msg),
                            Err(e) => Some(format!("Audio Doctor error: {e}")),
                        };
                        let doc = inspect_usb_audio_topology().ok();
                        let muted = get_windows_default_mic_mute().ok();
                        let _ = tx_async.send(EngineCommand::InternalAudioDoctorUpdated {
                            doctor: doc,
                            mic_muted: muted,
                            notice,
                        });
                    });
                }
                EngineCommand::SampleMicrophoneLevel { duration_ms } => {
                    // FIX #32: Offload blocking WASAPI mic sampling off the input loop.
                    let tx_async = cmd_tx.clone();
                    thread::spawn(move || {
                        if let Ok(reading) = sample_default_microphone_level(duration_ms) {
                            let _ = tx_async.send(EngineCommand::InternalMicLevelSampled(reading));
                        }
                    });
                }
                EngineCommand::ToggleWindowsMicMute => {
                    let tx_async = cmd_tx.clone();
                    thread::spawn(move || {
                        let res = toggle_windows_default_mic_mute();
                        let _ = tx_async.send(EngineCommand::InternalMicMuteResult(res));
                    });
                }
                EngineCommand::InternalMicLevelSampled(reading) => {
                    mic_level = reading;
                    last_system_notice = format!(
                        "Mic level: {:.1} dBFS ({})",
                        reading.db_fs,
                        if reading.signal_present {
                            "Signal Detected"
                        } else {
                            "Quiet / Muted"
                        }
                    );
                }
                EngineCommand::InternalMicMuteResult(res) => {
                    apply_windows_mic_mute_result(
                        &mut slots,
                        &mut windows_mic_muted,
                        &mut last_system_notice,
                        res,
                    );
                }
                EngineCommand::InternalAudioDoctorUpdated {
                    doctor,
                    mic_muted,
                    notice,
                } => {
                    audio_doctor = doctor;
                    windows_mic_muted = mic_muted;
                    if let Some(msg) = notice {
                        last_system_notice = msg;
                    }
                }
                EngineCommand::CaptureBeforeRepairBaseline { slot } => {
                    if let Some(s) = slots.iter().find(|s| s.slot_index == slot) {
                        let snap = s.build_snapshot(&profiles, now_sec);
                        let cert =
                            QcCertificate::from_slot(snap, RepairShopMetadata::default(), None);
                        before_repair_baselines.insert(s.id_key.clone(), cert);
                        let app_copy = appdata_dir.clone();
                        let map_copy = before_repair_baselines.clone();
                        disk_saver.enqueue(move || {
                            save_before_repair_baselines(&app_copy, &map_copy);
                        });
                        last_system_notice = format!(
                            "Saved 'Before Repair' baseline on disk for '{}'",
                            s.display_name
                        );
                    } else {
                        last_system_notice =
                            "Connect a controller before capturing a Before-Repair baseline"
                                .to_string();
                    }
                }
                EngineCommand::ExportQcCertificate {
                    slot,
                    metadata,
                    out_dir,
                } => {
                    let cert = if let Some(s) = slots.iter().find(|s| s.slot_index == slot) {
                        let snap = s.build_snapshot(&profiles, now_sec);
                        let prev_base = before_repair_baselines.get(&s.id_key);
                        QcCertificate::from_slot(snap, metadata, prev_base)
                    } else {
                        QcCertificate::build_untested_placeholder(metadata)
                    };

                    match export_qc_bundle(&cert, &out_dir) {
                        Ok(paths) => {
                            let app_copy = appdata_dir.clone();
                            let cert_copy = cert.clone();
                            disk_saver.enqueue(move || {
                                append_qc_history(&app_copy, &cert_copy);
                            });
                            let html_str = paths.html_path.to_string_lossy().into_owned();
                            last_system_notice = format!("Exported QC Certificate -> {html_str}");
                            last_exported_qc_html = Some(html_str);
                        }
                        Err(e) => {
                            last_system_notice = format!("QC export failed: {e}");
                        }
                    }
                }
                EngineCommand::StepHardwareStickCalibration { slot, action } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot) {
                        handle_stick_calibration_step(s, action);
                    }
                }
                EngineCommand::TriggerGyro360TestSpin {
                    counts,
                    delay_ms,
                    duration_ms,
                } => {
                    if let Some(prev) = gyro_spin_cancel.take() {
                        prev.store(true, Ordering::SeqCst);
                    }
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    gyro_spin_cancel = Some(Arc::clone(&cancel_flag));
                    let tx_spin = cmd_tx.clone();
                    let run_spin = Arc::clone(&running);
                    let clamped_counts = counts.clamp(
                        crate::profiles::GYRO_COUNTS_MIN,
                        crate::profiles::GYRO_COUNTS_MAX,
                    );
                    last_system_notice = format!(
                        "Gyro 360 test spin armed ({:.0} counts in {:.1}s) - click into your game window",
                        clamped_counts,
                        (delay_ms as f64) / 1000.0
                    );
                    let _ = thread::Builder::new()
                        .name("auraforge-gyro-360-spin".to_string())
                        .spawn(move || {
                            let mut waited = 0u64;
                            while waited < delay_ms {
                                if cancel_flag.load(Ordering::Relaxed)
                                    || !run_spin.load(Ordering::Relaxed)
                                {
                                    return;
                                }
                                let slice = (delay_ms - waited).min(25);
                                thread::sleep(Duration::from_millis(slice));
                                waited += slice;
                            }
                            if cancel_flag.load(Ordering::Relaxed)
                                || !run_spin.load(Ordering::Relaxed)
                            {
                                return;
                            }
                            let step_count = (duration_ms / 10).clamp(10, 120) as usize;
                            let steps = crate::profiles::plan_gyro_360_spin_steps(
                                clamped_counts,
                                step_count,
                            );
                            let mut si = Win32SendInput::new();
                            for dx in steps {
                                if cancel_flag.load(Ordering::Relaxed)
                                    || !run_spin.load(Ordering::Relaxed)
                                {
                                    return;
                                }
                                if dx != 0 {
                                    let _ = si.move_relative_float(dx as f64, 0.0);
                                }
                                thread::sleep(Duration::from_millis(10));
                            }
                            let _ = tx_spin.send(EngineCommand::InternalGyro360SpinNotice(format!(
                                "Completed 360 test spin ({:.0} counts) - nudge or set Observed Turn if camera over/undershot",
                                clamped_counts
                            )));
                        });
                }
                EngineCommand::CancelGyro360TestSpin => {
                    if let Some(flag) = gyro_spin_cancel.take() {
                        flag.store(true, Ordering::SeqCst);
                    }
                    last_system_notice = "Cancelled Gyro 360 test spin".to_string();
                }
                EngineCommand::InternalGyro360SpinNotice(msg) => {
                    last_system_notice = msg;
                }
            }
        }

        if !running.load(Ordering::Relaxed) {
            break;
        }

        if let Some(live_pid) = watched_live_game_pid {
            if now.duration_since(last_game_exit_probe) >= Duration::from_secs(1) {
                last_game_exit_probe = now;
                if !is_win32_process_alive(live_pid) {
                    watched_live_game_pid = None;
                    active_game_pid = 0;
                    audio_engine.set_target_game_pid(0);
                    let restored = restore_pre_game_profiles(
                        &profiles,
                        &mut slots,
                        &mut standby_profile_idx,
                        &mut standby_pre_game_profile_idx,
                        &mut last_system_notice,
                    );
                    let stopped_vp = auto_stop_virtual_pads_after_game_exit(
                        &mut slots,
                        &mut hidhide,
                        &mut slot_send_inputs,
                        &mut reconnect_memory,
                        &mut last_system_notice,
                    );
                    if restored || stopped_vp {
                        commands_processed = true;
                    }
                }
            }
        }

        let dsx_snap = dsx_server.as_ref().map(|s| s.snapshot());
        let (dsx_pkts, dsx_live) = match &dsx_snap {
            Some(sn) => (sn.packets_received, sn.any_live(Instant::now(), dsx_timeout)),
            None => (0, false),
        };

        if commands_processed {
            sync_running_virtual_pads(
                &mut slots,
                &profiles,
                &mut vigem_bus,
                &mut hidhide,
                &mut reconnect_memory,
            );
            last_ui_publish = Instant::now();
            publish_ui_snapshot(
                &snapshot_swap,
                active_slot_idx,
                &slots,
                &profiles,
                &known_map,
                &driver_health,
                chatter_cfg,
                ExtraUiState {
                    standby_profile_idx,
                    foreground_exe: &foreground_exe,
                    foreground_pid,
                    dsx_udp_port: dsx_port,
                    dsx_udp_packets: dsx_pkts,
                    dsx_udp_override_active: dsx_live,
                    audio_haptics: audio_haptics_cfg,
                    audio_doctor: &audio_doctor,
                    mic_level,
                    windows_mic_muted,
                    has_before_repair_baseline: active_slot_has_baseline(
                        &slots,
                        active_slot_idx,
                        &before_repair_baselines,
                    ),
                    last_exported_qc_html: &last_exported_qc_html,
                    last_system_notice: &last_system_notice,
                },
                now_sec,
            );
        }

        // FIX #32 & #53: Event-driven scans via WM_DEVICECHANGE / Re-Probe; only poll periodically when idle (0 pads).
        let should_scan = rescan_requested.swap(false, Ordering::Relaxed)
            || (slots.is_empty() && now.duration_since(last_scan) >= Duration::from_secs(3));

        if should_scan {
            last_scan = Instant::now();
            let api_opt = HidApi::new().ok();
            driver_health = build_driver_health(&hidhide, api_opt.as_ref());
            if let Some(api) = api_opt.as_ref() {
                let init_prof = standby_profile_idx.min(profiles.len().saturating_sub(1));
                discover_and_promote_slots(
                    api,
                    &mut slots,
                    &mut known_map,
                    &appdata_dir,
                    &disk_saver,
                    &io_event_tx,
                    init_prof,
                    &profiles,
                    &mut vigem_bus,
                    &mut hidhide,
                    &reconnect_memory,
                    &mut idle_parked_bt_ids,
                );
            }
        }

        if let Some(srv) = &dsx_server {
            if let Some(s0) = slots.first() {
                srv.sync_telemetry_for_replies(true, s0.battery_pct);
            } else {
                srv.sync_telemetry_for_replies(false, 0);
            }
        }

        let bt_audio_motors = audio_engine.bluetooth_haptic_motors();
        let mut disconnected_slot_ids: Vec<usize> = Vec::new();
        let mut b16_toggle_requested = false;

        for io_ev in io_events {
            match io_ev {
                SlotIoEvent::CalibrationError {
                    slot_index,
                    message,
                } => {
                    if let Some(s) = slots.iter_mut().find(|s| s.slot_index == slot_index) {
                        s.status_message = message;
                    }
                }
                SlotIoEvent::Disconnected { slot_index } => {
                    if !disconnected_slot_ids.contains(&slot_index) {
                        disconnected_slot_ids.push(slot_index);
                    }
                }
                SlotIoEvent::Frame {
                    slot_index,
                    outcome,
                } => {
                    let Some(slot) = slots.iter_mut().find(|s| s.slot_index == slot_index) else {
                        continue;
                    };
                    let prev_prof_idx = slot.profile_idx;
                    let slot_dsx_ov = dsx_snap.as_ref().and_then(|sn| {
                        let ov = sn.slots.get(slot.slot_index)?;
                        ov.is_live(Instant::now(), dsx_timeout).then_some(ov)
                    });
                    let slot_si =
                        &mut slot_send_inputs[slot.slot_index.min(MAX_CONTROLLER_SLOTS - 1)];

                    match outcome {
                        GamepadReadOutcome::DualSense {
                            frame,
                            clock_jitter,
                            transport_hint,
                        } => {
                            slot.is_bluetooth = frame.is_bluetooth;
                            slot.battery_pct = frame.battery_pct;
                            slot.battery_state = format!("{:?}", frame.battery_state);
                            slot.transport_hint = transport_hint;
                            let sensor_dt_sec = clock_jitter.map(|c| c.sensor_dt_ms / 1000.0);
                            let unified =
                                UnifiedPadInput::from_dualsense(&frame, now_sec, sensor_dt_sec);
                            if slot.ingest_unified_frame(
                                &unified,
                                clock_jitter,
                                &profiles,
                                &chatter_cfg,
                                slot_si,
                                slot_dsx_ov,
                                bt_audio_motors,
                            ) {
                                b16_toggle_requested = true;
                            }
                        }
                        GamepadReadOutcome::DualShock4 {
                            frame,
                            sensor_dt_sec,
                        } => {
                            slot.is_bluetooth = frame.is_bluetooth;
                            slot.battery_pct = frame.battery_pct;
                            slot.battery_state = format!("{:?}", frame.battery_state);
                            let unified = UnifiedPadInput::from_ds4(&frame, now_sec, sensor_dt_sec);
                            if slot.ingest_unified_frame(
                                &unified,
                                None,
                                &profiles,
                                &chatter_cfg,
                                slot_si,
                                slot_dsx_ov,
                                bt_audio_motors,
                            ) {
                                b16_toggle_requested = true;
                            }
                        }
                        _ => {}
                    }

                    if let Some(rec) = known_map.get_mut(&slot.id_key) {
                        if rec.last_battery_pct != slot.battery_pct {
                            rec.last_battery_pct = slot.battery_pct;
                        }
                    }

                    if slot.profile_idx != prev_prof_idx {
                        slot.last_activity_at = Instant::now();
                        sync_single_slot_virtual_pad(
                            slot,
                            &profiles,
                            &mut vigem_bus,
                            &mut hidhide,
                            &mut reconnect_memory,
                        );
                    }
                }
            }
        }

        // FIX #34: Wireless Bluetooth Idle Auto-Disconnect when idle_disconnect_min > 0.
        let now_idle_chk = Instant::now();
        let mut idle_timed_out: Vec<(usize, u32)> = Vec::new();
        for s in &slots {
            let idle_min = profiles
                .get(s.profile_idx)
                .map(|p| p.idle_disconnect_min)
                .unwrap_or(0);
            if has_exceeded_idle_timeout(
                s.is_bluetooth,
                idle_min,
                now_idle_chk.saturating_duration_since(s.last_activity_at),
            ) {
                idle_timed_out.push((s.slot_index, idle_min));
            }
        }
        for (timed_slot_idx, idle_min) in idle_timed_out {
            if let Some(pos) = slots.iter().position(|s| s.slot_index == timed_slot_idx) {
                let mut removed = slots.remove(pos);
                let was_running = removed.virtual_pad.is_some();
                reconnect_memory.insert(
                    removed.id_key.clone(),
                    ReconnectSlotState {
                        profile_idx: removed.profile_idx,
                        virtual_pad_active: was_running,
                    },
                );
                if let Some(mut io) = removed.io.take() {
                    io.send(SlotIoCommand::PowerOffOutputs);
                    io.shutdown(false);
                }
                if let Some(mut vp) = removed.virtual_pad.take() {
                    vp.unplug();
                }
                if !removed.device_path.is_empty() {
                    let _ = hidhide.uncloak_hid_path(&removed.device_path);
                }
                if let Some(si) = slot_send_inputs.get_mut(removed.slot_index) {
                    si.release_all();
                }
                let radio_off = try_bluetooth_radio_disconnect(&removed.mac_address);
                idle_parked_bt_ids.insert(removed.id_key.clone());
                last_system_notice = if radio_off {
                    format!(
                        "Idle timeout ({idle_min}m): powered off '{}' over Bluetooth",
                        removed.display_name
                    )
                } else {
                    format!(
                        "Idle timeout ({idle_min}m): parked '{}' (click Scan for Controllers to resume)",
                        removed.display_name
                    )
                };
            }
        }

        if b16_toggle_requested {
            let tx_async = cmd_tx.clone();
            thread::spawn(move || {
                let res = toggle_windows_default_mic_mute();
                let _ = tx_async.send(EngineCommand::InternalMicMuteResult(res));
            });
        }

        for disc_slot_idx in disconnected_slot_ids {
            if let Some(pos) = slots.iter().position(|s| s.slot_index == disc_slot_idx) {
                let mut removed = slots.remove(pos);
                let was_running = removed.virtual_pad.is_some();
                reconnect_memory.insert(
                    removed.id_key.clone(),
                    ReconnectSlotState {
                        profile_idx: removed.profile_idx,
                        virtual_pad_active: was_running,
                    },
                );
                if let Some(mut io) = removed.io.take() {
                    io.shutdown(false);
                }
                if let Some(mut vp) = removed.virtual_pad.take() {
                    vp.unplug();
                }
                if !removed.device_path.is_empty() {
                    let _ = hidhide.uncloak_hid_path(&removed.device_path);
                }
                if let Some(si) = slot_send_inputs.get_mut(removed.slot_index) {
                    si.release_all();
                }
                rescan_requested.store(true, Ordering::SeqCst);
            }
        }
        if slots.is_empty() {
            let _ = hidhide.uncloak_owned();
        }

        let publish_interval = if ui_visible.load(Ordering::Relaxed) {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(2000)
        };
        if Instant::now().duration_since(last_ui_publish) >= publish_interval {
            last_ui_publish = Instant::now();
            let dsx_snap_now = dsx_server.as_ref().map(|s| s.snapshot());
            let (pkts_now, live_now) = match &dsx_snap_now {
                Some(sn) => (sn.packets_received, sn.any_live(Instant::now(), dsx_timeout)),
                None => (0, false),
            };
            publish_ui_snapshot(
                &snapshot_swap,
                active_slot_idx,
                &slots,
                &profiles,
                &known_map,
                &driver_health,
                chatter_cfg,
                ExtraUiState {
                    standby_profile_idx,
                    foreground_exe: &foreground_exe,
                    foreground_pid,
                    dsx_udp_port: dsx_port,
                    dsx_udp_packets: pkts_now,
                    dsx_udp_override_active: live_now,
                    audio_haptics: audio_haptics_cfg,
                    audio_doctor: &audio_doctor,
                    mic_level,
                    windows_mic_muted,
                    has_before_repair_baseline: active_slot_has_baseline(
                        &slots,
                        active_slot_idx,
                        &before_repair_baselines,
                    ),
                    last_exported_qc_html: &last_exported_qc_html,
                    last_system_notice: &last_system_notice,
                },
                now_sec,
            );
        }
    }

    audio_engine.stop();
    if let Some(mut srv) = dsx_server.take() {
        srv.stop();
    }
    for si in &mut slot_send_inputs {
        si.release_all();
    }
    for mut s in slots {
        if let Some(mut io) = s.io.take() {
            io.shutdown(true);
        }
        if let Some(mut vp) = s.virtual_pad.take() {
            vp.unplug();
        }
    }
    let _ = hidhide.uncloak_owned();
    disk_saver.flush_and_stop();
}

fn enqueue_profiles_save(
    saver: &DiskSaveWorker,
    appdata_dir: &Path,
    profiles: &[ControllerProfile],
) {
    let dir = appdata_dir.to_path_buf();
    let cloned = profiles.to_vec();
    saver.enqueue(move || {
        let _ = save_v3_profiles(&dir, &cloned);
    });
}

fn enqueue_known_save(
    saver: &DiskSaveWorker,
    appdata_dir: &Path,
    known_map: &BTreeMap<String, KnownControllerRecord>,
) {
    let dir = appdata_dir.to_path_buf();
    let cloned = known_map.clone();
    saver.enqueue(move || {
        save_known_controllers(&dir, &cloned);
    });
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(
        dw_desired_access: u32,
        b_inherit_handle: i32,
        dw_process_id: u32,
    ) -> *mut std::ffi::c_void;
    fn GetExitCodeProcess(h_process: *mut std::ffi::c_void, lp_exit_code: *mut u32) -> i32;
    fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(
        h_module: *mut std::ffi::c_void,
        lp_proc_name: *const u8,
    ) -> *const std::ffi::c_void;
    fn DeviceIoControl(
        h_device: *mut std::ffi::c_void,
        dw_io_control_code: u32,
        lp_in_buffer: *const std::ffi::c_void,
        n_in_buffer_size: u32,
        lp_out_buffer: *mut std::ffi::c_void,
        n_out_buffer_size: u32,
        lp_bytes_returned: *mut u32,
        lp_overlapped: *mut std::ffi::c_void,
    ) -> i32;
}

pub fn apply_dsx_trigger_threshold(raw_norm: f64, threshold_u8: Option<u8>) -> f64 {
    match threshold_u8 {
        Some(t) if t > 0 => {
            let cap = ((t as f64) / 255.0).clamp(0.05, 1.0);
            (raw_norm.clamp(0.0, 1.0) / cap).clamp(0.0, 1.0)
        }
        _ => raw_norm,
    }
}

pub fn transport_matches_preference(is_bluetooth: bool, pref: TransportPreference) -> bool {
    match pref {
        TransportPreference::Any => true,
        TransportPreference::UsbOnly => !is_bluetooth,
        TransportPreference::BluetoothOnly => is_bluetooth,
    }
}

pub fn has_exceeded_idle_timeout(
    is_bluetooth: bool,
    idle_disconnect_min: u32,
    idle_elapsed: Duration,
) -> bool {
    is_bluetooth
        && idle_disconnect_min > 0
        && idle_elapsed >= Duration::from_secs((idle_disconnect_min as u64) * 60)
}

pub fn parse_mac_to_bth_addr_u64(mac: &str) -> Option<u64> {
    let hex: String = mac
        .chars()
        .filter(|c| *c != ':' && *c != '-')
        .collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let val = u64::from_str_radix(&hex, 16).ok()?;
    (val != 0).then_some(val)
}

fn try_bluetooth_radio_disconnect(mac: &str) -> bool {
    #[repr(C)]
    struct BluetoothFindRadioParams {
        dw_size: u32,
    }
    type FindFirstRadioFn = unsafe extern "system" fn(
        params: *const BluetoothFindRadioParams,
        out_radio: *mut *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
    type FindNextRadioFn = unsafe extern "system" fn(
        h_find: *mut std::ffi::c_void,
        out_radio: *mut *mut std::ffi::c_void,
    ) -> i32;
    type FindRadioCloseFn = unsafe extern "system" fn(h_find: *mut std::ffi::c_void) -> i32;

    const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x0041_000C;

    let Some(mut bth_addr) = parse_mac_to_bth_addr_u64(mac) else {
        return false;
    };
    let dll_w: Vec<u16> = "BluetoothApis.dll"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let h_mod = unsafe { LoadLibraryW(dll_w.as_ptr()) };
    if h_mod.is_null() {
        return false;
    }
    let p_first = unsafe { GetProcAddress(h_mod, b"BluetoothFindFirstRadio\0".as_ptr()) };
    let p_next = unsafe { GetProcAddress(h_mod, b"BluetoothFindNextRadio\0".as_ptr()) };
    let p_close = unsafe { GetProcAddress(h_mod, b"BluetoothFindRadioClose\0".as_ptr()) };
    if p_first.is_null() || p_next.is_null() || p_close.is_null() {
        return false;
    }
    let find_first: FindFirstRadioFn = unsafe { std::mem::transmute(p_first) };
    let find_next: FindNextRadioFn = unsafe { std::mem::transmute(p_next) };
    let find_close: FindRadioCloseFn = unsafe { std::mem::transmute(p_close) };

    let params = BluetoothFindRadioParams { dw_size: 4 };
    let mut h_radio: *mut std::ffi::c_void = std::ptr::null_mut();
    let h_find = unsafe { find_first(&params, &mut h_radio) };
    if h_find.is_null() {
        return false;
    }

    let mut disconnected = false;
    loop {
        if !h_radio.is_null() {
            let mut returned: u32 = 0;
            let ok = unsafe {
                DeviceIoControl(
                    h_radio,
                    IOCTL_BTH_DISCONNECT_DEVICE,
                    (&mut bth_addr as *mut u64) as *const std::ffi::c_void,
                    8,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            unsafe {
                let _ = CloseHandle(h_radio);
            }
            if ok != 0 {
                disconnected = true;
                break;
            }
        }
        h_radio = std::ptr::null_mut();
        if unsafe { find_next(h_find, &mut h_radio) } == 0 {
            break;
        }
    }
    unsafe {
        let _ = find_close(h_find);
    }
    disconnected
}

fn resolve_preferred_profile_idx(
    known_map: &BTreeMap<String, KnownControllerRecord>,
    id_key: &str,
    is_bt: bool,
    profiles: &[ControllerProfile],
) -> Option<usize> {
    let rec = known_map.get(id_key)?;
    let target_name = if is_bt {
        rec.preferred_bt_profile.as_deref()?
    } else {
        rec.preferred_usb_profile.as_deref()?
    };
    let clean = target_name.trim();
    if clean.is_empty() {
        return None;
    }
    profiles.iter().position(|p| {
        p.name.eq_ignore_ascii_case(clean)
            && transport_matches_preference(is_bt, p.transport_preference)
    })
}

pub fn import_profiles_from_file_content(
    fallback_name: &str,
    ext_lower: &str,
    content: &str,
) -> Result<Vec<ControllerProfile>, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("File is empty".to_string());
    }
    if ext_lower == "xml" || trimmed.starts_with('<') {
        return import_ds4windows_xml(fallback_name, trimmed).map(|p| vec![p]);
    }
    let val: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON: {e}"))?;
    if let Some(obj) = val.as_object() {
        let looks_like_dsx = obj.contains_key("ProfileName")
            || obj.contains_key("LeftTriggerMode")
            || obj.contains_key("RightTriggerMode")
            || obj.contains_key("ControllerEmulation")
            || obj.contains_key("VirtualController")
            || obj.contains_key("LedRed");
        if looks_like_dsx {
            return import_dsx_json(fallback_name, trimmed).map(|p| vec![p]);
        }
        let looks_like_v3 = obj.contains_key("output_target")
            || obj.contains_key("left_stick")
            || obj.contains_key("right_stick")
            || obj.contains_key("l2_effect")
            || obj.contains_key("bindings");
        if looks_like_v3 {
            let prof: ControllerProfile = serde_json::from_value(val)
                .map_err(|e| format!("Invalid AURAForge v3 profile JSON: {e}"))?;
            return Ok(vec![prof]);
        }
        return import_dsx_json(fallback_name, trimmed).map(|p| vec![p]);
    }
    if let Some(arr) = val.as_array() {
        let looks_like_v2 = arr.first().and_then(|v| v.as_object()).is_some_and(|o| {
            o.contains_key("output_mode") || o.contains_key("ls_deadzone") || o.contains_key("remaps")
        });
        if looks_like_v2 {
            return import_python_v2_profiles_json(trimmed);
        }
        let list: Vec<ControllerProfile> = serde_json::from_value(val)
            .map_err(|e| format!("Invalid profile list JSON: {e}"))?;
        return Ok(list);
    }
    Err("Unsupported profile file structure".to_string())
}

fn is_win32_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    const PROCESS_QUERY_LIMITED_INFO: u32 = 0x1000;
    const STILL_ACTIVE_CODE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFO, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        let _ = CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE_CODE
    }
}

fn adjust_index_after_delete(cur: usize, deleted: usize, new_len: usize) -> usize {
    if new_len == 0 {
        0
    } else if cur > deleted {
        (cur - 1).min(new_len - 1)
    } else {
        cur.min(new_len - 1)
    }
}

/// FIX #23: Allocates the lowest unused controller slot index in `0..MAX_CONTROLLER_SLOTS`.
fn allocate_free_slot_index(slots: &[ActiveSlot]) -> usize {
    (0..MAX_CONTROLLER_SLOTS)
        .find(|&idx| !slots.iter().any(|existing| existing.slot_index == idx))
        .unwrap_or(slots.len())
}

#[allow(clippy::too_many_arguments)]
fn apply_foreground_profile_transition(
    exe_name: &str,
    pid: u32,
    profiles: &[ControllerProfile],
    slots: &mut [ActiveSlot],
    standby_profile_idx: &mut usize,
    standby_pre_game: &mut Option<usize>,
    active_game_pid: &mut u32,
    watched_live_game_pid: &mut Option<u32>,
    last_system_notice: &mut String,
) {
    if let Some(match_idx) = profiles.iter().position(|p| p.matches_executable(exe_name)) {
        if pid != 0 {
            *active_game_pid = pid;
            if is_win32_process_alive(pid) {
                *watched_live_game_pid = Some(pid);
            }
        }
        if standby_pre_game.is_none() && *standby_profile_idx != match_idx {
            *standby_pre_game = Some(*standby_profile_idx);
        }
        *standby_profile_idx = match_idx;

        for s in slots.iter_mut() {
            let slot_match = profiles
                .iter()
                .position(|p| {
                    p.matches_executable(exe_name)
                        && transport_matches_preference(s.is_bluetooth, p.transport_preference)
                })
                .unwrap_or(match_idx);
            if s.pre_game_profile_idx.is_none() && s.profile_idx != slot_match {
                s.pre_game_profile_idx = Some(s.profile_idx);
            }
            s.profile_idx = slot_match;
            s.status_message = format!(
                "Auto-switched to '{}' ({exe_name})",
                profiles[slot_match].name
            );
        }
        *last_system_notice = format!("Auto-switched to '{}' ({exe_name})", profiles[match_idx].name);
    } else {
        if *active_game_pid != 0 && !is_win32_process_alive(*active_game_pid) {
            *active_game_pid = 0;
            *watched_live_game_pid = None;
        }
        let _ = restore_pre_game_profiles(
            profiles,
            slots,
            standby_profile_idx,
            standby_pre_game,
            last_system_notice,
        );
    }
}

fn restore_pre_game_profiles(
    profiles: &[ControllerProfile],
    slots: &mut [ActiveSlot],
    standby_profile_idx: &mut usize,
    standby_pre_game: &mut Option<usize>,
    last_system_notice: &mut String,
) -> bool {
    if profiles.is_empty() {
        return false;
    }
    let max_idx = profiles.len() - 1;
    let mut restored_name: Option<String> = None;
    if let Some(prev) = standby_pre_game.take() {
        let clamped = prev.min(max_idx);
        *standby_profile_idx = clamped;
        restored_name = Some(profiles[clamped].name.clone());
    }
    for s in slots.iter_mut() {
        if let Some(prev) = s.pre_game_profile_idx.take() {
            let clamped = prev.min(max_idx);
            s.profile_idx = clamped;
            s.status_message = format!("Restored '{}'", profiles[clamped].name);
            restored_name = Some(profiles[clamped].name.clone());
        }
    }
    if let Some(name) = restored_name {
        *last_system_notice = format!("Restored previous profile '{name}'");
        true
    } else {
        false
    }
}

fn apply_windows_mic_mute_result(
    slots: &mut [ActiveSlot],
    windows_mic_muted: &mut Option<bool>,
    last_system_notice: &mut String,
    res: Result<bool, String>,
) {
    match res {
        Ok(muted) => {
            *windows_mic_muted = Some(muted);
            let led = if muted {
                MicLedMode::SolidOrange
            } else {
                MicLedMode::Off
            };
            for s in slots.iter_mut() {
                s.mic_led_override = led;
                s.status_message = if muted {
                    "Windows Mic MUTED (Mic LED Orange)".to_string()
                } else {
                    "Windows Mic LIVE".to_string()
                };
            }
            *last_system_notice = if muted {
                "Windows Default Microphone Muted".to_string()
            } else {
                "Windows Default Microphone Unmuted".to_string()
            };
        }
        Err(e) => {
            *last_system_notice = format!("Mic mute unavailable: {e}");
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ReconnectSlotState {
    profile_idx: usize,
    virtual_pad_active: bool,
}

fn sync_single_slot_virtual_pad(
    slot: &mut ActiveSlot,
    profiles: &[ControllerProfile],
    vigem_bus: &mut Option<VigemBusConnection>,
    hidhide: &mut HidHideController,
    reconnect_memory: &mut BTreeMap<String, ReconnectSlotState>,
) {
    let is_active = slot.virtual_pad.is_some();
    reconnect_memory.insert(
        slot.id_key.clone(),
        ReconnectSlotState {
            profile_idx: slot.profile_idx,
            virtual_pad_active: is_active,
        },
    );
    if !is_active {
        return;
    }

    let prof = profiles
        .get(slot.profile_idx)
        .cloned()
        .unwrap_or_default();

    if !slot.device_path.is_empty() {
        if prof.auto_cloak_hidhide {
            let _ = hidhide.cloak_hid_path(&slot.device_path);
        } else {
            let _ = hidhide.uncloak_hid_path(&slot.device_path);
        }
    }

    let current_kind = slot.virtual_pad.as_ref().map(|vp| vp.kind);
    if current_kind != Some(prof.output_target) {
        if let Some(mut old_vp) = slot.virtual_pad.take() {
            old_vp.unplug();
        }
        if vigem_bus.is_none() {
            *vigem_bus = VigemBusConnection::connect().ok();
        }
        if let Some(bus) = vigem_bus.as_ref() {
            let inbox = Arc::clone(&slot.feedback_inbox);
            if let Ok(new_vp) = bus.plugin_target(
                prof.output_target,
                Some(move |ev: GameFeedbackEvent| {
                    if let Ok(mut slot_box) = inbox.lock() {
                        *slot_box = Some(ev);
                    }
                }),
            ) {
                slot.virtual_pad = Some(new_vp);
                slot.status_message = format!("Switched virtual output -> '{}'", prof.name);
            }
        }
    }
}

fn sync_running_virtual_pads(
    slots: &mut [ActiveSlot],
    profiles: &[ControllerProfile],
    vigem_bus: &mut Option<VigemBusConnection>,
    hidhide: &mut HidHideController,
    reconnect_memory: &mut BTreeMap<String, ReconnectSlotState>,
) {
    for slot in slots.iter_mut() {
        sync_single_slot_virtual_pad(slot, profiles, vigem_bus, hidhide, reconnect_memory);
    }
}

/// FIX #68: Auto-starts the virtual controller when a linked game with
/// `auto_start_virtual_pad_with_game == true` opens, and stops it cleanly when that game exits.
#[allow(clippy::too_many_arguments)]
fn sync_auto_virtual_pads_on_foreground_change(
    exe_name: &str,
    linked_game_process_alive: bool,
    profiles: &[ControllerProfile],
    slots: &mut [ActiveSlot],
    vigem_bus: &mut Option<VigemBusConnection>,
    hidhide: &mut HidHideController,
    slot_send_inputs: &mut [Win32SendInput; MAX_CONTROLLER_SLOTS],
    reconnect_memory: &mut BTreeMap<String, ReconnectSlotState>,
    last_system_notice: &mut String,
) {
    if let Some(match_idx) = profiles.iter().position(|p| p.matches_executable(exe_name)) {
        let should_auto_start = profiles
            .get(match_idx)
            .is_some_and(|p| p.auto_start_virtual_pad_with_game);
        if !should_auto_start {
            return;
        }
        if slots.is_empty() {
            *last_system_notice = format!(
                "Auto-switched to '{}' ({exe_name}) - Virtual pad auto-start armed",
                profiles[match_idx].name
            );
            return;
        }
        for s in slots.iter_mut() {
            let prof = profiles.get(s.profile_idx).cloned().unwrap_or_default();
            if !prof.auto_start_virtual_pad_with_game || s.virtual_pad.is_some() {
                continue;
            }
            if vigem_bus.is_none() {
                *vigem_bus = VigemBusConnection::connect().ok();
            }
            if let Some(bus) = vigem_bus.as_ref() {
                if prof.auto_cloak_hidhide && !s.device_path.is_empty() {
                    let _ = hidhide.cloak_hid_path(&s.device_path);
                }
                let inbox = Arc::clone(&s.feedback_inbox);
                if let Ok(vp) = bus.plugin_target(
                    prof.output_target,
                    Some(move |ev: GameFeedbackEvent| {
                        if let Ok(mut slot_box) = inbox.lock() {
                            *slot_box = Some(ev);
                        }
                    }),
                ) {
                    s.virtual_pad = Some(vp);
                    s.auto_started_virtual_pad_for_game = true;
                    reconnect_memory.insert(
                        s.id_key.clone(),
                        ReconnectSlotState {
                            profile_idx: s.profile_idx,
                            virtual_pad_active: true,
                        },
                    );
                    s.status_message =
                        format!("Auto-started virtual pad for '{}' ({exe_name})", prof.name);
                    *last_system_notice = s.status_message.clone();
                }
            }
        }
    } else if !linked_game_process_alive {
        let _ = auto_stop_virtual_pads_after_game_exit(
            slots,
            hidhide,
            slot_send_inputs,
            reconnect_memory,
            last_system_notice,
        );
    }
}

fn auto_stop_virtual_pads_after_game_exit(
    slots: &mut [ActiveSlot],
    hidhide: &mut HidHideController,
    slot_send_inputs: &mut [Win32SendInput; MAX_CONTROLLER_SLOTS],
    reconnect_memory: &mut BTreeMap<String, ReconnectSlotState>,
    last_system_notice: &mut String,
) -> bool {
    let mut stopped_any = false;
    for s in slots.iter_mut() {
        if !s.auto_started_virtual_pad_for_game {
            continue;
        }
        s.auto_started_virtual_pad_for_game = false;
        if let Some(mut vp) = s.virtual_pad.take() {
            vp.unplug();
        }
        if !s.device_path.is_empty() {
            let _ = hidhide.uncloak_hid_path(&s.device_path);
        }
        if let Some(si) = slot_send_inputs.get_mut(s.slot_index) {
            si.release_all();
        }
        s.reset_physical_outputs();
        reconnect_memory.insert(
            s.id_key.clone(),
            ReconnectSlotState {
                profile_idx: s.profile_idx,
                virtual_pad_active: false,
            },
        );
        s.status_message = "Auto-stopped virtual controller (linked game closed)".to_string();
        stopped_any = true;
    }
    if stopped_any {
        *last_system_notice =
            "Linked game closed - auto-stopped virtual controller".to_string();
    }
    stopped_any
}

#[allow(clippy::too_many_arguments)]
fn discover_and_promote_slots(
    api: &HidApi,
    slots: &mut Vec<ActiveSlot>,
    known_map: &mut BTreeMap<String, KnownControllerRecord>,
    appdata_dir: &Path,
    disk_saver: &DiskSaveWorker,
    io_event_tx: &mpsc::Sender<SlotIoEvent>,
    initial_profile_idx: usize,
    profiles: &[ControllerProfile],
    vigem_bus: &mut Option<VigemBusConnection>,
    hidhide: &mut HidHideController,
    reconnect_memory: &BTreeMap<String, ReconnectSlotState>,
    idle_parked_bt_ids: &mut BTreeSet<String>,
) {
    for slot in slots.iter_mut() {
        let allow_usb_upgrade = profiles
            .get(slot.profile_idx)
            .map(|p| p.transport_preference != TransportPreference::BluetoothOnly)
            .unwrap_or(true);
        if slot.is_bluetooth
            && allow_usb_upgrade
            && has_active_usb_candidate(api, Some(&slot.mac_address))
        {
            let empty = BTreeSet::new();
            if let Ok(new_dev) =
                SonyGamepadDevice::open_best_candidate(api, Some(&slot.mac_address), &empty)
            {
                if !new_dev.candidate.is_bluetooth {
                    let new_usb_path = new_dev.candidate.device_path.clone();
                    let is_ds_fam = new_dev.candidate.model.is_dualsense_family();
                    if let Some(mut old_io) = slot.io.take() {
                        old_io.shutdown(false);
                    }
                    slot.is_bluetooth = false;
                    slot.is_dualsense_family = is_ds_fam;
                    slot.device_path = new_usb_path.clone();
                    slot.last_activity_at = Instant::now();
                    slot.io = Some(SlotIoHandle::spawn(
                        slot.slot_index,
                        new_dev,
                        io_event_tx.clone(),
                    ));
                    slot.transport_hint.clear();
                    if slot.pre_game_profile_idx.is_none() {
                        if let Some(pref_usb_idx) =
                            resolve_preferred_profile_idx(known_map, &slot.id_key, false, profiles)
                        {
                            slot.profile_idx = pref_usb_idx;
                        }
                    }
                    if slot.virtual_pad.is_some() {
                        let auto_cloak = profiles
                            .get(slot.profile_idx)
                            .map(|p| p.auto_cloak_hidhide)
                            .unwrap_or(false);
                        if auto_cloak {
                            let _ = hidhide.cloak_hid_path(&new_usb_path);
                        }
                    }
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
        .filter(|s| !s.device_path.is_empty())
        .map(|s| s.device_path.to_ascii_lowercase())
        .collect();

    let scan = enumerate_sony_gamepads(api, None, &claimed_lower);
    if scan.candidates.is_empty() {
        return;
    }

    while slots.len() < MAX_CONTROLLER_SLOTS {
        let Ok(dev) = SonyGamepadDevice::open_best_candidate(api, None, &claimed_lower) else {
            break;
        };

        // FIX #58: Use MAC, serial, or compact hardware key -- never a raw 90-char \\?\HID#... path.
        let id_key = if dev.mac_address != "Unavailable" {
            dev.mac_address.clone()
        } else if !dev.candidate.serial_normalized.is_empty() {
            dev.candidate.serial_normalized.clone()
        } else {
            compact_controller_id_from_path(
                dev.candidate.pid,
                dev.candidate.is_bluetooth,
                &dev.candidate.device_path,
            )
        };

        claimed_lower.insert(dev.candidate.device_path.to_ascii_lowercase());
        if dev.candidate.is_bluetooth && idle_parked_bt_ids.contains(&id_key) {
            continue;
        }
        if !dev.candidate.is_bluetooth {
            idle_parked_bt_ids.remove(&id_key);
        }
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
        let is_ds_fam = dev.candidate.model.is_dualsense_family();
        let is_bt = dev.candidate.is_bluetooth;
        let pid = dev.candidate.pid;
        let dev_mac = dev.mac_address.clone();
        let dev_hid_path = dev.candidate.device_path.clone();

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
        enqueue_known_save(disk_saver, appdata_dir, known_map);

        let mem_opt = reconnect_memory.get(&id_key).copied();
        let restored_prof_idx = mem_opt
            .map(|m| m.profile_idx.min(profiles.len().saturating_sub(1)))
            .or_else(|| resolve_preferred_profile_idx(known_map, &id_key, is_bt, profiles))
            .unwrap_or(initial_profile_idx);

        let next_idx = allocate_free_slot_index(slots);
        let io_handle = SlotIoHandle::spawn(next_idx, dev, io_event_tx.clone());
        let mut new_slot = ActiveSlot::new_synthetic_or_hw(
            next_idx,
            id_key,
            Some(io_handle),
            dev_hid_path.clone(),
            is_ds_fam,
            pid,
            model_name,
            nickname,
            is_bt,
            dev_mac,
            board_rev,
            fw_str,
            restored_prof_idx,
        );

        if mem_opt.map(|m| m.virtual_pad_active).unwrap_or(false) {
            if vigem_bus.is_none() {
                *vigem_bus = VigemBusConnection::connect().ok();
            }
            if let Some(bus) = vigem_bus.as_ref() {
                let prof = profiles
                    .get(restored_prof_idx)
                    .cloned()
                    .unwrap_or_default();
                if prof.auto_cloak_hidhide {
                    let _ = hidhide.cloak_hid_path(&dev_hid_path);
                }
                let inbox = Arc::clone(&new_slot.feedback_inbox);
                if let Ok(vp) = bus.plugin_target(
                    prof.output_target,
                    Some(move |ev: GameFeedbackEvent| {
                        if let Ok(mut slot_box) = inbox.lock() {
                            *slot_box = Some(ev);
                        }
                    }),
                ) {
                    new_slot.virtual_pad = Some(vp);
                    new_slot.status_message = format!("Reconnected & resumed '{}'", prof.name);
                }
            }
        }

        slots.push(new_slot);
    }
}

fn handle_stick_calibration_step(slot: &mut ActiveSlot, cmd: StickCalibCommand) {
    match cmd {
        StickCalibCommand::StartUsbSession => {
            match StickCalibrationSession::new_usb_checked(slot.pid, slot.is_bluetooth) {
                Ok(sess) => {
                    slot.calib_session = Some(sess);
                    slot.calibrated_since_ram_write = false;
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
                slot.calibrated_since_ram_write = false;
                slot.status_message = if sess.needs_power_cycle {
                    "Aborted mid-sampling: unplug and reconnect USB cable to reset sticks"
                        .to_string()
                } else {
                    "Stick calibration closed".to_string()
                };
            }
        }
        StickCalibCommand::CommitPermanentNvs {
            second_confirm_checked,
        } => {
            if !second_confirm_checked {
                slot.status_message =
                    "Confirmation switch is off; permanent NVS flash was not touched.".to_string();
            } else {
                slot.status_message =
                    "Permanent NVS flash write is safety-locked (#42); Temporary RAM calibration remains active until USB unplug."
                        .to_string();
            }
        }
        other => {
            let is_post_ram_calibrated = slot.calibrated_once && slot.calibrated_since_ram_write;
            let l_summary = slot.left_circ.summary();
            let r_summary = slot.right_circ.summary();
            let max_drift = slot.axes[0..4]
                .iter()
                .map(|a| a.drift_pct())
                .fold(0.0f64, f64::max);
            let l_err = l_summary.1.unwrap_or(99.0) as f64;
            let r_err = r_summary.1.unwrap_or(99.0) as f64;

            if matches!(
                other,
                StickCalibCommand::BeginCenterSampling
                    | StickCalibCommand::ApplyCenterToTempRam
                    | StickCalibCommand::BeginRangeSampling
                    | StickCalibCommand::ApplyRangeToTempRam
            ) {
                slot.calibrated_since_ram_write = false;
            }

            if other == StickCalibCommand::ArmFirstNvsConfirmation {
                if !is_post_ram_calibrated {
                    slot.status_message =
                        "Run the 3.0s Hands-Off Check after applying RAM calibration before verifying."
                            .to_string();
                    return;
                }
                if l_summary.0 < 24 || r_summary.0 < 24 {
                    slot.status_message =
                        "Sweep both sticks 360 deg (>= 24/36 sectors) after RAM calibration before verifying."
                            .to_string();
                    return;
                }
            }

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
                StickCalibCommand::ArmFirstNvsConfirmation => sess
                    .verify_ram_sandbox_metrics(max_drift, l_err, r_err)
                    .and_then(|()| sess.arm_first_nvs_confirmation())
                    .map(|()| Vec::new()),
                StickCalibCommand::StartUsbSession
                | StickCalibCommand::AbortSession
                | StickCalibCommand::CommitPermanentNvs { .. } => Ok(Vec::new()),
            };

            match ops_res {
                Ok(ops) => {
                    if !ops.is_empty() {
                        if let Some(io) = slot.io.as_ref() {
                            io.send(SlotIoCommand::RunCalibrationOps(ops));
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

fn active_slot_has_baseline(
    slots: &[ActiveSlot],
    active_slot_idx: usize,
    baselines: &BTreeMap<String, QcCertificate>,
) -> bool {
    if slots.is_empty() {
        return !baselines.is_empty();
    }
    slots
        .iter()
        .find(|s| s.slot_index == active_slot_idx)
        .or_else(|| slots.first())
        .map(|s| baselines.contains_key(&s.id_key))
        .unwrap_or(false)
}

pub fn is_legacy_raw_or_virtual_id_key(id_key: &str) -> bool {
    let t = id_key.trim();
    t.starts_with(r"\\?\")
        || t.starts_with(r"\??\")
        || t.to_ascii_uppercase().starts_with("HID\\")
        || ((t.contains("VID_") || t.contains("PID_")) && has_virtual_pnp_ancestor(t))
}

fn load_known_controllers(appdata_dir: &Path) -> BTreeMap<String, KnownControllerRecord> {
    let p = appdata_dir.join("known_controllers.json");
    let list: Vec<KnownControllerRecord> = read_json_with_backup(&p).unwrap_or_default();
    let orig_len = list.len();
    let map: BTreeMap<String, KnownControllerRecord> = list
        .into_iter()
        .filter(|r| !is_legacy_raw_or_virtual_id_key(&r.id_key))
        .map(|r| (r.id_key.clone(), r))
        .collect();
    if map.len() != orig_len {
        save_known_controllers(appdata_dir, &map);
    }
    map
}

fn save_known_controllers(appdata_dir: &Path, map: &BTreeMap<String, KnownControllerRecord>) {
    let _ = fs::create_dir_all(appdata_dir);
    let list: Vec<&KnownControllerRecord> = map.values().collect();
    if let Ok(txt) = serde_json::to_string_pretty(&list) {
        let _ = atomic_write_str_with_backup(&appdata_dir.join("known_controllers.json"), &txt);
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
    use std::net::UdpSocket;
    use auraforge_protocol::dualsense::{TouchFinger, DUALSENSE_PID};

    fn make_test_slot(idx: usize, mac: &str) -> ActiveSlot {
        ActiveSlot::new_synthetic_or_hw(
            idx,
            mac.to_string(),
            None,
            String::new(),
            true,
            DUALSENSE_PID,
            "Sony DualSense".to_string(),
            "My BDM-050".to_string(),
            true,
            mac.to_string(),
            "BDM-050".to_string(),
            "0x0110002A".to_string(),
            0,
        )
    }

    #[test]
    fn unslop_honest_untested_grades_and_chord_profile_switch() {
        let profiles = crate::profiles::build_builtin_v3_profiles();
        let mut slot = make_test_slot(0, "02:00:00:00:00:01");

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
        let mic_req = slot.ingest_unified_frame(
            &frame,
            None,
            &profiles,
            &chatter,
            &mut send_in,
            None,
            (0, 0),
        );
        assert!(!mic_req);
        assert_eq!(slot.profile_idx, 1);
    }

    #[test]
    fn free_slot_index_reuse_and_ds4_game_lightbar_passthrough() {
        let mut slots = vec![
            make_test_slot(0, "02:00:00:00:00:01"),
            make_test_slot(2, "02:00:00:00:00:03"),
        ];
        // Slot 1 is free, so next controller must reuse 1 instead of colliding with 2 (#23)
        assert_eq!(allocate_free_slot_index(&slots), 1);
        slots.push(make_test_slot(1, "02:00:00:00:00:02"));
        assert_eq!(allocate_free_slot_index(&slots), 3);

        // DS4 game lightbar passthrough forwards GameFeedbackEvent RGB (#53)
        let mut prof = ControllerProfile::default();
        prof.lightbar_mode = LightbarMode::Ds4GamePassthrough;
        slots[0].held_game_ds4_rgb = Some([250, 30, 90]);
        assert_eq!(slots[0].resolve_lightbar_rgb(&prof, 0, None), [250, 30, 90]);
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

    #[test]
    fn supervisor_integrates_dsx_udp_mods_foreground_auto_profile_and_qc_export() {
        let tmp_dir = std::env::temp_dir().join("auraforge_sprint_2b_int_test");
        let _ = fs::remove_dir_all(&tmp_dir);

        let mut sup = EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
        let udp_port = sup.snapshot().dsx_udp_port;
        assert_ne!(udp_port, 0);

        let mut p1 = sup.snapshot().profiles[1].clone();
        p1.linked_executables = vec!["eldenring.exe".to_string()];
        sup.send_command(EngineCommand::UpdateProfile {
            profile_idx: 1,
            profile: p1,
        });
        sup.send_command(EngineCommand::NotifyForegroundProcess {
            pid: 4242,
            exe_name: "eldenring.exe".to_string(),
        });

        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mod_pkt = r#"{"Instructions":[{"type":"TriggerUpdate","parameters":[0,2,"Weapon"]}]}"#;
        client
            .send_to(mod_pkt.as_bytes(), ("127.0.0.1", udp_port))
            .unwrap();

        let qc_dir = tmp_dir.join("reports");
        sup.send_command(EngineCommand::ExportQcCertificate {
            slot: 0,
            metadata: RepairShopMetadata {
                shop_name: "AURAForge Unit Lab".to_string(),
                technician: "Tech-01".to_string(),
                ticket_or_customer: "SPRINT-2B".to_string(),
                notes: String::new(),
                mask_identifier: true,
            },
            out_dir: qc_dir,
        });

        let deadline = Instant::now() + Duration::from_millis(1800);
        let mut ok_all = false;
        while Instant::now() < deadline {
            let s = sup.snapshot();
            if s.foreground_pid == 4242
                && s.foreground_exe == "eldenring.exe"
                && s.dsx_udp_packets >= 1
                && s.dsx_udp_override_active
                && s.last_exported_qc_html.is_some()
            {
                let html_path = s.last_exported_qc_html.as_ref().unwrap();
                assert!(Path::new(html_path).exists());
                ok_all = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(ok_all, "Sprint 2B supervisor integration check timed out");

        sup.shutdown();
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn standby_profile_persistence_delete_shift_and_game_exit_restore() {
        let tmp_dir = std::env::temp_dir().join("auraforge_batch2_viability_test");
        let _ = fs::remove_dir_all(&tmp_dir);

        {
            let mut sup = EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
            sup.send_command(EngineCommand::SelectProfile {
                slot: 0,
                profile_idx: 2,
            });
            sup.send_command(EngineCommand::SetAdaptiveTriggers {
                slot: 0,
                l2: Some(TriggerEffect::Rigid),
                r2: Some(TriggerEffect::preset_by_name("Weapon")),
                intensity: Some(TriggerIntensity::Strong),
            });
            let mut ah = AudioHapticsConfig::default();
            ah.bass_gain = 2.25;
            ah.game_only_process_loopback = false;
            sup.send_command(EngineCommand::SetAudioHapticsConfig(ah));

            let mut p3 = sup.snapshot().profiles[3].clone();
            p3.linked_executables = vec!["notepad.exe".to_string()];
            sup.send_command(EngineCommand::UpdateProfile {
                profile_idx: 3,
                profile: p3,
            });
            sup.send_command(EngineCommand::NotifyForegroundProcess {
                pid: 7777,
                exe_name: "notepad.exe".to_string(),
            });

            let deadline = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < deadline {
                if sup.snapshot().standby_profile_idx == 3 {
                    break;
                }
                thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(sup.snapshot().standby_profile_idx, 3);

            sup.send_command(EngineCommand::NotifyForegroundProcess {
                pid: 1111,
                exe_name: "explorer.exe".to_string(),
            });
            let deadline2 = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < deadline2 {
                if sup.snapshot().standby_profile_idx == 2 {
                    break;
                }
                thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(sup.snapshot().standby_profile_idx, 2);

            let expected_name = sup.snapshot().profiles[2].name.clone();
            sup.send_command(EngineCommand::DeleteProfile { profile_idx: 0 });
            let deadline3 = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < deadline3 {
                if sup.snapshot().standby_profile_idx == 1 {
                    break;
                }
                thread::sleep(Duration::from_millis(15));
            }
            assert_eq!(sup.snapshot().profiles[1].name, expected_name);
            sup.shutdown();
        }

        let mut sup2 = EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
        let snap2 = sup2.snapshot();
        assert_eq!(snap2.profiles[1].l2_effect, TriggerEffect::Rigid);
        assert_eq!(snap2.profiles[1].trigger_intensity, TriggerIntensity::Strong);
        assert!((snap2.audio_haptics.bass_gain - 2.25).abs() < 0.01);
        assert!(!snap2.audio_haptics.game_only_process_loopback);
        sup2.shutdown();

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn auto_start_virtual_pad_with_linked_game_keeps_alive_on_alt_tab_and_stops_on_exit() {
        let tmp_dir = std::env::temp_dir().join("auraforge_fix68_auto_vpad_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).unwrap();

        let mut profiles = crate::profiles::build_builtin_v3_profiles();
        profiles[1].linked_executables = vec!["eldenring.exe".to_string()];
        profiles[1].auto_start_virtual_pad_with_game = true;

        let mut slot = make_test_slot(0, "02:00:00:00:00:68");
        slot.auto_started_virtual_pad_for_game = true;
        let mut slots = vec![slot];
        let mut hidhide = HidHideController::new(tmp_dir.join("hidhide_state.json"));
        let mut send_inputs: [Win32SendInput; MAX_CONTROLLER_SLOTS] =
            std::array::from_fn(|_| Win32SendInput::new());
        let mut reconnect_mem: BTreeMap<String, ReconnectSlotState> = BTreeMap::new();
        let mut notice = String::new();
        let mut vigem_none: Option<VigemBusConnection> = None;

        // 1. Alt-Tab to browser while game process is STILL alive -> must NOT stop game virtual pad
        sync_auto_virtual_pads_on_foreground_change(
            "chrome.exe",
            true,
            &profiles,
            &mut slots,
            &mut vigem_none,
            &mut hidhide,
            &mut send_inputs,
            &mut reconnect_mem,
            &mut notice,
        );
        assert!(slots[0].auto_started_virtual_pad_for_game);

        // 2. Game process closes -> auto-stops virtual pad and resets latch
        sync_auto_virtual_pads_on_foreground_change(
            "explorer.exe",
            false,
            &profiles,
            &mut slots,
            &mut vigem_none,
            &mut hidhide,
            &mut send_inputs,
            &mut reconnect_mem,
            &mut notice,
        );
        assert!(!slots[0].auto_started_virtual_pad_for_game);
        assert!(notice.contains("auto-stopped virtual controller"));

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn calibration_safety_gates_reject_uncalibrated_or_incomplete_sweep_and_lock_nvs() {
        let mut usb_slot = make_test_slot(0, "02:00:00:00:00:10");
        usb_slot.is_bluetooth = false;

        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::StartUsbSession);
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::BeginCenterSampling);
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::RecordCenterSample);
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::ApplyCenterToTempRam);
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::BeginRangeSampling);
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::ApplyRangeToTempRam);
        assert_eq!(
            usb_slot.calib_session.as_ref().map(|s| s.stage),
            Some(CalibrationStage::RamSandboxActive)
        );

        // 1. Uncalibrated slot (drift_pct() == 0.0 fallback) must NOT pass verification (#42)
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::ArmFirstNvsConfirmation);
        assert_eq!(
            usb_slot.calib_session.as_ref().map(|s| s.stage),
            Some(CalibrationStage::RamSandboxActive)
        );

        // 2. Stale pre-RAM calibration must NOT pass verification (#42)
        usb_slot.calibrated_once = true;
        usb_slot.calibrated_since_ram_write = false;
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::ArmFirstNvsConfirmation);
        assert_eq!(
            usb_slot.calib_session.as_ref().map(|s| s.stage),
            Some(CalibrationStage::RamSandboxActive)
        );

        // 3. Post-RAM Hands-Off calibration completes, but < 24 circularity sectors still blocks
        for ax in &mut usb_slot.axes[0..4] {
            ax.calib_samples = vec![0.01, -0.01, 0.005];
        }
        usb_slot.finish_hands_off_calibration();
        assert!(usb_slot.calibrated_since_ram_write);
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::ArmFirstNvsConfirmation);
        assert_eq!(
            usb_slot.calib_session.as_ref().map(|s| s.stage),
            Some(CalibrationStage::RamSandboxActive)
        );

        // 4. Fill >= 24 sectors around unit circle -> verification passes to AwaitingSecondNvsConfirmation
        for i in 0..30 {
            let ang = (i as f64) * (std::f64::consts::TAU / 30.0);
            usb_slot.left_circ.record(ang.cos(), ang.sin());
            usb_slot.right_circ.record(ang.cos(), ang.sin());
        }
        handle_stick_calibration_step(&mut usb_slot, StickCalibCommand::ArmFirstNvsConfirmation);
        assert_eq!(
            usb_slot.calib_session.as_ref().map(|s| s.stage),
            Some(CalibrationStage::AwaitingSecondNvsConfirmation)
        );

        // 5. CommitPermanentNvs stays safety-locked (#42) and never transitions to NvsCommitted
        handle_stick_calibration_step(
            &mut usb_slot,
            StickCalibCommand::CommitPermanentNvs {
                second_confirm_checked: true,
            },
        );
        assert_eq!(
            usb_slot.calib_session.as_ref().map(|s| s.stage),
            Some(CalibrationStage::AwaitingSecondNvsConfirmation)
        );
        assert!(usb_slot.status_message.contains("safety-locked"));
    }

    #[test]
    fn dsx_threshold_transport_lock_idle_timeout_profile_import_and_per_pad_memory() {
        // 1. DSX TriggerThreshold scales half-pull (0.51) to 1.0 when threshold == 128 (#34)
        assert!((apply_dsx_trigger_threshold(0.51, Some(128)) - 1.0).abs() < 1e-6);
        assert!((apply_dsx_trigger_threshold(0.40, None) - 0.40).abs() < 1e-6);

        // 2. TransportPreference enforcement (#34)
        assert!(!transport_matches_preference(true, TransportPreference::UsbOnly));
        assert!(!transport_matches_preference(false, TransportPreference::BluetoothOnly));
        assert!(transport_matches_preference(true, TransportPreference::Any));

        let mut usb_only_prof = ControllerProfile::default();
        usb_only_prof.transport_preference = TransportPreference::UsbOnly;
        let profiles = vec![usb_only_prof];
        let mut bt_slot = make_test_slot(0, "02:00:11:22:33:01");
        bt_slot.is_bluetooth = true;
        let mut send_in = Win32SendInput::new();
        let frame = UnifiedPadInput {
            host_time_sec: 0.020,
            sensor_dt_sec: Some(0.004),
            lx: 0.0,
            ly: 0.0,
            rx: 0.0,
            ry: 0.0,
            l2: 0.5,
            r2: 0.5,
            raw_gyro: [0; 3],
            raw_accel: [0, 8192, 0],
            gyro_rad_s: [0.0; 3],
            accel_m_s2: [0.0, 9.81, 0.0],
            roll_deg: 0.0,
            pitch_deg: 0.0,
            touch: [TouchFinger::default(); 2],
            pressed_mask: 0,
        };
        let _ = bt_slot.ingest_unified_frame(
            &frame,
            None,
            &profiles,
            &ChatterConfig::default(),
            &mut send_in,
            None,
            (0, 0),
        );
        assert!(bt_slot.status_message.contains("requires Wired USB"));

        // 3. Bluetooth Idle Auto-Off predicate & BTH_ADDR u64 MAC parser (#34)
        assert!(!has_exceeded_idle_timeout(false, 5, Duration::from_secs(600)));
        assert!(!has_exceeded_idle_timeout(true, 0, Duration::from_secs(600)));
        assert!(has_exceeded_idle_timeout(true, 5, Duration::from_secs(301)));
        assert_eq!(
            parse_mac_to_bth_addr_u64("02:00:11:22:33:01"),
            Some(0x0000_0200_1122_3301)
        );

        // 4. DS4Windows XML & DSX JSON file importer + per-controller USB/BT preferred profiles (#34, #39)
        let tmp_dir = std::env::temp_dir().join("auraforge_batch5_import_and_prefs_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).unwrap();

        let xml_path = tmp_dir.join("ds4w_sample.xml");
        fs::write(
            &xml_path,
            "<DS4Windows><ContType>DS4</ContType><LSDeadZone>12</LSDeadZone><Color>10,200,90</Color></DS4Windows>",
        )
        .unwrap();

        let dsx_path = tmp_dir.join("dsx_sample.json");
        fs::write(
            &dsx_path,
            r#"{"ProfileName":"Imported DSX Rig","LeftTriggerMode":"Rigid","RightTriggerMode":"Weapon","LedRed":240,"LedGreen":80,"LedBlue":20}"#,
        )
        .unwrap();

        let seed_known = vec![KnownControllerRecord {
            id_key: "02:00:11:22:33:01".to_string(),
            nickname: "Bench Pad".to_string(),
            model_name: "Sony DualSense".to_string(),
            board_revision: "BDM-050".to_string(),
            firmware_str: "0x0110002A".to_string(),
            preferred_usb_profile: None,
            preferred_bt_profile: None,
            last_transport: "BT".to_string(),
            last_battery_pct: 80,
            last_seen_unix_sec: 1,
        }];
        fs::write(
            tmp_dir.join("known_controllers.json"),
            serde_json::to_string_pretty(&seed_known).unwrap(),
        )
        .unwrap();

        let mut sup = EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
        sup.send_command(EngineCommand::ImportProfileFromPath(xml_path));
        sup.send_command(EngineCommand::ImportProfileFromPath(dsx_path));
        sup.send_command(EngineCommand::SetControllerPreferredProfiles {
            id_key: "02:00:11:22:33:01".to_string(),
            usb_profile: Some("Imported DSX Rig".to_string()),
            bt_profile: Some("ds4w_sample".to_string()),
        });

        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut imported_ok = false;
        while Instant::now() < deadline {
            let s = sup.snapshot();
            let has_dsx = s.profiles.iter().any(|p| {
                p.name == "Imported DSX Rig"
                    && p.l2_effect == TriggerEffect::Rigid
                    && p.lightbar_rgb == [240, 80, 20]
            });
            let has_xml = s.profiles.iter().any(|p| p.name == "ds4w_sample");
            let saved_prefs = s.known_controllers.iter().any(|k| {
                k.preferred_usb_profile.as_deref() == Some("Imported DSX Rig")
                    && k.preferred_bt_profile.as_deref() == Some("ds4w_sample")
            });
            if has_dsx && has_xml && saved_prefs {
                imported_ok = true;
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        assert!(imported_ok, "Imported DS4W/DSX profiles or per-pad prefs did not persist");

        sup.shutdown();
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn prunes_legacy_raw_hid_paths_and_forgets_controller() {
        let tmp_dir = std::env::temp_dir().join("auraforge_fix58_prune_known_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).unwrap();

        let bogus_key =
            r"\\?\HID#VID_054C&PID_05C4&REV_0100#2&BE03103&0&0000#{4D1E55B2-F16F-11CF-88CB-001111000030}"
                .to_string();
        let seed = vec![
            KnownControllerRecord {
                id_key: bogus_key.clone(),
                nickname: "Phantom ViGEm DS4".to_string(),
                model_name: "Sony DualShock 4 v1".to_string(),
                board_revision: "N/A".to_string(),
                firmware_str: "Hidden".to_string(),
                preferred_usb_profile: None,
                preferred_bt_profile: None,
                last_transport: "USB".to_string(),
                last_battery_pct: 100,
                last_seen_unix_sec: 1,
            },
            KnownControllerRecord {
                id_key: "02:00:11:22:33:01".to_string(),
                nickname: "Real Pad".to_string(),
                model_name: "Sony DualSense".to_string(),
                board_revision: "BDM-050".to_string(),
                firmware_str: "0x0110002A".to_string(),
                preferred_usb_profile: None,
                preferred_bt_profile: None,
                last_transport: "BT".to_string(),
                last_battery_pct: 85,
                last_seen_unix_sec: 2,
            },
        ];
        fs::write(
            tmp_dir.join("known_controllers.json"),
            serde_json::to_string_pretty(&seed).unwrap(),
        )
        .unwrap();

        let mut sup = EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
        let initial_known = sup.snapshot().known_controllers.clone();
        assert!(!initial_known.iter().any(|k| k.id_key == bogus_key));
        assert!(initial_known.iter().any(|k| k.id_key == "02:00:11:22:33:01"));

        sup.send_command(EngineCommand::ForgetKnownController {
            id_key: "02:00:11:22:33:01".to_string(),
        });
        let deadline = Instant::now() + Duration::from_millis(1200);
        while Instant::now() < deadline {
            if !sup
                .snapshot()
                .known_controllers
                .iter()
                .any(|k| k.id_key == "02:00:11:22:33:01")
            {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        assert!(!sup
            .snapshot()
            .known_controllers
            .iter()
            .any(|k| k.id_key == "02:00:11:22:33:01"));

        sup.shutdown();
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}