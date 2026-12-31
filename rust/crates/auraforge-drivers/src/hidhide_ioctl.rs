//! Direct Win32 `\\.\HidHide` Kernel Filter IOCTL Client (`auraforge-drivers::hidhide_ioctl`):
//! - Bypasses `HidHideCLI.exe` v1.5.230 completely (avoiding the Windows 11 25H2+ / build 26300
//!   zero-size buffer fail-fast crash `0xc0000409`).
//! - Opens `\\.\HidHide` unelevated only for sub-millisecond transactions so the official
//!   HidHide Configuration Client GUI is never locked out while AURAForge runs.
//! - Converts Win32 drive paths (`C:\...`) into kernel NT device paths (`\Device\HarddiskVolumeX\...`)
//!   via `QueryDosDeviceW`.
//! - Surgically adds/removes ONLY AURAForge's cloaked Device Instance IDs and persists crash-recovery
//!   state to `%APPDATA%\AURAForge\hidhide_state.json` so a power loss never leaves a pad hidden.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::fs;
use std::mem::zeroed;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use auraforge_protocol::math::hid_path_to_instance_id;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, QueryDosDeviceW};
use windows_sys::Win32::System::IO::DeviceIoControl;

const GENERIC_READ_ACCESS: u32 = 0x8000_0000;
const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const OPEN_EXISTING_DISP: u32 = 3;
const FILE_ATTRIBUTE_NORMAL_VAL: u32 = 0x0000_0080;

const ERROR_INSUFFICIENT_BUFFER_CODE: u32 = 122;
const ERROR_MORE_DATA_CODE: u32 = 234;

// HidHide CTL_CODE(32769, 2048..2053, METHOD_BUFFERED, FILE_READ_DATA)
pub const IOCTL_HIDHIDE_GET_WHITELIST: u32 = 0x8001_6000;
pub const IOCTL_HIDHIDE_SET_WHITELIST: u32 = 0x8001_6004;
pub const IOCTL_HIDHIDE_GET_BLACKLIST: u32 = 0x8001_6008;
pub const IOCTL_HIDHIDE_SET_BLACKLIST: u32 = 0x8001_600C;
pub const IOCTL_HIDHIDE_GET_ACTIVE: u32 = 0x8001_6010;
pub const IOCTL_HIDHIDE_SET_ACTIVE: u32 = 0x8001_6014;

/// Initial 64 KB output buffer (`32,768` UTF-16 code units) avoiding the 0-byte probe crash on Win11 26200+.
const INITIAL_MULTI_SZ_BYTES: usize = 65_536;
const MAX_MULTI_SZ_BYTES: usize = 524_288;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HidHideError {
    DriverNotInstalled,
    OpenFailed(u32),
    IoctlFailed { code: u32, win32_err: u32 },
    DosDeviceLookupFailed { drive: String, win32_err: u32 },
    InvalidPath(String),
}

impl std::fmt::Display for HidHideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DriverNotInstalled => write!(f, "HidHide kernel driver (\\\\.\\HidHide) is not installed"),
            Self::OpenFailed(e) => write!(f, "Could not open \\\\.\\HidHide (Win32 error {e})"),
            Self::IoctlFailed { code, win32_err } => {
                write!(f, "HidHide IOCTL 0x{code:08X} failed (Win32 error {win32_err})")
            }
            Self::DosDeviceLookupFailed { drive, win32_err } => {
                write!(f, "QueryDosDeviceW failed for {drive} (Win32 error {win32_err})")
            }
            Self::InvalidPath(p) => write!(f, "Cannot convert path to NT device path: {p}"),
        }
    }
}

impl std::error::Error for HidHideError {}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedCloakState {
    pub added_instances: Vec<String>,
    pub was_active_before: bool,
}

/// Surgical HidHide kernel controller with crash-recovery persistence.
#[derive(Debug)]
pub struct HidHideController {
    state_file: PathBuf,
    owned_instances: BTreeSet<String>,
    was_active_before: Option<bool>,
    pub last_status: String,
}

impl Default for HidHideController {
    fn default() -> Self {
        Self::new(default_hidhide_state_path())
    }
}

impl HidHideController {
    pub fn new(state_file: PathBuf) -> Self {
        let mut ctrl = Self {
            state_file,
            owned_instances: BTreeSet::new(),
            was_active_before: None,
            last_status: "Checking HidHide...".to_string(),
        };
        ctrl.recover_leftover_cloaks();
        ctrl
    }

    /// True if `\\.\HidHide` responds on this Windows machine.
    pub fn is_installed(&self) -> bool {
        with_hidhide_handle(|h| get_active_flag(h)).is_ok()
    }

    /// Whitelists the currently running `.exe` (and optional extra `.exe` paths) before HID handles open.
    pub fn whitelist_current_executable(&mut self) -> Result<String, HidHideError> {
        let exe = std::env::current_exe()
            .map_err(|e| HidHideError::InvalidPath(format!("current_exe error: {e}")))?;
        let nt_path = win32_path_to_nt_device_path(&exe)?;
        with_hidhide_handle(|h| {
            let mut list = get_multi_sz_list(h, IOCTL_HIDHIDE_GET_WHITELIST)?;
            if !list.iter().any(|existing| existing.eq_ignore_ascii_case(&nt_path)) {
                list.push(nt_path.clone());
                set_multi_sz_list(h, IOCTL_HIDHIDE_SET_WHITELIST, &list)?;
            }
            Ok(())
        })?;
        Ok(nt_path)
    }

    /// Cloaks a physical controller's HID path from games while keeping AURAForge whitelisted.
    pub fn cloak_hid_path(&mut self, hid_device_path: &str) -> Result<String, HidHideError> {
        let instance_id = hid_path_to_instance_id(hid_device_path);
        if instance_id.is_empty() {
            return Err(HidHideError::InvalidPath(hid_device_path.to_string()));
        }

        let _ = self.whitelist_current_executable()?;

        let prior_active = with_hidhide_handle(|h| {
            let cur_active = get_active_flag(h)?;
            let mut blacklist = get_multi_sz_list(h, IOCTL_HIDHIDE_GET_BLACKLIST)?;
            if !blacklist
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&instance_id))
            {
                blacklist.push(instance_id.clone());
                set_multi_sz_list(h, IOCTL_HIDHIDE_SET_BLACKLIST, &blacklist)?;
            }
            if !cur_active {
                set_active_flag(h, true)?;
            }
            Ok(cur_active)
        })?;

        if self.was_active_before.is_none() {
            self.was_active_before = Some(prior_active);
        }
        self.owned_instances.insert(instance_id.clone());
        self.persist_state();
        self.last_status = format!("Cloaked ({instance_id})");
        Ok(instance_id)
    }

    /// FIX #20: Surgically uncloaks a single controller's HID path while leaving other active pads cloaked.
    pub fn uncloak_hid_path(&mut self, hid_device_path: &str) -> Result<(), HidHideError> {
        let instance_id = hid_path_to_instance_id(hid_device_path);
        if instance_id.is_empty() {
            return Ok(());
        }
        self.owned_instances
            .retain(|existing| !existing.eq_ignore_ascii_case(&instance_id));
        let all_owned_cleared = self.owned_instances.is_empty();
        let was_active = self.was_active_before.unwrap_or(false);

        let res = with_hidhide_handle(|h| {
            let current = get_multi_sz_list(h, IOCTL_HIDHIDE_GET_BLACKLIST)?;
            let remaining: Vec<String> = current
                .into_iter()
                .filter(|item| !item.eq_ignore_ascii_case(&instance_id))
                .collect();
            set_multi_sz_list(h, IOCTL_HIDHIDE_SET_BLACKLIST, &remaining)?;
            if all_owned_cleared && remaining.is_empty() && !was_active {
                set_active_flag(h, false)?;
            }
            Ok(())
        });

        if res.is_ok() {
            if all_owned_cleared {
                self.was_active_before = None;
                self.clear_state_file();
                self.last_status = "Uncloaked AURAForge devices".to_string();
            } else {
                self.persist_state();
                self.last_status = format!("Uncloaked ({instance_id})");
            }
        }
        res
    }

    /// Removes ONLY the instance IDs cloaked by AURAForge, leaving other user rules intact (Watch-List W7 fix).
    pub fn uncloak_owned(&mut self) -> Result<(), HidHideError> {
        if self.owned_instances.is_empty() {
            self.clear_state_file();
            return Ok(());
        }

        let to_remove = self.owned_instances.clone();
        let was_active = self.was_active_before.unwrap_or(false);

        let res = with_hidhide_handle(|h| {
            let current = get_multi_sz_list(h, IOCTL_HIDHIDE_GET_BLACKLIST)?;
            let remaining: Vec<String> = current
                .into_iter()
                .filter(|item| !to_remove.iter().any(|rem| rem.eq_ignore_ascii_case(item)))
                .collect();
            set_multi_sz_list(h, IOCTL_HIDHIDE_SET_BLACKLIST, &remaining)?;

            // Only turn global cloaking off if no other hidden devices remain AND it was off before AURAForge.
            if remaining.is_empty() && !was_active {
                set_active_flag(h, false)?;
            }
            Ok(())
        });

        if res.is_ok() {
            self.owned_instances.clear();
            self.was_active_before = None;
            self.clear_state_file();
            self.last_status = "Uncloaked AURAForge devices".to_string();
        }
        res
    }

    fn recover_leftover_cloaks(&mut self) {
        let Ok(raw) = fs::read_to_string(&self.state_file) else {
            self.last_status = if self.is_installed() {
                "HidHide Ready (Direct IOCTL)".to_string()
            } else {
                "HidHide Not Installed (Optional)".to_string()
            };
            return;
        };

        if let Ok(saved) = serde_json::from_str::<PersistedCloakState>(&raw) {
            if !saved.added_instances.is_empty() {
                self.owned_instances = saved.added_instances.into_iter().collect();
                self.was_active_before = Some(saved.was_active_before);
                if self.uncloak_owned().is_ok() {
                    self.last_status =
                        "Restored controller visibility from previous session".to_string();
                    return;
                }
            }
        }
        self.clear_state_file();
        self.last_status = if self.is_installed() {
            "HidHide Ready (Direct IOCTL)".to_string()
        } else {
            "HidHide Not Installed (Optional)".to_string()
        };
    }

    fn persist_state(&self) {
        if self.owned_instances.is_empty() {
            self.clear_state_file();
            return;
        }
        if let Some(parent) = self.state_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let payload = PersistedCloakState {
            added_instances: self.owned_instances.iter().cloned().collect(),
            was_active_before: self.was_active_before.unwrap_or(false),
        };
        if let Ok(txt) = serde_json::to_string_pretty(&payload) {
            let _ = fs::write(&self.state_file, txt);
        }
    }

    fn clear_state_file(&self) {
        if self.state_file.exists() {
            let _ = fs::remove_file(&self.state_file);
        }
    }
}

impl Drop for HidHideController {
    fn drop(&mut self) {
        let _ = self.uncloak_owned();
    }
}

pub fn default_hidhide_state_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata)
            .join("AURAForge")
            .join("hidhide_state.json")
    } else {
        PathBuf::from("hidhide_state.json")
    }
}

fn is_invalid_handle(h: HANDLE) -> bool {
    let zero: HANDLE = unsafe { zeroed() };
    h == zero || h == INVALID_HANDLE_VALUE
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn with_hidhide_handle<T, F>(op: F) -> Result<T, HidHideError>
where
    F: FnOnce(HANDLE) -> Result<T, HidHideError>,
{
    let path_w = to_wide_null(r"\\.\HidHide");
    let zero_handle: HANDLE = unsafe { zeroed() };
    let h = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            GENERIC_READ_ACCESS,
            FILE_SHARE_ALL,
            null(),
            OPEN_EXISTING_DISP,
            FILE_ATTRIBUTE_NORMAL_VAL,
            zero_handle,
        )
    };
    if is_invalid_handle(h) {
        let err = unsafe { GetLastError() };
        return if err == 2 || err == 3 {
            Err(HidHideError::DriverNotInstalled)
        } else {
            Err(HidHideError::OpenFailed(err))
        };
    }

    let result = op(h);
    unsafe {
        CloseHandle(h);
    }
    result
}

/// Converts a Windows filesystem path (`C:\Dir\App.exe` or `\\?\C:\Dir\App.exe`) into an NT volume path.
pub fn win32_path_to_nt_device_path(path: &Path) -> Result<String, HidHideError> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);

    if stripped.starts_with(r"\Device\") {
        return Ok(stripped.to_string());
    }

    let bytes = stripped.as_bytes();
    if bytes.len() < 3 || bytes[1] != b':' || (bytes[2] != b'\\' && bytes[2] != b'/') {
        return Err(HidHideError::InvalidPath(stripped.to_string()));
    }

    let drive = &stripped[..2]; // e.g. "C:"
    let rest = &stripped[2..]; // e.g. "\Apps\AURAForge\..."
    let drive_w = to_wide_null(drive);
    let mut target_buf = vec![0u16; 1024];
    let chars = unsafe {
        QueryDosDeviceW(
            drive_w.as_ptr(),
            target_buf.as_mut_ptr(),
            target_buf.len() as u32,
        )
    };
    if chars == 0 {
        let err = unsafe { GetLastError() };
        return Err(HidHideError::DosDeviceLookupFailed {
            drive: drive.to_string(),
            win32_err: err,
        });
    }

    let first_nul = target_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(chars as usize);
    let device_prefix = String::from_utf16_lossy(&target_buf[..first_nul]);
    Ok(format!("{device_prefix}{}", rest.replace('/', r"\")))
}

/// Encodes a slice of strings into a Win32 UTF-16 double-null-terminated `REG_MULTI_SZ` byte buffer.
pub fn encode_utf16_multi_sz(items: &[String]) -> Vec<u8> {
    let mut u16_buf: Vec<u16> = Vec::new();
    for s in items {
        let clean = s.trim_matches('\0').trim();
        if clean.is_empty() {
            continue;
        }
        u16_buf.extend(clean.encode_utf16());
        u16_buf.push(0);
    }
    // Trailing list terminator (even an empty list is encoded as a single trailing `\0` -> 2 bytes,
    // or double `\0\0` when non-empty). HidHide expects a final `0x0000` wchar terminator.
    u16_buf.push(0);

    let mut bytes = Vec::with_capacity(u16_buf.len() * 2);
    for w in u16_buf {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
}

/// Decodes a Win32 UTF-16 double-null-terminated `REG_MULTI_SZ` byte slice into `Vec<String>`.
pub fn decode_utf16_multi_sz(raw_bytes: &[u8]) -> Vec<String> {
    let word_count = raw_bytes.len() / 2;
    let mut words = Vec::with_capacity(word_count);
    for i in 0..word_count {
        words.push(u16::from_le_bytes([raw_bytes[i * 2], raw_bytes[i * 2 + 1]]));
    }

    let mut out = Vec::new();
    let mut cur: Vec<u16> = Vec::new();
    for w in words {
        if w == 0 {
            if cur.is_empty() {
                break;
            }
            let s = String::from_utf16_lossy(&cur).trim().to_string();
            if !s.is_empty() {
                out.push(s);
            }
            cur.clear();
        } else {
            cur.push(w);
        }
    }
    if !cur.is_empty() {
        let s = String::from_utf16_lossy(&cur).trim().to_string();
        if !s.is_empty() {
            out.push(s);
        }
    }
    out
}

fn get_multi_sz_list(handle: HANDLE, ioctl_code: u32) -> Result<Vec<String>, HidHideError> {
    // FIX #3 (Trap 4): Pre-allocate 64 KB output buffer instead of 0-byte size probe so Windows 11
    // builds 26200+ / 26300 never fail with ERROR_INVALID_PARAMETER.
    let mut cap = INITIAL_MULTI_SZ_BYTES;
    loop {
        let mut buf = vec![0u8; cap];
        let mut returned: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                handle,
                ioctl_code,
                null(),
                0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut returned,
                null_mut(),
            )
        };
        if ok != 0 {
            let valid_len = (returned as usize).min(buf.len());
            return Ok(decode_utf16_multi_sz(&buf[..valid_len]));
        }

        let err = unsafe { GetLastError() };
        if (err == ERROR_MORE_DATA_CODE || err == ERROR_INSUFFICIENT_BUFFER_CODE)
            && cap < MAX_MULTI_SZ_BYTES
        {
            cap *= 2;
            continue;
        }
        return Err(HidHideError::IoctlFailed {
            code: ioctl_code,
            win32_err: err,
        });
    }
}

fn set_multi_sz_list(handle: HANDLE, ioctl_code: u32, items: &[String]) -> Result<(), HidHideError> {
    let encoded = encode_utf16_multi_sz(items);
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            ioctl_code,
            encoded.as_ptr() as *const c_void,
            encoded.len() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(HidHideError::IoctlFailed {
            code: ioctl_code,
            win32_err: err,
        });
    }
    Ok(())
}

fn get_active_flag(handle: HANDLE) -> Result<bool, HidHideError> {
    let mut flag: u8 = 0;
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_HIDHIDE_GET_ACTIVE,
            null(),
            0,
            (&mut flag as *mut u8) as *mut c_void,
            1,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(HidHideError::IoctlFailed {
            code: IOCTL_HIDHIDE_GET_ACTIVE,
            win32_err: err,
        });
    }
    Ok(flag != 0)
}

fn set_active_flag(handle: HANDLE, active: bool) -> Result<(), HidHideError> {
    let flag: u8 = u8::from(active);
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_HIDHIDE_SET_ACTIVE,
            (&flag as *const u8) as *const c_void,
            1,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(HidHideError::IoctlFailed {
            code: IOCTL_HIDHIDE_SET_ACTIVE,
            win32_err: err,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_multi_sz_roundtrip_and_dos_device_path() {
        let sample = vec![
            r"\Device\HarddiskVolume3\Apps\auraforge-app.exe".to_string(),
            r"HID\VID_054C&PID_0CE6&MI_03\7&2B3C4D5E&0&0000".to_string(),
        ];
        let bytes = encode_utf16_multi_sz(&sample);
        let decoded = decode_utf16_multi_sz(&bytes);
        assert_eq!(decoded, sample);

        assert!(decode_utf16_multi_sz(&encode_utf16_multi_sz(&[])).is_empty());

        let cur_exe = std::env::current_exe().expect("current_exe");
        let nt_path = win32_path_to_nt_device_path(&cur_exe).expect("QueryDosDeviceW conversion");
        assert!(
            nt_path.starts_with(r"\Device\"),
            "Expected \\Device\\... prefix, got {nt_path}"
        );
    }
}