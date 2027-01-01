//! Zero-Busy-Wait Sony HID Transport (`auraforge-drivers::hid_worker`):
//! - Enumerates DualSense (`0x0CE6`), DualSense Edge (`0x0DF2`), and DualShock 4 (`0x05C4`/`0x09CC`/`0x0BA0`).
//! - Filters strictly for Generic Desktop Gamepad HID (`0x0001:0x0005`), rejecting `MI_01..MI_03` audio endpoints.
//! - Prioritizes wired USB ahead of Bluetooth (`BTHENUM` / `00001124`) and probes live packet arrival.
//! - Uses blocking `HidDevice::read_timeout` (0% idle CPU, zero `SDL2`, zero `winmm.timeBeginPeriod(1)`).
//! - Separates DualSense `0.333us` hardware sensor-clock delta from Windows host-arrival jitter.
//! - Executes 2-Stage Hardware Stick Calibration Feature Reports (`0x82`/`0x83`, `0x80`/`0x81`, `0x90`..`0x92`).

use std::collections::BTreeSet;
use std::ffi::CString;
use std::time::Instant;

use auraforge_protocol::calibration::FeatureReportOp;
use auraforge_protocol::ds4::{
    parse_ds4_input, parse_ds4_usb_mac_0x12, Ds4InputFrame, Ds4OutputState, DS4_DONGLE_PID,
    DS4_V1_PID, DS4_V2_PID,
};
use auraforge_protocol::dualsense::{
    parse_dualsense_input, parse_pairing_mac_0x09, verify_bt_packet_crc32, BatteryState,
    DualSenseDecodeError, DualSenseFirmwareInfo, DualSenseInputFrame, DualSenseOutputState,
    ImuCalibration, BT_FEATURE_CRC_SEED, DUALSENSE_EDGE_PID, DUALSENSE_PID, SONY_VID,
};
use auraforge_protocol::math::{
    hid_path_to_instance_id, SensorClockJitterTracker, SensorClockSample,
};

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Locate_DevNodeW(pdn_dev_inst: *mut u32, p_device_id: *const u16, ul_flags: u32) -> u32;
    fn CM_Get_Parent(pdn_dev_inst: *mut u32, dn_dev_inst: u32, ul_flags: u32) -> u32;
    fn CM_Get_Device_IDW(
        dn_dev_inst: u32,
        buffer: *mut u16,
        buffer_len: u32,
        ul_flags: u32,
    ) -> u32;
}
use hidapi::{HidApi, HidDevice};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SonyModel {
    DualSense,
    DualSenseEdge,
    DualShock4V1,
    DualShock4V2,
    DualShock4UsbAdapter,
}

impl SonyModel {
    pub fn from_pid(pid: u16) -> Option<Self> {
        match pid {
            DUALSENSE_PID => Some(Self::DualSense),
            DUALSENSE_EDGE_PID => Some(Self::DualSenseEdge),
            DS4_V1_PID => Some(Self::DualShock4V1),
            DS4_V2_PID => Some(Self::DualShock4V2),
            DS4_DONGLE_PID => Some(Self::DualShock4UsbAdapter),
            _ => None,
        }
    }

    pub fn pid(self) -> u16 {
        match self {
            Self::DualSense => DUALSENSE_PID,
            Self::DualSenseEdge => DUALSENSE_EDGE_PID,
            Self::DualShock4V1 => DS4_V1_PID,
            Self::DualShock4V2 => DS4_V2_PID,
            Self::DualShock4UsbAdapter => DS4_DONGLE_PID,
        }
    }

    pub fn is_dualsense_family(self) -> bool {
        matches!(self, Self::DualSense | Self::DualSenseEdge)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::DualSense => "Sony DualSense",
            Self::DualSenseEdge => "Sony DualSense Edge",
            Self::DualShock4V1 => "Sony DualShock 4 v1",
            Self::DualShock4V2 => "Sony DualShock 4 v2",
            Self::DualShock4UsbAdapter => "Sony DS4 Wireless Adapter",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SonyHidCandidate {
    pub model: SonyModel,
    pub pid: u16,
    pub device_path: String,
    pub is_bluetooth: bool,
    pub serial_normalized: String,
    pub product_string: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SonyEnumerationScan {
    pub candidates: Vec<SonyHidCandidate>,
    pub usb_endpoints_seen: usize,
    pub bt_endpoints_seen: usize,
}

#[derive(Debug, Clone)]
pub enum HidTransportError {
    HidApiInit(String),
    NoCandidateFound,
    OpenBlocked(String),
    IoError(String),
    DecodeError(DualSenseDecodeError),
}

impl std::fmt::Display for HidTransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HidApiInit(e) => write!(f, "HIDAPI init error: {e}"),
            Self::NoCandidateFound => write!(f, "No unclaimed Sony Gamepad HID endpoint found"),
            Self::OpenBlocked(e) => write!(f, "Gamepad HID open blocked: {e}"),
            Self::IoError(e) => write!(f, "Gamepad HID I/O error: {e}"),
            Self::DecodeError(e) => write!(f, "Gamepad packet decode error: {e:?}"),
        }
    }
}

impl std::error::Error for HidTransportError {}

/// Decoded packet frame returned by `SonyGamepadDevice::read_next_frame`.
#[derive(Debug, Clone)]
pub enum GamepadReadOutcome {
    Timeout,
    WokeBluetoothExtendedMode,
    DroppedCorruptPacket,
    DualSense {
        frame: DualSenseInputFrame,
        clock_jitter: Option<SensorClockSample>,
        transport_hint: String,
    },
    DualShock4 {
        frame: Ds4InputFrame,
        sensor_dt_sec: Option<f64>,
    },
}

pub fn normalize_serial(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn format_mac_colon(norm12: &str) -> Option<String> {
    let clean = normalize_serial(norm12);
    if clean.len() == 12 {
        Some(format!(
            "{}:{}:{}:{}:{}:{}",
            &clean[0..2],
            &clean[2..4],
            &clean[4..6],
            &clean[6..8],
            &clean[8..10],
            &clean[10..12]
        ))
    } else {
        None
    }
}

pub fn is_bluetooth_hid_path(path_lower: &str) -> bool {
    path_lower.contains("bthenum") || path_lower.contains("00001124")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PnpBusKind {
    PhysicalHardware,
    VirtualSoftware,
    Intermediate,
}

/// FIX #58: Classifies a Windows PnP ancestor while walking up from `HID\...` to `HTREE\ROOT\0`.
/// Physical USB pads always hit `USB\ROOT_HUB...`, `USB4\...`, `PCI\...`, or `ACPI\...` before
/// `ROOT\ACPI_HAL\0000`; physical Bluetooth pads hit `BTHENUM\...` / `BTH\...`; virtual ViGEmBus
/// pads jump straight from a synthetic `USB\VID_...` node to `ROOT\SYSTEM\...` (or `SWD\`/`UMB\`).
pub fn classify_pnp_ancestor(instance_id: &str) -> PnpBusKind {
    let up = instance_id.trim().to_ascii_uppercase();
    if up.is_empty() || up.starts_with("HTREE\\") {
        return PnpBusKind::Intermediate;
    }
    if up.contains("VIGEM") || up.contains("VIRTUALPAD") || up.contains("VJOY") {
        return PnpBusKind::VirtualSoftware;
    }
    if up.starts_with("USB\\ROOT_HUB")
        || up.starts_with("USB4\\")
        || up.starts_with("PCI\\")
        || up.starts_with("BTH\\")
        || up.starts_with("BTHENUM\\")
        || up.starts_with("BTHLE\\")
        || up.starts_with("BTHLEDEVICE\\")
        || up.starts_with("ACPI\\")
        || up.starts_with("ACPI_HAL\\")
        || up.starts_with("ROOT\\ACPI_HAL\\")
    {
        return PnpBusKind::PhysicalHardware;
    }
    if up.starts_with("ROOT\\") || up.starts_with("SWD\\") || up.starts_with("UMB\\") {
        return PnpBusKind::VirtualSoftware;
    }
    PnpBusKind::Intermediate
}

/// FIX #58: Walks the Windows PnP parent chain via `cfgmgr32` so virtual ViGEmBus DualShock 4
/// targets (`VID_054C&PID_05C4` under `ROOT\SYSTEM\...`) are never mistaken for physical pads.
pub fn has_virtual_pnp_ancestor(hid_device_path: &str) -> bool {
    let inst = hid_path_to_instance_id(hid_device_path);
    if inst.is_empty() {
        return false;
    }
    match classify_pnp_ancestor(&inst) {
        PnpBusKind::VirtualSoftware => return true,
        PnpBusKind::PhysicalHardware => return false,
        PnpBusKind::Intermediate => {}
    }
    let inst_w: Vec<u16> = inst.encode_utf16().chain(std::iter::once(0)).collect();
    let mut cur_node: u32 = 0;
    if unsafe { CM_Locate_DevNodeW(&mut cur_node, inst_w.as_ptr(), 0) } != 0 {
        return false;
    }
    let mut buf = [0u16; 512];
    for _ in 0..16 {
        let mut parent_node: u32 = 0;
        if unsafe { CM_Get_Parent(&mut parent_node, cur_node, 0) } != 0 {
            break;
        }
        buf.fill(0);
        if unsafe { CM_Get_Device_IDW(parent_node, buf.as_mut_ptr(), buf.len() as u32, 0) } != 0 {
            break;
        }
        let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let parent_id = String::from_utf16_lossy(&buf[..nul]);
        if parent_id.trim().to_ascii_uppercase().starts_with("HTREE\\") {
            return false;
        }
        match classify_pnp_ancestor(&parent_id) {
            PnpBusKind::PhysicalHardware => return false,
            PnpBusKind::VirtualSoftware => return true,
            PnpBusKind::Intermediate => cur_node = parent_node,
        }
    }
    false
}

fn extract_12hex_mac_from_instance(inst: &str) -> Option<String> {
    let tail = inst.rsplit('\\').next()?;
    for token in tail.split(['&', '_']) {
        if token.len() == 12
            && token.chars().all(|c| c.is_ascii_hexdigit())
            && !token.chars().all(|c| c == '0')
        {
            if let Some(mac) = format_mac_colon(token) {
                return Some(mac);
            }
        }
    }
    None
}

/// Extracts `XX:XX:XX:XX:XX:XX` from a Bluetooth `HID\...` path or its `BTHENUM\...` PnP parent.
pub fn extract_bt_mac_from_hid_path(device_path: &str) -> Option<String> {
    if !is_bluetooth_hid_path(&device_path.to_ascii_lowercase()) {
        return None;
    }
    let inst = hid_path_to_instance_id(device_path);
    if let Some(mac) = extract_12hex_mac_from_instance(&inst) {
        return Some(mac);
    }
    let inst_w: Vec<u16> = inst.encode_utf16().chain(std::iter::once(0)).collect();
    let mut cur_node: u32 = 0;
    if unsafe { CM_Locate_DevNodeW(&mut cur_node, inst_w.as_ptr(), 0) } != 0 {
        return None;
    }
    let mut buf = [0u16; 512];
    for _ in 0..3 {
        let mut parent_node: u32 = 0;
        if unsafe { CM_Get_Parent(&mut parent_node, cur_node, 0) } != 0 {
            break;
        }
        buf.fill(0);
        if unsafe { CM_Get_Device_IDW(parent_node, buf.as_mut_ptr(), buf.len() as u32, 0) } != 0 {
            break;
        }
        let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let parent_id = String::from_utf16_lossy(&buf[..nul]);
        if let Some(mac) = extract_12hex_mac_from_instance(&parent_id) {
            return Some(mac);
        }
        cur_node = parent_node;
    }
    None
}

/// Compact fallback controller identifier (`USB-05C4-2BE03103`) so raw 90-char `\\?\HID#...` paths never leak to UI.
pub fn compact_controller_id_from_path(pid: u16, is_bt: bool, device_path: &str) -> String {
    let bus = if is_bt { "BT" } else { "USB" };
    let inst = hid_path_to_instance_id(device_path);
    let tail = inst.rsplit('\\').next().unwrap_or("PAD");
    let parts: Vec<&str> = tail.split('&').collect();
    let token_src = if parts.len() >= 2 {
        format!("{}{}", parts[0], parts[1])
    } else {
        tail.to_string()
    };
    let clean: String = token_src
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(10)
        .collect();
    if clean.is_empty() {
        format!("{bus}-{pid:04X}")
    } else {
        format!("{bus}-{pid:04X}-{clean}")
    }
}

/// Strict Gamepad HID usage filter (Stage 4.5 Task 1): accepts `0x0001:0x0005` and rejects audio `MI_01..03`.
pub fn is_gamepad_hid_interface(
    usage_page: u16,
    usage: u16,
    interface_number: i32,
    path_lower: &str,
) -> bool {
    if usage_page != 0 || usage != 0 {
        usage_page == 0x0001 && usage == 0x0005
    } else {
        (interface_number == -1 || interface_number == 0)
            && !path_lower.contains("mi_01")
            && !path_lower.contains("mi_02")
            && !path_lower.contains("mi_03")
    }
}

/// Computes user-actionable diagnostic hint when charging on a power-only cable or dual-enumerated on BT.
pub fn compute_transport_hint(
    is_bluetooth: bool,
    usb_endpoints_seen: usize,
    battery_state: BatteryState,
) -> String {
    if !is_bluetooth {
        return String::new();
    }
    if usb_endpoints_seen == 0
        && matches!(battery_state, BatteryState::Charging | BatteryState::Full)
    {
        "USB Power Only (0 USB Data Endpoints): Controller is charging via a power-only cable while communicating over Bluetooth 0x31. Use a data-capable USB-C cable for wired USB + 4-channel HD Haptics.".to_string()
    } else if usb_endpoints_seen > 0 {
        "USB & Bluetooth Both Enumerated: DualSense firmware is still routing HID over Bluetooth. Toggle Bluetooth off briefly or press Re-Probe USB to switch transports.".to_string()
    } else {
        String::new()
    }
}

/// Enumerates all connected Sony DualSense / Edge / DS4 HID gamepad endpoints, sorting USB ahead of BT.
pub fn enumerate_sony_gamepads(
    api: &HidApi,
    target_serial: Option<&str>,
    claimed_paths_lower: &BTreeSet<String>,
) -> SonyEnumerationScan {
    let want_serial = target_serial.map(normalize_serial).unwrap_or_default();
    let mut scan = SonyEnumerationScan::default();

    for info in api.device_list() {
        if info.vendor_id() != SONY_VID {
            continue;
        }
        let Some(model) = SonyModel::from_pid(info.product_id()) else {
            continue;
        };

        let path_str = info.path().to_string_lossy().into_owned();
        let path_low = path_str.to_ascii_lowercase();
        if !is_gamepad_hid_interface(
            info.usage_page(),
            info.usage(),
            info.interface_number(),
            &path_low,
        ) {
            continue;
        }
        // FIX #58: Reject virtual ViGEmBus / root-enumerated DualShock 4 & gamepad endpoints.
        if has_virtual_pnp_ancestor(&path_str) {
            continue;
        }

        let is_bt = is_bluetooth_hid_path(&path_low);
        if is_bt {
            scan.bt_endpoints_seen += 1;
        } else {
            scan.usb_endpoints_seen += 1;
        }

        if claimed_paths_lower.contains(&path_low) {
            continue;
        }

        let serial_norm = info.serial_number().map(normalize_serial).unwrap_or_default();
        let product_string = info
            .product_string()
            .unwrap_or_else(|| model.display_name())
            .trim()
            .to_string();

        scan.candidates.push(SonyHidCandidate {
            model,
            pid: info.product_id(),
            device_path: path_str,
            is_bluetooth: is_bt,
            serial_normalized: serial_norm,
            product_string,
        });
    }

    // USB candidates first (`is_bluetooth == false`), then exact serial matches.
    scan.candidates.sort_by_key(|c| {
        let bt_rank = u8::from(c.is_bluetooth);
        let ser_rank = if !want_serial.is_empty() && c.serial_normalized == want_serial {
            0u8
        } else {
            1u8
        };
        (bt_rank, ser_rank)
    });

    scan
}

/// Checks if a wired USB endpoint for `target_serial` is actively streaming packets (for BT -> USB hot-upgrade).
pub fn has_active_usb_candidate(api: &HidApi, target_serial: Option<&str>) -> bool {
    let empty = BTreeSet::new();
    let scan = enumerate_sony_gamepads(api, target_serial, &empty);
    for cand in scan.candidates.into_iter().filter(|c| !c.is_bluetooth) {
        let Ok(c_path) = CString::new(cand.device_path.as_bytes()) else {
            continue;
        };
        let Ok(dev) = api.open_path(c_path.as_c_str()) else {
            continue;
        };
        let mut buf = [0u8; 128];
        for _ in 0..4 {
            if let Ok(n) = dev.read_timeout(&mut buf, 8) {
                if n >= 32 {
                    return true;
                }
            }
        }
    }
    false
}

/// Owned, single-writer physical Sony DualSense / Edge / DS4 HID handle.
pub struct SonyGamepadDevice {
    dev: HidDevice,
    pub candidate: SonyHidCandidate,
    pub mac_address: String,
    pub imu_calibration: ImuCalibration,
    pub firmware_info: Option<DualSenseFirmwareInfo>,
    pub usb_endpoints_seen: usize,
    pub bt_endpoints_seen: usize,
    bt_seq: u8,
    verify_bt_input_crc: bool,
    clock_tracker: SensorClockJitterTracker,
    ds4_last_ts: Option<u16>,
    start_instant: Instant,
    buffered_first_packet: Option<Vec<u8>>,
}

impl SonyGamepadDevice {
    /// Opens the highest-priority packet-producing Sony controller (USB preferred over stale BT).
    pub fn open_best_candidate(
        api: &HidApi,
        target_serial: Option<&str>,
        claimed_paths_lower: &BTreeSet<String>,
    ) -> Result<Self, HidTransportError> {
        let scan = enumerate_sony_gamepads(api, target_serial, claimed_paths_lower);
        if scan.candidates.is_empty() {
            return Err(HidTransportError::NoCandidateFound);
        }

        let multi_candidates = scan.candidates.len() > 1;
        let mut fallback_opened: Option<(HidDevice, SonyHidCandidate)> = None;
        let mut last_err = String::new();

        for cand in scan.candidates {
            let Ok(c_path) = CString::new(cand.device_path.as_bytes()) else {
                continue;
            };
            let dev = match api.open_path(c_path.as_c_str()) {
                Ok(d) => d,
                Err(e) => {
                    last_err = e.to_string();
                    continue;
                }
            };
            let _ = dev.set_blocking_mode(true);

            // Wake Bluetooth Extended Report mode (0x31 on DualSense via 0x05; 0x11 on DS4 via 0x02).
            wake_extended_reports(&dev, cand.model, cand.is_bluetooth);

            let probe_tries = if multi_candidates { 6 } else { 3 };
            let mut got_packet: Option<Vec<u8>> = None;
            let mut probe_buf = [0u8; 128];
            for _ in 0..probe_tries {
                match dev.read_timeout(&mut probe_buf, 10) {
                    Ok(n) if n >= 10 => {
                        got_packet = Some(probe_buf[..n].to_vec());
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }

            if got_packet.is_some() {
                return Ok(Self::initialize_opened(
                    dev,
                    cand,
                    got_packet,
                    scan.usb_endpoints_seen,
                    scan.bt_endpoints_seen,
                ));
            }

            if fallback_opened.is_none() {
                fallback_opened = Some((dev, cand));
            }
        }

        if let Some((dev, cand)) = fallback_opened {
            return Ok(Self::initialize_opened(
                dev,
                cand,
                None,
                scan.usb_endpoints_seen,
                scan.bt_endpoints_seen,
            ));
        }

        Err(HidTransportError::OpenBlocked(last_err))
    }

    fn initialize_opened(
        dev: HidDevice,
        cand: SonyHidCandidate,
        first_pkt: Option<Vec<u8>>,
        usb_seen: usize,
        bt_seen: usize,
    ) -> Self {
        let mut mac_address = format_mac_colon(&cand.serial_normalized)
            .or_else(|| extract_bt_mac_from_hid_path(&cand.device_path))
            .unwrap_or_else(|| "Unavailable".to_string());
        let mut imu_calibration = ImuCalibration::default();
        let mut firmware_info = None;

        // FIX #46 & #58: Read 128-byte Feature Reports (DualSense 0x05/0x09/0x20; DS4 USB 0x12 MAC).
        if cand.model.is_dualsense_family() {
            if let Some(buf05) = read_feature_report_128(&dev, 0x05, 41, cand.is_bluetooth) {
                if let Ok(cal) = ImuCalibration::from_feature_report_0x05(&buf05[..41]) {
                    imu_calibration = cal;
                }
            }
            if let Some(buf09) = read_feature_report_128(&dev, 0x09, 20, cand.is_bluetooth) {
                if let Ok(mac) = parse_pairing_mac_0x09(&buf09[..20]) {
                    mac_address = mac;
                }
            }
            if let Some(buf20) = read_feature_report_128(&dev, 0x20, 64, cand.is_bluetooth) {
                if let Ok(fw) =
                    DualSenseFirmwareInfo::from_feature_report_0x20(cand.pid, &buf20[..64])
                {
                    firmware_info = Some(fw);
                }
            }
        } else if !cand.is_bluetooth && mac_address == "Unavailable" {
            if let Some(buf12) = read_feature_report_128(&dev, 0x12, 16, false) {
                if let Ok(mac) = parse_ds4_usb_mac_0x12(&buf12[..16]) {
                    mac_address = mac;
                }
            }
        }

        let mut instance = Self {
            dev,
            candidate: cand,
            mac_address,
            imu_calibration,
            firmware_info,
            usb_endpoints_seen: usb_seen,
            bt_endpoints_seen: bt_seen,
            bt_seq: 0,
            verify_bt_input_crc: true,
            clock_tracker: SensorClockJitterTracker::default(),
            ds4_last_ts: None,
            start_instant: Instant::now(),
            buffered_first_packet: first_pkt,
        };

        // Push initial default LED/trigger frame so Bluetooth 0x31 transitions cleanly.
        if instance.candidate.model.is_dualsense_family() {
            let mut init_state = DualSenseOutputState::default();
            init_state.compat_vibration2 = instance.supports_compat_vibration2();
            let _ = instance.write_dualsense_output(&init_state);
        }

        instance
    }

    pub fn supports_compat_vibration2(&self) -> bool {
        self.firmware_info
            .as_ref()
            .map(|f| f.supports_compat_vibration2)
            .unwrap_or(true)
    }

    /// Blocking hardware-interrupt read (`timeout_ms` e.g. `15` ms) — sleeps at 0% CPU until packet arrival.
    pub fn read_next_frame(&mut self, timeout_ms: i32) -> Result<GamepadReadOutcome, HidTransportError> {
        let mut raw = [0u8; 128];
        let pkt_len = if let Some(first) = self.buffered_first_packet.take() {
            let n = first.len().min(raw.len());
            raw[..n].copy_from_slice(&first[..n]);
            n
        } else {
            match self.dev.read_timeout(&mut raw, timeout_ms) {
                Ok(0) => return Ok(GamepadReadOutcome::Timeout),
                Ok(n) => n,
                Err(e) => return Err(HidTransportError::IoError(e.to_string())),
            }
        };

        let pkt = &raw[..pkt_len];
        let now_sec = self.start_instant.elapsed().as_secs_f64();

        if self.candidate.model.is_dualsense_family() {
            match parse_dualsense_input(
                pkt,
                self.candidate.is_bluetooth,
                self.verify_bt_input_crc,
                &self.imu_calibration,
            ) {
                Ok(frame) => {
                    let clock_jitter = self
                        .clock_tracker
                        .record(frame.sensor_timestamp_ticks, now_sec);
                    let transport_hint = compute_transport_hint(
                        frame.is_bluetooth,
                        self.usb_endpoints_seen,
                        frame.battery_state,
                    );
                    Ok(GamepadReadOutcome::DualSense {
                        frame,
                        clock_jitter,
                        transport_hint,
                    })
                }
                Err(DualSenseDecodeError::BluetoothBasicModeNeedsWake) => {
                    self.candidate.is_bluetooth = true;
                    wake_extended_reports(&self.dev, self.candidate.model, true);
                    let mut wake_out = DualSenseOutputState::default();
                    wake_out.compat_vibration2 = self.supports_compat_vibration2();
                    let _ = self.write_dualsense_output(&wake_out);
                    Ok(GamepadReadOutcome::WokeBluetoothExtendedMode)
                }
                // FIX #18: Skip single corrupt Bluetooth frames instead of dropping the controller.
                Err(
                    DualSenseDecodeError::CrcMismatch { .. }
                    | DualSenseDecodeError::PacketTooShort
                    | DualSenseDecodeError::UnsupportedReportId(_),
                ) => Ok(GamepadReadOutcome::DroppedCorruptPacket),
                Err(e) => Err(HidTransportError::DecodeError(e)),
            }
        } else {
            match parse_ds4_input(pkt, self.candidate.is_bluetooth, self.verify_bt_input_crc) {
                Ok(frame) => {
                    // FIX #52: Track DS4 5.333us hardware sensor clock delta for smooth gyro aim.
                    let sensor_dt_sec = self
                        .ds4_last_ts
                        .map(|prev| {
                            let ticks = frame.sensor_timestamp_ticks.wrapping_sub(prev);
                            (ticks as f64) * (16.0 / 3_000_000.0)
                        })
                        .filter(|&dt| (0.0002..=0.05).contains(&dt));
                    self.ds4_last_ts = Some(frame.sensor_timestamp_ticks);
                    Ok(GamepadReadOutcome::DualShock4 {
                        frame,
                        sensor_dt_sec,
                    })
                }
                Err(DualSenseDecodeError::BluetoothBasicModeNeedsWake) => {
                    self.candidate.is_bluetooth = true;
                    wake_extended_reports(&self.dev, self.candidate.model, true);
                    let _ = self.write_ds4_output(&Ds4OutputState::default());
                    Ok(GamepadReadOutcome::WokeBluetoothExtendedMode)
                }
                // FIX #18: Skip transient corrupt Bluetooth frames on DS4 as well.
                Err(
                    DualSenseDecodeError::CrcMismatch { .. }
                    | DualSenseDecodeError::PacketTooShort
                    | DualSenseDecodeError::UnsupportedReportId(_),
                ) => Ok(GamepadReadOutcome::DroppedCorruptPacket),
                Err(e) => Err(HidTransportError::DecodeError(e)),
            }
        }
    }

    /// Writes one atomic DualSense output packet (64B USB `0x02` or 78B BT `0x31` with rolling `bt_seq`).
    pub fn write_dualsense_output(
        &mut self,
        state: &DualSenseOutputState,
    ) -> Result<(), HidTransportError> {
        let mut adjusted = *state;
        adjusted.compat_vibration2 = state.compat_vibration2 && self.supports_compat_vibration2();

        if self.candidate.is_bluetooth {
            let seq = self.bt_seq;
            self.bt_seq = (self.bt_seq + 1) & 0x0F;
            let pkt = adjusted.build_bt_0x31_report(seq);
            self.dev
                .write(&pkt)
                .map(|_| ())
                .map_err(|e| HidTransportError::IoError(e.to_string()))
        } else {
            let pkt = adjusted.build_usb_0x02_report();
            self.dev
                .write(&pkt)
                .map(|_| ())
                .map_err(|e| HidTransportError::IoError(e.to_string()))
        }
    }

    /// Writes one atomic DualShock 4 output packet (32B USB `0x05` or 78B BT `0x11`).
    pub fn write_ds4_output(&mut self, state: &Ds4OutputState) -> Result<(), HidTransportError> {
        if self.candidate.is_bluetooth {
            let pkt = state.build_bt_0x11_report();
            self.dev
                .write(&pkt)
                .map(|_| ())
                .map_err(|e| HidTransportError::IoError(e.to_string()))
        } else {
            let pkt = state.build_usb_0x05_report();
            self.dev
                .write(&pkt)
                .map(|_| ())
                .map_err(|e| HidTransportError::IoError(e.to_string()))
        }
    }

    /// Executes 2-stage stick calibration Feature Report sequences (`0x82`/`0x83`, `0x80`/`0x81`, `0x90`..`0x92`).
    pub fn execute_calibration_ops(
        &self,
        ops: &[FeatureReportOp],
    ) -> Result<Vec<Vec<u8>>, HidTransportError> {
        let mut responses = Vec::new();
        for op in ops {
            match op {
                FeatureReportOp::SetFeature { payload, .. } => {
                    self.dev
                        .send_feature_report(payload)
                        .map_err(|e| HidTransportError::IoError(e.to_string()))?;
                }
                FeatureReportOp::GetFeature { report_id, length } => {
                    let mut buf = vec![0u8; (*length).max(2)];
                    buf[0] = *report_id;
                    let n = self
                        .dev
                        .get_feature_report(&mut buf)
                        .map_err(|e| HidTransportError::IoError(e.to_string()))?;
                    buf.truncate(n);
                    responses.push(buf);
                }
            }
        }
        Ok(responses)
    }
}

fn verify_bt_feature_slice(buf: &[u8], usb_len: usize, is_bt: bool) -> bool {
    if !is_bt || buf.len() < usb_len + 4 {
        return true;
    }
    let crc_slice = &buf[usb_len..usb_len + 4];
    if crc_slice == [0, 0, 0, 0] {
        return true;
    }
    verify_bt_packet_crc32(BT_FEATURE_CRC_SEED, &buf[..usb_len + 4]).is_ok()
}

fn read_feature_report_128(
    dev: &HidDevice,
    report_id: u8,
    usb_len: usize,
    is_bt: bool,
) -> Option<[u8; 128]> {
    let mut buf = [0u8; 128];
    buf[0] = report_id;
    let n = dev.get_feature_report(&mut buf).ok()?;
    if n < usb_len || !verify_bt_feature_slice(&buf[..n.min(128)], usb_len, is_bt) {
        return None;
    }
    Some(buf)
}

fn wake_extended_reports(dev: &HidDevice, model: SonyModel, is_bt: bool) {
    if model.is_dualsense_family() {
        let _ = read_feature_report_128(dev, 0x05, 41, is_bt);
    } else {
        let _ = read_feature_report_128(dev, 0x02, 37, is_bt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_gamepad_filter_and_transport_hints() {
        assert!(is_gamepad_hid_interface(0x0001, 0x0005, 3, r"\\?\hid#vid_054c&pid_0ce6&mi_03"));
        assert!(!is_gamepad_hid_interface(0xFF00, 0x0001, 3, r"\\?\hid#vid_054c&pid_0ce6&mi_03"));
        assert!(!is_gamepad_hid_interface(0, 0, 1, r"\\?\usb#vid_054c&pid_0ce6&mi_01"));
        assert!(is_gamepad_hid_interface(
            0,
            0,
            -1,
            r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&0ce6"
        ));

        assert!(is_bluetooth_hid_path(
            r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&0ce6"
        ));
        assert!(!is_bluetooth_hid_path(r"\\?\hid#vid_054c&pid_0ce6&mi_03#7&2b3c"));

        let charge_hint = compute_transport_hint(true, 0, BatteryState::Charging);
        assert!(charge_hint.contains("USB Power Only"));

        let dual_hint = compute_transport_hint(true, 1, BatteryState::Discharging);
        assert!(dual_hint.contains("Both Enumerated"));

        assert!(compute_transport_hint(false, 1, BatteryState::Charging).is_empty());
        // FIX #37: Use locally-administered test MAC instead of a real device address.
        assert_eq!(
            format_mac_colon("02-00-00-00-00-01").as_deref(),
            Some("02:00:00:00:00:01")
        );

        // FIX #46: Verify 128-byte padded Bluetooth 0xA3 Feature Report CRC validation
        let mut rep09_bt = [0u8; 128];
        rep09_bt[0] = 0x09;
        rep09_bt[1..7].copy_from_slice(&[0x01, 0x33, 0x22, 0x11, 0x00, 0x02]);
        let crc = auraforge_protocol::dualsense::compute_ds_crc32(BT_FEATURE_CRC_SEED, &rep09_bt[..20]);
        rep09_bt[20..24].copy_from_slice(&crc.to_le_bytes());
        assert!(verify_bt_feature_slice(&rep09_bt, 20, true));
        rep09_bt[3] ^= 0xFF;
        assert!(!verify_bt_feature_slice(&rep09_bt, 20, true));
    }

    #[test]
    fn virtual_pnp_filter_ds4_0x12_and_bt_path_mac() {
        assert_eq!(
            classify_pnp_ancestor(r"ROOT\SYSTEM\0003"),
            PnpBusKind::VirtualSoftware
        );
        assert_eq!(
            classify_pnp_ancestor(r"SWD\DRIVERENUM\VIRTUALPAD"),
            PnpBusKind::VirtualSoftware
        );
        assert_eq!(
            classify_pnp_ancestor(r"USB\VID_054C&PID_05C4&REV_0100\1&2D12BED1&0&01"),
            PnpBusKind::Intermediate
        );
        assert_eq!(
            classify_pnp_ancestor(r"USB\ROOT_HUB30\4&1A2B3C&0&0"),
            PnpBusKind::PhysicalHardware
        );
        assert_eq!(
            classify_pnp_ancestor(r"BTH\MS_BTHBRB\7&123456&0&1"),
            PnpBusKind::PhysicalHardware
        );
        assert_eq!(
            classify_pnp_ancestor(r"ROOT\ACPI_HAL\0000"),
            PnpBusKind::PhysicalHardware
        );
        assert_eq!(
            classify_pnp_ancestor(r"HTREE\ROOT\0"),
            PnpBusKind::Intermediate
        );

        let bt_path = r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&09cc#8&1dd396b7&0&020011223301_c00000000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(
            extract_bt_mac_from_hid_path(bt_path).as_deref(),
            Some("02:00:11:22:33:01")
        );

        let mut rep12 = [0u8; 16];
        rep12[0] = 0x12;
        rep12[1..7].copy_from_slice(&[0x01, 0x33, 0x22, 0x11, 0x00, 0x02]);
        assert_eq!(
            parse_ds4_usb_mac_0x12(&rep12).unwrap(),
            "02:00:11:22:33:01"
        );

        let raw_usb = r"\\?\HID#VID_054C&PID_05C4&REV_0100#2&BE03103&0&0000#{4D1E55B2-F16F-11CF-88CB-001111000030}";
        let compact = compact_controller_id_from_path(0x05C4, false, raw_usb);
        assert_eq!(compact, "USB-05C4-2BE03103");
        assert!(!compact.contains(r"\\?\"));

        if let Ok(api) = HidApi::new() {
            let scan = enumerate_sony_gamepads(&api, None, &BTreeSet::new());
            assert!(
                scan.candidates
                    .iter()
                    .all(|c| !has_virtual_pnp_ancestor(&c.device_path)),
                "Virtual ViGEmBus / ROOT controller leaked into Sony physical enumeration"
            );
        }
    }
}