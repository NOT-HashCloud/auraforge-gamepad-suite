//! Direct Win32 `ViGEmBus.sys` Kernel IOCTL Client (`auraforge-drivers::vigem_ioctl`):
//! - Zero dependency on `ViGEmClient.dll` or the incomplete `vigem-client` crate.
//! - Discovers `{96E42B22-F5E9-42F8-B043-ED0F932F014F}` directly via `cfgmgr32.dll`
//!   (`CM_Get_Device_Interface_ListW`) with zero `SetupDi` struct-packing pitfalls.
//! - Supports both `Xbox360Wired` (`XUSB_SUBMIT_REPORT`) and full 63-byte `DualShock4Wired`
//!   (`DS4_SUBMIT_REPORT_EX` with 2-finger capacitive touchpad + 6-axis IMU passthrough).
//! - Asynchronous overlapped notification worker forwarding game rumble & lightbar callbacks.
//! - Deterministic ghost-pad cleanup on `Drop`, `Ctrl+C` (`SetConsoleCtrlHandler`), and panic hook.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::CreateFileW;
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::IO::{
    CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED,
};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

const GENERIC_RW_ACCESS: u32 = 0x8000_0000 | 0x4000_0000;
const FILE_SHARE_RW: u32 = 0x0000_0001 | 0x0000_0002;
const OPEN_EXISTING_DISP: u32 = 3;
const FILE_FLAG_OVERLAPPED_IO: u32 = 0x4000_0000;

const ERROR_IO_PENDING_CODE: u32 = 997;
const ERROR_OPERATION_ABORTED_CODE: u32 = 995;

const VIGEM_COMMON_VERSION: u32 = 0x0001;

// Exact CTL_CODEs from ViGEmBusShared.h (FILE_DEVICE_BUSENUM = 0x2A, base = 0x801)
pub const IOCTL_VIGEM_PLUGIN_TARGET: u32 = 0x002A_A004; // BUSENUM_W_IOCTL(0x801 + 0x000)
pub const IOCTL_VIGEM_UNPLUG_TARGET: u32 = 0x002A_A008; // BUSENUM_W_IOCTL(0x801 + 0x001)
pub const IOCTL_VIGEM_CHECK_VERSION: u32 = 0x002A_A00C; // BUSENUM_W_IOCTL(0x801 + 0x002)
pub const IOCTL_VIGEM_WAIT_DEVICE_READY: u32 = 0x002A_A010; // BUSENUM_W_IOCTL(0x801 + 0x003)
pub const IOCTL_XUSB_REQUEST_NOTIFICATION: u32 = 0x002A_E804; // BUSENUM_RW_IOCTL(0x801 + 0x200)
pub const IOCTL_XUSB_SUBMIT_REPORT: u32 = 0x002A_A808; // BUSENUM_W_IOCTL(0x801 + 0x201)
pub const IOCTL_DS4_SUBMIT_REPORT: u32 = 0x002A_A80C; // BUSENUM_W_IOCTL(0x801 + 0x202)
pub const IOCTL_DS4_REQUEST_NOTIFICATION: u32 = 0x002A_A810; // BUSENUM_W_IOCTL(0x801 + 0x203)

/// Xbox 360 (`XUSB`) button bitmasks.
pub mod xusb_buttons {
    pub const DPAD_UP: u16 = 0x0001;
    pub const DPAD_DOWN: u16 = 0x0002;
    pub const DPAD_LEFT: u16 = 0x0004;
    pub const DPAD_RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LEFT_THUMB: u16 = 0x0040;
    pub const RIGHT_THUMB: u16 = 0x0080;
    pub const LEFT_SHOULDER: u16 = 0x0100;
    pub const RIGHT_SHOULDER: u16 = 0x0200;
    pub const GUIDE: u16 = 0x0400;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
}

/// DualShock 4 (`wButtons` in `DS4_REPORT_EX`) bitmasks.
pub mod ds4_buttons {
    pub const DPAD_NORTH: u16 = 0x0000;
    pub const DPAD_NORTHEAST: u16 = 0x0001;
    pub const DPAD_EAST: u16 = 0x0002;
    pub const DPAD_SOUTHEAST: u16 = 0x0003;
    pub const DPAD_SOUTH: u16 = 0x0004;
    pub const DPAD_SOUTHWEST: u16 = 0x0005;
    pub const DPAD_WEST: u16 = 0x0006;
    pub const DPAD_NORTHWEST: u16 = 0x0007;
    pub const DPAD_NONE: u16 = 0x0008;

    pub const SQUARE: u16 = 1 << 4;
    pub const CROSS: u16 = 1 << 5;
    pub const CIRCLE: u16 = 1 << 6;
    pub const TRIANGLE: u16 = 1 << 7;
    pub const SHOULDER_LEFT: u16 = 1 << 8;
    pub const SHOULDER_RIGHT: u16 = 1 << 9;
    pub const TRIGGER_LEFT: u16 = 1 << 10;
    pub const TRIGGER_RIGHT: u16 = 1 << 11;
    pub const SHARE: u16 = 1 << 12;
    pub const OPTIONS: u16 = 1 << 13;
    pub const THUMB_LEFT: u16 = 1 << 14;
    pub const THUMB_RIGHT: u16 = 1 << 15;

    pub const SPECIAL_PS: u8 = 1 << 0;
    pub const SPECIAL_TOUCHPAD: u8 = 1 << 1;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid128 {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `{96E42B22-F5E9-42F8-B043-ED0F932F014F}` (`GUID_DEVINTERFACE_BUSENUM_VIGEM`).
const GUID_DEVINTERFACE_VIGEM: Guid128 = Guid128 {
    data1: 0x96E4_2B22,
    data2: 0xF5E9,
    data3: 0x42F8,
    data4: [0xB0, 0x43, 0xED, 0x0F, 0x93, 0x2F, 0x01, 0x4F],
};

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(
        pul_len: *mut u32,
        interface_class_guid: *const Guid128,
        p_device_id: *const u16,
        ul_flags: u32,
    ) -> u32;

    fn CM_Get_Device_Interface_ListW(
        interface_class_guid: *const Guid128,
        p_device_id: *const u16,
        buffer: *mut u16,
        buffer_len: u32,
        ul_flags: u32,
    ) -> u32;
}

/// `VIGEM_TARGET_TYPE` from `ViGEm/Common.h` (NOTE: `1` is intentionally skipped in ViGEmBus).
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VigemTargetKind {
    Xbox360Wired = 0,
    DualShock4Wired = 2,
}

impl VigemTargetKind {
    pub fn default_vid_pid(self) -> (u16, u16) {
        match self {
            Self::Xbox360Wired => (0x045E, 0x028E),
            Self::DualShock4Wired => (0x054C, 0x05C4),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VigemError {
    BusNotInstalled,
    OpenBusFailed(u32),
    VersionCheckFailed(u32),
    EventCreationFailed(u32),
    PluginFailed(u32),
    WaitReadyFailed(u32),
    SubmitFailed(u32),
}

impl std::fmt::Display for VigemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BusNotInstalled => write!(f, "ViGEmBus kernel driver is not installed or running"),
            Self::OpenBusFailed(e) => write!(f, "Failed to open ViGEmBus interface (Win32 error {e})"),
            Self::VersionCheckFailed(e) => write!(f, "ViGEmBus version check failed (Win32 error {e})"),
            Self::EventCreationFailed(e) => write!(f, "CreateEventW failed (Win32 error {e})"),
            Self::PluginFailed(e) => write!(f, "ViGEmBus target plug-in failed (Win32 error {e})"),
            Self::WaitReadyFailed(e) => write!(f, "ViGEmBus wait-device-ready failed (Win32 error {e})"),
            Self::SubmitFailed(e) => write!(f, "ViGEmBus report submit failed (Win32 error {e})"),
        }
    }
}

impl std::error::Error for VigemError {}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemCheckVersion {
    size: u32,
    version: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemPluginTarget {
    size: u32,
    serial_no: u32,
    target_type: u32,
    vendor_id: u16,
    product_id: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemUnplugTarget {
    size: u32,
    serial_no: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemWaitDeviceReady {
    size: u32,
    serial_no: u32,
}

/// Standard 12-byte Xbox 360 input report (`XUSB_REPORT`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XusbReport {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

impl XusbReport {
    /// Converts normalized float stick `[-1.0..=1.0]` (`+Y` = down in SDL/HID) into XInput `i16` (`+Y` = up).
    pub fn from_normalized(
        buttons: u16,
        l2_norm: f64,
        r2_norm: f64,
        lx: f64,
        ly_down: f64,
        rx: f64,
        ry_down: f64,
    ) -> Self {
        let to_i16 = |v: f64| -> i16 {
            let c = v.clamp(-1.0, 1.0);
            if c >= 0.0 {
                (c * 32767.0).round() as i16
            } else {
                (c * 32768.0).round() as i16
            }
        };
        Self {
            buttons,
            left_trigger: (l2_norm.clamp(0.0, 1.0) * 255.0).round() as u8,
            right_trigger: (r2_norm.clamp(0.0, 1.0) * 255.0).round() as u8,
            thumb_lx: to_i16(lx),
            thumb_ly: to_i16(-ly_down),
            thumb_rx: to_i16(rx),
            thumb_ry: to_i16(-ry_down),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XusbSubmitReport {
    size: u32,
    serial_no: u32,
    report: XusbReport,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XusbRequestNotification {
    size: u32,
    serial_no: u32,
    large_motor: u8,
    small_motor: u8,
    led_number: u8,
}

/// Complete 63-byte DualShock 4 v1 Extended Input Report (`DS4_REPORT_EX`, bytes `1..64` of USB `0x01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds4ExReport {
    pub bytes: [u8; 63],
}

impl Default for Ds4ExReport {
    fn default() -> Self {
        let mut b = [0u8; 63];
        b[0] = 128; // LX center
        b[1] = 128; // LY center
        b[2] = 128; // RX center
        b[3] = 128; // RY center
        b[4] = ds4_buttons::DPAD_NONE as u8;
        b[11] = 0xFF; // battery level
        b[29] = 0x1B; // cable connected + full
        // Mark current & 2 previous touch slots lifted (bit 7 = 1 -> 0x80)
        for &off in &[34usize, 38, 43, 47, 52, 56] {
            b[off] = 0x80;
        }
        Self { bytes: b }
    }
}

impl Ds4ExReport {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        lx: f64,
        ly_down: f64,
        rx: f64,
        ry_down: f64,
        l2_norm: f64,
        r2_norm: f64,
        buttons_without_dpad: u16,
        dpad_dir: u16,
        special_buttons: u8,
        frame_counter: u8,
        timestamp_5_33us: u16,
        gyro_raw: [i16; 3],
        accel_raw: [i16; 3],
        finger1: Option<(u8, u16, u16)>,
        finger2: Option<(u8, u16, u16)>,
        touch_packet_counter: u8,
    ) -> Self {
        let mut r = Self::default();
        let axis_u8 = |v: f64| -> u8 { (((v.clamp(-1.0, 1.0) + 1.0) * 127.5).round()) as u8 };

        r.bytes[0] = axis_u8(lx);
        r.bytes[1] = axis_u8(ly_down);
        r.bytes[2] = axis_u8(rx);
        r.bytes[3] = axis_u8(ry_down);

        let mut btn = (buttons_without_dpad & 0xFFF0) | (dpad_dir & 0x000F);
        let l2_u8 = (l2_norm.clamp(0.0, 1.0) * 255.0).round() as u8;
        let r2_u8 = (r2_norm.clamp(0.0, 1.0) * 255.0).round() as u8;
        if l2_u8 > 0 {
            btn |= ds4_buttons::TRIGGER_LEFT;
        }
        if r2_u8 > 0 {
            btn |= ds4_buttons::TRIGGER_RIGHT;
        }
        r.bytes[4..6].copy_from_slice(&btn.to_le_bytes());
        r.bytes[6] = (special_buttons & 0x03) | ((frame_counter & 0x3F) << 2);
        r.bytes[7] = l2_u8;
        r.bytes[8] = r2_u8;
        r.bytes[9..11].copy_from_slice(&timestamp_5_33us.to_le_bytes());

        r.bytes[12..14].copy_from_slice(&gyro_raw[0].to_le_bytes());
        r.bytes[14..16].copy_from_slice(&gyro_raw[1].to_le_bytes());
        r.bytes[16..18].copy_from_slice(&gyro_raw[2].to_le_bytes());
        r.bytes[18..20].copy_from_slice(&accel_raw[0].to_le_bytes());
        r.bytes[20..22].copy_from_slice(&accel_raw[1].to_le_bytes());
        r.bytes[22..24].copy_from_slice(&accel_raw[2].to_le_bytes());

        if finger1.is_some() || finger2.is_some() {
            r.bytes[32] = 0x01; // 1 touch packet present
            r.bytes[33] = touch_packet_counter;
        }

        if let Some((track_id, x, y)) = finger1 {
            let xc = x.min(1919);
            let yc = y.min(941);
            r.bytes[34] = track_id & 0x7F; // bit 7 == 0 -> active
            r.bytes[35] = (xc & 0xFF) as u8;
            r.bytes[36] = (((xc >> 8) & 0x0F) as u8) | (((yc & 0x0F) as u8) << 4);
            r.bytes[37] = ((yc >> 4) & 0xFF) as u8;
        }

        if let Some((track_id, x, y)) = finger2 {
            let xc = x.min(1919);
            let yc = y.min(941);
            r.bytes[38] = track_id & 0x7F;
            r.bytes[39] = (xc & 0xFF) as u8;
            r.bytes[40] = (((xc >> 8) & 0x0F) as u8) | (((yc & 0x0F) as u8) << 4);
            r.bytes[41] = ((yc >> 4) & 0xFF) as u8;
        }

        r
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Ds4SubmitReportEx {
    size: u32,
    serial_no: u32,
    report: [u8; 63],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Ds4OutputReport {
    large_motor: u8,
    small_motor: u8,
    lightbar_color: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Ds4RequestNotification {
    size: u32,
    serial_no: u32,
    report: Ds4OutputReport,
}

/// Game vibration / LED feedback emitted by a game into our virtual Xbox 360 or DS4 controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GameFeedbackEvent {
    pub large_motor: u8,
    pub small_motor: u8,
    pub led_number: u8,
    pub ds4_lightbar_rgb: Option<[u8; 3]>,
}

#[derive(Debug)]
struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}
unsafe impl Sync for SendHandle {}

impl Drop for SendHandle {
    fn drop(&mut self) {
        if !is_invalid_handle(self.0) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Global emergency registry so `Ctrl+C` or panics unplug active kernel targets cleanly.
static ACTIVE_TARGETS: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());
static HOOKS_INSTALLED: Once = Once::new();

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
    emergency_unplug_all();
    0 // allow default handler chain to continue
}

pub fn install_vigem_cleanup_hooks() {
    HOOKS_INSTALLED.call_once(|| {
        unsafe {
            SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
        }
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            emergency_unplug_all();
            prev_hook(info);
        }));
    });
}

pub fn emergency_unplug_all() {
    let Ok(mut list) = ACTIVE_TARGETS.lock() else {
        return;
    };
    for (handle_usize, serial_no) in list.drain(..) {
        let h = handle_usize as HANDLE;
        if !is_invalid_handle(h) {
            let _ = send_unplug_sync(h, serial_no);
        }
    }
}

/// Discovers the live `ViGEmBus` symbolic link path if the kernel driver is installed & running.
pub fn find_vigembus_device_path() -> Option<String> {
    let mut len_wchars: u32 = 0;
    let cr = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len_wchars,
            &GUID_DEVINTERFACE_VIGEM,
            null(),
            0, // CM_GET_DEVICE_INTERFACE_LIST_PRESENT
        )
    };
    if cr != 0 || len_wchars <= 1 {
        return None;
    }

    let mut buf = vec![0u16; len_wchars as usize];
    let cr2 = unsafe {
        CM_Get_Device_Interface_ListW(
            &GUID_DEVINTERFACE_VIGEM,
            null(),
            buf.as_mut_ptr(),
            len_wchars,
            0,
        )
    };
    if cr2 != 0 {
        return None;
    }

    let first_nul = buf.iter().position(|&c| c == 0).unwrap_or(0);
    if first_nul == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..first_nul]))
}

/// True if `ViGEmBus.sys` is installed, running, and exposing its device interface.
pub fn is_vigembus_ready() -> bool {
    find_vigembus_device_path().is_some()
}

/// Connection to `\\?\ROOT#SYSTEM#...#{96e42b22-f5e9-42f8-b043-ed0f932f014f}`.
pub struct VigemBusConnection {
    bus_handle: Arc<SendHandle>,
    next_serial: AtomicU32,
}

impl VigemBusConnection {
    pub fn connect() -> Result<Self, VigemError> {
        install_vigem_cleanup_hooks();
        let path = find_vigembus_device_path().ok_or(VigemError::BusNotInstalled)?;
        let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let zero_h: HANDLE = unsafe { zeroed() };

        let h = unsafe {
            CreateFileW(
                path_w.as_ptr(),
                GENERIC_RW_ACCESS,
                FILE_SHARE_RW,
                null(),
                OPEN_EXISTING_DISP,
                FILE_FLAG_OVERLAPPED_IO,
                zero_h,
            )
        };
        if is_invalid_handle(h) {
            return Err(VigemError::OpenBusFailed(unsafe { GetLastError() }));
        }

        let bus = Arc::new(SendHandle(h));
        let ev = create_manual_event()?;
        let ver = VigemCheckVersion {
            size: size_of::<VigemCheckVersion>() as u32,
            version: VIGEM_COMMON_VERSION,
        };
        overlapped_ioctl_in(bus.0, ev.0, IOCTL_VIGEM_CHECK_VERSION, &ver)
            .map_err(VigemError::VersionCheckFailed)?;

        Ok(Self {
            bus_handle: bus,
            next_serial: AtomicU32::new(1),
        })
    }

    /// Plugs in a new virtual Xbox 360 or DualShock 4 target and optionally starts rumble notifications.
    pub fn plugin_target<F>(
        &self,
        kind: VigemTargetKind,
        on_feedback: Option<F>,
    ) -> Result<VigemVirtualTarget, VigemError>
    where
        F: Fn(GameFeedbackEvent) + Send + 'static,
    {
        let serial_no = self.next_serial.fetch_add(1, Ordering::Relaxed);
        let submit_event = create_manual_event()?;
        let (vendor_id, product_id) = kind.default_vid_pid();

        let plugin = VigemPluginTarget {
            size: size_of::<VigemPluginTarget>() as u32,
            serial_no,
            target_type: kind as u32,
            vendor_id,
            product_id,
        };
        overlapped_ioctl_in(
            self.bus_handle.0,
            submit_event.0,
            IOCTL_VIGEM_PLUGIN_TARGET,
            &plugin,
        )
        .map_err(VigemError::PluginFailed)?;

        let wait_ready = VigemWaitDeviceReady {
            size: size_of::<VigemWaitDeviceReady>() as u32,
            serial_no,
        };
        if let Err(e) = overlapped_ioctl_in(
            self.bus_handle.0,
            submit_event.0,
            IOCTL_VIGEM_WAIT_DEVICE_READY,
            &wait_ready,
        ) {
            let _ = send_unplug_sync(self.bus_handle.0, serial_no);
            return Err(VigemError::WaitReadyFailed(e));
        }

        if let Ok(mut reg) = ACTIVE_TARGETS.lock() {
            reg.push((self.bus_handle.0 as usize, serial_no));
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let mut notify_thread = None;

        if let Some(cb) = on_feedback {
            let bus_clone = Arc::clone(&self.bus_handle);
            let stop_clone = Arc::clone(&stop_flag);
            notify_thread = Some(thread::spawn(move || {
                run_notification_loop(bus_clone.0, serial_no, kind, stop_clone, cb);
            }));
        }

        Ok(VigemVirtualTarget {
            bus_handle: Arc::clone(&self.bus_handle),
            submit_event,
            serial_no,
            kind,
            stop_flag,
            notify_thread,
            unplugged: false,
        })
    }
}

/// Active kernel virtual controller (`Xbox360Wired` or `DualShock4Wired`).
pub struct VigemVirtualTarget {
    bus_handle: Arc<SendHandle>,
    submit_event: SendHandle,
    pub serial_no: u32,
    pub kind: VigemTargetKind,
    stop_flag: Arc<AtomicBool>,
    notify_thread: Option<JoinHandle<()>>,
    unplugged: bool,
}

impl VigemVirtualTarget {
    /// Submits a 12-byte Xbox 360 state update (`IOCTL_XUSB_SUBMIT_REPORT`).
    pub fn submit_x360(&self, report: &XusbReport) -> Result<(), VigemError> {
        let req = XusbSubmitReport {
            size: size_of::<XusbSubmitReport>() as u32,
            serial_no: self.serial_no,
            report: *report,
        };
        overlapped_ioctl_in(
            self.bus_handle.0,
            self.submit_event.0,
            IOCTL_XUSB_SUBMIT_REPORT,
            &req,
        )
        .map_err(VigemError::SubmitFailed)
    }

    /// Submits a full 63-byte DualShock 4 state update including touchpad & IMU (`DS4_SUBMIT_REPORT_EX`).
    pub fn submit_ds4_ex(&self, report: &Ds4ExReport) -> Result<(), VigemError> {
        let req = Ds4SubmitReportEx {
            size: size_of::<Ds4SubmitReportEx>() as u32,
            serial_no: self.serial_no,
            report: report.bytes,
        };
        overlapped_ioctl_in(
            self.bus_handle.0,
            self.submit_event.0,
            IOCTL_DS4_SUBMIT_REPORT,
            &req,
        )
        .map_err(VigemError::SubmitFailed)
    }

    /// Unplugs the virtual controller from Windows immediately.
    pub fn unplug(&mut self) {
        if self.unplugged {
            return;
        }
        self.unplugged = true;
        self.stop_flag.store(true, Ordering::SeqCst);

        // Cancel any pending overlapped notification IRP on this bus handle before joining worker.
        unsafe {
            CancelIoEx(self.bus_handle.0, null());
        }
        let _ = send_unplug_sync(self.bus_handle.0, self.serial_no);

        if let Ok(mut reg) = ACTIVE_TARGETS.lock() {
            let key = (self.bus_handle.0 as usize, self.serial_no);
            reg.retain(|&item| item != key);
        }

        if let Some(jh) = self.notify_thread.take() {
            let _ = jh.join();
        }
    }
}

impl Drop for VigemVirtualTarget {
    fn drop(&mut self) {
        self.unplugged = false.then_some(false).unwrap_or(self.unplugged);
        self.unplug();
    }
}

fn is_invalid_handle(h: HANDLE) -> bool {
    let zero: HANDLE = unsafe { zeroed() };
    h == zero || h == INVALID_HANDLE_VALUE
}

fn create_manual_event() -> Result<SendHandle, VigemError> {
    let h = unsafe { CreateEventW(null(), 1, 0, null()) };
    if is_invalid_handle(h) {
        Err(VigemError::EventCreationFailed(unsafe { GetLastError() }))
    } else {
        Ok(SendHandle(h))
    }
}

fn overlapped_ioctl_in<T>(
    bus: HANDLE,
    event: HANDLE,
    ioctl_code: u32,
    payload: &T,
) -> Result<(), u32> {
    unsafe {
        ResetEvent(event);
        let mut ov: OVERLAPPED = zeroed();
        ov.hEvent = event;
        let mut transferred: u32 = 0;

        let ok = DeviceIoControl(
            bus,
            ioctl_code,
            (payload as *const T) as *const c_void,
            size_of::<T>() as u32,
            null_mut(),
            0,
            &mut transferred,
            &mut ov,
        );
        if ok == 0 {
            let err = GetLastError();
            if err != ERROR_IO_PENDING_CODE {
                return Err(err);
            }
            if GetOverlappedResult(bus, &ov, &mut transferred, 1) == 0 {
                return Err(GetLastError());
            }
        }
    }
    Ok(())
}

fn overlapped_ioctl_inout<T>(
    bus: HANDLE,
    event: HANDLE,
    ioctl_code: u32,
    payload: &mut T,
) -> Result<(), u32> {
    unsafe {
        ResetEvent(event);
        let mut ov: OVERLAPPED = zeroed();
        ov.hEvent = event;
        let mut transferred: u32 = 0;
        let ptr = (payload as *mut T) as *mut c_void;
        let sz = size_of::<T>() as u32;

        let ok = DeviceIoControl(bus, ioctl_code, ptr, sz, ptr, sz, &mut transferred, &mut ov);
        if ok == 0 {
            let err = GetLastError();
            if err != ERROR_IO_PENDING_CODE {
                return Err(err);
            }
            if GetOverlappedResult(bus, &ov, &mut transferred, 1) == 0 {
                return Err(GetLastError());
            }
        }
    }
    Ok(())
}

fn send_unplug_sync(bus: HANDLE, serial_no: u32) -> Result<(), u32> {
    let Ok(ev) = create_manual_event() else {
        return Err(1);
    };
    let req = VigemUnplugTarget {
        size: size_of::<VigemUnplugTarget>() as u32,
        serial_no,
    };
    let res = overlapped_ioctl_in(bus, ev.0, IOCTL_VIGEM_UNPLUG_TARGET, &req);
    unsafe {
        SetEvent(ev.0);
    }
    res
}

fn run_notification_loop<F>(
    bus: HANDLE,
    serial_no: u32,
    kind: VigemTargetKind,
    stop: Arc<AtomicBool>,
    on_feedback: F,
) where
    F: Fn(GameFeedbackEvent),
{
    let Ok(ev) = create_manual_event() else {
        return;
    };

    while !stop.load(Ordering::Relaxed) {
        match kind {
            VigemTargetKind::Xbox360Wired => {
                let mut req = XusbRequestNotification {
                    size: size_of::<XusbRequestNotification>() as u32,
                    serial_no,
                    large_motor: 0,
                    small_motor: 0,
                    led_number: 0,
                };
                match overlapped_ioctl_inout(bus, ev.0, IOCTL_XUSB_REQUEST_NOTIFICATION, &mut req) {
                    Ok(()) => {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        on_feedback(GameFeedbackEvent {
                            large_motor: req.large_motor,
                            small_motor: req.small_motor,
                            led_number: req.led_number,
                            ds4_lightbar_rgb: None,
                        });
                    }
                    Err(e) if e == ERROR_OPERATION_ABORTED_CODE => break,
                    Err(_) => break,
                }
            }
            VigemTargetKind::DualShock4Wired => {
                let mut req = Ds4RequestNotification {
                    size: size_of::<Ds4RequestNotification>() as u32,
                    serial_no,
                    report: Ds4OutputReport {
                        large_motor: 0,
                        small_motor: 0,
                        lightbar_color: [0; 3],
                    },
                };
                match overlapped_ioctl_inout(bus, ev.0, IOCTL_DS4_REQUEST_NOTIFICATION, &mut req) {
                    Ok(()) => {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        on_feedback(GameFeedbackEvent {
                            large_motor: req.report.large_motor,
                            small_motor: req.report.small_motor,
                            led_number: 0,
                            ds4_lightbar_rgb: Some(req.report.lightbar_color),
                        });
                    }
                    Err(e) if e == ERROR_OPERATION_ABORTED_CODE => break,
                    Err(_) => break,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use auraforge_protocol::ds4::parse_ds4_input;

    #[test]
    fn ioctl_codes_and_struct_sizes_match_vigembus_abi() {
        assert_eq!(IOCTL_VIGEM_PLUGIN_TARGET, 0x002A_A004);
        assert_eq!(IOCTL_VIGEM_UNPLUG_TARGET, 0x002A_A008);
        assert_eq!(IOCTL_VIGEM_CHECK_VERSION, 0x002A_A00C);
        assert_eq!(IOCTL_VIGEM_WAIT_DEVICE_READY, 0x002A_A010);
        assert_eq!(IOCTL_XUSB_REQUEST_NOTIFICATION, 0x002A_E804);
        assert_eq!(IOCTL_XUSB_SUBMIT_REPORT, 0x002A_A808);
        assert_eq!(IOCTL_DS4_SUBMIT_REPORT, 0x002A_A80C);
        assert_eq!(IOCTL_DS4_REQUEST_NOTIFICATION, 0x002A_A810);

        assert_eq!(size_of::<VigemCheckVersion>(), 8);
        assert_eq!(size_of::<VigemPluginTarget>(), 16);
        assert_eq!(size_of::<VigemUnplugTarget>(), 8);
        assert_eq!(size_of::<VigemWaitDeviceReady>(), 8);
        assert_eq!(size_of::<XusbReport>(), 12);
        assert_eq!(size_of::<XusbSubmitReport>(), 20);
        assert_eq!(size_of::<XusbRequestNotification>(), 12);
        assert_eq!(size_of::<Ds4SubmitReportEx>(), 72);
        assert_eq!(size_of::<Ds4RequestNotification>(), 16);
    }

    #[test]
    fn ds4_ex_63_byte_report_roundtrips_through_protocol_parser() {
        let ex = Ds4ExReport::build(
            0.0,
            -1.0, // full up -> LY = 0
            0.0,
            0.0,
            1.0, // full L2 -> 255
            0.5,
            ds4_buttons::CROSS | ds4_buttons::SHOULDER_RIGHT,
            ds4_buttons::DPAD_EAST,
            ds4_buttons::SPECIAL_PS,
            7,
            1234,
            [10, -20, 30],
            [0, 8192, 0],
            Some((3, 1400, 700)),
            None,
            9,
        );

        let mut usb_01 = [0u8; 64];
        usb_01[0] = 0x01;
        usb_01[1..64].copy_from_slice(&ex.bytes);

        let parsed = parse_ds4_input(&usb_01, false, false).expect("valid DS4 USB 0x01 packet");
        assert_eq!(parsed.ly_u8, 0);
        assert_eq!(parsed.l2_u8, 255);
        assert!(parsed.buttons.cross);
        assert!(parsed.buttons.r1);
        assert!(parsed.buttons.dpad_right);
        assert!(parsed.buttons.ps);
        assert_eq!(parsed.sensor_timestamp_ticks, 1234);
        assert_eq!(parsed.raw_gyro, [10, -20, 30]);
        assert!(parsed.touch[0].active);
        assert_eq!(parsed.touch[0].raw_x, 1400);
        assert_eq!(parsed.touch[0].raw_y, 700);
        assert!(!parsed.touch[1].active);
    }
}