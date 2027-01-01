//! Sony DualShock 4 (`0x05C4` v1, `0x09CC` v2, `0x0BA0` USB Wireless Adapter) Wire Protocol Codec:
//! - USB Input Report `0x01` (64B) & Bluetooth Extended Input Report `0x11` (78B + `0xA1` CRC-32)
//! - 2-finger capacitive touchpad (`1920 x 942`), 6-axis raw IMU, and cable/battery telemetry
//! - USB Output Report `0x05` (32B) & Bluetooth Output Report `0x11` (78B + `0xA2` CRC-32)

use serde::{Deserialize, Serialize};

use crate::dualsense::{
    compute_ds_crc32, verify_bt_packet_crc32, BatteryState, DualSenseDecodeError, TouchFinger,
    BT_INPUT_CRC_SEED, BT_OUTPUT_CRC_SEED, DEG_TO_RAD, STANDARD_GRAVITY,
};

pub const DS4_V1_PID: u16 = 0x05C4;
pub const DS4_V2_PID: u16 = 0x09CC;
pub const DS4_DONGLE_PID: u16 = 0x0BA0;

/// FIX #58: Extracts `XX:XX:XX:XX:XX:XX` controller MAC from DualShock 4 USB Feature Report `0x12` (16 bytes).
pub fn parse_ds4_usb_mac_0x12(buf: &[u8]) -> Result<String, DualSenseDecodeError> {
    if buf.len() < 7 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }
    if buf[0] != 0x12 {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Ds4Buttons {
    pub cross: bool,
    pub circle: bool,
    pub square: bool,
    pub triangle: bool,
    pub l1: bool,
    pub r1: bool,
    pub l2_digital: bool,
    pub r2_digital: bool,
    pub share: bool,
    pub options: bool,
    pub l3: bool,
    pub r3: bool,
    pub ps: bool,
    pub touch_click: bool,
    pub dpad_up: bool,
    pub dpad_down: bool,
    pub dpad_left: bool,
    pub dpad_right: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ds4InputFrame {
    pub is_bluetooth: bool,
    pub frame_counter: u8,
    pub lx_u8: u8,
    pub ly_u8: u8,
    pub rx_u8: u8,
    pub ry_u8: u8,
    pub l2_u8: u8,
    pub r2_u8: u8,
    pub lx: f64,
    pub ly: f64,
    pub rx: f64,
    pub ry: f64,
    pub l2: f64,
    pub r2: f64,
    pub buttons: Ds4Buttons,
    pub raw_gyro: [i16; 3],
    pub raw_accel: [i16; 3],
    pub gyro_rad_s: [f64; 3],
    pub accel_m_s2: [f64; 3],
    /// Internal `5.333us` hardware timestamp ticks (`u16`).
    pub sensor_timestamp_ticks: u16,
    pub touch: [TouchFinger; 2],
    pub cable_connected: bool,
    pub battery_pct: u8,
    pub battery_state: BatteryState,
}

impl Ds4InputFrame {
    pub fn any_touch_active(&self) -> bool {
        self.touch[0].active || self.touch[1].active
    }
}

#[inline]
fn u8_to_signed_axis(v: u8) -> f64 {
    (((v as f64) / 127.5) - 1.0).clamp(-1.0, 1.0)
}

/// Parses a DualShock 4 input report (`0x01` USB 64B or `0x11` Bluetooth 78B).
pub fn parse_ds4_input(
    pkt: &[u8],
    is_bt_transport: bool,
    verify_bt_crc: bool,
) -> Result<Ds4InputFrame, DualSenseDecodeError> {
    if pkt.len() < 10 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }

    let (is_bt, data) = match pkt[0] {
        0x11 => {
            if pkt.len() < 78 {
                return Err(DualSenseDecodeError::PacketTooShort);
            }
            if verify_bt_crc {
                verify_bt_packet_crc32(BT_INPUT_CRC_SEED, &pkt[..78])?;
            }
            (true, &pkt[3..])
        }
        0x01 => {
            if is_bt_transport && pkt.len() < 64 {
                // Bluetooth basic 10-byte 0x01 mode: read Feature Report 0x02 to wake 0x11 reports.
                return Err(DualSenseDecodeError::BluetoothBasicModeNeedsWake);
            }
            if pkt.len() < 64 {
                return Err(DualSenseDecodeError::PacketTooShort);
            }
            (false, &pkt[1..])
        }
        other => return Err(DualSenseDecodeError::UnsupportedReportId(other)),
    };

    if data.len() < 42 {
        return Err(DualSenseDecodeError::PacketTooShort);
    }

    let lx_u8 = data[0];
    let ly_u8 = data[1];
    let rx_u8 = data[2];
    let ry_u8 = data[3];

    let b0 = data[4];
    let b1 = data[5];
    let b2 = data[6];
    let hat = b0 & 0x0F;
    let frame_counter = b2 >> 2;

    let buttons = Ds4Buttons {
        square: (b0 & 0x10) != 0,
        cross: (b0 & 0x20) != 0,
        circle: (b0 & 0x40) != 0,
        triangle: (b0 & 0x80) != 0,
        l1: (b1 & 0x01) != 0,
        r1: (b1 & 0x02) != 0,
        l2_digital: (b1 & 0x04) != 0,
        r2_digital: (b1 & 0x08) != 0,
        share: (b1 & 0x10) != 0,
        options: (b1 & 0x20) != 0,
        l3: (b1 & 0x40) != 0,
        r3: (b1 & 0x80) != 0,
        ps: (b2 & 0x01) != 0,
        touch_click: (b2 & 0x02) != 0,
        dpad_up: matches!(hat, 0 | 1 | 7),
        dpad_right: matches!(hat, 1 | 2 | 3),
        dpad_down: matches!(hat, 3 | 4 | 5),
        dpad_left: matches!(hat, 5 | 6 | 7),
    };

    let l2_u8 = data[7];
    let r2_u8 = data[8];
    let sensor_timestamp_ticks = u16::from_le_bytes([data[9], data[10]]);

    let read_i16 = |off: usize| i16::from_le_bytes([data[off], data[off + 1]]);
    let gx = read_i16(12);
    let gy = read_i16(14);
    let gz = read_i16(16);
    let ax = read_i16(18);
    let ay = read_i16(20);
    let az = read_i16(22);

    // Nominal DS4 scale: 16 LSB/(deg/s) for +/-2000 dps gyro; 8192 LSB/g for +/-4g accel.
    let g_scale = (1.0 / 16.384) * DEG_TO_RAD;
    let a_scale = STANDARD_GRAVITY / 8192.0;

    let status0 = data[29];
    let cable_connected = (status0 & 0x10) != 0;
    let raw_lvl = status0 & 0x0F;
    let (battery_pct, battery_state) = if cable_connected {
        if raw_lvl >= 11 {
            (100, BatteryState::Full)
        } else {
            ((raw_lvl * 10).min(100), BatteryState::Charging)
        }
    } else {
        ((raw_lvl * 10 + 5).min(100), BatteryState::Discharging)
    };

    let mut touch = [TouchFinger::default(); 2];
    for (slot, finger) in touch.iter_mut().enumerate() {
        let base = 34 + slot * 4;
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
                ((raw_y as f32) / 941.0).clamp(0.0, 1.0)
            } else {
                0.0
            },
        };
    }

    Ok(Ds4InputFrame {
        is_bluetooth: is_bt,
        frame_counter,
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
        gyro_rad_s: [(gx as f64) * g_scale, (gy as f64) * g_scale, (gz as f64) * g_scale],
        accel_m_s2: [(ax as f64) * a_scale, (ay as f64) * a_scale, (az as f64) * a_scale],
        sensor_timestamp_ticks,
        touch,
        cable_connected,
        battery_pct,
        battery_state,
    })
}

/// Output state for Sony DualShock 4 rumble motors and RGB lightbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ds4OutputState {
    pub rumble_left_heavy: u8,
    pub rumble_right_light: u8,
    pub rgb: [u8; 3],
    pub flash_on: u8,
    pub flash_off: u8,
}

impl Default for Ds4OutputState {
    fn default() -> Self {
        Self {
            rumble_left_heavy: 0,
            rumble_right_light: 0,
            rgb: [0, 80, 255],
            flash_on: 0,
            flash_off: 0,
        }
    }
}

impl Ds4OutputState {
    fn build_common_10(&self) -> [u8; 10] {
        [
            0x07, // valid_flag0: rumble (0x01) | lightbar (0x02) | blink (0x04)
            0x04, // valid_flag1
            0x00, // reserved
            self.rumble_right_light,
            self.rumble_left_heavy,
            self.rgb[0],
            self.rgb[1],
            self.rgb[2],
            self.flash_on,
            self.flash_off,
        ]
    }

    /// Builds a 32-byte USB Output Report `0x05` (`pkt[4]` = right motor, `pkt[5]` = left motor).
    pub fn build_usb_0x05_report(&self) -> [u8; 32] {
        let mut pkt = [0u8; 32];
        pkt[0] = 0x05;
        pkt[1..11].copy_from_slice(&self.build_common_10());
        pkt
    }

    /// Builds a 78-byte Bluetooth Output Report `0x11` (`pkt[6]` = right, `pkt[7]` = left, `0xA2` CRC-32).
    pub fn build_bt_0x11_report(&self) -> [u8; 78] {
        let mut pkt = [0u8; 78];
        pkt[0] = 0x11;
        pkt[1] = 0xC0; // HID + CRC flag
        pkt[2] = 0x00;
        pkt[3..13].copy_from_slice(&self.build_common_10());
        let crc = compute_ds_crc32(BT_OUTPUT_CRC_SEED, &pkt[..74]);
        pkt[74..78].copy_from_slice(&crc.to_le_bytes());
        pkt
    }
}