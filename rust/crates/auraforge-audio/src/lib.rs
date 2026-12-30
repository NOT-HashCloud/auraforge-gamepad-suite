//! `auraforge-audio` — Windows 11 Per-Process WASAPI Audio-to-Haptics, 4-Channel DualSense VCM Router,
//! USB Audio Topology Doctor, and `B16` Windows Default Microphone Mute Engine.

pub mod dsp;
#[allow(dead_code)]
pub mod win_audio;

pub use dsp::{
    measure_mic_pcm_f32, AudioHapticsConfig, BiquadFilter, HapticAudioProcessor, MicLevelReading,
    SpeakerTestToneGenerator,
};
pub use win_audio::{
    apply_one_click_audio_doctor_fix, get_windows_default_mic_mute, inspect_usb_audio_topology,
    sample_default_microphone_level, toggle_windows_default_mic_mute, AudioHapticsEngine,
    UsbAudioDoctorReport,
};

pub const CRATE_READY: bool = true;