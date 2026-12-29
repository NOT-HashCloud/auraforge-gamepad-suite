//! Core mathematical pipelines for AURAForge v3.0:
//! - Radial analog stick deadzone, anti-deadzone, max-zone & response curves
//! - Trigger normalization & perceptual x^1.6 voice-coil haptics shaping
//! - True mechanical switch chatter bounce detection
//! - HidHide Bluetooth-safe Windows Device Instance ID normalization
//! - DualSense 0.33us hardware sensor-clock vs. host-arrival jitter separation

use serde::{Deserialize, Serialize};

/// DS4Windows / AURAForge radial stick response curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StickCurve {
    #[default]
    Linear,
    Enhanced,
    Quadratic,
    Instant,
}

impl StickCurve {
    pub const ALL: [StickCurve; 4] = [
        StickCurve::Linear,
        StickCurve::Enhanced,
        StickCurve::Quadratic,
        StickCurve::Instant,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            StickCurve::Linear => "Linear",
            StickCurve::Enhanced => "Enhanced",
            StickCurve::Quadratic => "Quadratic",
            StickCurve::Instant => "Instant",
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name.trim() {
            "Enhanced" => StickCurve::Enhanced,
            "Quadratic" => StickCurve::Quadratic,
            "Instant" => StickCurve::Instant,
            _ => StickCurve::Linear,
        }
    }
}

/// Radial shaping parameters for one 2D analog stick.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StickShapingParams {
    pub deadzone: f64,
    pub anti_deadzone: f64,
    pub max_zone: f64,
    pub sensitivity: f64,
    pub curve: StickCurve,
}

impl Default for StickShapingParams {
    fn default() -> Self {
        Self {
            deadzone: 0.08,
            anti_deadzone: 0.0,
            max_zone: 1.0,
            sensitivity: 1.0,
            curve: StickCurve::Linear,
        }
    }
}

/// Maps radial input magnitude `r` in `[0.0 ..= 1.0+]` onto shaped output `[0.0 ..= 1.0]`.
pub fn shape_radial_magnitude(r: f64, params: &StickShapingParams) -> f64 {
    if r <= params.deadzone || r < 1e-6 {
        return 0.0;
    }
    let span = (params.max_zone - params.deadzone).max(0.05);
    let norm = ((r - params.deadzone) / span).min(1.0);

    let curved = match params.curve {
        StickCurve::Linear => norm,
        StickCurve::Enhanced => 0.55 * norm + 0.45 * norm.powi(3),
        StickCurve::Quadratic => norm * norm,
        StickCurve::Instant => norm.sqrt(),
    };

    let mut shaped = (curved * params.sensitivity).min(1.0);
    if params.anti_deadzone > 0.0 && shaped > 0.0 {
        shaped = params.anti_deadzone + shaped * (1.0 - params.anti_deadzone);
    }
    shaped.clamp(0.0, 1.0)
}

/// Preserves exact 2D input angle while shaping radial magnitude.
pub fn shape_radial_stick(raw_x: f64, raw_y: f64, params: &StickShapingParams) -> (f64, f64) {
    let r = raw_x.hypot(raw_y);
    let shaped = shape_radial_magnitude(r, params);
    if shaped <= 0.0 || r < 1e-6 {
        return (0.0, 0.0);
    }
    let ux = raw_x / r;
    let uy = raw_y / r;
    ((ux * shaped).clamp(-1.0, 1.0), (uy * shaped).clamp(-1.0, 1.0))
}

/// Samples `(input_r, output_r)` points across `[0.0 ..= 1.0]` for UI transfer-curve plots.
pub fn sample_stick_curve_points(params: &StickShapingParams, steps: usize) -> Vec<(f32, f32)> {
    let n = steps.max(4);
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let x = (i as f64) / (n as f64);
        let y = shape_radial_magnitude(x, params);
        pts.push((x as f32, y as f32));
    }
    pts
}

/// Shapes an already-normalized `[0.0 ..= 1.0]` trigger value (e.g. `raw_u8 as f64 / 255.0`).
pub fn shape_trigger_norm(norm_0_to_1: f64, deadzone: f64, sensitivity: f64) -> f64 {
    let norm = norm_0_to_1.clamp(0.0, 1.0);
    if norm <= deadzone {
        return 0.0;
    }
    let denom = (1.0 - deadzone).max(0.05);
    (((norm - deadzone) / denom) * sensitivity).clamp(0.0, 1.0)
}

/// Shapes a signed `[-1.0 ..= +1.0]` SDL-style trigger axis onto `[0.0 ..= 1.0]`.
pub fn shape_trigger_signed(raw_signed: f64, deadzone: f64, sensitivity: f64) -> f64 {
    let norm = ((raw_signed + 1.0) * 0.5).clamp(0.0, 1.0);
    shape_trigger_norm(norm, deadzone, sensitivity)
}

/// Motor routing mode for live Trigger-to-Haptics feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HapticBalanceMode {
    #[default]
    Balanced,
    Split,
}

/// Perceptual `0.12 + 0.88 * x^1.6` trigger-to-haptics curve returning `(left_u8, right_u8)`.
pub fn shape_perceptual_haptic_pair(
    l2_norm: f64,
    r2_norm: f64,
    mode: HapticBalanceMode,
) -> (u8, u8) {
    fn curve_u8(v: f64) -> u8 {
        let clamped = v.clamp(0.0, 1.0);
        if clamped < 0.04 {
            return 0;
        }
        let curved = (0.12 + 0.88 * clamped.powf(1.6)).clamp(0.0, 1.0);
        (curved * 255.0).round() as u8
    }

    let lv = curve_u8(l2_norm);
    let rv = curve_u8(r2_norm);
    match mode {
        HapticBalanceMode::Balanced => {
            let peak = lv.max(rv);
            let left = ((peak as f64) * 0.85).round() as u8;
            (left, peak)
        }
        HapticBalanceMode::Split => (lv, rv),
    }
}

/// Thresholds for true mechanical switch bounce detection (Bug #1 fix preserved).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChatterConfig {
    pub gap_thresh_ms: f64,
    pub hold_thresh_ms: f64,
}

impl Default for ChatterConfig {
    fn default() -> Self {
        Self {
            gap_thresh_ms: 5.0,
            hold_thresh_ms: 18.0,
        }
    }
}

/// Pure predicate testing whether a press transition qualifies as mechanical contact chatter.
pub fn is_chatter_bounce(
    gap_ms: f64,
    prev_hold_ms: f64,
    deflected_stick_click: bool,
    cfg: &ChatterConfig,
) -> bool {
    if deflected_stick_click {
        return false;
    }
    gap_ms > 0.0
        && gap_ms < cfg.gap_thresh_ms
        && prev_hold_ms > 0.0
        && prev_hold_ms < cfg.hold_thresh_ms
}

/// Per-button state tracker measuring presses, shortest pulse, fastest gap, and chatter events.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ButtonBounceTracker {
    pub pressed: bool,
    pub press_count: u64,
    pub chatter_count: u32,
    pub stuck_at_idle: bool,
    pub last_press_sec: f64,
    pub last_release_sec: f64,
    pub last_hold_ms: f64,
    pub min_hold_ms: f64,
    pub fastest_gap_ms: f64,
}

impl ButtonBounceTracker {
    /// Updates button state on each HID packet; returns `true` if a new chatter bounce occurred.
    pub fn update(
        &mut self,
        is_down: bool,
        now_sec: f64,
        deflected_stick_click: bool,
        cfg: &ChatterConfig,
    ) -> bool {
        let mut bounced = false;
        if is_down && !self.pressed {
            self.press_count += 1;
            if self.last_release_sec > 0.0 {
                let gap_ms = (now_sec - self.last_release_sec) * 1000.0;
                if gap_ms > 0.0 && gap_ms < 250.0 {
                    self.fastest_gap_ms = if self.fastest_gap_ms == 0.0 {
                        gap_ms
                    } else {
                        self.fastest_gap_ms.min(gap_ms)
                    };
                }
                if is_chatter_bounce(gap_ms, self.last_hold_ms, deflected_stick_click, cfg) {
                    self.chatter_count += 1;
                    bounced = true;
                }
            }
            self.last_press_sec = now_sec;
        } else if !is_down && self.pressed {
            let hold_ms = ((now_sec - self.last_press_sec) * 1000.0).max(0.0);
            self.last_hold_ms = hold_ms;
            self.min_hold_ms = if self.min_hold_ms == 0.0 {
                hold_ms
            } else {
                self.min_hold_ms.min(hold_ms)
            };
            self.last_release_sec = now_sec;
        }
        self.pressed = is_down;
        bounced
    }
}

/// Converts a Windows HID device path (`\\?\hid#...#{guid}`) into an upper-case Device Instance ID.
/// Uses `rsplit_once("#{")` so Bluetooth HID service GUIDs (`#{00001124-...}`) are preserved (Fix F6).
pub fn hid_path_to_instance_id(hid_path: &str) -> String {
    let mut p = hid_path.trim();
    if let Some(rest) = p.strip_prefix(r"\\?\") {
        p = rest;
    } else if let Some(rest) = p.strip_prefix(r"\??\") {
        p = rest;
    }
    if let Some((before_guid, _)) = p.rsplit_once("#{") {
        p = before_guid;
    }
    p.replace('#', r"\").to_ascii_uppercase()
}

/// Separates DualSense internal `0.333us` sensor-clock delta from Windows USB/BT arrival jitter.
/// DualSense sensor timestamp ticks at 3 MHz (`3_000.0` ticks per millisecond) and wraps every ~23.8 min.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct SensorClockSample {
    pub sensor_dt_ms: f64,
    pub host_dt_ms: f64,
    /// Difference (`host_dt_ms - sensor_dt_ms`): positive spikes indicate BT radio / OS scheduling delay.
    pub transport_jitter_ms: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SensorClockJitterTracker {
    prev_sensor_ticks: Option<u32>,
    prev_host_sec: f64,
}

impl SensorClockJitterTracker {
    pub const TICKS_PER_MS: f64 = 3_000.0;

    pub fn reset(&mut self) {
        self.prev_sensor_ticks = None;
        self.prev_host_sec = 0.0;
    }

    pub fn record(&mut self, sensor_ticks: u32, host_now_sec: f64) -> Option<SensorClockSample> {
        let prev_ticks = match self.prev_sensor_ticks {
            Some(t) => t,
            None => {
                self.prev_sensor_ticks = Some(sensor_ticks);
                self.prev_host_sec = host_now_sec;
                return None;
            }
        };

        // u32::wrapping_sub prevents a false lag spike when the 3 MHz counter rolls over at ~23.8 min.
        let delta_ticks = sensor_ticks.wrapping_sub(prev_ticks);
        let host_dt_ms = (host_now_sec - self.prev_host_sec) * 1000.0;
        self.prev_sensor_ticks = Some(sensor_ticks);
        self.prev_host_sec = host_now_sec;

        if delta_ticks == 0 || host_dt_ms <= 0.05 || host_dt_ms > 100.0 {
            return None;
        }
        let sensor_dt_ms = (delta_ticks as f64) / Self::TICKS_PER_MS;
        Some(SensorClockSample {
            sensor_dt_ms,
            host_dt_ms,
            transport_jitter_ms: host_dt_ms - sensor_dt_ms,
        })
    }
}