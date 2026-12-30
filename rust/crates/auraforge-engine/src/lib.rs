//! `auraforge-engine` — Lock-Free 4-Controller Supervisor, Competitive Pro Gyro Mapper,
//! DualSense Edge Paddle Layer, DSX UDP `:6969` Mod Server, Foreground Game Watcher,
//! Windows 11 WASAPI Audio-to-Haptics Bridge, and Offline Vector SVG QC Certificate Exporter.

pub mod dsx_udp;
#[allow(dead_code)]
pub mod game_watcher;
pub mod mapper;
pub mod profiles;
pub mod qc_reports;
pub mod supervisor;

pub use arc_swap::ArcSwap;
pub use auraforge_audio::{
    apply_one_click_audio_doctor_fix, get_windows_default_mic_mute, inspect_usb_audio_topology,
    sample_default_microphone_level, toggle_windows_default_mic_mute, AudioHapticsConfig,
    MicLevelReading, UsbAudioDoctorReport,
};
pub use dsx_udp::{DsxUdpServer, DEFAULT_DSX_UDP_PORT};
pub use game_watcher::{
    inspect_current_foreground_window, ForegroundAppEvent, ForegroundGameWatcher,
};
pub use qc_reports::{
    evaluate_guided_test_steps, export_qc_bundle, GuidedStepStatus, OverallVerdict, QcCertificate,
    QcExportPaths, RepairShopMetadata,
};
pub use supervisor::{
    DiagnosticGrade, EngineCommand, EngineSupervisor, EngineUiSnapshot, SlotSnapshot,
    StickCalibCommand,
};

pub const CRATE_READY: bool = true;