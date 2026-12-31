//! `auraforge-protocol` — Pure, zero-IO wire codecs, DSP/stick math, 17-mode DSX triggers,
//! and 2-stage safe hardware thumbstick calibration for AURAForge Gamepad Suite v3.0.

pub mod calibration;
pub mod ds4;
pub mod dualsense;
pub mod math;
pub mod triggers;

/// Workspace readiness marker consumed by scaffolded binaries until Sprints 1B-3A replace them.
pub const CRATE_READY: bool = true;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;

    use serde::Deserialize;

    use crate::calibration::{
        CalibrationError, CalibrationStage, StickCalibrationSession,
    };
    use crate::ds4::{parse_ds4_input, Ds4OutputState};
    use crate::dualsense::{
        compute_ds_crc32, parse_dualsense_input, parse_pairing_mac_0x09,
        DualSenseDecodeError, DualSenseFirmwareInfo, DualSenseOutputState, ImuCalibration,
        BT_INPUT_CRC_SEED, BT_OUTPUT_CRC_SEED, DUALSENSE_EDGE_PID, DUALSENSE_PID,
    };
    use crate::math::{
        hid_path_to_instance_id, is_chatter_bounce, shape_radial_stick, ChatterConfig,
        SensorClockJitterTracker, StickCurve, StickShapingParams,
    };
    use crate::triggers::{rumble_to_trigger_effect, TriggerEffect, TriggerIntensity, TRIGGER_OFF_BYTES};

    #[derive(Debug, Deserialize)]
    struct GoldenFixtures {
        schema_version: String,
        dualsense_usb_0x02_v3: Usb02Fixture,
        dualsense_bt_0x31_v3: Bt31Fixture,
        imu_0x05_calibration: Imu05Fixture,
        stick_shaping: StickShapingFixture,
        chatter_filter: ChatterFixture,
        hidhide_path_parsing: Vec<HidHideCase>,
    }

    #[derive(Debug, Deserialize)]
    struct Usb02Fixture {
        r_motor: u8,
        l_motor: u8,
        rgb: [u8; 3],
        expected_64_bytes: Vec<u8>,
    }

    #[derive(Debug, Deserialize)]
    struct Bt31Fixture {
        seq: u8,
        r_motor: u8,
        l_motor: u8,
        rgb: [u8; 3],
        valid_flag2_offset_in_common: usize,
        valid_flag2_value: u8,
        expected_crc32_u32: u32,
        expected_78_bytes: Vec<u8>,
    }

    #[derive(Debug, Deserialize)]
    struct Imu05Fixture {
        report_0x05_41_bytes: Vec<u8>,
        raw_gyro: [i16; 3],
        raw_accel: [i16; 3],
        expected_gyro_rad_s: [f64; 3],
        expected_accel_m_s2: [f64; 3],
    }

    #[derive(Debug, Deserialize)]
    struct StickShapingFixture {
        params: StickParamsJson,
        curves: HashMap<String, Vec<StickCaseJson>>,
    }

    #[derive(Debug, Deserialize)]
    struct StickParamsJson {
        dz: f64,
        adz: f64,
        max_z: f64,
        sens: f64,
    }

    #[derive(Debug, Deserialize)]
    struct StickCaseJson {
        #[serde(rename = "in")]
        input: [f64; 2],
        out: [f64; 2],
    }

    #[derive(Debug, Deserialize)]
    struct ChatterFixture {
        gap_thresh_ms: f64,
        hold_thresh_ms: f64,
        cases: Vec<ChatterCaseJson>,
    }

    #[derive(Debug, Deserialize)]
    struct ChatterCaseJson {
        gap_ms: f64,
        prev_hold_ms: f64,
        deflected_stick_click: bool,
        expect_chatter: bool,
    }

    #[derive(Debug, Deserialize)]
    struct HidHideCase {
        input: String,
        expected_instance_id: String,
    }

    fn load_golden_fixtures() -> GoldenFixtures {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/golden_vectors.json");
        let raw = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()));
        serde_json::from_str(&raw).expect("Invalid golden_vectors.json schema")
    }

    #[test]
    fn golden_vectors_full_parity() {
        let g = load_golden_fixtures();
        assert_eq!(g.schema_version, "3.0.0");

        // 1. USB 0x02 64-byte output report parity (including byte-38 valid_flag2 fix)
        let usb_state = DualSenseOutputState {
            game_rumble_right: g.dualsense_usb_0x02_v3.r_motor,
            game_rumble_left: g.dualsense_usb_0x02_v3.l_motor,
            rgb: g.dualsense_usb_0x02_v3.rgb,
            compat_vibration2: true,
            ..Default::default()
        };
        let usb_pkt = usb_state.build_usb_0x02_report();
        assert_eq!(usb_pkt.as_slice(), g.dualsense_usb_0x02_v3.expected_64_bytes.as_slice());

        // 2. Bluetooth 0x31 78-byte output report & 0xA2 CRC-32 parity
        let bt_state = DualSenseOutputState {
            game_rumble_right: g.dualsense_bt_0x31_v3.r_motor,
            game_rumble_left: g.dualsense_bt_0x31_v3.l_motor,
            rgb: g.dualsense_bt_0x31_v3.rgb,
            compat_vibration2: true,
            ..Default::default()
        };
        let common = bt_state.build_common_47();
        assert_eq!(
            common[g.dualsense_bt_0x31_v3.valid_flag2_offset_in_common],
            g.dualsense_bt_0x31_v3.valid_flag2_value
        );
        let bt_pkt = bt_state.build_bt_0x31_report(g.dualsense_bt_0x31_v3.seq);
        assert_eq!(bt_pkt.as_slice(), g.dualsense_bt_0x31_v3.expected_78_bytes.as_slice());
        let crc = u32::from_le_bytes([bt_pkt[74], bt_pkt[75], bt_pkt[76], bt_pkt[77]]);
        assert_eq!(crc, g.dualsense_bt_0x31_v3.expected_crc32_u32);

        // 3. Feature Report 0x05 factory IMU calibration parity
        let imu = ImuCalibration::from_feature_report_0x05(&g.imu_0x05_calibration.report_0x05_41_bytes)
            .expect("0x05 calibration parse failed");
        assert!(imu.valid);
        let [rgx, rgy, rgz] = g.imu_0x05_calibration.raw_gyro;
        let [rax, ray, raz] = g.imu_0x05_calibration.raw_accel;
        let got_gyro = imu.transform_gyro(rgx, rgy, rgz);
        let got_accel = imu.transform_accel(rax, ray, raz);
        for i in 0..3 {
            assert!(
                (got_gyro[i] - g.imu_0x05_calibration.expected_gyro_rad_s[i]).abs() < 1e-5,
                "gyro axis {i} mismatch"
            );
            assert!(
                (got_accel[i] - g.imu_0x05_calibration.expected_accel_m_s2[i]).abs() < 1e-5,
                "accel axis {i} mismatch"
            );
        }

        // 4. Radial stick shaping parity across all 4 curves
        for (curve_name, cases) in &g.stick_shaping.curves {
            let params = StickShapingParams {
                deadzone: g.stick_shaping.params.dz,
                anti_deadzone: g.stick_shaping.params.adz,
                max_zone: g.stick_shaping.params.max_z,
                sensitivity: g.stick_shaping.params.sens,
                curve: StickCurve::from_name(curve_name),
            };
            for case in cases {
                let (ox, oy) = shape_radial_stick(case.input[0], case.input[1], &params);
                assert!((ox - case.out[0]).abs() < 1e-5, "{curve_name} X mismatch");
                assert!((oy - case.out[1]).abs() < 1e-5, "{curve_name} Y mismatch");
            }
        }

        // 5. Mechanical switch chatter filter parity
        let c_cfg = ChatterConfig {
            gap_thresh_ms: g.chatter_filter.gap_thresh_ms,
            hold_thresh_ms: g.chatter_filter.hold_thresh_ms,
        };
        for case in &g.chatter_filter.cases {
            let res = is_chatter_bounce(
                case.gap_ms,
                case.prev_hold_ms,
                case.deflected_stick_click,
                &c_cfg,
            );
            assert_eq!(res, case.expect_chatter);
        }

        // 6. HidHide Bluetooth & USB MI_03 instance ID normalization parity
        for case in &g.hidhide_path_parsing {
            assert_eq!(hid_path_to_instance_id(&case.input), case.expected_instance_id);
        }
    }

    #[test]
    fn all_17_dsx_trigger_modes_and_udp_translation() {
        for &name in &TriggerEffect::PRESET_NAMES {
            let eff = TriggerEffect::preset_by_name(name);
            let bytes = eff.encode(TriggerIntensity::Full);
            if name == "Off" {
                assert_eq!(bytes, TRIGGER_OFF_BYTES);
            } else {
                assert_ne!(bytes[0], 0x05, "Preset {name} unexpectedly encoded to Off");
            }
            // Turning global intensity Off must silence every preset cleanly
            assert_eq!(eff.encode(TriggerIntensity::Off), TRIGGER_OFF_BYTES);
        }

        // Verify frequency byte lands at index 9 (which maps to common[19] R2 / common[30] L2)
        let mg = TriggerEffect::preset_by_name("MachineGun").encode(TriggerIntensity::Full);
        assert_eq!(mg[0], 0x26);
        assert_eq!(mg[9], 24);

        // FIX #49: Verify official Paliverse DSX UDP TriggerMode IDs 0..=21 & CustomTriggerValue sub-modes
        assert_eq!(TriggerEffect::from_dsx_udp(0, &[]), TriggerEffect::Off);
        assert_eq!(TriggerEffect::from_dsx_udp(1, &[]).mode_name(), "Section"); // GameCube
        assert_eq!(TriggerEffect::from_dsx_udp(2, &[]).mode_name(), "Soft"); // VerySoft
        assert_eq!(TriggerEffect::from_dsx_udp(3, &[]).mode_name(), "Soft"); // Soft
        assert_eq!(TriggerEffect::from_dsx_udp(4, &[]).mode_name(), "Strong"); // Hard
        assert_eq!(TriggerEffect::from_dsx_udp(6, &[]).mode_name(), "Rigid"); // Hardest
        assert_eq!(TriggerEffect::from_dsx_udp(7, &[]).mode_name(), "Rigid"); // Rigid
        assert_eq!(TriggerEffect::from_dsx_udp(8, &[30]).mode_name(), "Vibrate"); // VibrateTrigger
        assert_eq!(TriggerEffect::from_dsx_udp(9, &[]).mode_name(), "Choppy");
        assert_eq!(TriggerEffect::from_dsx_udp(10, &[]).mode_name(), "Medium");
        assert_eq!(TriggerEffect::from_dsx_udp(11, &[]).mode_name(), "Pulse");
        assert_eq!(TriggerEffect::from_dsx_udp(16, &[2, 6, 8]).mode_name(), "Weapon");
        assert_eq!(TriggerEffect::from_dsx_udp(18, &[2, 8, 8, 0, 24, 0]).mode_name(), "MachineGun");
        assert_eq!(TriggerEffect::from_dsx_udp(20, &[1, 9, 2, 8]).mode_name(), "SlopeFeedback");
        for mode_id in 0..=21u8 {
            let b = TriggerEffect::from_dsx_udp(mode_id, &[2, 7, 8, 6, 20, 0]).encode(TriggerIntensity::Full);
            assert!(
                matches!(b[0], 0x01 | 0x02 | 0x05 | 0x21 | 0x22 | 0x25 | 0x26),
                "DSX mode {mode_id} produced invalid DualSense opcode 0x{:02X}",
                b[0]
            );
        }
        for sub in 0..=16u8 {
            let b = TriggerEffect::from_dsx_udp(12, &[sub, 32, 180, 220]).encode(TriggerIntensity::Full);
            assert!(
                matches!(b[0], 0x01 | 0x02 | 0x05 | 0x21 | 0x22 | 0x25 | 0x26),
                "DSX CustomTriggerValue sub-mode {sub} produced invalid opcode 0x{:02X}",
                b[0]
            );
        }

        assert_eq!(rumble_to_trigger_effect(0, 2), TriggerEffect::Off);
        assert_eq!(rumble_to_trigger_effect(200, 2).mode_name(), "Vibrate");
    }

    #[test]
    fn dualsense_edge_paddles_bt_crc_and_sensor_clock_wrap() {
        let mut pkt = [0u8; 78];
        pkt[0] = 0x31;
        pkt[1] = 0x02;
        let data = &mut pkt[2..];
        data[0] = 128;
        data[1] = 128;
        data[2] = 128;
        data[3] = 128;
        data[4] = 255; // L2 full pull
        data[7] = 0x20; // Cross + D-Pad Up (hat = 0)
        data[9] = 0x04 | 0x10 | 0x80; // MicMute + Edge Fn-L + Edge Paddle-R
        data[27..31].copy_from_slice(&0xFFFF_FF00u32.to_le_bytes());

        // Finger 0 active at (960, 540), Finger 1 inactive (0x80)
        let x: u16 = 960;
        let y: u16 = 540;
        data[32] = 0x01; // active (bit 7 == 0), id = 1
        data[33] = (x & 0xFF) as u8;
        data[34] = (((x >> 8) & 0x0F) as u8) | (((y & 0x0F) as u8) << 4);
        data[35] = ((y >> 4) & 0xFF) as u8;
        data[36] = 0x80; // slot 1 lifted
        data[52] = (0x01 << 4) | 0x08; // Charging, 85%

        let crc = compute_ds_crc32(BT_INPUT_CRC_SEED, &pkt[..74]);
        pkt[74..78].copy_from_slice(&crc.to_le_bytes());

        let cal = ImuCalibration::default();
        let frame = parse_dualsense_input(&pkt, true, true, &cal).expect("BT 0x31 input decode");
        assert!(frame.is_bluetooth);
        assert!(frame.buttons.cross);
        assert!(frame.buttons.dpad_up);
        assert!(frame.buttons.mic_mute);
        assert!(frame.buttons.edge_fn_left);
        assert!(frame.buttons.edge_paddle_right);
        assert!(!frame.buttons.edge_paddle_left);
        assert!(frame.any_touch_active());
        assert_eq!(frame.touch[0].raw_x, 960);
        assert_eq!(frame.touch[0].raw_y, 540);
        assert!(!frame.touch[1].active);
        assert_eq!(frame.battery_pct, 85);

        // Corrupting a byte must trigger CrcMismatch
        pkt[10] ^= 0xFF;
        assert!(matches!(
            parse_dualsense_input(&pkt, true, true, &cal),
            Err(DualSenseDecodeError::CrcMismatch { .. })
        ));

        // 0.333us 3MHz sensor clock wrap-around across u32::MAX (12,000 ticks = 4.000 ms)
        let mut tracker = SensorClockJitterTracker::default();
        assert!(tracker.record(u32::MAX - 2_999, 1.000).is_none());
        let sample = tracker.record(9_000, 1.0055).expect("clock sample");
        assert!((sample.sensor_dt_ms - 4.0).abs() < 1e-6);
        assert!((sample.transport_jitter_ms - 1.5).abs() < 1e-6);

        // Feature Reports 0x09 & 0x20 (FIX #37: locally-administered test MAC)
        let rep09 = [0x09, 0x01, 0x33, 0x22, 0x11, 0x00, 0x02, 0];
        assert_eq!(parse_pairing_mac_0x09(&rep09).unwrap(), "02:00:11:22:33:01");

        let mut rep20 = [0u8; 64];
        rep20[0] = 0x20;
        rep20[1..12].copy_from_slice(b"Jul  4 2025");
        rep20[12..20].copy_from_slice(b"10:10:32");
        rep20[24..28].copy_from_slice(&0x0000_0711u32.to_le_bytes());
        rep20[28..32].copy_from_slice(&0x0110_002Au32.to_le_bytes());
        let fw = DualSenseFirmwareInfo::from_feature_report_0x20(DUALSENSE_PID, &rep20).unwrap();
        assert_eq!(fw.board_revision, "BDM-050");
        assert_eq!(fw.build_date, "Jul 4 2025 10:10:32");
        assert!(fw.supports_compat_vibration2);
    }

    #[test]
    fn ds4_usb_and_bt_roundtrip() {
        let out = Ds4OutputState {
            rumble_left_heavy: 190,
            rumble_right_light: 95,
            rgb: [16, 185, 129],
            flash_on: 0,
            flash_off: 0,
        };
        let usb = out.build_usb_0x05_report();
        assert_eq!(usb[0], 0x05);
        assert_eq!(usb[4], 95);
        assert_eq!(usb[5], 190);
        assert_eq!(&usb[6..9], &[16, 185, 129]);

        let bt = out.build_bt_0x11_report();
        assert_eq!(bt[0], 0x11);
        assert_eq!(bt[6], 95);
        assert_eq!(bt[7], 190);
        let expected_crc = compute_ds_crc32(BT_OUTPUT_CRC_SEED, &bt[..74]);
        assert_eq!(&bt[74..78], &expected_crc.to_le_bytes());

        let mut in_bt = [0u8; 78];
        in_bt[0] = 0x11;
        in_bt[1] = 0xC0;
        in_bt[3 + 4] = 0x28; // Cross pressed, hat neutral (8)
        in_bt[3 + 34] = 0x80;
        in_bt[3 + 38] = 0x80;
        let in_crc = compute_ds_crc32(BT_INPUT_CRC_SEED, &in_bt[..74]);
        in_bt[74..78].copy_from_slice(&in_crc.to_le_bytes());
        let parsed = parse_ds4_input(&in_bt, true, true).expect("DS4 BT 0x11 parse");
        assert!(parsed.buttons.cross);
        assert!(!parsed.any_touch_active());
    }

    #[test]
    fn two_stage_stick_calibration_safety_gates() {
        // Guardrail 1: Block Bluetooth
        assert_eq!(
            StickCalibrationSession::new_usb_checked(DUALSENSE_PID, true).unwrap_err(),
            CalibrationError::RequiresUsbConnection
        );
        // Guardrail 2: Block DualSense Edge 0x0DF2
        assert_eq!(
            StickCalibrationSession::new_usb_checked(DUALSENSE_EDGE_PID, false).unwrap_err(),
            CalibrationError::UnsupportedOnDualSenseEdge
        );

        // Guardrail 3: Require RAM verification + double confirmation before NVS flash
        let mut sess = StickCalibrationSession::new_usb_checked(DUALSENSE_PID, false).unwrap();
        assert_eq!(
            sess.arm_first_nvs_confirmation().unwrap_err(),
            CalibrationError::RamVerificationNotPassed
        );

        sess.begin_center_sampling().unwrap();
        sess.record_center_sample().unwrap();
        sess.apply_center_to_temp_ram().unwrap();
        sess.begin_range_sampling().unwrap();
        sess.apply_range_to_temp_ram().unwrap();
        assert_eq!(sess.stage, CalibrationStage::RamSandboxActive);

        // Reject high post-calibration drift (>= 5%)
        assert_eq!(
            sess.verify_ram_sandbox_metrics(6.2, 7.5, 8.0).unwrap_err(),
            CalibrationError::RestingDriftTooHigh
        );

        // Pass live verification -> require double confirmation
        sess.verify_ram_sandbox_metrics(1.4, 7.2, 7.8).unwrap();
        sess.arm_first_nvs_confirmation().unwrap();
        assert_eq!(
            sess.build_permanent_nvs_commit(false).unwrap_err(),
            CalibrationError::SecondConfirmationRequired
        );
        let ops = sess.build_permanent_nvs_commit(true).unwrap();
        assert_eq!(ops.len(), 6);
        assert_eq!(sess.stage, CalibrationStage::NvsCommitted);

        // Guardrail 4: Aborting mid-sampling flags needs_power_cycle
        let mut interrupted = StickCalibrationSession::new_usb_checked(DUALSENSE_PID, false).unwrap();
        interrupted.begin_center_sampling().unwrap();
        interrupted.abort_or_disconnect();
        assert!(interrupted.needs_power_cycle);
        assert_eq!(interrupted.stage, CalibrationStage::AbortedNeedsPowerCycle);
    }
}