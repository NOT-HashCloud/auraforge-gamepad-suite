//! All 17 DSX-compatible DualSense Adaptive Trigger hardware modes,
//! global intensity scaling, rumble-to-trigger translation, and DSX UDP mapping.

use serde::{Deserialize, Serialize};

/// Canonical 11-byte "Off" payload releasing the DualSense trigger actuator cleanly.
pub const TRIGGER_OFF_BYTES: [u8; 11] = [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// Per-profile global intensity scaler for Adaptive Trigger motor force.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TriggerIntensity {
    Off,
    Weak,
    Medium,
    Strong,
    #[default]
    Full,
}

impl TriggerIntensity {
    pub fn scale_u8(self, value: u8) -> u8 {
        let factor = match self {
            TriggerIntensity::Off => return 0,
            TriggerIntensity::Weak => 0.35,
            TriggerIntensity::Medium => 0.60,
            TriggerIntensity::Strong => 0.82,
            TriggerIntensity::Full => 1.00,
        };
        ((value as f64) * factor).round().clamp(0.0, 255.0) as u8
    }

    /// Scales a `1..=8` zone strength level (where `0` means inactive).
    pub fn scale_zone_level(self, level_0_to_8: u8) -> u8 {
        let lvl = level_0_to_8.min(8);
        if lvl == 0 {
            return 0;
        }
        match self {
            TriggerIntensity::Off => 0,
            TriggerIntensity::Weak => ((lvl as u16 * 35) / 100).max(1) as u8,
            TriggerIntensity::Medium => ((lvl as u16 * 62) / 100).max(1) as u8,
            TriggerIntensity::Strong => ((lvl as u16 * 84) / 100).max(1) as u8,
            TriggerIntensity::Full => lvl,
        }
    }
}

/// Complete 17-mode DualSense Adaptive Trigger catalog (+ raw 11-byte custom passthrough).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TriggerEffect {
    /// 1. Releases actuator resistance (`0x05`).
    #[default]
    Off,
    /// 2. Continuous resistance from `start_pos` (`0..=255`) at `force` (`0..=255`) (`0x01`).
    Resistance { start_pos: u8, force: u8 },
    /// 3. Section / GameCube half-press wall between `start_pos` and `end_pos` (`0x02`).
    Section { start_pos: u8, end_pos: u8, force: u8 },
    /// 4. Firearm trigger wall and crisp break (`0x22`, zones `2..=7` -> `3..=8`, strength `1..=8`).
    Weapon { start_zone: u8, end_zone: u8, strength: u8 },
    /// 5. Bow draw resistance with snap-back force (`0x25`, zones `1..=7` -> `2..=8`, levels `1..=8`).
    Bow {
        start_zone: u8,
        end_zone: u8,
        strength: u8,
        snap_force: u8,
    },
    /// 6. Rhythmic two-step galloping pulse (`0x26`, `frequency_hz` typically `8..=18`).
    Gallop { frequency_hz: u8 },
    /// 7. Automatic recoil vibration (`0x26`, `start_zone` `0..=8`, `strength` `1..=8`).
    MachineGun {
        start_zone: u8,
        strength: u8,
        frequency_hz: u8,
        period_tenths: u8,
    },
    /// 8. Immediate full-travel heavy mechanical lock (`0x01`).
    Rigid,
    /// 9. Midpoint tactile catch and release (`0x02`).
    Pulse,
    /// 10. Three-stepped mechanical ratchet detents across zones `1, 4, 7` (`0x21`).
    Choppy,
    /// 11. Light linear preload across travel (`0x21`).
    Soft,
    /// 12. Balanced medium tension across travel (`0x21`).
    Medium,
    /// 13. Maximum linear tension across full travel (`0x21`).
    Strong,
    /// 14. Continuous vibration past `start_zone` (`0..=8`) (`0x26`).
    Vibrate {
        start_zone: u8,
        amplitude: u8,
        frequency_hz: u8,
    },
    /// 15. Smoothly ramped pedal resistance from `start_strength` to `end_strength` (`0x21`).
    SlopeFeedback {
        start_zone: u8,
        end_zone: u8,
        start_strength: u8,
        end_strength: u8,
    },
    /// 16. Arbitrary 10-zone resistance profile (`0` = off, `1..=8` = force per zone) (`0x21`).
    MultiplePositionFeedback { zones: [u8; 10] },
    /// 17. Arbitrary 10-zone vibration profile (`0` = off, `1..=8` = amplitude per zone) (`0x26`).
    MultiplePositionVibration { frequency_hz: u8, zones: [u8; 10] },
    /// Raw 11-byte DualSense actuator payload (used by DSX `CustomTriggerValue` game mods).
    RawCustom { bytes: [u8; 11] },
}

impl TriggerEffect {
    /// Named quick-select presets for UI toolbars and CLI commands.
    pub const PRESET_NAMES: [&'static str; 17] = [
        "Off",
        "Resistance",
        "Section",
        "Weapon",
        "Bow",
        "Gallop",
        "MachineGun",
        "Rigid",
        "Pulse",
        "Choppy",
        "Soft",
        "Medium",
        "Strong",
        "Vibrate",
        "SlopeFeedback",
        "MultiplePositionFeedback",
        "MultiplePositionVibration",
    ];

    pub fn preset_by_name(name: &str) -> Self {
        match name.trim() {
            "Resistance" => TriggerEffect::Resistance { start_pos: 36, force: 210 },
            "Section" | "GameCube" => TriggerEffect::Section {
                start_pos: 72,
                end_pos: 168,
                force: 255,
            },
            "Weapon" => TriggerEffect::Weapon {
                start_zone: 2,
                end_zone: 6,
                strength: 8,
            },
            "Bow" => TriggerEffect::Bow {
                start_zone: 1,
                end_zone: 7,
                strength: 8,
                snap_force: 7,
            },
            "Gallop" => TriggerEffect::Gallop { frequency_hz: 11 },
            "MachineGun" => TriggerEffect::MachineGun {
                start_zone: 3,
                strength: 8,
                frequency_hz: 24,
                period_tenths: 0,
            },
            "Rigid" => TriggerEffect::Rigid,
            "Pulse" => TriggerEffect::Pulse,
            "Choppy" => TriggerEffect::Choppy,
            "Soft" | "VerySoft" => TriggerEffect::Soft,
            "Medium" => TriggerEffect::Medium,
            "Strong" | "Hard" | "VeryHard" => TriggerEffect::Strong,
            "Vibrate" => TriggerEffect::Vibrate {
                start_zone: 2,
                amplitude: 6,
                frequency_hz: 32,
            },
            "SlopeFeedback" => TriggerEffect::SlopeFeedback {
                start_zone: 1,
                end_zone: 9,
                start_strength: 2,
                end_strength: 8,
            },
            "MultiplePositionFeedback" => TriggerEffect::MultiplePositionFeedback {
                zones: [0, 2, 3, 4, 5, 6, 7, 8, 8, 8],
            },
            "MultiplePositionVibration" => TriggerEffect::MultiplePositionVibration {
                frequency_hz: 28,
                zones: [0, 0, 3, 4, 5, 6, 7, 8, 8, 8],
            },
            _ => TriggerEffect::Off,
        }
    }

    pub fn mode_name(&self) -> &'static str {
        match self {
            TriggerEffect::Off => "Off",
            TriggerEffect::Resistance { .. } => "Resistance",
            TriggerEffect::Section { .. } => "Section",
            TriggerEffect::Weapon { .. } => "Weapon",
            TriggerEffect::Bow { .. } => "Bow",
            TriggerEffect::Gallop { .. } => "Gallop",
            TriggerEffect::MachineGun { .. } => "MachineGun",
            TriggerEffect::Rigid => "Rigid",
            TriggerEffect::Pulse => "Pulse",
            TriggerEffect::Choppy => "Choppy",
            TriggerEffect::Soft => "Soft",
            TriggerEffect::Medium => "Medium",
            TriggerEffect::Strong => "Strong",
            TriggerEffect::Vibrate { .. } => "Vibrate",
            TriggerEffect::SlopeFeedback { .. } => "SlopeFeedback",
            TriggerEffect::MultiplePositionFeedback { .. } => "MultiplePositionFeedback",
            TriggerEffect::MultiplePositionVibration { .. } => "MultiplePositionVibration",
            TriggerEffect::RawCustom { .. } => "RawCustom",
        }
    }

    /// Serializes the effect into the exact 11-byte DualSense trigger register block.
    pub fn encode(&self, intensity: TriggerIntensity) -> [u8; 11] {
        if intensity == TriggerIntensity::Off {
            return TRIGGER_OFF_BYTES;
        }

        match *self {
            TriggerEffect::Off => TRIGGER_OFF_BYTES,

            TriggerEffect::Resistance { start_pos, force } => {
                let scaled = intensity.scale_u8(force);
                if scaled == 0 {
                    TRIGGER_OFF_BYTES
                } else {
                    [0x01, start_pos, scaled, 0, 0, 0, 0, 0, 0, 0, 0]
                }
            }

            TriggerEffect::Section {
                start_pos,
                end_pos,
                force,
            } => {
                let scaled = intensity.scale_u8(force);
                if scaled == 0 {
                    return TRIGGER_OFF_BYTES;
                }
                let s = start_pos.min(245);
                let e = end_pos.max(s.saturating_add(10));
                [0x02, s, e, scaled, 0, 0, 0, 0, 0, 0, 0]
            }

            TriggerEffect::Weapon {
                start_zone,
                end_zone,
                strength,
            } => {
                let lvl = intensity.scale_zone_level(strength);
                if lvl == 0 {
                    return TRIGGER_OFF_BYTES;
                }
                let s = start_zone.clamp(2, 7);
                let e = end_zone.clamp(s + 1, 8);
                let mask = (1u16 << s) | (1u16 << e);
                let [m0, m1] = mask.to_le_bytes();
                [0x22, m0, m1, (lvl - 1) & 0x07, 0, 0, 0, 0, 0, 0, 0]
            }

            TriggerEffect::Bow {
                start_zone,
                end_zone,
                strength,
                snap_force,
            } => {
                let str_lvl = intensity.scale_zone_level(strength);
                let snap_lvl = intensity.scale_zone_level(snap_force);
                if str_lvl == 0 {
                    return TRIGGER_OFF_BYTES;
                }
                let s = start_zone.clamp(1, 7);
                let e = end_zone.clamp(s + 1, 8);
                let mask = (1u16 << s) | (1u16 << e);
                let [m0, m1] = mask.to_le_bytes();
                let snap_bits = if snap_lvl > 0 { (snap_lvl - 1) & 0x07 } else { 0 };
                let forces = ((str_lvl - 1) & 0x07) | (snap_bits << 3);
                [0x25, m0, m1, forces, 0, 0, 0, 0, 0, 0, 0]
            }

            TriggerEffect::Gallop { frequency_hz } => {
                let mut zones = [0u8; 10];
                for z in 2..10 {
                    let raw = if z % 2 == 1 { 8 } else { 4 };
                    zones[z] = intensity.scale_zone_level(raw);
                }
                encode_multi_zone_vibration(frequency_hz.max(1), 0, &zones)
            }

            TriggerEffect::MachineGun {
                start_zone,
                strength,
                frequency_hz,
                period_tenths,
            } => {
                let lvl = intensity.scale_zone_level(strength);
                if lvl == 0 {
                    return TRIGGER_OFF_BYTES;
                }
                let mut zones = [0u8; 10];
                let s = (start_zone as usize).min(9);
                for z in zones.iter_mut().skip(s) {
                    *z = lvl;
                }
                encode_multi_zone_vibration(frequency_hz.max(1), period_tenths, &zones)
            }

            TriggerEffect::Rigid => {
                let scaled = intensity.scale_u8(255);
                [0x01, 0x00, scaled, 0, 0, 0, 0, 0, 0, 0, 0]
            }

            TriggerEffect::Pulse => {
                let scaled = intensity.scale_u8(235);
                [0x02, 0x24, 0x94, scaled, 0, 0, 0, 0, 0, 0, 0]
            }

            TriggerEffect::Choppy => {
                let notch = intensity.scale_zone_level(7);
                let mut zones = [0u8; 10];
                zones[1] = notch;
                zones[4] = notch;
                zones[7] = notch;
                encode_multi_zone_feedback(&zones)
            }

            TriggerEffect::Soft => {
                let lvl = intensity.scale_zone_level(2);
                let zones = [0, lvl, lvl, lvl, lvl, lvl, lvl, lvl, lvl, lvl];
                encode_multi_zone_feedback(&zones)
            }

            TriggerEffect::Medium => {
                let lvl = intensity.scale_zone_level(5);
                let zones = [0, lvl, lvl, lvl, lvl, lvl, lvl, lvl, lvl, lvl];
                encode_multi_zone_feedback(&zones)
            }

            TriggerEffect::Strong => {
                let lvl = intensity.scale_zone_level(8);
                let zones = [lvl; 10];
                encode_multi_zone_feedback(&zones)
            }

            TriggerEffect::Vibrate {
                start_zone,
                amplitude,
                frequency_hz,
            } => {
                let lvl = intensity.scale_zone_level(amplitude);
                if lvl == 0 || frequency_hz == 0 {
                    return TRIGGER_OFF_BYTES;
                }
                let mut zones = [0u8; 10];
                let s = (start_zone as usize).min(9);
                for z in zones.iter_mut().skip(s) {
                    *z = lvl;
                }
                encode_multi_zone_vibration(frequency_hz, 0, &zones)
            }

            TriggerEffect::SlopeFeedback {
                start_zone,
                end_zone,
                start_strength,
                end_strength,
            } => {
                let s = (start_zone as usize).min(8);
                let e = (end_zone as usize).clamp(s + 1, 9);
                let s_lvl = start_strength.clamp(1, 8) as f64;
                let e_lvl = end_strength.clamp(1, 8) as f64;
                let span = (e - s) as f64;
                let mut zones = [0u8; 10];
                for (i, slot) in zones.iter_mut().enumerate().take(e + 1).skip(s) {
                    let t = ((i - s) as f64) / span;
                    let interp = (s_lvl + (e_lvl - s_lvl) * t).round() as u8;
                    *slot = intensity.scale_zone_level(interp);
                }
                encode_multi_zone_feedback(&zones)
            }

            TriggerEffect::MultiplePositionFeedback { zones } => {
                let mut scaled = [0u8; 10];
                for i in 0..10 {
                    scaled[i] = intensity.scale_zone_level(zones[i]);
                }
                encode_multi_zone_feedback(&scaled)
            }

            TriggerEffect::MultiplePositionVibration {
                frequency_hz,
                zones,
            } => {
                if frequency_hz == 0 {
                    return TRIGGER_OFF_BYTES;
                }
                let mut scaled = [0u8; 10];
                for i in 0..10 {
                    scaled[i] = intensity.scale_zone_level(zones[i]);
                }
                encode_multi_zone_vibration(frequency_hz, 0, &scaled)
            }

            TriggerEffect::RawCustom { bytes } => bytes,
        }
    }

    /// FIX #49: Translates official Paliverse DSX v2 / v3.1 UDP `TriggerMode` IDs `0..=21`
    /// and `CustomTriggerValue` (`12`) sub-modes into valid DualSense hardware opcodes.
    pub fn from_dsx_udp(mode_id: u8, params: &[u8]) -> Self {
        let p = |idx: usize, default: u8| params.get(idx).copied().unwrap_or(default);
        match mode_id {
            0 => TriggerEffect::Off, // Normal
            1 => TriggerEffect::Section {
                // GameCube half-press wall + click
                start_pos: 144,
                end_pos: 168,
                force: 255,
            },
            2 | 3 => TriggerEffect::Soft, // VerySoft / Soft
            4 | 5 => TriggerEffect::Strong, // Hard / VeryHard
            6 | 7 => TriggerEffect::Rigid, // Hardest / Rigid
            8 => TriggerEffect::Vibrate {
                // VibrateTrigger (custom frequency at params[0])
                start_zone: 1,
                amplitude: 8,
                frequency_hz: p(0, 36).max(1),
            },
            9 => TriggerEffect::Choppy,
            10 => TriggerEffect::Medium,
            11 => TriggerEffect::Pulse, // VibrateTriggerPulse
            12 => {
                // CustomTriggerValue: either raw DualSense opcode (0x21..=0x26) or DSX sub-mode (0..=16)
                let sub = p(0, 0);
                if matches!(sub, 0x21 | 0x22 | 0x25 | 0x26) {
                    let mut raw = [0u8; 11];
                    for (dst, src) in raw.iter_mut().zip(params.iter().copied()) {
                        *dst = src;
                    }
                    TriggerEffect::RawCustom { bytes: raw }
                } else {
                    match sub {
                        0 => TriggerEffect::Off,
                        1 | 2 => TriggerEffect::Resistance {
                            start_pos: p(1, 0),
                            force: p(2, 255).max(1),
                        },
                        3 | 4 => TriggerEffect::Section {
                            start_pos: p(1, 64),
                            end_pos: p(2, 192),
                            force: p(3, 255).max(1),
                        },
                        5..=16 => {
                            let freq = p(1, 0);
                            if freq > 0 {
                                TriggerEffect::Vibrate {
                                    start_zone: (p(2, 36) / 28).min(8),
                                    amplitude: 8,
                                    frequency_hz: freq,
                                }
                            } else {
                                TriggerEffect::Pulse
                            }
                        }
                        _ => TriggerEffect::Off,
                    }
                }
            }
            13 => {
                let raw_s = p(0, 1);
                let start_pos = if raw_s <= 9 { raw_s * 28 } else { raw_s };
                let raw_f = p(1, 8);
                let force = if raw_f <= 8 {
                    ((raw_f.max(1) as u16 * 255) / 8) as u8
                } else {
                    raw_f
                };
                TriggerEffect::Resistance { start_pos, force }
            }
            14 => TriggerEffect::Bow {
                start_zone: p(0, 1),
                end_zone: p(1, 7),
                strength: p(2, 8),
                snap_force: p(3, 7),
            },
            15 => TriggerEffect::Gallop {
                frequency_hz: p(4, 11).max(1),
            },
            16 => TriggerEffect::Weapon {
                start_zone: p(0, 2),
                end_zone: p(1, 6),
                strength: p(2, 8),
            },
            17 => TriggerEffect::Vibrate {
                start_zone: p(0, 2),
                amplitude: p(1, 6).clamp(1, 8),
                frequency_hz: p(2, 28).max(1),
            },
            18 => TriggerEffect::MachineGun {
                start_zone: p(0, 2),
                strength: p(2, 8).clamp(1, 8),
                frequency_hz: p(4, 24).max(1),
                period_tenths: p(5, 0),
            },
            19 => {
                if params.len() <= 2 {
                    // DSX VIBRATE_TRIGGER_10Hz
                    TriggerEffect::Vibrate {
                        start_zone: 1,
                        amplitude: 8,
                        frequency_hz: 10,
                    }
                } else {
                    let mut zones = [0u8; 10];
                    for (i, slot) in zones.iter_mut().enumerate() {
                        *slot = p(i, 0).min(8);
                    }
                    TriggerEffect::MultiplePositionFeedback { zones }
                }
            }
            20 => TriggerEffect::SlopeFeedback {
                start_zone: p(0, 1),
                end_zone: p(1, 9),
                start_strength: p(2, 2),
                end_strength: p(3, 8),
            },
            21 => {
                let freq = p(0, 25).max(1);
                let mut zones = [0u8; 10];
                for (i, slot) in zones.iter_mut().enumerate() {
                    *slot = p(i + 1, 0).min(8);
                }
                TriggerEffect::MultiplePositionVibration {
                    frequency_hz: freq,
                    zones,
                }
            }
            _ => TriggerEffect::Off,
        }
    }
}

/// Converts a game rumble motor byte (`0..=255`) into a dynamic Adaptive Trigger vibration effect.
pub fn rumble_to_trigger_effect(motor_u8: u8, start_zone: u8) -> TriggerEffect {
    if motor_u8 < 12 {
        return TriggerEffect::Off;
    }
    let amplitude = (((motor_u8 as u16) * 8) / 255).clamp(1, 8) as u8;
    let frequency_hz = (14 + ((motor_u8 as u16) * 34) / 255) as u8;
    TriggerEffect::Vibrate {
        start_zone: start_zone.min(7),
        amplitude,
        frequency_hz,
    }
}

fn pack_10_zones_3bit(zones: &[u8; 10]) -> (u16, u32) {
    let mut mask = 0u16;
    let mut packed = 0u32;
    for (i, &lvl) in zones.iter().enumerate() {
        let clamped = lvl.min(8);
        if clamped > 0 {
            mask |= 1u16 << i;
            let three_bit = ((clamped - 1) & 0x07) as u32;
            packed |= three_bit << (3 * i);
        }
    }
    (mask, packed)
}

fn encode_multi_zone_feedback(zones: &[u8; 10]) -> [u8; 11] {
    let (mask, packed) = pack_10_zones_3bit(zones);
    if mask == 0 {
        return TRIGGER_OFF_BYTES;
    }
    let [m0, m1] = mask.to_le_bytes();
    let [f0, f1, f2, f3] = packed.to_le_bytes();
    [0x21, m0, m1, f0, f1, f2, f3, 0, 0, 0, 0]
}

fn encode_multi_zone_vibration(freq_hz: u8, period_tenths: u8, zones: &[u8; 10]) -> [u8; 11] {
    let (mask, packed) = pack_10_zones_3bit(zones);
    if mask == 0 || freq_hz == 0 {
        return TRIGGER_OFF_BYTES;
    }
    let [m0, m1] = mask.to_le_bytes();
    let [a0, a1, a2, a3] = packed.to_le_bytes();
    // Byte 9 (`freq_hz`) maps to common[19] (R2) and common[30] (L2) per DualSense spec.
    [0x26, m0, m1, a0, a1, a2, a3, 0, 0, freq_hz, period_tenths]
}