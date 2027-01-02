//! AURAForge v3.0 Profile Engine & Zero-Friction Migrator (`auraforge-engine::profiles`):
//! - Full profile schema covering X360/DS4 output, radial stick shaping, 17-mode DSX triggers,
//!   Capacitive Touchpad-Touch Gyro Ratcheting, Natural Gyro Scale + Flick Stick, DualSense Edge
//!   (`0x0DF2`) back paddles & `Fn` buttons, `Hold/Toggle/Turbo/Cycle` modifiers, and per-game `.exe` links.
//! - Zero-loss migration from Python v2.1 `%APPDATA%\AURAForge\ds4_profiles.json`.
//! - 1-click importers for standard DS4Windows `.xml` profiles and DSX `.json` profiles.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use auraforge_drivers::send_input::{KeyTarget, MouseButton};
use auraforge_drivers::vigem_ioctl::VigemTargetKind;
use auraforge_protocol::math::{HapticBalanceMode, StickCurve, StickShapingParams};
use auraforge_protocol::triggers::{TriggerEffect, TriggerIntensity};
use serde::{Deserialize, Serialize};

use crate::qc_reports::{atomic_write_str_with_backup, read_json_with_backup};

/// Canonical physical button / trigger identifiers across DualSense, DualSense Edge, DS4, and Xbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PhysicalButton {
    Cross,
    Circle,
    Square,
    Triangle,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    DUp,
    DDown,
    DLeft,
    DRight,
    Share,
    Options,
    Ps,
    TouchClick,
    MicMute,
    EdgeFnLeft,
    EdgeFnRight,
    EdgePaddleLeft,
    EdgePaddleRight,
}

impl PhysicalButton {
    pub const ALL: [PhysicalButton; 23] = [
        Self::Cross,
        Self::Circle,
        Self::Square,
        Self::Triangle,
        Self::L1,
        Self::R1,
        Self::L2,
        Self::R2,
        Self::L3,
        Self::R3,
        Self::DUp,
        Self::DDown,
        Self::DLeft,
        Self::DRight,
        Self::Share,
        Self::Options,
        Self::Ps,
        Self::TouchClick,
        Self::MicMute,
        Self::EdgeFnLeft,
        Self::EdgeFnRight,
        Self::EdgePaddleLeft,
        Self::EdgePaddleRight,
    ];

    pub fn id_str(self) -> &'static str {
        match self {
            Self::Cross => "Cross",
            Self::Circle => "Circle",
            Self::Square => "Square",
            Self::Triangle => "Triangle",
            Self::L1 => "L1",
            Self::R1 => "R1",
            Self::L2 => "L2",
            Self::R2 => "R2",
            Self::L3 => "L3",
            Self::R3 => "R3",
            Self::DUp => "D-Up",
            Self::DDown => "D-Down",
            Self::DLeft => "D-Left",
            Self::DRight => "D-Right",
            Self::Share => "Share",
            Self::Options => "Options",
            Self::Ps => "PS",
            Self::TouchClick => "TouchClk",
            Self::MicMute => "MicMute",
            Self::EdgeFnLeft => "Fn-L",
            Self::EdgeFnRight => "Fn-R",
            Self::EdgePaddleLeft => "Paddle-L",
            Self::EdgePaddleRight => "Paddle-R",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim() {
            "Cross" | "Cross / A" | "A" => Some(Self::Cross),
            "Circle" | "Circle / B" | "B" => Some(Self::Circle),
            "Square" | "Square / X" | "X" => Some(Self::Square),
            "Triangle" | "Triangle / Y" | "Y" => Some(Self::Triangle),
            "L1" | "L1 / LB" | "LB" => Some(Self::L1),
            "R1" | "R1 / RB" | "RB" => Some(Self::R1),
            "L2" | "L2 / LT" | "LT" => Some(Self::L2),
            "R2" | "R2 / RT" | "RT" => Some(Self::R2),
            "L3" | "L3 / LS" | "LS" => Some(Self::L3),
            "R3" | "R3 / RS" | "RS" => Some(Self::R3),
            "D-Up" | "DUp" => Some(Self::DUp),
            "D-Down" | "DDown" => Some(Self::DDown),
            "D-Left" | "DLeft" => Some(Self::DLeft),
            "D-Right" | "DRight" => Some(Self::DRight),
            "Share" | "Create" | "Back" => Some(Self::Share),
            "Options" | "Start" => Some(Self::Options),
            "PS" | "Guide" => Some(Self::Ps),
            "TouchClk" | "TouchClick" => Some(Self::TouchClick),
            "MicMute" => Some(Self::MicMute),
            "Fn-L" | "EdgeFnLeft" => Some(Self::EdgeFnLeft),
            "Fn-R" | "EdgeFnRight" => Some(Self::EdgeFnRight),
            "Paddle-L" | "EdgePaddleLeft" => Some(Self::EdgePaddleLeft),
            "Paddle-R" | "EdgePaddleRight" => Some(Self::EdgePaddleRight),
            _ => None,
        }
    }
}

/// Target action executed when a physical button is triggered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RemapTarget {
    #[default]
    Passthrough,
    GamepadButton(PhysicalButton),
    Keyboard(KeyTarget),
    MouseClick(MouseButton),
    GyroRatchetHold,
    Disabled,
}

/// Execution behavior modifier (`Hold` 1:1, `Toggle` latch, `Turbo` rapid-fire, or `Cycle` sequence).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BindingModifier {
    #[default]
    Hold,
    Toggle,
    Turbo { hz: u8 },
    Cycle { sequence: Vec<RemapTarget> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ButtonBinding {
    pub target: RemapTarget,
    pub modifier: BindingModifier,
}

impl ButtonBinding {
    /// Parses Python v2.1 string remap rules (`"Key: Space"`, `"Turbo Rapid (15Hz)"`, `"Cross / A"`).
    pub fn from_legacy_v2_rule(btn: PhysicalButton, rule: &str) -> Option<Self> {
        let trimmed = rule.trim();
        if trimmed.is_empty() || trimmed == "Default (1:1)" {
            return None;
        }
        if trimmed == "Turbo Rapid (15Hz)" {
            return Some(Self {
                target: RemapTarget::GamepadButton(btn),
                modifier: BindingModifier::Turbo { hz: 15 },
            });
        }
        if trimmed == "Mouse: Left Click" {
            return Some(Self {
                target: RemapTarget::MouseClick(MouseButton::Left),
                modifier: BindingModifier::Hold,
            });
        }
        if trimmed == "Mouse: Right Click" {
            return Some(Self {
                target: RemapTarget::MouseClick(MouseButton::Right),
                modifier: BindingModifier::Hold,
            });
        }
        if let Some(key) = KeyTarget::from_remap_label(trimmed) {
            return Some(Self {
                target: RemapTarget::Keyboard(key),
                modifier: BindingModifier::Hold,
            });
        }
        if let Some(mapped_btn) = PhysicalButton::from_name(trimmed) {
            return Some(Self {
                target: RemapTarget::GamepadButton(mapped_btn),
                modifier: BindingModifier::Hold,
            });
        }
        None
    }
}

/// FIX #70: Multi-Track Macro Timeline playback modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MacroPlayMode {
    #[default]
    OnceOnPress,
    LoopWhileHeld,
    ToggleLoop,
}

impl MacroPlayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::OnceOnPress => "Play Once",
            Self::LoopWhileHeld => "Loop While Held",
            Self::ToggleLoop => "Toggle Loop",
        }
    }
}

/// FIX #70: Parallel lane assignment on the 3-track macro timeline canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroTrackKind {
    Gamepad,
    KeyboardMouse,
    HapticCue,
}

impl MacroTrackKind {
    pub const ALL: [MacroTrackKind; 3] = [
        Self::Gamepad,
        Self::KeyboardMouse,
        Self::HapticCue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gamepad => "Gamepad",
            Self::KeyboardMouse => "Key / Mouse",
            Self::HapticCue => "Haptic Cue",
        }
    }
}

/// FIX #70: Timed action executed during a macro block's `[start_ms .. start_ms + duration_ms)` window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroEventAction {
    GamepadButton(PhysicalButton),
    Keyboard(KeyTarget),
    MouseClick(MouseButton),
    RumbleCue { strength_pct: u8 },
}

impl MacroEventAction {
    pub fn track(self) -> MacroTrackKind {
        match self {
            Self::GamepadButton(_) => MacroTrackKind::Gamepad,
            Self::Keyboard(_) | Self::MouseClick(_) => MacroTrackKind::KeyboardMouse,
            Self::RumbleCue { .. } => MacroTrackKind::HapticCue,
        }
    }

    pub fn short_label(self) -> String {
        match self {
            Self::GamepadButton(b) => b.id_str().to_string(),
            Self::Keyboard(k) => format!("Key {k:?}"),
            Self::MouseClick(MouseButton::Left) => "Mouse L".to_string(),
            Self::MouseClick(MouseButton::Right) => "Mouse R".to_string(),
            Self::MouseClick(MouseButton::Middle) => "Mouse M".to_string(),
            Self::RumbleCue { strength_pct } => format!("Rumble {}%", strength_pct.clamp(10, 100)),
        }
    }

    pub fn catalog() -> Vec<MacroEventAction> {
        vec![
            Self::GamepadButton(PhysicalButton::Cross),
            Self::GamepadButton(PhysicalButton::Circle),
            Self::GamepadButton(PhysicalButton::Square),
            Self::GamepadButton(PhysicalButton::Triangle),
            Self::GamepadButton(PhysicalButton::L1),
            Self::GamepadButton(PhysicalButton::R1),
            Self::GamepadButton(PhysicalButton::L2),
            Self::GamepadButton(PhysicalButton::R2),
            Self::GamepadButton(PhysicalButton::L3),
            Self::GamepadButton(PhysicalButton::R3),
            Self::GamepadButton(PhysicalButton::DUp),
            Self::GamepadButton(PhysicalButton::DDown),
            Self::GamepadButton(PhysicalButton::DLeft),
            Self::GamepadButton(PhysicalButton::DRight),
            Self::Keyboard(KeyTarget::Space),
            Self::Keyboard(KeyTarget::Shift),
            Self::Keyboard(KeyTarget::Ctrl),
            Self::Keyboard(KeyTarget::W),
            Self::Keyboard(KeyTarget::E),
            Self::Keyboard(KeyTarget::R),
            Self::Keyboard(KeyTarget::F),
            Self::Keyboard(KeyTarget::Tab),
            Self::Keyboard(KeyTarget::Esc),
            Self::MouseClick(MouseButton::Left),
            Self::MouseClick(MouseButton::Right),
            Self::MouseClick(MouseButton::Middle),
            Self::RumbleCue { strength_pct: 75 },
        ]
    }
}

/// FIX #70: One timed block on a multi-track macro timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroTrackEvent {
    pub action: MacroEventAction,
    pub start_ms: u32,
    pub duration_ms: u32,
}

impl MacroTrackEvent {
    pub fn end_ms(&self) -> u32 {
        self.start_ms.saturating_add(self.duration_ms.max(10))
    }
}

/// FIX #70: Complete multi-track macro timeline attached to a physical controller button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MacroTimeline {
    pub name: String,
    pub play_mode: MacroPlayMode,
    pub loop_gap_ms: u32,
    pub events: Vec<MacroTrackEvent>,
}

impl MacroTimeline {
    pub fn total_duration_ms(&self) -> u32 {
        self.events.iter().map(MacroTrackEvent::end_ms).max().unwrap_or(0)
    }

    pub fn cycle_period_ms(&self) -> u32 {
        self.total_duration_ms()
            .saturating_add(self.loop_gap_ms)
            .max(10)
    }

    pub fn preset_quick_scope() -> Self {
        Self {
            name: "Quick-Scope + Cue".to_string(),
            play_mode: MacroPlayMode::OnceOnPress,
            loop_gap_ms: 80,
            events: vec![
                MacroTrackEvent {
                    action: MacroEventAction::GamepadButton(PhysicalButton::L2),
                    start_ms: 0,
                    duration_ms: 320,
                },
                MacroTrackEvent {
                    action: MacroEventAction::GamepadButton(PhysicalButton::R2),
                    start_ms: 160,
                    duration_ms: 90,
                },
                MacroTrackEvent {
                    action: MacroEventAction::RumbleCue { strength_pct: 75 },
                    start_ms: 160,
                    duration_ms: 70,
                },
            ],
        }
    }

    pub fn preset_slide_jump() -> Self {
        Self {
            name: "Sprint Slide-Jump".to_string(),
            play_mode: MacroPlayMode::OnceOnPress,
            loop_gap_ms: 100,
            events: vec![
                MacroTrackEvent {
                    action: MacroEventAction::Keyboard(KeyTarget::Shift),
                    start_ms: 0,
                    duration_ms: 420,
                },
                MacroTrackEvent {
                    action: MacroEventAction::Keyboard(KeyTarget::Ctrl),
                    start_ms: 60,
                    duration_ms: 160,
                },
                MacroTrackEvent {
                    action: MacroEventAction::Keyboard(KeyTarget::Space),
                    start_ms: 230,
                    duration_ms: 110,
                },
                MacroTrackEvent {
                    action: MacroEventAction::RumbleCue { strength_pct: 60 },
                    start_ms: 230,
                    duration_ms: 65,
                },
            ],
        }
    }
}

/// 6-Axis Gyroscope modes including Capacitive Touchpad-Touch Ratcheting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GyroMode {
    #[default]
    Off,
    AlwaysOnMouse,
    AimOnL2,
    /// Gyro aims ONLY while a finger rests on the capacitive touchpad (lift finger to recenter).
    TouchpadRatchetTouchOn,
    /// Gyro aims continuously EXCEPT while touching the capacitive touchpad (touch pad to pause & recenter).
    TouchpadRatchetTouchPause,
    /// Roll tilt steers virtual Left Stick X.
    SteeringWheelLx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GyroAxisMix {
    #[default]
    YawOnly,
    RollOnly,
    CombinedYawRoll,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GyroConfig {
    pub mode: GyroMode,
    /// Real-world sensitivity ratio (`4.0` = 90 deg physical turn produces 360 deg in-game turn).
    pub natural_scale: f64,
    /// Mouse counts corresponding to a full 360-degree turn in the user's game (default `6283.0` ~ 1000 px/rad).
    pub counts_per_360: f64,
    pub deadzone_rad_s: f64,
    pub invert_y: bool,
    pub axis_mix: GyroAxisMix,
    pub flick_stick_enabled: bool,
    pub flick_stick_time_ms: f64,
}

impl Default for GyroConfig {
    fn default() -> Self {
        Self {
            mode: GyroMode::Off,
            natural_scale: 2.5,
            counts_per_360: 3_770.0, // ~600 px/radian * 2.5 = 1500 px/rad baseline
            deadzone_rad_s: 0.018,
            invert_y: false,
            axis_mix: GyroAxisMix::YawOnly,
            flick_stick_enabled: false,
            flick_stick_time_ms: 95.0,
        }
    }
}

pub const GYRO_COUNTS_MIN: f64 = 500.0;
pub const GYRO_COUNTS_MAX: f64 = 16_000.0;

/// FIX #69: Game engine yaw presets for calculating exact `counts_per_360` without trial-and-error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GyroGamePreset {
    #[default]
    Cs2ApexSource,
    Valorant,
    CodOverwatchRivals,
    FortnitePercent,
    RainbowSixSiege,
    CmPer360AtDpi,
}

impl GyroGamePreset {
    pub const ALL: [GyroGamePreset; 6] = [
        Self::Cs2ApexSource,
        Self::Valorant,
        Self::CodOverwatchRivals,
        Self::FortnitePercent,
        Self::RainbowSixSiege,
        Self::CmPer360AtDpi,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cs2ApexSource => "CS2 / Apex / Source",
            Self::Valorant => "Valorant",
            Self::CodOverwatchRivals => "CoD / OW2 / Rivals",
            Self::FortnitePercent => "Fortnite (%)",
            Self::RainbowSixSiege => "Rainbow Six Siege",
            Self::CmPer360AtDpi => "cm/360 + Mouse DPI",
        }
    }

    pub fn default_sensitivity(self) -> f64 {
        match self {
            Self::Cs2ApexSource => 2.0,
            Self::Valorant => 0.5,
            Self::CodOverwatchRivals => 6.0,
            Self::FortnitePercent => 8.0,
            Self::RainbowSixSiege => 10.0,
            Self::CmPer360AtDpi => 30.0,
        }
    }

    pub fn sensitivity_range(self) -> std::ops::RangeInclusive<f64> {
        match self {
            Self::Cs2ApexSource => 0.2..=8.0,
            Self::Valorant => 0.1..=3.0,
            Self::CodOverwatchRivals => 1.0..=30.0,
            Self::FortnitePercent => 1.0..=35.0,
            Self::RainbowSixSiege => 1.0..=50.0,
            Self::CmPer360AtDpi => 10.0..=90.0,
        }
    }

    pub fn compute_raw_counts_per_360(self, game_sens_or_cm: f64, dpi: f64) -> f64 {
        match self {
            Self::Cs2ApexSource => 360.0 / (0.022 * game_sens_or_cm.max(0.05)),
            Self::Valorant => 360.0 / (0.07 * game_sens_or_cm.max(0.02)),
            Self::CodOverwatchRivals => 360.0 / (0.0066 * game_sens_or_cm.max(0.1)),
            Self::FortnitePercent => 360.0 / (0.05555 * game_sens_or_cm.max(0.2)),
            Self::RainbowSixSiege => 360.0 / (0.00572 * game_sens_or_cm.max(0.2)),
            Self::CmPer360AtDpi => (game_sens_or_cm.max(2.0) / 2.54) * dpi.max(100.0),
        }
    }

    pub fn compute_clamped_counts_per_360(self, game_sens_or_cm: f64, dpi: f64) -> f64 {
        self.compute_raw_counts_per_360(game_sens_or_cm, dpi)
            .round()
            .clamp(GYRO_COUNTS_MIN, GYRO_COUNTS_MAX)
    }
}

/// FIX #69: Adjusts `counts_per_360` proportionally from how many degrees a test spin rotated in-game.
pub fn calibrate_counts_from_observed_turn(current_counts: f64, observed_turn_deg: f64) -> f64 {
    let cur = current_counts.clamp(GYRO_COUNTS_MIN, GYRO_COUNTS_MAX);
    let deg = observed_turn_deg.clamp(30.0, 1440.0);
    ((cur * (360.0 / deg)).round()).clamp(GYRO_COUNTS_MIN, GYRO_COUNTS_MAX)
}

/// FIX #69: Splits a 360-degree test spin into smooth integer sub-steps whose sum equals
/// `total_counts.round() as i32` with zero cumulative rounding drift.
pub fn plan_gyro_360_spin_steps(total_counts: f64, step_count: usize) -> Vec<i32> {
    let target_total = total_counts.clamp(-64_000.0, 64_000.0).round() as i32;
    let n = step_count.max(1);
    let mut out = Vec::with_capacity(n);
    let mut emitted: i32 = 0;
    for i in 1..=n {
        let cumulative = ((target_total as f64) * (i as f64) / (n as f64)).round() as i32;
        out.push(cumulative - emitted);
        emitted = cumulative;
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TouchpadMode {
    #[default]
    MouseAndScroll,
    Ds4Passthrough,
    SwipeShortcuts,
    GyroRatchetSurfaceOnly,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LightbarMode {
    #[default]
    ManualRgb,
    BatteryGradient,
    ProfileBlue,
    RainbowCycle,
    Ds4GamePassthrough,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MicButtonAction {
    #[default]
    ControllerHardwareOnly,
    ToggleWindowsDefaultMicMute,
    PushToTalkKey(KeyTarget),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TransportPreference {
    #[default]
    Any,
    UsbOnly,
    BluetoothOnly,
}

/// Complete v3.0 Controller Profile (`#[serde(default)]` ensures new fields never break older files).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControllerProfile {
    pub name: String,
    pub output_target: VigemTargetKind,
    pub auto_cloak_hidhide: bool,
    pub left_stick: StickShapingParams,
    pub right_stick: StickShapingParams,
    pub l2_deadzone: f64,
    pub r2_deadzone: f64,
    pub trigger_sensitivity: f64,
    pub rumble_boost: f64,
    pub mirror_rumble_to_triggers: bool,
    pub trigger_haptics_enabled: bool,
    pub trigger_haptics_balance: HapticBalanceMode,
    pub l2_effect: TriggerEffect,
    pub r2_effect: TriggerEffect,
    pub trigger_intensity: TriggerIntensity,
    pub gyro: GyroConfig,
    pub touchpad_mode: TouchpadMode,
    pub touchpad_sensitivity: f64,
    pub lightbar_mode: LightbarMode,
    pub lightbar_rgb: [u8; 3],
    pub player_leds: u8,
    pub b16_mic_action: MicButtonAction,
    pub shift_share_media: bool,
    pub ps_chord_shortcuts: bool,
    pub idle_disconnect_min: u32,
    pub bindings: BTreeMap<String, ButtonBinding>,
    /// Foreground game `.exe` filenames (`"eldenring.exe"`) that auto-activate this profile.
    pub linked_executables: Vec<String>,
    pub transport_preference: TransportPreference,
    /// Opt-in (#68): Auto-start virtual controller when a linked game opens and stop it when it exits.
    #[serde(default)]
    pub auto_start_virtual_pad_with_game: bool,
    /// Opt-in (#70): Multi-track macro timelines keyed by `PhysicalButton::id_str()`.
    #[serde(default)]
    pub macros: BTreeMap<String, MacroTimeline>,
}

impl Default for ControllerProfile {
    fn default() -> Self {
        Self {
            name: "Default (Xbox 360)".to_string(),
            output_target: VigemTargetKind::Xbox360Wired,
            auto_cloak_hidhide: true,
            left_stick: StickShapingParams::default(),
            right_stick: StickShapingParams::default(),
            l2_deadzone: 0.02,
            r2_deadzone: 0.02,
            trigger_sensitivity: 1.0,
            rumble_boost: 1.0,
            mirror_rumble_to_triggers: false,
            trigger_haptics_enabled: false,
            trigger_haptics_balance: HapticBalanceMode::Balanced,
            l2_effect: TriggerEffect::Off,
            r2_effect: TriggerEffect::Off,
            trigger_intensity: TriggerIntensity::Full,
            gyro: GyroConfig::default(),
            touchpad_mode: TouchpadMode::MouseAndScroll,
            touchpad_sensitivity: 1.6,
            lightbar_mode: LightbarMode::ManualRgb,
            lightbar_rgb: [37, 99, 235],
            player_leds: 1,
            b16_mic_action: MicButtonAction::ControllerHardwareOnly,
            // FIX #52: Default Share+D-Pad media shift to false so holding Share/Back in games
            // never triggers Windows volume/track keys unless explicitly enabled.
            shift_share_media: false,
            ps_chord_shortcuts: true,
            idle_disconnect_min: 0,
            bindings: BTreeMap::new(),
            linked_executables: Vec::new(),
            transport_preference: TransportPreference::Any,
            auto_start_virtual_pad_with_game: false,
            macros: BTreeMap::new(),
        }
    }
}

impl ControllerProfile {
    pub fn set_binding(&mut self, btn: PhysicalButton, binding: Option<ButtonBinding>) {
        let key = btn.id_str().to_string();
        match binding {
            Some(b) if b.target != RemapTarget::Passthrough || b.modifier != BindingModifier::Hold => {
                self.bindings.insert(key, b);
            }
            _ => {
                self.bindings.remove(&key);
            }
        }
    }

    pub fn get_binding(&self, btn: PhysicalButton) -> Option<&ButtonBinding> {
        self.bindings.get(btn.id_str())
    }

    pub fn set_macro(&mut self, btn: PhysicalButton, timeline: Option<MacroTimeline>) {
        let key = btn.id_str().to_string();
        match timeline {
            Some(tl) if !tl.events.is_empty() => {
                self.macros.insert(key, tl);
            }
            _ => {
                self.macros.remove(&key);
            }
        }
    }

    pub fn get_macro(&self, btn: PhysicalButton) -> Option<&MacroTimeline> {
        self.macros.get(btn.id_str())
    }

    pub fn has_custom_mapping(&self, btn: PhysicalButton) -> bool {
        self.get_binding(btn).is_some() || self.get_macro(btn).is_some()
    }

    pub fn matches_executable(&self, exe_filename: &str) -> bool {
        let needle = exe_filename.trim();
        if needle.is_empty() {
            return false;
        }
        self.linked_executables
            .iter()
            .any(|cand| cand.trim().eq_ignore_ascii_case(needle))
    }
}

/// Built-in v3.0 factory presets (preserving all 4 v2.1 presets + Pro Gyro Ratchet preset).
pub fn build_builtin_v3_profiles() -> Vec<ControllerProfile> {
    let default_x360 = ControllerProfile::default();

    let fps_comp = ControllerProfile {
        name: "FPS Competitive (Gyro Ratchet)".to_string(),
        left_stick: StickShapingParams {
            deadzone: 0.05,
            anti_deadzone: 0.10,
            max_zone: 0.95,
            sensitivity: 1.0,
            curve: StickCurve::Instant,
        },
        right_stick: StickShapingParams {
            deadzone: 0.04,
            anti_deadzone: 0.12,
            max_zone: 1.0,
            sensitivity: 1.15,
            curve: StickCurve::Enhanced,
        },
        l2_deadzone: 0.0,
        r2_deadzone: 0.0,
        trigger_sensitivity: 1.60,
        rumble_boost: 1.25,
        r2_effect: TriggerEffect::preset_by_name("Weapon"),
        gyro: GyroConfig {
            mode: GyroMode::TouchpadRatchetTouchPause,
            natural_scale: 3.5,
            ..GyroConfig::default()
        },
        touchpad_mode: TouchpadMode::GyroRatchetSurfaceOnly,
        lightbar_mode: LightbarMode::ProfileBlue,
        ..ControllerProfile::default()
    };

    let racing = ControllerProfile {
        name: "Racing / Gyro Wheel".to_string(),
        left_stick: StickShapingParams {
            deadzone: 0.03,
            ..StickShapingParams::default()
        },
        l2_deadzone: 0.0,
        r2_deadzone: 0.0,
        trigger_sensitivity: 1.20,
        rumble_boost: 1.40,
        l2_effect: TriggerEffect::preset_by_name("SlopeFeedback"),
        r2_effect: TriggerEffect::preset_by_name("Resistance"),
        gyro: GyroConfig {
            mode: GyroMode::SteeringWheelLx,
            natural_scale: 1.5,
            ..GyroConfig::default()
        },
        touchpad_mode: TouchpadMode::SwipeShortcuts,
        lightbar_mode: LightbarMode::RainbowCycle,
        ..ControllerProfile::default()
    };

    let mut couch = ControllerProfile {
        name: "Couch Desktop Media".to_string(),
        output_target: VigemTargetKind::DualShock4Wired,
        left_stick: StickShapingParams {
            deadzone: 0.10,
            ..StickShapingParams::default()
        },
        right_stick: StickShapingParams {
            deadzone: 0.10,
            ..StickShapingParams::default()
        },
        gyro: GyroConfig {
            mode: GyroMode::AlwaysOnMouse,
            natural_scale: 2.0,
            ..GyroConfig::default()
        },
        touchpad_mode: TouchpadMode::MouseAndScroll,
        touchpad_sensitivity: 1.8,
        lightbar_mode: LightbarMode::BatteryGradient,
        ..ControllerProfile::default()
    };
    couch.set_binding(
        PhysicalButton::Cross,
        ButtonBinding::from_legacy_v2_rule(PhysicalButton::Cross, "Key: Space"),
    );
    couch.set_binding(
        PhysicalButton::Circle,
        ButtonBinding::from_legacy_v2_rule(PhysicalButton::Circle, "Key: Esc"),
    );
    couch.set_binding(
        PhysicalButton::Triangle,
        ButtonBinding::from_legacy_v2_rule(PhysicalButton::Triangle, "Media: Play/Pause"),
    );

    vec![default_x360, fps_comp, racing, couch]
}

pub fn get_appdata_auraforge_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("AURAForge")
    } else {
        PathBuf::from("auraforge_data")
    }
}

/// FIX #26: Loads `profiles_v3.json` with automatic `.bak` recovery & `.corrupt` preservation,
/// or migrates Python v2.1 `ds4_profiles.json` on first run.
pub fn load_or_migrate_profiles(appdata_dir: &Path) -> Vec<ControllerProfile> {
    let v3_path = appdata_dir.join("profiles_v3.json");
    let bak_path = appdata_dir.join("profiles_v3.json.bak");
    if v3_path.exists() || bak_path.exists() {
        if let Some(list) = read_json_with_backup::<Vec<ControllerProfile>>(&v3_path) {
            if !list.is_empty() {
                return list;
            }
        }
    }

    let v2_path = appdata_dir.join("ds4_profiles.json");
    if let Ok(raw_v2) = fs::read_to_string(&v2_path) {
        if let Ok(migrated) = import_python_v2_profiles_json(&raw_v2) {
            if !migrated.is_empty() {
                let _ = save_v3_profiles(appdata_dir, &migrated);
                return migrated;
            }
        }
    }

    build_builtin_v3_profiles()
}

pub fn save_v3_profiles(appdata_dir: &Path, profiles: &[ControllerProfile]) -> std::io::Result<()> {
    let v3_path = appdata_dir.join("profiles_v3.json");
    let json = serde_json::to_string_pretty(profiles).map_err(std::io::Error::other)?;
    atomic_write_str_with_backup(&v3_path, &json).map_err(std::io::Error::other)
}

/// FIX #66: Produces a clean Windows-safe `.json` filename for sharing a single profile.
pub fn sanitize_profile_filename(profile_name: &str) -> String {
    let mut stem = String::with_capacity(profile_name.len());
    let mut prev_underscore = false;
    for ch in profile_name.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            stem.push(ch);
            prev_underscore = false;
        } else if (ch.is_whitespace() || ch == '_') && !prev_underscore && !stem.is_empty() {
            stem.push('_');
            prev_underscore = true;
        }
    }
    let clean = stem.trim_matches('_');
    if clean.is_empty() {
        "AURAForge_Profile.json".to_string()
    } else {
        format!("{clean}.json")
    }
}

/// FIX #66: Exports one shareable `ControllerProfile` to a standalone `.json` file (atomic write,
/// strips any directory prefixes from `linked_executables`, and leaves no `.bak` clutter).
pub fn export_single_profile_to_path(
    profile: &ControllerProfile,
    dest_path: &Path,
) -> Result<(), String> {
    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create export folder: {e}"))?;
        }
    }
    let mut clean_prof = profile.clone();
    clean_prof.linked_executables = clean_prof
        .linked_executables
        .iter()
        .map(|s| crate::game_watcher::extract_exe_filename(s))
        .filter(|s| !s.is_empty())
        .collect();

    let json = serde_json::to_string_pretty(&clean_prof)
        .map_err(|e| format!("Failed to serialize profile: {e}"))?;
    let tmp_path = dest_path.with_extension("json.tmp");
    fs::write(&tmp_path, json.as_bytes())
        .map_err(|e| format!("Failed to write temporary profile file: {e}"))?;
    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(&tmp_path, dest_path)
        .map_err(|e| format!("Failed to finalize exported profile: {e}"))
}

// ---------------- ZERO-FRICTION IMPORTERS (PYTHON v2.1, DS4WINDOWS XML, DSX JSON) ----------------

#[derive(Debug, Deserialize)]
struct LegacyPythonV2Profile {
    #[serde(default = "default_prof_name")]
    name: String,
    #[serde(default)]
    output_mode: String,
    #[serde(default = "default_dz")]
    ls_deadzone: f64,
    #[serde(default)]
    ls_anti_deadzone: f64,
    #[serde(default = "default_one")]
    ls_max_zone: f64,
    #[serde(default = "default_one")]
    ls_sensitivity: f64,
    #[serde(default)]
    ls_curve: String,
    #[serde(default = "default_dz")]
    rs_deadzone: f64,
    #[serde(default)]
    rs_anti_deadzone: f64,
    #[serde(default = "default_one")]
    rs_max_zone: f64,
    #[serde(default = "default_one")]
    rs_sensitivity: f64,
    #[serde(default)]
    rs_curve: String,
    #[serde(default)]
    l2_deadzone: f64,
    #[serde(default)]
    r2_deadzone: f64,
    #[serde(default = "default_one")]
    trigger_sensitivity: f64,
    #[serde(default = "default_one")]
    rumble_boost: f64,
    #[serde(default)]
    gyro_mode: String,
    #[serde(default = "default_gyro_sens")]
    gyro_sensitivity: f64,
    #[serde(default)]
    gyro_invert_y: bool,
    #[serde(default)]
    touchpad_mode: String,
    #[serde(default = "default_tp_sens")]
    touchpad_sens: f64,
    #[serde(default)]
    lightbar_mode: String,
    #[serde(default = "default_true")]
    shift_share_media: bool,
    #[serde(default)]
    idle_disconnect_min: u32,
    #[serde(default)]
    remaps: BTreeMap<String, String>,
}

fn default_prof_name() -> String {
    "Migrated Profile".to_string()
}
fn default_dz() -> f64 {
    0.08
}
fn default_one() -> f64 {
    1.0
}
fn default_gyro_sens() -> f64 {
    1.4
}
fn default_tp_sens() -> f64 {
    1.6
}
fn default_true() -> bool {
    true
}

/// Migrates Python v2.1 `ds4_profiles.json` array into v3.0 `ControllerProfile` records.
pub fn import_python_v2_profiles_json(json_str: &str) -> Result<Vec<ControllerProfile>, String> {
    let raw_list: Vec<LegacyPythonV2Profile> =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid v2 profile JSON: {e}"))?;

    let mut out = Vec::with_capacity(raw_list.len());
    for p in raw_list {
        let output_target = if p.output_mode.eq_ignore_ascii_case("DualShock 4") {
            VigemTargetKind::DualShock4Wired
        } else {
            VigemTargetKind::Xbox360Wired
        };

        let gyro_mode = match p.gyro_mode.as_str() {
            "Gyro Mouse" => GyroMode::AlwaysOnMouse,
            "Gyro Aim (L2)" => GyroMode::AimOnL2,
            "Gyro Steer (LX)" => GyroMode::SteeringWheelLx,
            _ => GyroMode::Off,
        };

        let touchpad_mode = match p.touchpad_mode.as_str() {
            "DS4 Passthrough" => TouchpadMode::Ds4Passthrough,
            "Swipe Shortcuts" => TouchpadMode::SwipeShortcuts,
            "Disabled" => TouchpadMode::Disabled,
            _ => TouchpadMode::MouseAndScroll,
        };

        let lightbar_mode = match p.lightbar_mode.as_str() {
            "Battery" => LightbarMode::BatteryGradient,
            "Profile Blue" => LightbarMode::ProfileBlue,
            "Rainbow" => LightbarMode::RainbowCycle,
            "Off" => LightbarMode::Off,
            _ => LightbarMode::ManualRgb,
        };

        let mut migrated = ControllerProfile {
            name: p.name,
            output_target,
            left_stick: StickShapingParams {
                deadzone: p.ls_deadzone.clamp(0.0, 0.50),
                anti_deadzone: p.ls_anti_deadzone.clamp(0.0, 0.45),
                max_zone: p.ls_max_zone.clamp(0.50, 1.0),
                sensitivity: p.ls_sensitivity.clamp(0.25, 3.0),
                curve: StickCurve::from_name(&p.ls_curve),
            },
            right_stick: StickShapingParams {
                deadzone: p.rs_deadzone.clamp(0.0, 0.50),
                anti_deadzone: p.rs_anti_deadzone.clamp(0.0, 0.45),
                max_zone: p.rs_max_zone.clamp(0.50, 1.0),
                sensitivity: p.rs_sensitivity.clamp(0.25, 3.0),
                curve: StickCurve::from_name(&p.rs_curve),
            },
            l2_deadzone: p.l2_deadzone.clamp(0.0, 0.50),
            r2_deadzone: p.r2_deadzone.clamp(0.0, 0.50),
            trigger_sensitivity: p.trigger_sensitivity.clamp(0.25, 3.0),
            rumble_boost: p.rumble_boost.clamp(0.0, 2.5),
            gyro: GyroConfig {
                mode: gyro_mode,
                natural_scale: (p.gyro_sensitivity * 1.8).clamp(0.4, 8.0),
                invert_y: p.gyro_invert_y,
                ..GyroConfig::default()
            },
            touchpad_mode,
            touchpad_sensitivity: p.touchpad_sens.clamp(0.3, 4.0),
            lightbar_mode,
            shift_share_media: p.shift_share_media,
            idle_disconnect_min: p.idle_disconnect_min,
            ..ControllerProfile::default()
        };

        for (btn_key, rule) in &p.remaps {
            if let Some(phys) = PhysicalButton::from_name(btn_key) {
                migrated.set_binding(phys, ButtonBinding::from_legacy_v2_rule(phys, rule));
            }
        }
        out.push(migrated);
    }

    Ok(out)
}

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

/// Imports a standard DS4Windows `.xml` profile into a v3.0 `ControllerProfile`.
pub fn import_ds4windows_xml(profile_name: &str, xml: &str) -> Result<ControllerProfile, String> {
    if !xml.contains("<DS4Windows") && !xml.contains("<Profile") && !xml.contains("<LSDeadZone>") {
        return Err("Not a recognized DS4Windows XML profile".to_string());
    }

    let mut prof = ControllerProfile {
        name: if profile_name.trim().is_empty() {
            "Imported DS4Windows".to_string()
        } else {
            profile_name.trim().to_string()
        },
        ..ControllerProfile::default()
    };

    if let Some(out_dev) = extract_xml_tag(xml, "ContType").or_else(|| extract_xml_tag(xml, "outputMode")) {
        if out_dev.to_ascii_lowercase().contains("ds4") {
            prof.output_target = VigemTargetKind::DualShock4Wired;
        }
    }

    // DS4Windows stores stick deadzones either as 0..127 byte units or float
    let parse_ds4w_dz = |s: &str| -> Option<f64> {
        let v: f64 = s.parse().ok()?;
        Some(if v > 1.0 { (v / 127.0).clamp(0.0, 0.5) } else { v.clamp(0.0, 0.5) })
    };

    if let Some(v) = extract_xml_tag(xml, "LSDeadZone").and_then(parse_ds4w_dz) {
        prof.left_stick.deadzone = v;
    }
    if let Some(v) = extract_xml_tag(xml, "RSDeadZone").and_then(parse_ds4w_dz) {
        prof.right_stick.deadzone = v;
    }
    if let Some(v) = extract_xml_tag(xml, "LSAntiDeadZone").and_then(|s| s.parse::<f64>().ok()) {
        prof.left_stick.anti_deadzone = (if v > 1.0 { v / 100.0 } else { v }).clamp(0.0, 0.45);
    }
    if let Some(v) = extract_xml_tag(xml, "RSAntiDeadZone").and_then(|s| s.parse::<f64>().ok()) {
        prof.right_stick.anti_deadzone = (if v > 1.0 { v / 100.0 } else { v }).clamp(0.0, 0.45);
    }
    if let Some(v) = extract_xml_tag(xml, "L2DeadZone").and_then(|s| s.parse::<f64>().ok()) {
        prof.l2_deadzone = (if v > 1.0 { v / 255.0 } else { v }).clamp(0.0, 0.5);
    }
    if let Some(v) = extract_xml_tag(xml, "R2DeadZone").and_then(|s| s.parse::<f64>().ok()) {
        prof.r2_deadzone = (if v > 1.0 { v / 255.0 } else { v }).clamp(0.0, 0.5);
    }

    if let Some(color) = extract_xml_tag(xml, "Color") {
        let parts: Vec<u8> = color
            .split(',')
            .filter_map(|p| p.trim().parse::<u8>().ok())
            .collect();
        if parts.len() == 3 {
            prof.lightbar_rgb = [parts[0], parts[1], parts[2]];
            prof.lightbar_mode = LightbarMode::ManualRgb;
        }
    }

    if let Some(idle) = extract_xml_tag(xml, "IdleDisconnectTimeout").and_then(|s| s.parse::<u32>().ok()) {
        prof.idle_disconnect_min = idle / 60;
    }

    Ok(prof)
}

/// Imports a DSX `.json` profile export into a v3.0 `ControllerProfile`.
pub fn import_dsx_json(fallback_name: &str, json_str: &str) -> Result<ControllerProfile, String> {
    let val: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid DSX JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "DSX profile root must be a JSON object".to_string())?;

    let name = obj
        .get("Name")
        .or_else(|| obj.get("ProfileName"))
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_name)
        .trim();

    let mut prof = ControllerProfile {
        name: if name.is_empty() {
            "Imported DSX Profile".to_string()
        } else {
            name.to_string()
        },
        ..ControllerProfile::default()
    };

    if let Some(emu) = obj
        .get("ControllerEmulation")
        .or_else(|| obj.get("VirtualController"))
        .and_then(|v| v.as_str())
    {
        if emu.to_ascii_lowercase().contains("ds4") || emu.to_ascii_lowercase().contains("dualshock") {
            prof.output_target = VigemTargetKind::DualShock4Wired;
        }
    }

    if let Some(l2_name) = obj.get("LeftTriggerMode").and_then(|v| v.as_str()) {
        prof.l2_effect = TriggerEffect::preset_by_name(l2_name);
    }
    if let Some(r2_name) = obj.get("RightTriggerMode").and_then(|v| v.as_str()) {
        prof.r2_effect = TriggerEffect::preset_by_name(r2_name);
    }

    let r = obj.get("LedRed").and_then(|v| v.as_u64());
    let g = obj.get("LedGreen").and_then(|v| v.as_u64());
    let b = obj.get("LedBlue").and_then(|v| v.as_u64());
    if let (Some(rv), Some(gv), Some(bv)) = (r, g, b) {
        prof.lightbar_rgb = [(rv & 0xFF) as u8, (gv & 0xFF) as u8, (bv & 0xFF) as u8];
    }

    Ok(prof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_python_v2_ds4windows_xml_and_dsx_json_profiles() {
        let py_json = r#"[
            {
                "name": "My v2 FPS",
                "output_mode": "DualShock 4",
                "ls_deadzone": 0.05,
                "rs_curve": "Enhanced",
                "gyro_mode": "Gyro Aim (L2)",
                "remaps": {
                    "Cross": "Key: Space",
                    "R1": "Turbo Rapid (15Hz)",
                    "Paddle-L": "Circle / B"
                }
            }
        ]"#;
        let migrated = import_python_v2_profiles_json(py_json).expect("v2 migration");
        assert_eq!(migrated.len(), 1);
        let p = &migrated[0];
        assert_eq!(p.name, "My v2 FPS");
        assert_eq!(p.output_target, VigemTargetKind::DualShock4Wired);
        assert_eq!(p.right_stick.curve, StickCurve::Enhanced);
        assert_eq!(p.gyro.mode, GyroMode::AimOnL2);
        assert_eq!(
            p.get_binding(PhysicalButton::Cross).unwrap().target,
            RemapTarget::Keyboard(KeyTarget::Space)
        );
        assert_eq!(
            p.get_binding(PhysicalButton::R1).unwrap().modifier,
            BindingModifier::Turbo { hz: 15 }
        );
        assert_eq!(
            p.get_binding(PhysicalButton::EdgePaddleLeft).unwrap().target,
            RemapTarget::GamepadButton(PhysicalButton::Circle)
        );

        let ds4w_xml = r#"
            <DS4Windows>
                <ContType>DS4</ContType>
                <LSDeadZone>10</LSDeadZone>
                <Color>255,64,128</Color>
                <IdleDisconnectTimeout>600</IdleDisconnectTimeout>
            </DS4Windows>
        "#;
        let xml_prof = import_ds4windows_xml("DS4W Test", ds4w_xml).expect("DS4W XML");
        assert_eq!(xml_prof.output_target, VigemTargetKind::DualShock4Wired);
        assert!((xml_prof.left_stick.deadzone - (10.0 / 127.0)).abs() < 1e-4);
        assert_eq!(xml_prof.lightbar_rgb, [255, 64, 128]);
        assert_eq!(xml_prof.idle_disconnect_min, 10);

        let dsx_json = r#"{
            "ProfileName": "Cyberpunk Triggers",
            "LeftTriggerMode": "Bow",
            "RightTriggerMode": "MachineGun",
            "LedRed": 0, "LedGreen": 240, "LedBlue": 200
        }"#;
        let dsx_prof = import_dsx_json("Fallback", dsx_json).expect("DSX JSON");
        assert_eq!(dsx_prof.name, "Cyberpunk Triggers");
        assert_eq!(dsx_prof.l2_effect.mode_name(), "Bow");
        assert_eq!(dsx_prof.r2_effect.mode_name(), "MachineGun");
        assert_eq!(dsx_prof.lightbar_rgb, [0, 240, 200]);
    }

    #[test]
    fn corrupt_profile_file_recovers_from_bak_and_fills_missing_serde_fields() {
        let tmp = std::env::temp_dir().join("auraforge_profiles_bak_test");
        let _ = fs::remove_dir_all(&tmp);

        let mut custom = build_builtin_v3_profiles();
        custom[0].name = "Saved Primary Profile".to_string();
        save_v3_profiles(&tmp, &custom).expect("first save");
        custom[0].name = "Saved Updated Profile".to_string();
        save_v3_profiles(&tmp, &custom).expect("second save creates .bak");
        assert!(tmp.join("profiles_v3.json.bak").exists());

        // Corrupt primary profiles_v3.json -> recovers from .bak and preserves .corrupt
        fs::write(tmp.join("profiles_v3.json"), "[{truncated").unwrap();
        let recovered = load_or_migrate_profiles(&tmp);
        assert_eq!(recovered[0].name, "Saved Primary Profile");
        assert!(tmp.join("profiles_v3.json.corrupt").exists());

        // Minimal partial JSON -> #[serde(default)] fills all newer fields cleanly
        fs::write(tmp.join("profiles_v3.json"), r#"[{"name":"Minimal Schema"}]"#).unwrap();
        let partial = load_or_migrate_profiles(&tmp);
        assert_eq!(partial.len(), 1);
        assert_eq!(partial[0].name, "Minimal Schema");
        assert!(!partial[0].shift_share_media);
        assert!(!partial[0].auto_start_virtual_pad_with_game);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn export_single_profile_sanitizes_paths_and_roundtrips_json() {
        let tmp = std::env::temp_dir().join("auraforge_fix66_single_export_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        assert_eq!(
            sanitize_profile_filename("FPS Competitive (Gyro Ratchet)"),
            "FPS_Competitive_Gyro_Ratchet.json"
        );
        assert_eq!(sanitize_profile_filename("   ???   "), "AURAForge_Profile.json");

        let mut prof = ControllerProfile {
            name: "Shareable Elden Profile".to_string(),
            output_target: VigemTargetKind::DualShock4Wired,
            l2_effect: TriggerEffect::preset_by_name("Bow"),
            r2_effect: TriggerEffect::preset_by_name("Weapon"),
            lightbar_rgb: [12, 210, 165],
            auto_start_virtual_pad_with_game: true,
            linked_executables: vec![
                ["D:", "Games", "ELDEN RING", "Game", "eldenring.exe"].join("\\"),
            ],
            ..ControllerProfile::default()
        };
        prof.set_binding(
            PhysicalButton::EdgePaddleLeft,
            Some(ButtonBinding {
                target: RemapTarget::Keyboard(KeyTarget::Space),
                modifier: BindingModifier::Hold,
            }),
        );

        let out_file = tmp.join(sanitize_profile_filename(&prof.name));
        export_single_profile_to_path(&prof, &out_file).expect("export single profile");
        assert!(out_file.exists());
        assert!(!out_file.with_extension("json.tmp").exists());

        let raw = fs::read_to_string(&out_file).unwrap();
        assert!(!raw.contains("ELDEN RING"));
        assert!(raw.contains("eldenring.exe"));

        let imported =
            crate::supervisor::import_profiles_from_file_content("Fallback", "json", &raw)
                .expect("re-import exported single profile");
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].name, "Shareable Elden Profile");
        assert_eq!(imported[0].output_target, VigemTargetKind::DualShock4Wired);
        assert!(imported[0].auto_start_virtual_pad_with_game);
        assert_eq!(imported[0].linked_executables, vec!["eldenring.exe".to_string()]);
        assert_eq!(
            imported[0].get_binding(PhysicalButton::EdgePaddleLeft).unwrap().target,
            RemapTarget::Keyboard(KeyTarget::Space)
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn gyro_360_guided_setup_math_and_smooth_spin_planner() {
        // Undershot (270 deg instead of 360 deg) -> increases counts proportionally (3600 -> 4800)
        assert_eq!(calibrate_counts_from_observed_turn(3_600.0, 270.0), 4_800.0);
        // Overshot (450 deg instead of 360 deg) -> decreases counts proportionally (4500 -> 3600)
        assert_eq!(calibrate_counts_from_observed_turn(4_500.0, 450.0), 3_600.0);
        assert_eq!(calibrate_counts_from_observed_turn(3_770.0, 360.0), 3_770.0);

        // Source/CS2 sensitivity 2.0 (m_yaw 0.022) -> 360 / 0.044 = 8181.8 -> 8182 counts
        assert_eq!(
            GyroGamePreset::Cs2ApexSource.compute_clamped_counts_per_360(2.0, 800.0),
            8_182.0
        );
        // Valorant sensitivity 0.5 (yaw 0.07) -> 360 / 0.035 = 10285.7 -> 10286 counts
        assert_eq!(
            GyroGamePreset::Valorant.compute_clamped_counts_per_360(0.5, 800.0),
            10_286.0
        );
        // Physical 25.4 cm/360 (10 inches) at 800 DPI -> exact 8000 counts
        assert_eq!(
            GyroGamePreset::CmPer360AtDpi.compute_clamped_counts_per_360(25.4, 800.0),
            8_000.0
        );

        // Smooth spin step planner preserves exact integer sum across arbitrary counts & step counts
        for (counts, steps_n) in [(3_770.0, 35usize), (8_182.0, 35), (15_999.0, 40), (500.0, 20)] {
            let steps = plan_gyro_360_spin_steps(counts, steps_n);
            assert_eq!(steps.len(), steps_n);
            let sum: i32 = steps.iter().sum();
            assert_eq!(sum, counts.round() as i32);
            let min_s = *steps.iter().min().unwrap();
            let max_s = *steps.iter().max().unwrap();
            assert!(max_s - min_s <= 1, "Steps must be uniform within 1 px: {min_s}..={max_s}");
        }
    }
}