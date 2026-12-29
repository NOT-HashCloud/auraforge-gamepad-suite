//! `auraforge-drivers` — Zero-DLL Windows 11 Hardware & Kernel IOCTL Bridges:
//! - `hid_worker`: Blocking `hidapi` Sony DualSense / Edge / DS4 transport & USB-first hot-probe
//! - `hidhide_ioctl`: Direct `\\.\HidHide` 64 KB Win11-safe surgical cloaker + crash recovery
//! - `vigem_ioctl`: Direct `ViGEmBus.sys` `Xbox360Wired` & `DS4_REPORT_EX` virtual pad client
//! - `send_input`: Win32 `SendInput` sub-pixel Raw Input mouse + hardware scan-code key injector

pub mod hid_worker;
pub mod hidhide_ioctl;
pub mod send_input;
pub mod vigem_ioctl;

use std::collections::BTreeSet;

use hidapi::HidApi;
use serde::{Deserialize, Serialize};

use crate::hid_worker::{enumerate_sony_gamepads, SonyHidCandidate};
use crate::hidhide_ioctl::HidHideController;
use crate::vigem_ioctl::find_vigembus_device_path;

pub const CRATE_READY: bool = true;

/// One-shot kernel driver & connected Sony HID health snapshot for CLI and UI status bars.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriverHealthReport {
    pub vigembus_ready: bool,
    pub vigembus_device_path: Option<String>,
    pub hidhide_installed: bool,
    pub hidhide_status: String,
    pub usb_endpoints_seen: usize,
    pub bt_endpoints_seen: usize,
    pub candidates: Vec<SonyHidCandidate>,
}

pub fn probe_driver_health() -> DriverHealthReport {
    let vigembus_device_path = find_vigembus_device_path();
    let vigembus_ready = vigembus_device_path.is_some();

    let hh = HidHideController::default();
    let hidhide_installed = hh.is_installed();
    let hidhide_status = hh.last_status.clone();

    let (usb_endpoints_seen, bt_endpoints_seen, candidates) = match HidApi::new() {
        Ok(api) => {
            let scan = enumerate_sony_gamepads(&api, None, &BTreeSet::new());
            (scan.usb_endpoints_seen, scan.bt_endpoints_seen, scan.candidates)
        }
        Err(_) => (0, 0, Vec::new()),
    };

    DriverHealthReport {
        vigembus_ready,
        vigembus_device_path,
        hidhide_installed,
        hidhide_status,
        usb_endpoints_seen,
        bt_endpoints_seen,
        candidates,
    }
}