//! Zero-Allocation Audio-to-Haptics DSP, Speaker Test Synth & Mic Meter (`auraforge-audio::dsp`):
//! - Direct Form II Transposed biquad filters separating deep sub-bass (`< 95 Hz`, left actuator)
//!   from mid/high-bass impact transients (`110..420 Hz`, right actuator).
//! - Simultaneous output for **Wired USB 4-Channel Quadraphonic VCM HD Haptics** (`[f32; 4]` where
//!   indices `2, 3` drive the DualSense Left & Right Voice-Coil Actuators) and **Wireless Bluetooth
//!   `0x31` Actuator Envelope** (`(u8, u8)`).
//! - Phase-continuous 48 kHz DualSense speaker chirp generator and RMS / Peak dBFS mic meter.

use std::f32::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

/// User-tunable 3-band Audio-to-Haptics EQ & routing settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioHapticsConfig {
    pub enabled: bool,
    /// Sub-bass (`25..95 Hz`) gain driving heavy rumble / left VCM coil (`0.0 ..= 3.0`).
    pub bass_gain: f32,
    /// Punch / mid-bass (`110..420 Hz`) gain driving crisp right VCM coil (`0.0 ..= 3.0`).
    pub mid_gain: f32,
    /// Extra transient-attack boost accentuating gunshots, hits, and gear shifts (`0.0 ..= 3.0`).
    pub transient_gain: f32,
    /// When `true`, mirrors game audio onto DualSense USB Speaker/Jack (Channels 1–2); default `false`
    /// keeps PC headset silent on the pad speaker while driving VCM HD Haptics on Channels 3–4.
    pub passthrough_speaker_ch1_2: bool,
    /// Noise floor gate (`0.0 ..= 0.25`) preventing quiet ambient hum from vibrating over Bluetooth.
    pub bt_gate_threshold: f32,
    /// FIX #50: When `true`, locks WASAPI Process Loopback onto matched linked-game PIDs across Alt-Tabs.
    #[serde(default = "default_game_only_loopback")]
    pub game_only_process_loopback: bool,
}

fn default_game_only_loopback() -> bool {
    true
}

impl Default for AudioHapticsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bass_gain: 1.35,
            mid_gain: 1.15,
            transient_gain: 1.25,
            passthrough_speaker_ch1_2: false,
            bt_gate_threshold: 0.025,
            game_only_process_loopback: true,
        }
    }
}

/// Zero-allocation Direct Form II Transposed Biquad IIR filter.
#[derive(Debug, Clone, Copy, Default)]
pub struct BiquadFilter {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadFilter {
    pub fn new_lowpass(sample_rate_hz: f32, cutoff_hz: f32, q: f32) -> Self {
        let sr = sample_rate_hz.max(8_000.0);
        let fc = cutoff_hz.clamp(15.0, sr * 0.45);
        let q_safe = q.max(0.1);

        let w0 = TAU * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q_safe);

        let b0 = (1.0 - cos_w0) * 0.5;
        let b1 = 1.0 - cos_w0;
        let b2 = (1.0 - cos_w0) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn new_bandpass(sample_rate_hz: f32, center_hz: f32, q: f32) -> Self {
        let sr = sample_rate_hz.max(8_000.0);
        let fc = center_hz.clamp(25.0, sr * 0.45);
        let q_safe = q.max(0.1);

        let w0 = TAU * fc / sr;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q_safe);

        let b0 = alpha;
        let b1 = 0.0;
        let b2 = -alpha;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let clean_x = if x.is_finite() { x } else { 0.0 };
        let y = self.b0 * clean_x + self.z1;
        self.z1 = self.b1 * clean_x - self.a1 * y + self.z2;
        self.z2 = self.b2 * clean_x - self.a2 * y;
        y
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Real-time stereo-to-4-channel VCM & Bluetooth envelope DSP processor.
#[derive(Debug, Clone)]
pub struct HapticAudioProcessor {
    sample_rate_hz: f32,
    sub_lp_l: BiquadFilter,
    sub_lp_r: BiquadFilter,
    punch_bp_l: BiquadFilter,
    punch_bp_r: BiquadFilter,
    fast_env_l: f32,
    slow_env_l: f32,
    fast_env_r: f32,
    slow_env_r: f32,
    bt_env_left: f32,
    bt_env_right: f32,
    attack_coeff: f32,
    slow_coeff: f32,
    bt_release_coeff: f32,
}

impl HapticAudioProcessor {
    pub fn new(sample_rate_hz: u32) -> Self {
        let sr = (sample_rate_hz.max(8_000)) as f32;
        // 2 ms fast attack, 35 ms slow baseline for transient detection, 55 ms smooth BT decay
        let attack_coeff = (-1.0 / (0.002 * sr)).exp();
        let slow_coeff = (-1.0 / (0.035 * sr)).exp();
        let bt_release_coeff = (-1.0 / (0.055 * sr)).exp();

        Self {
            sample_rate_hz: sr,
            sub_lp_l: BiquadFilter::new_lowpass(sr, 95.0, 0.707),
            sub_lp_r: BiquadFilter::new_lowpass(sr, 95.0, 0.707),
            punch_bp_l: BiquadFilter::new_bandpass(sr, 220.0, 0.85),
            punch_bp_r: BiquadFilter::new_bandpass(sr, 220.0, 0.85),
            fast_env_l: 0.0,
            slow_env_l: 0.0,
            fast_env_r: 0.0,
            slow_env_r: 0.0,
            bt_env_left: 0.0,
            bt_env_right: 0.0,
            attack_coeff,
            slow_coeff,
            bt_release_coeff,
        }
    }

    pub fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz as u32
    }

    pub fn reset(&mut self) {
        self.sub_lp_l.reset();
        self.sub_lp_r.reset();
        self.punch_bp_l.reset();
        self.punch_bp_r.reset();
        self.fast_env_l = 0.0;
        self.slow_env_l = 0.0;
        self.fast_env_r = 0.0;
        self.slow_env_r = 0.0;
        self.bt_env_left = 0.0;
        self.bt_env_right = 0.0;
    }

    /// Processes one stereo input frame `(left, right)` in `[-1.0 ..= 1.0]` and returns
    /// Quadraphonic `[ch1_spk_l, ch2_spk_r, ch3_vcm_l, ch4_vcm_r]` for DualSense USB 4-channel output.
    #[inline]
    pub fn process_stereo_frame(
        &mut self,
        left: f32,
        right: f32,
        cfg: &AudioHapticsConfig,
    ) -> [f32; 4] {
        if !cfg.enabled {
            self.bt_env_left *= self.bt_release_coeff;
            self.bt_env_right *= self.bt_release_coeff;
            return [0.0; 4];
        }

        let in_l = if left.is_finite() { left.clamp(-1.5, 1.5) } else { 0.0 };
        let in_r = if right.is_finite() { right.clamp(-1.5, 1.5) } else { 0.0 };

        let sub_l = self.sub_lp_l.process(in_l) * cfg.bass_gain;
        let sub_r = self.sub_lp_r.process(in_r) * cfg.bass_gain;
        let mid_l = self.punch_bp_l.process(in_l) * cfg.mid_gain;
        let mid_r = self.punch_bp_r.process(in_r) * cfg.mid_gain;

        // Fast-vs-slow envelope difference isolates sharp impacts (gunfire, collisions, footsteps)
        let abs_l = in_l.abs();
        let abs_r = in_r.abs();
        self.fast_env_l = self.attack_coeff * self.fast_env_l + (1.0 - self.attack_coeff) * abs_l;
        self.slow_env_l = self.slow_coeff * self.slow_env_l + (1.0 - self.slow_coeff) * abs_l;
        self.fast_env_r = self.attack_coeff * self.fast_env_r + (1.0 - self.attack_coeff) * abs_r;
        self.slow_env_r = self.slow_coeff * self.slow_env_r + (1.0 - self.slow_coeff) * abs_r;

        let trans_l = (self.fast_env_l - self.slow_env_l).max(0.0) * cfg.transient_gain;
        let trans_r = (self.fast_env_r - self.slow_env_r).max(0.0) * cfg.transient_gain;

        // Soft-saturate VCM coils via tanh so heavy bass bursts never hard-clip DualSense actuators
        let vcm_l = ((sub_l * 0.85 + mid_l * 0.45) * (1.0 + trans_l * 1.4)).tanh();
        let vcm_r = ((sub_r * 0.55 + mid_r * 0.90) * (1.0 + trans_r * 1.6)).tanh();

        // Update Bluetooth 0x31 motors: Left emphasizes deep bass weight, Right emphasizes crisp transients
        let inst_bt_l = (sub_l.abs() * 1.15 + trans_l * 0.80).min(1.0);
        let inst_bt_r = (mid_r.abs() * 1.10 + trans_r * 1.35 + sub_r.abs() * 0.35).min(1.0);

        self.bt_env_left = if inst_bt_l > self.bt_env_left {
            inst_bt_l
        } else {
            self.bt_env_left * self.bt_release_coeff
        };
        self.bt_env_right = if inst_bt_r > self.bt_env_right {
            inst_bt_r
        } else {
            self.bt_env_right * self.bt_release_coeff
        };

        let (spk_l, spk_r) = if cfg.passthrough_speaker_ch1_2 {
            (in_l.clamp(-1.0, 1.0), in_r.clamp(-1.0, 1.0))
        } else {
            (0.0, 0.0)
        };

        [spk_l, spk_r, vcm_l, vcm_r]
    }

    /// Reads current wireless Bluetooth `0x31` actuator pair `(left_u8, right_u8)`.
    pub fn current_bluetooth_motors(&self, cfg: &AudioHapticsConfig) -> (u8, u8) {
        if !cfg.enabled {
            return (0, 0);
        }
        let gate = cfg.bt_gate_threshold.clamp(0.0, 0.40);
        let map_motor = |env: f32| -> u8 {
            if env <= gate {
                0
            } else {
                let norm = ((env - gate) / (1.0 - gate).max(0.1)).clamp(0.0, 1.0);
                // Perceptual lift so subtle footsteps are felt above voice-coil stiction
                ((0.10 + 0.90 * norm.powf(0.85)) * 255.0).round().clamp(0.0, 255.0) as u8
            }
        };
        (map_motor(self.bt_env_left), map_motor(self.bt_env_right))
    }
}

/// Phase-continuous 48 kHz diagnostic chirp generator (`140 Hz -> 1,400 Hz`) for DualSense speaker testing.
#[derive(Debug, Clone)]
pub struct SpeakerTestToneGenerator {
    sample_rate_hz: f32,
    phase: f32,
    elapsed_frames: u64,
    total_frames: u64,
}

impl SpeakerTestToneGenerator {
    pub fn new_chirp(sample_rate_hz: u32, duration_ms: u32) -> Self {
        let sr = sample_rate_hz.max(8_000);
        let total_frames = ((sr as u64) * (duration_ms.clamp(50, 5_000) as u64)) / 1_000;
        Self {
            sample_rate_hz: sr as f32,
            phase: 0.0,
            elapsed_frames: 0,
            total_frames: total_frames.max(1),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.elapsed_frames >= self.total_frames
    }

    /// Returns the next mono chirp sample in `[-0.65 ..= +0.65]` with smooth raised-cosine fade-in/out.
    pub fn next_sample(&mut self) -> f32 {
        if self.is_finished() {
            return 0.0;
        }
        let progress = (self.elapsed_frames as f32) / (self.total_frames as f32);
        let freq_hz = 140.0 + (1_400.0 - 140.0) * progress;

        // 10% fade-in and 10% fade-out window prevents speaker pop
        let env = if progress < 0.10 {
            0.5 * (1.0 - (PI * (progress / 0.10)).cos())
        } else if progress > 0.90 {
            let tail = (1.0 - progress) / 0.10;
            0.5 * (1.0 - (PI * tail).cos())
        } else {
            1.0
        };

        let sample = self.phase.sin() * 0.65 * env;
        self.phase = (self.phase + TAU * freq_hz / self.sample_rate_hz) % TAU;
        self.elapsed_frames += 1;
        sample
    }
}

/// Live microphone telemetry meter computing RMS, Peak, and dBFS (`-96.0 ..= 0.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MicLevelReading {
    pub rms_norm: f32,
    pub peak_norm: f32,
    pub db_fs: f32,
    pub signal_present: bool,
}

impl Default for MicLevelReading {
    fn default() -> Self {
        Self {
            rms_norm: 0.0,
            peak_norm: 0.0,
            db_fs: -96.0,
            signal_present: false,
        }
    }
}

pub fn measure_mic_pcm_f32(samples: &[f32]) -> MicLevelReading {
    if samples.is_empty() {
        return MicLevelReading::default();
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    let mut count = 0usize;

    for &s in samples {
        if s.is_finite() {
            let a = s.abs().min(2.0);
            if a > peak {
                peak = a;
            }
            sum_sq += (s as f64) * (s as f64);
            count += 1;
        }
    }

    if count == 0 {
        return MicLevelReading::default();
    }
    let rms = ((sum_sq / (count as f64)).sqrt() as f32).clamp(0.0, 1.0);
    let db_fs = if rms <= 1.584_893e-5 {
        -96.0
    } else {
        (20.0 * rms.log10()).clamp(-96.0, 0.0)
    };

    MicLevelReading {
        rms_norm: rms,
        peak_norm: peak.clamp(0.0, 1.0),
        db_fs,
        signal_present: db_fs > -48.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biquad_haptic_dsp_routes_sub_bass_to_vcm_and_attenuates_high_treble() {
        let cfg = AudioHapticsConfig {
            enabled: true,
            passthrough_speaker_ch1_2: false,
            ..AudioHapticsConfig::default()
        };

        // 1. Feed 60 Hz sub-bass wave -> strong energy on USB VCM Ch3/Ch4 and BT Left motor
        let mut proc_bass = HapticAudioProcessor::new(48_000);
        let mut peak_vcm_bass = 0.0f32;
        for n in 0..2_400 {
            let t = (n as f32) / 48_000.0;
            let s = (TAU * 60.0 * t).sin() * 0.85;
            let quad = proc_bass.process_stereo_frame(s, s, &cfg);
            assert_eq!(quad[0], 0.0);
            assert_eq!(quad[1], 0.0);
            peak_vcm_bass = peak_vcm_bass.max(quad[2].abs());
        }
        let (bt_l_bass, _) = proc_bass.current_bluetooth_motors(&cfg);

        // 2. Feed 5,000 Hz steady treble wave (after initial transient settles) -> heavily attenuated
        let mut proc_treble = HapticAudioProcessor::new(48_000);
        let mut steady_vcm_treble = 0.0f32;
        for n in 0..4_800 {
            let t = (n as f32) / 48_000.0;
            let s = (TAU * 5_000.0 * t).sin() * 0.85;
            let quad = proc_treble.process_stereo_frame(s, s, &cfg);
            if n > 3_600 {
                steady_vcm_treble = steady_vcm_treble.max(quad[2].abs());
            }
        }

        assert!(
            peak_vcm_bass > 0.45,
            "Expected strong 60Hz VCM drive, got {peak_vcm_bass}"
        );
        assert!(bt_l_bass > 100, "Expected strong BT bass motor, got {bt_l_bass}");
        assert!(
            steady_vcm_treble < 0.08,
            "Expected 5kHz treble rejection, got {steady_vcm_treble}"
        );
    }

    #[test]
    fn speaker_chirp_and_mic_dbfs_meter_behave_cleanly() {
        let mut chirp = SpeakerTestToneGenerator::new_chirp(48_000, 100);
        let mut peak = 0.0f32;
        let mut count = 0usize;
        while !chirp.is_finished() {
            let s = chirp.next_sample();
            assert!(s.is_finite() && s.abs() <= 0.66);
            peak = peak.max(s.abs());
            count += 1;
        }
        assert_eq!(count, 4_800);
        assert!(peak > 0.50);

        let silent = measure_mic_pcm_f32(&[0.0; 512]);
        assert_eq!(silent.db_fs, -96.0);
        assert!(!silent.signal_present);

        let mut sine = Vec::with_capacity(960);
        for i in 0..960 {
            sine.push((TAU * (i as f32) / 48.0).sin());
        }
        let loud = measure_mic_pcm_f32(&sine);
        assert!((loud.db_fs - (-3.01)).abs() < 0.15);
        assert!(loud.signal_present);
    }
}