//! Sony DualSense (`0x0CE6`) & DualSense Edge (`0x0DF2`) Wire Protocol Codec:
//! - Atomic 47-byte output common with fixed byte-38 `valid_flag2` (`0x02 | 0x04`)
//! - USB `0x02` (64B) & Bluetooth `0x31` (78B, `31 [seq<<4] 10` header + `0xA2` CRC-32)
//! - Feature Reports `0x05` (factory IMU calibration), `0x09` (MAC), `0x20` (BDM & firmware)
//! - USB `0x01` & BT `0x31` input parser including `0.33us` sensor clock, 2-finger touch,
//!   and DualSense Edge (`0x0DF2`) `Fn` + Back-Paddle buttons.

use serde::{Deserialize, Serialize};

use crate::triggers::TRIGGER_OFF_BYTES;

pub const SONY_VID: u16 = 0x054C;
pub const DUALSENSE_PID: u16 = 0x0CE6;
pub const DUALSENSE_EDGE_PID: u16 = 0x0DF2;

pub const STANDARD_GRAVITY: f64 = 9.80665;
pub const DEG_TO_RAD: f64 = std::f64::consts::PI / 180.0;

pub const BT_INPUT_CRC_SEED: u8 = 0xA1;
pub const BT_OUTPUT_CRC_SEED: u8 = 0xA2;
pub const BT_FEATURE_CRC_SEED: u8 = 0xA3;

/// White Player Indicator LED bitmasks (0..=5 active LEDs under the touchpad).
pub const PLAYER_LED_MASKS: [u8; 6] = [0x00, 0x04, 0x0A, 0x15, 0x1B, 0x1F];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualSenseDecodeError {
    PacketTooShort,
    UnsupportedReportId(u8),
    BluetoothBasicModeNeedsWake,
    CrcMismatch { expected: u32, actual: u32 },
    InvalidCalibration,
}

/// Computes Sony's seeded IEEE CRC-32 (`crc32([seed_prefix] + payload_without_crc)`).
pub fn compute_ds_crc32(seed_prefix: u8, payload_without_crc: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&[seed_prefix]);
    hasher.update(payload_without_crc);
    hasher.finalize()
}

/// Verifies the trailing 4-byte little-endian CRC-32 on a Bluetooth DualSense/DS4 packet.
pub fn verify_bt_packet_crc32(seed_prefix: u8, full_packet: &[u8]) -> Result<(), DualSenseDecodeError> {
    if full_packet.len() < 5 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }
    let split = full_packet.len() - 4;
    let expected = compute_ds_crc32(seed_prefix, &full_packet[..split]);
    let actual = u32::from_le_bytes([
        full_packet[split],
        full_packet[split + 1],
        full_packet[split + 2],
        full_packet[split + 3],
    ]);
    if expected == actual {
        Ok(())
    } else {
        Err(DualSenseDecodeError::CrcMismatch { expected, actual })
    }
}

/// Decodes DualSense motherboard revision (`BDM-010..060` or `Edge`) from Feature Report `0x20`.
pub fn decode_bdm_revision(pid: u16, hw_info: u32) -> String {
    if pid == DUALSENSE_EDGE_PID {
        return "DualSense Edge (CFI-ZCP1)".to_string();
    }
    if hw_info == 0 {
        return "Unknown".to_string();
    }
    let rev_byte = ((hw_info >> 8) & 0xFF) as u8;
    match rev_byte {
        0x03 => "BDM-010".to_string(),
        0x04 => "BDM-020".to_string(),
        0x05 => "BDM-030".to_string(),
        0x06 => "BDM-040".to_string(),
        0x07 | 0x08 => "BDM-050".to_string(),
        b if b > 0x08 => format!("BDM-060 (HW 0x{:04X})", hw_info & 0xFFFF),
        _ => format!("BDM (0x{:04X})", hw_info & 0xFFFF),
    }
}

/// Decoded metadata from DualSense Feature Report `0x20` (64 bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualSenseFirmwareInfo {
    pub build_date: String,
    pub hw_info: u32,
    pub fw_version: u32,
    pub board_revision: String,
    pub supports_compat_vibration2: bool,
}

impl DualSenseFirmwareInfo {
    pub fn from_feature_report_0x20(pid: u16, buf: &[u8]) -> Result<Self, DualSenseDecodeError> {
        if buf.len() < 32 {
            return Err(DualSenseDecodeError::PacketTooShort);
        }
        if buf[0] != 0x20 {
            return Err(DualSenseDecodeError::UnsupportedReportId(buf[0]));
        }
        let date_raw = String::from_utf8_lossy(&buf[1..12]);
        let time_raw = String::from_utf8_lossy(&buf[12..20]);
        let date_clean = date_raw
            .trim_matches(char::from(0))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let time_clean = time_raw.trim_matches(char::from(0)).trim();
        let build_date = if time_clean.is_empty() {
            date_clean
        } else {
            format!("{date_clean} {time_clean}")
        };

        let hw_info = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]);
        let fw_version = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]);
        let board_revision = decode_bdm_revision(pid, hw_info);
        let supports_compat_vibration2 = fw_version >= 0x0224;

        Ok(Self {
            build_date,
            hw_info,
            fw_version,
            board_revision,
            supports_compat_vibration2,
        })
    }
}

/// Extracts `XX:XX:XX:XX:XX:XX` Bluetooth pairing MAC from Feature Report `0x09` (20 bytes).
pub fn parse_pairing_mac_0x09(buf: &[u8]) -> Result<String, DualSenseDecodeError> {
    if buf.len() < 7 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }
    if buf[0] != 0x09 {
        return Err(DualSenseDecodeError::UnsupportedReportId(buf[0]));
    }
    let mac = [buf[6], buf[5], buf[4], buf[3], buf[2], buf[1]];
    if mac.iter().all(|&b| b == 0) {
        return Err(DualSenseDecodeError::InvalidCalibration);
    }
    Ok(format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    ))
}

/// Factory 6-Axis IMU trim decoded from DualSense Feature Report `0x05` (41 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImuCalibration {
    pub valid: bool,
    pub gyro_bias: [f64; 3],
    pub gyro_scale_rad_s: [f64; 3],
    pub accel_bias: [f64; 3],
    pub accel_scale_m_s2: [f64; 3],
}

impl Default for ImuCalibration {
    fn default() -> Self {
        let nom_g = (2000.0 / 32768.0) * DEG_TO_RAD;
        let nom_a = STANDARD_GRAVITY / 8192.0;
        Self {
            valid: false,
            gyro_bias: [0.0; 3],
            gyro_scale_rad_s: [nom_g; 3],
            accel_bias: [0.0; 3],
            accel_scale_m_s2: [nom_a; 3],
        }
    }
}

impl ImuCalibration {
    pub fn from_feature_report_0x05(buf: &[u8]) -> Result<Self, DualSenseDecodeError> {
        if buf.len() < 35 {
            return Err(DualSenseDecodeError::PacketTooShort);
        }
        if buf[0] != 0x05 {
            return Err(DualSenseDecodeError::UnsupportedReportId(buf[0]));
        }

        let read_i16 = |off: usize| i16::from_le_bytes([buf[off], buf[off + 1]]);

        let gb = [read_i16(1), read_i16(3), read_i16(5)];
        let v = [
            read_i16(7),
            read_i16(9),
            read_i16(11),
            read_i16(13),
            read_i16(15),
            read_i16(17),
        ];
        let spd_plus = read_i16(19);
        let spd_minus = read_i16(21);
        let av = [
            read_i16(23),
            read_i16(25),
            read_i16(27),
            read_i16(29),
            read_i16(31),
            read_i16(33),
        ];

        // Auto-detect interleaved (USB) vs grouped (some BT firmware) gyro plus/minus ordering.
        let g_pairs = if (v[0] as i32 + v[1] as i32).abs() <= (v[0] as i32 + v[3] as i32).abs() {
            [(v[0], v[1]), (v[2], v[3]), (v[4], v[5])]
        } else {
            [(v[0], v[3]), (v[1], v[4]), (v[2], v[5])]
        };

        let speed_2x = (spd_plus as f64) + (spd_minus as f64);
        if speed_2x <= 100.0 {
            return Err(DualSenseDecodeError::InvalidCalibration);
        }

        let mut gyro_scale_rad_s = [0.0; 3];
        for (i, &(plus_v, minus_v)) in g_pairs.iter().enumerate() {
            let denom = ((plus_v as f64) - (minus_v as f64)).abs();
            if denom < 500.0 {
                return Err(DualSenseDecodeError::InvalidCalibration);
            }
            gyro_scale_rad_s[i] = (speed_2x / denom) * DEG_TO_RAD;
        }

        let a_pairs = [(av[0], av[1]), (av[2], av[3]), (av[4], av[5])];
        let mut accel_bias = [0.0; 3];
        let mut accel_scale_m_s2 = [0.0; 3];
        for (i, &(plus_v, minus_v)) in a_pairs.iter().enumerate() {
            let span = ((plus_v as f64) - (minus_v as f64)).abs();
            if span < 1000.0 {
                return Err(DualSenseDecodeError::InvalidCalibration);
            }
            accel_bias[i] = ((plus_v as f64) + (minus_v as f64)) * 0.5;
            accel_scale_m_s2[i] = (2.0 * STANDARD_GRAVITY) / span;
        }

        Ok(Self {
            valid: true,
            gyro_bias: [gb[0] as f64, gb[1] as f64, gb[2] as f64],
            gyro_scale_rad_s,
            accel_bias,
            accel_scale_m_s2,
        })
    }

    pub fn transform_gyro(&self, gx: i16, gy: i16, gz: i16) -> [f64; 3] {
        [
            (gx as f64 - self.gyro_bias[0]) * self.gyro_scale_rad_s[0],
            (gy as f64 - self.gyro_bias[1]) * self.gyro_scale_rad_s[1],
            (gz as f64 - self.gyro_bias[2]) * self.gyro_scale_rad_s[2],
        ]
    }

    pub fn transform_accel(&self, ax: i16, ay: i16, az: i16) -> [f64; 3] {
        [
            (ax as f64 - self.accel_bias[0]) * self.accel_scale_m_s2[0],
            (ay as f64 - self.accel_bias[1]) * self.accel_scale_m_s2[1],
            (az as f64 - self.accel_bias[2]) * self.accel_scale_m_s2[2],
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BatteryState {
    #[default]
    Discharging,
    Charging,
    Full,
    AbnormalVoltage,
    AbnormalTemperature,
    ChargingError,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct TouchFinger {
    pub active: bool,
    pub tracking_id: u8,
    pub raw_x: u16,
    pub raw_y: u16,
    pub norm_x: f32,
    pub norm_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DualSenseButtons {
    pub cross: bool,
    pub circle: bool,
    pub square: bool,
    pub triangle: bool,
    pub l1: bool,
    pub r1: bool,
    pub l2_digital: bool,
    pub r2_digital: bool,
    pub create: bool,
    pub options: bool,
    pub l3: bool,
    pub r3: bool,
    pub ps: bool,
    pub touch_click: bool,
    pub mic_mute: bool,
    pub dpad_up: bool,
    pub dpad_down: bool,
    pub dpad_left: bool,
    pub dpad_right: bool,
    // DualSense Edge (`0x0DF2`) hardware buttons in `data[9]`
    pub edge_fn_left: bool,
    pub edge_fn_right: bool,
    pub edge_paddle_left: bool,
    pub edge_paddle_right: bool,
}

/// Decoded full telemetry frame from DualSense USB `0x01` or Bluetooth `0x31`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DualSenseInputFrame {
    pub is_bluetooth: bool,
    pub seq_number: u8,
    pub lx_u8: u8,
    pub ly_u8: u8,
    pub rx_u8: u8,
    pub ry_u8: u8,
    pub l2_u8: u8,
    pub r2_u8: u8,
    /// Signed `[-1.0 ..= +1.0]` analog stick coordinates (`+Y` = down, matching SDL convention).
    pub lx: f64,
    pub ly: f64,
    pub rx: f64,
    pub ry: f64,
    /// Normalized `[0.0 ..= 1.0]` trigger pull depths.
    pub l2: f64,
    pub r2: f64,
    pub buttons: DualSenseButtons,
    pub raw_gyro: [i16; 3],
    pub raw_accel: [i16; 3],
    pub gyro_rad_s: [f64; 3],
    pub accel_m_s2: [f64; 3],
    /// Internal 3 MHz (`0.333us`) hardware sensor timestamp for radio vs. host jitter split.
    pub sensor_timestamp_ticks: u32,
    pub sensor_temp_raw: u8,
    pub touch: [TouchFinger; 2],
    pub battery_pct: u8,
    pub battery_state: BatteryState,
    pub headphones_plugged: bool,
    pub headset_mic_plugged: bool,
}

impl DualSenseInputFrame {
    /// True whenever at least one finger touches the capacitive pad (used for Gyro Ratcheting).
    pub fn any_touch_active(&self) -> bool {
        self.touch[0].active || self.touch[1].active
    }
}

#[inline]
fn u8_to_signed_axis(v: u8) -> f64 {
    (((v as f64) / 127.5) - 1.0).clamp(-1.0, 1.0)
}

/// Parses a DualSense / DualSense Edge input packet (`0x01` USB 64B or `0x31` BT 78B).
pub fn parse_dualsense_input(
    pkt: &[u8],
    is_bt_transport: bool,
    verify_bt_crc: bool,
    imu_cal: &ImuCalibration,
) -> Result<DualSenseInputFrame, DualSenseDecodeError> {
    if pkt.len() < 10 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }

    let (is_bt, data) = match pkt[0] {
        0x31 => {
            if pkt.len() < 78 {
                return Err(DualSenseDecodeError::PacketTooShort);
            }
            if verify_bt_crc {
                verify_bt_packet_crc32(BT_INPUT_CRC_SEED, &pkt[..78])?;
            }
            (true, &pkt[2..])
        }
        0x01 => {
            if is_bt_transport || pkt.len() > 64 {
                // Bluetooth basic 0x01 packet: caller should read Feature Report 0x05 / flush 0x31.
                return Err(DualSenseDecodeError::BluetoothBasicModeNeedsWake);
            }
            if pkt.len() < 63 {
                return Err(DualSenseDecodeError::PacketTooShort);
            }
            (false, &pkt[1..])
        }
        other => return Err(DualSenseDecodeError::UnsupportedReportId(other)),
    };

    if data.len() < 54 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }

    let lx_u8 = data[0];
    let ly_u8 = data[1];
    let rx_u8 = data[2];
    let ry_u8 = data[3];
    let l2_u8 = data[4];
    let r2_u8 = data[5];
    let seq_number = data[6];

    let b0 = data[7];
    let b1 = data[8];
    let b2 = data[9];
    let hat = b0 & 0x0F;

    let buttons = DualSenseButtons {
        square: (b0 & 0x10) != 0,
        cross: (b0 & 0x20) != 0,
        circle: (b0 & 0x40) != 0,
        triangle: (b0 & 0x80) != 0,
        l1: (b1 & 0x01) != 0,
        r1: (b1 & 0x02) != 0,
        l2_digital: (b1 & 0x04) != 0,
        r2_digital: (b1 & 0x08) != 0,
        create: (b1 & 0x10) != 0,
        options: (b1 & 0x20) != 0,
        l3: (b1 & 0x40) != 0,
        r3: (b1 & 0x80) != 0,
        ps: (b2 & 0x01) != 0,
        touch_click: (b2 & 0x02) != 0,
        mic_mute: (b2 & 0x04) != 0,
        dpad_up: matches!(hat, 0 | 1 | 7),
        dpad_right: matches!(hat, 1 | 2 | 3),
        dpad_down: matches!(hat, 3 | 4 | 5),
        dpad_left: matches!(hat, 5 | 6 | 7),
        edge_fn_left: (b2 & 0x10) != 0,
        edge_fn_right: (b2 & 0x20) != 0,
        edge_paddle_left: (b2 & 0x40) != 0,
        edge_paddle_right: (b2 & 0x80) != 0,
    };

    let read_i16 = |off: usize| i16::from_le_bytes([data[off], data[off + 1]]);
    let gx = read_i16(15);
    let gy = read_i16(17);
    let gz = read_i16(19);
    let ax = read_i16(21);
    let ay = read_i16(23);
    let az = read_i16(25);

    let sensor_timestamp_ticks = u32::from_le_bytes([data[27], data[28], data[29], data[30]]);
    let sensor_temp_raw = data[31];

    let mut touch = [TouchFinger::default(); 2];
    for (slot, finger) in touch.iter_mut().enumerate() {
        let base = 32 + slot * 4;
        let contact = data[base];
        let active = (contact & 0x80) == 0;
        let tracking_id = contact & 0x7F;
        let b_lo = data[base + 1] as u16;
        let b_mid = data[base + 2] as u16;
        let b_hi = data[base + 3] as u16;
        let raw_x = ((b_mid & 0x0F) << 8) | b_lo;
        let raw_y = (b_hi << 4) | ((b_mid & 0xF0) >> 4);
        *finger = TouchFinger {
            active,
            tracking_id,
            raw_x,
            raw_y,
            norm_x: if active {
                ((raw_x as f32) / 1919.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
            norm_y: if active {
                ((raw_y as f32) / 1079.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
        };
    }

    let bat = data[52];
    let bat_raw = bat & 0x0F;
    let bat_status = (bat >> 4) & 0x0F;
    let (battery_pct, battery_state) = match bat_status {
        0x00 => ((bat_raw * 10 + 5).min(100), BatteryState::Discharging),
        0x01 => ((bat_raw * 10 + 5).min(100), BatteryState::Charging),
        0x02 => (100, BatteryState::Full),
        0x0A | 0x0E => ((bat_raw * 10 + 5).min(100), BatteryState::AbnormalVoltage),
        0x0B => ((bat_raw * 10 + 5).min(100), BatteryState::AbnormalTemperature),
        _ => ((bat_raw * 10 + 5).min(100), BatteryState::ChargingError),
    };

    let jack = data[53];
    let headphones_plugged = (jack & 0x01) != 0;
    let headset_mic_plugged = (jack & 0x02) != 0;

    Ok(DualSenseInputFrame {
        is_bluetooth: is_bt,
        seq_number,
        lx_u8,
        ly_u8,
        rx_u8,
        ry_u8,
        l2_u8,
        r2_u8,
        lx: u8_to_signed_axis(lx_u8),
        ly: u8_to_signed_axis(ly_u8),
        rx: u8_to_signed_axis(rx_u8),
        ry: u8_to_signed_axis(ry_u8),
        l2: (l2_u8 as f64) / 255.0,
        r2: (r2_u8 as f64) / 255.0,
        buttons,
        raw_gyro: [gx, gy, gz],
        raw_accel: [ax, ay, az],
        gyro_rad_s: imu_cal.transform_gyro(gx, gy, gz),
        accel_m_s2: imu_cal.transform_accel(ax, ay, az),
        sensor_timestamp_ticks,
        sensor_temp_raw,
        touch,
        battery_pct,
        battery_state,
        headphones_plugged,
        headset_mic_plugged,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MicLedMode {
    #[default]
    Off = 0,
    SolidOrange = 1,
    PulseOrange = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LedBrightness {
    #[default]
    High = 0,
    Medium = 1,
    Low = 2,
}

/// Unified output state serialized atomically so rumble, triggers, and LEDs never collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DualSenseOutputState {
    pub game_rumble_left: u8,
    pub game_rumble_right: u8,
    pub haptic_rumble_left: u8,
    pub haptic_rumble_right: u8,
    pub l2_bytes: [u8; 11],
    pub r2_bytes: [u8; 11],
    pub rgb: [u8; 3],
    pub player_leds_count: u8,
    pub player_led_brightness: LedBrightness,
    pub mic_led: MicLedMode,
    /// Enables `COMPATIBLE_VIBRATION2` (`0x04`) in `common[38]` on DualSense FW `>= 0x0224`.
    pub compat_vibration2: bool,
}

impl Default for DualSenseOutputState {
    fn default() -> Self {
        Self {
            game_rumble_left: 0,
            game_rumble_right: 0,
            haptic_rumble_left: 0,
            haptic_rumble_right: 0,
            l2_bytes: TRIGGER_OFF_BYTES,
            r2_bytes: TRIGGER_OFF_BYTES,
            rgb: [0, 80, 255],
            player_leds_count: 1,
            player_led_brightness: LedBrightness::High,
            mic_led: MicLedMode::Off,
            compat_vibration2: true,
        }
    }
}

impl DualSenseOutputState {
    /// Builds the verified 47-byte `dualsense_output_report_common` (`0..=46`).
    pub fn build_common_47(&self) -> [u8; 47] {
        let mut c = [0u8; 47];
        let low_left = self.game_rumble_left.max(self.haptic_rumble_left);
        let high_right = self.game_rumble_right.max(self.haptic_rumble_right);

        // valid_flag0: compat_vib (0x01) | haptics (0x02) | R2 (0x04) | L2 (0x08)
        c[0] = 0x0F;
        // valid_flag1: mic_led (0x01) | rgb_led (0x04) | player_leds (0x10)
        c[1] = 0x15;
        c[2] = high_right;
        c[3] = low_left;
        c[8] = self.mic_led as u8;
        c[10..21].copy_from_slice(&self.r2_bytes);
        c[21..32].copy_from_slice(&self.l2_bytes);

        // FIX #1 (Trap 1): valid_flag2 lives at index 38 (after 28-byte block 10..=37), NOT 39.
        c[38] = 0x02 | if self.compat_vibration2 { 0x04 } else { 0x00 };
        c[41] = 0x02; // lightbar_setup = fade/enable
        c[42] = self.player_led_brightness as u8;
        let led_idx = (self.player_leds_count as usize).min(5);
        c[43] = PLAYER_LED_MASKS[led_idx];
        c[44] = self.rgb[0];
        c[45] = self.rgb[1];
        c[46] = self.rgb[2];
        c
    }

    /// Builds a 64-byte USB Output Report `0x02` (`rep[1..48] = common`).
    pub fn build_usb_0x02_report(&self) -> [u8; 64] {
        let mut pkt = [0u8; 64];
        pkt[0] = 0x02;
        let common = self.build_common_47();
        pkt[1..48].copy_from_slice(&common);
        pkt
    }

    /// Builds a 78-byte Bluetooth Output Report `0x31` (`31 [seq<<4] 10`, `rep[3..50] = common`, `0xA2` CRC-32).
    pub fn build_bt_0x31_report(&self, seq: u8) -> [u8; 78] {
        let mut pkt = [0u8; 78];
        pkt[0] = 0x31;
        pkt[1] = (seq & 0x0F) << 4;
        pkt[2] = 0x10; // DS_OUTPUT_TAG
        let common = self.build_common_47();
        pkt[3..50].copy_from_slice(&common);
        let crc = compute_ds_crc32(BT_OUTPUT_CRC_SEED, &pkt[..74]);
        pkt[74..78].copy_from_slice(&crc.to_le_bytes());
        pkt
    }
}