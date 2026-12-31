//! Zero-DLL Windows 11 CoreAudio / WASAPI Engine (`auraforge-audio::win_audio`):
//! - **USB Audio Topology Doctor**: inspects DualSense USB Speaker (`4ch 48kHz` Quadraphonic VCM vs
//!   collapsed `2ch Stereo`), detects if Windows hijacked Default PC Audio onto the controller when
//!   plugged in, and offers a **1-Click Fix** (unmutes DualSense to 100% + restores normal PC speakers
//!   via `IPolicyConfig::SetDefaultEndpoint`).
//! - **`B16` Windows Default Microphone Mute**: reads & toggles system mic mute via `IAudioEndpointVolume`.
//! - **Windows 11 Per-Process Game Audio Loopback** (`mmdevapi.dll!ActivateAudioInterfaceAsync` with
//!   `IAgileObject` + `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`) so Discord / browser audio never vibrates
//!   the pad, with automatic System Loopback fallback, feeding DualSense USB Channels `3–4` (VCM)
//!   and lock-free Bluetooth `0x31` haptic motors!

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::dsp::{
    measure_mic_pcm_f32, AudioHapticsConfig, HapticAudioProcessor, MicLevelReading,
    SpeakerTestToneGenerator,
};

// ---------------- MINIMAL ZERO-CRATE WIN32 COM / COREAUDIO FFI ----------------

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid {
    d1: 0x0000_0000,
    d2: 0x0000,
    d3: 0x0000,
    d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IAGILE_OBJECT: Guid = Guid {
    d1: 0x94EA_2B94,
    d2: 0xE9CC,
    d3: 0x49E0,
    d4: [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
};
const CLSID_MMDEVICE_ENUMERATOR: Guid = Guid {
    d1: 0xBCDE_0395,
    d2: 0xE52F,
    d3: 0x467C,
    d4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMMDEVICE_ENUMERATOR: Guid = Guid {
    d1: 0xA956_64D2,
    d2: 0x9614,
    d3: 0x4F35,
    d4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_IAUDIO_CLIENT: Guid = Guid {
    d1: 0x1CB9_AD4C,
    d2: 0xDBFA,
    d3: 0x4C32,
    d4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};
const IID_IAUDIO_RENDER_CLIENT: Guid = Guid {
    d1: 0xF294_ACFC,
    d2: 0x3146,
    d3: 0x4483,
    d4: [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
};
const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid {
    d1: 0xC8AD_BD64,
    d2: 0xE71E,
    d3: 0x48A0,
    d4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};
const IID_IAUDIO_ENDPOINT_VOLUME: Guid = Guid {
    d1: 0x5CDF_2C82,
    d2: 0x841E,
    d3: 0x4546,
    d4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
};
const CLSID_POLICY_CONFIG_CLIENT: Guid = Guid {
    d1: 0x870A_F99C,
    d2: 0x171D,
    d3: 0x4F9E,
    d4: [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9],
};
const IID_IPOLICY_CONFIG: Guid = Guid {
    d1: 0xF867_9F50,
    d2: 0x850A,
    d3: 0x41CF,
    d4: [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8],
};
const IID_IPOLICY_CONFIG_VISTA: Guid = Guid {
    d1: 0x568B_9108,
    d2: 0x44BF,
    d3: 0x40B4,
    d4: [0x90, 0x06, 0x86, 0xAF, 0xE5, 0xB5, 0xA6, 0x20],
};
const IID_ACTIVATE_COMPLETION_HANDLER: Guid = Guid {
    d1: 0x41D9_49AB,
    d2: 0x9862,
    d3: 0x444A,
    d4: [0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB],
};
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: Guid = Guid {
    d1: 0x0000_0003,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

#[repr(C)]
struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}

const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: Guid {
        d1: 0xA45C_254E,
        d2: 0xDF1C,
        d3: 0x4EFD,
        d4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

#[repr(C)]
struct PropVariant {
    vt: u16,
    w_reserved1: u16,
    w_reserved2: u16,
    w_reserved3: u16,
    data0: usize,
    data1: usize,
}

#[repr(C)]
struct ComObj<V> {
    lp_vtbl: *const V,
}

#[repr(C)]
struct IUnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ImmDeviceEnumeratorVtbl {
    base: IUnknownVtbl,
    enum_audio_endpoints: unsafe extern "system" fn(
        *mut ComObj<ImmDeviceEnumeratorVtbl>,
        u32,
        u32,
        *mut *mut ComObj<ImmDeviceCollectionVtbl>,
    ) -> i32,
    get_default_audio_endpoint: unsafe extern "system" fn(
        *mut ComObj<ImmDeviceEnumeratorVtbl>,
        u32,
        u32,
        *mut *mut ComObj<ImmDeviceVtbl>,
    ) -> i32,
    _get_device: usize,
    _register_notify: usize,
    _unregister_notify: usize,
}

#[repr(C)]
struct ImmDeviceCollectionVtbl {
    base: IUnknownVtbl,
    get_count: unsafe extern "system" fn(*mut ComObj<ImmDeviceCollectionVtbl>, *mut u32) -> i32,
    item: unsafe extern "system" fn(
        *mut ComObj<ImmDeviceCollectionVtbl>,
        u32,
        *mut *mut ComObj<ImmDeviceVtbl>,
    ) -> i32,
}

#[repr(C)]
struct ImmDeviceVtbl {
    base: IUnknownVtbl,
    activate: unsafe extern "system" fn(
        *mut ComObj<ImmDeviceVtbl>,
        *const Guid,
        u32,
        *const c_void,
        *mut *mut c_void,
    ) -> i32,
    open_property_store: unsafe extern "system" fn(
        *mut ComObj<ImmDeviceVtbl>,
        u32,
        *mut *mut ComObj<IPropertyStoreVtbl>,
    ) -> i32,
    get_id: unsafe extern "system" fn(*mut ComObj<ImmDeviceVtbl>, *mut *mut u16) -> i32,
    _get_state: usize,
}

#[repr(C)]
struct IPropertyStoreVtbl {
    base: IUnknownVtbl,
    _get_count: usize,
    _get_at: usize,
    get_value: unsafe extern "system" fn(
        *mut ComObj<IPropertyStoreVtbl>,
        *const PropertyKey,
        *mut PropVariant,
    ) -> i32,
    _set_value: usize,
    _commit: usize,
}

#[repr(C)]
struct IAudioEndpointVolumeVtbl {
    base: IUnknownVtbl,
    _reg_notify: usize,
    _unreg_notify: usize,
    _get_channel_count: usize,
    _set_master_db: usize,
    set_master_scalar: unsafe extern "system" fn(
        *mut ComObj<IAudioEndpointVolumeVtbl>,
        f32,
        *const Guid,
    ) -> i32,
    _get_master_db: usize,
    get_master_scalar:
        unsafe extern "system" fn(*mut ComObj<IAudioEndpointVolumeVtbl>, *mut f32) -> i32,
    _set_ch_db: usize,
    _set_ch_scalar: usize,
    _get_ch_db: usize,
    _get_ch_scalar: usize,
    set_mute:
        unsafe extern "system" fn(*mut ComObj<IAudioEndpointVolumeVtbl>, i32, *const Guid) -> i32,
    get_mute: unsafe extern "system" fn(*mut ComObj<IAudioEndpointVolumeVtbl>, *mut i32) -> i32,
}

#[repr(C)]
struct IAudioClientVtbl {
    base: IUnknownVtbl,
    initialize: unsafe extern "system" fn(
        *mut ComObj<IAudioClientVtbl>,
        u32,
        u32,
        i64,
        i64,
        *const u8,
        *const Guid,
    ) -> i32,
    get_buffer_size: unsafe extern "system" fn(*mut ComObj<IAudioClientVtbl>, *mut u32) -> i32,
    _get_stream_latency: usize,
    get_current_padding: unsafe extern "system" fn(*mut ComObj<IAudioClientVtbl>, *mut u32) -> i32,
    _is_format_supported: usize,
    get_mix_format:
        unsafe extern "system" fn(*mut ComObj<IAudioClientVtbl>, *mut *mut u8) -> i32,
    _get_device_period: usize,
    start: unsafe extern "system" fn(*mut ComObj<IAudioClientVtbl>) -> i32,
    stop: unsafe extern "system" fn(*mut ComObj<IAudioClientVtbl>) -> i32,
    _reset: usize,
    _set_event_handle: usize,
    get_service: unsafe extern "system" fn(
        *mut ComObj<IAudioClientVtbl>,
        *const Guid,
        *mut *mut c_void,
    ) -> i32,
}

#[repr(C)]
struct IAudioRenderClientVtbl {
    base: IUnknownVtbl,
    get_buffer:
        unsafe extern "system" fn(*mut ComObj<IAudioRenderClientVtbl>, u32, *mut *mut u8) -> i32,
    release_buffer:
        unsafe extern "system" fn(*mut ComObj<IAudioRenderClientVtbl>, u32, u32) -> i32,
}

#[repr(C)]
struct IAudioCaptureClientVtbl {
    base: IUnknownVtbl,
    get_buffer: unsafe extern "system" fn(
        *mut ComObj<IAudioCaptureClientVtbl>,
        *mut *mut u8,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32,
    release_buffer: unsafe extern "system" fn(*mut ComObj<IAudioCaptureClientVtbl>, u32) -> i32,
    get_next_packet_size:
        unsafe extern "system" fn(*mut ComObj<IAudioCaptureClientVtbl>, *mut u32) -> i32,
}

#[repr(C)]
struct IPolicyConfigVtbl {
    base: IUnknownVtbl,
    _s3: usize,
    _s4: usize,
    _s5: usize,
    _s6: usize,
    _s7: usize,
    _s8: usize,
    _s9: usize,
    _s10: usize,
    _s11: usize,
    _s12: usize,
    set_default_endpoint:
        unsafe extern "system" fn(*mut ComObj<IPolicyConfigVtbl>, *const u16, u32) -> i32,
    _s14: usize,
}

#[repr(C)]
struct IActivateAsyncOpVtbl {
    base: IUnknownVtbl,
    get_activate_result: unsafe extern "system" fn(
        *mut ComObj<IActivateAsyncOpVtbl>,
        *mut i32,
        *mut *mut c_void,
    ) -> i32,
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *const c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(pv: *const c_void);
    fn PropVariantClear(pvar: *mut PropVariant) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
    fn CreateEventW(
        lp_event_attributes: *const c_void,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn SetEvent(h_event: *mut c_void) -> i32;
    fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
}

const COINIT_MULTITHREADED: u32 = 0x0;
const RPC_E_CHANGED_MODE_HR: i32 = 0x8001_0106u32 as i32;
const E_NOINTERFACE_HR: i32 = 0x8000_4002u32 as i32;
const CLSCTX_ALL_VAL: u32 = 23;
const STGM_READ_VAL: u32 = 0;
const DEVICE_STATE_ACTIVE_VAL: u32 = 0x0000_0001;
const EDATAFLOW_RENDER: u32 = 0;
const EDATAFLOW_CAPTURE: u32 = 1;
const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x0000_0002;
const VT_LPWSTR_VAL: u16 = 31;
const VT_BLOB_VAL: u16 = 65;

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED) };
        if hr == 0 || hr == 1 {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE_HR {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(format!("CoInitializeEx failed (0x{:08X})", hr as u32))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct ComRef<V>(*mut ComObj<V>);

impl<V> ComRef<V> {
    fn from_raw(ptr: *mut ComObj<V>) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn as_ptr(&self) -> *mut ComObj<V> {
        self.0
    }
}

impl<V> Drop for ComRef<V> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let unk_vtbl = (*self.0).lp_vtbl as *const IUnknownVtbl;
                ((*unk_vtbl).release)(self.0 as *mut c_void);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ParsedWaveFormat {
    channels: u16,
    sample_rate_hz: u32,
    bits_per_sample: u16,
    block_align: u16,
    is_float: bool,
}

unsafe fn parse_wave_format_ptr(ptr: *const u8) -> ParsedWaveFormat {
    let tag = u16::from_le_bytes([*ptr, *ptr.add(1)]);
    let channels = u16::from_le_bytes([*ptr.add(2), *ptr.add(3)]);
    let sample_rate_hz =
        u32::from_le_bytes([*ptr.add(4), *ptr.add(5), *ptr.add(6), *ptr.add(7)]);
    let block_align = u16::from_le_bytes([*ptr.add(12), *ptr.add(13)]);
    let bits_per_sample = u16::from_le_bytes([*ptr.add(14), *ptr.add(15)]);
    let cb_size = u16::from_le_bytes([*ptr.add(16), *ptr.add(17)]);

    let mut is_float = tag == 3;
    if tag == 0xFFFE && cb_size >= 22 {
        let mut sub: Guid = zeroed();
        std::ptr::copy_nonoverlapping(ptr.add(24), (&mut sub as *mut Guid) as *mut u8, 16);
        if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            is_float = true;
        }
    }

    ParsedWaveFormat {
        channels,
        sample_rate_hz,
        bits_per_sample,
        block_align,
        is_float,
    }
}

fn build_pcm_float_stereo_48k_waveformat() -> [u8; 18] {
    let mut b = [0u8; 18];
    b[0..2].copy_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    b[2..4].copy_from_slice(&2u16.to_le_bytes()); // 2 channels
    b[4..8].copy_from_slice(&48_000u32.to_le_bytes());
    b[8..12].copy_from_slice(&(48_000u32 * 8).to_le_bytes());
    b[12..14].copy_from_slice(&8u16.to_le_bytes()); // block_align = 8
    b[14..16].copy_from_slice(&32u16.to_le_bytes()); // 32-bit float
    b[16..18].copy_from_slice(&0u16.to_le_bytes());
    b
}

unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_dualsense_audio_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("dualsense") || low.contains("wireless controller")
}

// ---------------- USB AUDIO TOPOLOGY DOCTOR & B16 WINDOWS MIC MUTE ----------------

/// Diagnostic snapshot produced by AURAForge's USB Audio Topology Doctor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbAudioDoctorReport {
    pub dualsense_usb_audio_present: bool,
    pub dualsense_endpoint_id: Option<String>,
    pub dualsense_friendly_name: Option<String>,
    pub channels: u16,
    pub sample_rate_hz: u32,
    pub is_muted: bool,
    pub volume_pct: u8,
    pub quad_vcm_ready: bool,
    pub hijacked_default_pc_audio: bool,
    pub fallback_pc_speaker_id: Option<String>,
    pub fallback_pc_speaker_name: Option<String>,
    pub actionable_summary: String,
}

fn create_enumerator() -> Result<ComRef<ImmDeviceEnumeratorVtbl>, String> {
    let mut raw: *mut c_void = null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL_VAL,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut raw,
        )
    };
    if hr < 0 || raw.is_null() {
        return Err(format!("MMDeviceEnumerator failed (0x{:08X})", hr as u32));
    }
    ComRef::from_raw(raw as *mut ComObj<ImmDeviceEnumeratorVtbl>)
        .ok_or_else(|| "Null MMDeviceEnumerator".to_string())
}

fn read_device_id_and_name(dev: &ComRef<ImmDeviceVtbl>) -> (String, String) {
    let mut id_str = String::new();
    let mut raw_id: *mut u16 = null_mut();
    unsafe {
        if ((*(*dev.as_ptr()).lp_vtbl).get_id)(dev.as_ptr(), &mut raw_id) >= 0 && !raw_id.is_null()
        {
            id_str = wide_ptr_to_string(raw_id);
            CoTaskMemFree(raw_id as *const c_void);
        }
    }

    let mut friendly = String::new();
    let mut raw_store: *mut ComObj<IPropertyStoreVtbl> = null_mut();
    unsafe {
        if ((*(*dev.as_ptr()).lp_vtbl).open_property_store)(
            dev.as_ptr(),
            STGM_READ_VAL,
            &mut raw_store,
        ) >= 0
        {
            if let Some(store) = ComRef::from_raw(raw_store) {
                let mut pv: PropVariant = zeroed();
                if ((*(*store.as_ptr()).lp_vtbl).get_value)(
                    store.as_ptr(),
                    &PKEY_DEVICE_FRIENDLY_NAME,
                    &mut pv,
                ) >= 0
                {
                    if pv.vt == VT_LPWSTR_VAL && pv.data0 != 0 {
                        friendly = wide_ptr_to_string(pv.data0 as *const u16);
                    }
                    let _ = PropVariantClear(&mut pv);
                }
            }
        }
    }
    (id_str, friendly)
}

/// Inspects active Windows Render endpoints to diagnose DualSense USB 4-channel VCM HD Haptics & speaker hijack.
pub fn inspect_usb_audio_topology() -> Result<UsbAudioDoctorReport, String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;

    let mut default_render_id = String::new();
    let mut raw_def: *mut ComObj<ImmDeviceVtbl> = null_mut();
    unsafe {
        if ((*(*enumerator.as_ptr()).lp_vtbl).get_default_audio_endpoint)(
            enumerator.as_ptr(),
            EDATAFLOW_RENDER,
            0, // eConsole
            &mut raw_def,
        ) >= 0
        {
            if let Some(def_dev) = ComRef::from_raw(raw_def) {
                default_render_id = read_device_id_and_name(&def_dev).0;
            }
        }
    }

    let mut raw_coll: *mut ComObj<ImmDeviceCollectionVtbl> = null_mut();
    let hr = unsafe {
        ((*(*enumerator.as_ptr()).lp_vtbl).enum_audio_endpoints)(
            enumerator.as_ptr(),
            EDATAFLOW_RENDER,
            DEVICE_STATE_ACTIVE_VAL,
            &mut raw_coll,
        )
    };
    if hr < 0 {
        return Err(format!("EnumAudioEndpoints failed (0x{:08X})", hr as u32));
    }
    let Some(coll) = ComRef::from_raw(raw_coll) else {
        return Err("Empty endpoint collection".to_string());
    };

    let mut count: u32 = 0;
    unsafe {
        let _ = ((*(*coll.as_ptr()).lp_vtbl).get_count)(coll.as_ptr(), &mut count);
    }

    let mut ds_dev: Option<(ComRef<ImmDeviceVtbl>, String, String)> = None;
    let mut fallback_pc: Option<(String, String)> = None;

    for idx in 0..count {
        let mut raw_item: *mut ComObj<ImmDeviceVtbl> = null_mut();
        if unsafe { ((*(*coll.as_ptr()).lp_vtbl).item)(coll.as_ptr(), idx, &mut raw_item) } < 0 {
            continue;
        }
        let Some(dev) = ComRef::from_raw(raw_item) else {
            continue;
        };
        let (dev_id, friendly) = read_device_id_and_name(&dev);
        if is_dualsense_audio_name(&friendly) {
            if ds_dev.is_none() {
                ds_dev = Some((dev, dev_id, friendly));
            }
        } else if fallback_pc.is_none() {
            fallback_pc = Some((dev_id, friendly));
        }
    }

    let Some((ds, ds_id, ds_name)) = ds_dev else {
        return Ok(UsbAudioDoctorReport {
            dualsense_usb_audio_present: false,
            dualsense_endpoint_id: None,
            dualsense_friendly_name: None,
            channels: 0,
            sample_rate_hz: 0,
            is_muted: false,
            volume_pct: 0,
            quad_vcm_ready: false,
            hijacked_default_pc_audio: false,
            fallback_pc_speaker_id: fallback_pc.as_ref().map(|x| x.0.clone()),
            fallback_pc_speaker_name: fallback_pc.as_ref().map(|x| x.1.clone()),
            actionable_summary: "No DualSense USB Audio endpoint detected (Wireless Bluetooth mode uses 0x31 Biquad Envelope Haptics automatically).".to_string(),
        });
    };

    // Inspect MixFormat (`IAudioClient::GetMixFormat`) & Volume/Mute (`IAudioEndpointVolume`)
    let mut channels = 0u16;
    let mut sample_rate_hz = 0u32;
    let mut raw_ac: *mut c_void = null_mut();
    unsafe {
        if ((*(*ds.as_ptr()).lp_vtbl).activate)(
            ds.as_ptr(),
            &IID_IAUDIO_CLIENT,
            CLSCTX_ALL_VAL,
            null(),
            &mut raw_ac,
        ) >= 0
        {
            if let Some(ac) = ComRef::from_raw(raw_ac as *mut ComObj<IAudioClientVtbl>) {
                let mut fmt_ptr: *mut u8 = null_mut();
                if ((*(*ac.as_ptr()).lp_vtbl).get_mix_format)(ac.as_ptr(), &mut fmt_ptr) >= 0
                    && !fmt_ptr.is_null()
                {
                    let parsed = parse_wave_format_ptr(fmt_ptr);
                    channels = parsed.channels;
                    sample_rate_hz = parsed.sample_rate_hz;
                    CoTaskMemFree(fmt_ptr as *const c_void);
                }
            }
        }
    }

    let mut is_muted = false;
    let mut volume_pct = 100u8;
    let mut raw_epv: *mut c_void = null_mut();
    unsafe {
        if ((*(*ds.as_ptr()).lp_vtbl).activate)(
            ds.as_ptr(),
            &IID_IAUDIO_ENDPOINT_VOLUME,
            CLSCTX_ALL_VAL,
            null(),
            &mut raw_epv,
        ) >= 0
        {
            if let Some(epv) = ComRef::from_raw(raw_epv as *mut ComObj<IAudioEndpointVolumeVtbl>) {
                let mut m: i32 = 0;
                if ((*(*epv.as_ptr()).lp_vtbl).get_mute)(epv.as_ptr(), &mut m) >= 0 {
                    is_muted = m != 0;
                }
                let mut sc: f32 = 1.0;
                if ((*(*epv.as_ptr()).lp_vtbl).get_master_scalar)(epv.as_ptr(), &mut sc) >= 0 {
                    volume_pct = (sc.clamp(0.0, 1.0) * 100.0).round() as u8;
                }
            }
        }
    }

    let hijacked = !default_render_id.is_empty()
        && default_render_id.eq_ignore_ascii_case(&ds_id)
        && fallback_pc.is_some();
    let quad_vcm_ready = channels >= 4 && !is_muted && volume_pct >= 50;

    let actionable_summary = if channels < 4 {
        format!(
            "DualSense USB Audio is configured as {channels}-Channel Stereo ({sample_rate_hz} Hz) — Channels 3-4 VCM HD Haptics are disabled by Windows. Open Windows Sound -> More sound settings -> Configure Wireless Controller -> select Quadraphonic."
        )
    } else if hijacked {
        format!(
            "Windows switched Default PC Audio to '{ds_name}'. Click '1-Click Audio Doctor Fix' to restore '{}' while keeping 4-channel VCM HD Haptics active.",
            fallback_pc
                .as_ref()
                .map(|x| x.1.as_str())
                .unwrap_or("PC Speakers")
        )
    } else if is_muted || volume_pct < 50 {
        format!(
            "DualSense 4-Channel VCM endpoint is {} ({volume_pct}% volume). Click '1-Click Audio Doctor Fix' to unmute VCM actuators to 100%.",
            if is_muted { "MUTED" } else { "attenuated" }
        )
    } else {
        format!("4-Channel 48 kHz Quadraphonic VCM HD Haptics Ready ('{ds_name}' @ {volume_pct}%).")
    };

    Ok(UsbAudioDoctorReport {
        dualsense_usb_audio_present: true,
        dualsense_endpoint_id: Some(ds_id),
        dualsense_friendly_name: Some(ds_name),
        channels,
        sample_rate_hz,
        is_muted,
        volume_pct,
        quad_vcm_ready,
        hijacked_default_pc_audio: hijacked,
        fallback_pc_speaker_id: fallback_pc.as_ref().map(|x| x.0.clone()),
        fallback_pc_speaker_name: fallback_pc.as_ref().map(|x| x.1.clone()),
        actionable_summary,
    })
}

/// 1-Click Audio Doctor Fix: unmutes DualSense USB endpoint to 100% and restores primary PC speakers/headset.
pub fn apply_one_click_audio_doctor_fix() -> Result<String, String> {
    let report = inspect_usb_audio_topology()?;
    if !report.dualsense_usb_audio_present {
        return Ok("No DualSense USB Audio endpoint connected to fix.".to_string());
    }

    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;
    let mut actions: Vec<String> = Vec::new();

    // 1. Unmute DualSense endpoint & set volume to 100% so VCM Channels 3-4 have full headroom
    let mut raw_coll: *mut ComObj<ImmDeviceCollectionVtbl> = null_mut();
    unsafe {
        if ((*(*enumerator.as_ptr()).lp_vtbl).enum_audio_endpoints)(
            enumerator.as_ptr(),
            EDATAFLOW_RENDER,
            DEVICE_STATE_ACTIVE_VAL,
            &mut raw_coll,
        ) >= 0
        {
            if let Some(coll) = ComRef::from_raw(raw_coll) {
                let mut count = 0u32;
                let _ = ((*(*coll.as_ptr()).lp_vtbl).get_count)(coll.as_ptr(), &mut count);
                for idx in 0..count {
                    let mut raw_item: *mut ComObj<ImmDeviceVtbl> = null_mut();
                    if ((*(*coll.as_ptr()).lp_vtbl).item)(coll.as_ptr(), idx, &mut raw_item) >= 0 {
                        if let Some(dev) = ComRef::from_raw(raw_item) {
                            let (id, _) = read_device_id_and_name(&dev);
                            if Some(id.as_str()) == report.dualsense_endpoint_id.as_deref() {
                                let mut raw_epv: *mut c_void = null_mut();
                                if ((*(*dev.as_ptr()).lp_vtbl).activate)(
                                    dev.as_ptr(),
                                    &IID_IAUDIO_ENDPOINT_VOLUME,
                                    CLSCTX_ALL_VAL,
                                    null(),
                                    &mut raw_epv,
                                ) >= 0
                                {
                                    if let Some(epv) = ComRef::from_raw(
                                        raw_epv as *mut ComObj<IAudioEndpointVolumeVtbl>,
                                    ) {
                                        let _ = ((*(*epv.as_ptr()).lp_vtbl).set_mute)(
                                            epv.as_ptr(),
                                            0,
                                            null(),
                                        );
                                        let _ = ((*(*epv.as_ptr()).lp_vtbl).set_master_scalar)(
                                            epv.as_ptr(),
                                            1.0,
                                            null(),
                                        );
                                        actions.push("Unmuted DualSense VCM endpoint to 100%".to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // FIX #51: Check IPolicyConfig HRESULTs, try IPolicyConfigVista fallback, and warn honestly if still 2-ch Stereo.
    if report.hijacked_default_pc_audio {
        if let Some(pc_id) = &report.fallback_pc_speaker_id {
            let mut raw_pc: *mut c_void = null_mut();
            let mut hr = unsafe {
                CoCreateInstance(
                    &CLSID_POLICY_CONFIG_CLIENT,
                    null_mut(),
                    CLSCTX_ALL_VAL,
                    &IID_IPOLICY_CONFIG,
                    &mut raw_pc,
                )
            };
            if hr < 0 || raw_pc.is_null() {
                raw_pc = null_mut();
                hr = unsafe {
                    CoCreateInstance(
                        &CLSID_POLICY_CONFIG_CLIENT,
                        null_mut(),
                        CLSCTX_ALL_VAL,
                        &IID_IPOLICY_CONFIG_VISTA,
                        &mut raw_pc,
                    )
                };
            }
            if hr >= 0 {
                if let Some(policy) = ComRef::from_raw(raw_pc as *mut ComObj<IPolicyConfigVtbl>) {
                    let wide_id = to_wide_z(pc_id);
                    let mut all_roles_ok = true;
                    for role in 0..=2u32 {
                        let set_hr = unsafe {
                            ((*(*policy.as_ptr()).lp_vtbl).set_default_endpoint)(
                                policy.as_ptr(),
                                wide_id.as_ptr(),
                                role,
                            )
                        };
                        if set_hr < 0 {
                            all_roles_ok = false;
                        }
                    }
                    if all_roles_ok {
                        actions.push(format!(
                            "Restored Default PC Audio -> '{}'",
                            report
                                .fallback_pc_speaker_name
                                .as_deref()
                                .unwrap_or("PC Speakers")
                        ));
                    } else {
                        actions.push(
                            "Could not switch Default PC Audio automatically (select your PC speakers in Windows Sound)"
                                .to_string(),
                        );
                    }
                }
            } else {
                actions.push(format!(
                    "IPolicyConfig unavailable (0x{:08X}); switch Default PC Audio manually in Windows Sound",
                    hr as u32
                ));
            }
        }
    }

    if report.channels > 0 && report.channels < 4 {
        actions.push(format!(
            "Note: DualSense USB is still {}-Channel Stereo (open mmsys.cpl -> Configure Wireless Controller -> Quadraphonic)",
            report.channels
        ));
    }

    if actions.is_empty() {
        Ok("DualSense USB Audio topology is already healthy (4-Channel Quadraphonic ready).".to_string())
    } else {
        Ok(actions.join(" | "))
    }
}

/// Reads whether the Windows Default Capture Microphone is currently muted.
pub fn get_windows_default_mic_mute() -> Result<bool, String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;
    let mut raw_mic: *mut ComObj<ImmDeviceVtbl> = null_mut();
    let hr = unsafe {
        ((*(*enumerator.as_ptr()).lp_vtbl).get_default_audio_endpoint)(
            enumerator.as_ptr(),
            EDATAFLOW_CAPTURE,
            2, // eCommunications
            &mut raw_mic,
        )
    };
    if hr < 0 || raw_mic.is_null() {
        return Err("No active Windows capture microphone found".to_string());
    }
    let Some(mic) = ComRef::from_raw(raw_mic) else {
        return Err("Null capture microphone".to_string());
    };

    let mut raw_epv: *mut c_void = null_mut();
    let hr2 = unsafe {
        ((*(*mic.as_ptr()).lp_vtbl).activate)(
            mic.as_ptr(),
            &IID_IAUDIO_ENDPOINT_VOLUME,
            CLSCTX_ALL_VAL,
            null(),
            &mut raw_epv,
        )
    };
    if hr2 < 0 || raw_epv.is_null() {
        return Err("Could not open microphone volume interface".to_string());
    }
    let Some(epv) = ComRef::from_raw(raw_epv as *mut ComObj<IAudioEndpointVolumeVtbl>) else {
        return Err("Null IAudioEndpointVolume".to_string());
    };

    let mut muted: i32 = 0;
    let hr3 = unsafe { ((*(*epv.as_ptr()).lp_vtbl).get_mute)(epv.as_ptr(), &mut muted) };
    if hr3 < 0 {
        return Err(format!("GetMute failed (0x{:08X})", hr3 as u32));
    }
    Ok(muted != 0)
}

/// Toggles mute on the Windows Default Capture Microphone (`B16 MicMute` action), returning new `is_muted`.
pub fn toggle_windows_default_mic_mute() -> Result<bool, String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;
    let current = get_windows_default_mic_mute()?;
    let target_mute = if current { 0 } else { 1 };

    for role in [0u32, 2u32] {
        let mut raw_mic: *mut ComObj<ImmDeviceVtbl> = null_mut();
        unsafe {
            if ((*(*enumerator.as_ptr()).lp_vtbl).get_default_audio_endpoint)(
                enumerator.as_ptr(),
                EDATAFLOW_CAPTURE,
                role,
                &mut raw_mic,
            ) >= 0
            {
                if let Some(mic) = ComRef::from_raw(raw_mic) {
                    let mut raw_epv: *mut c_void = null_mut();
                    if ((*(*mic.as_ptr()).lp_vtbl).activate)(
                        mic.as_ptr(),
                        &IID_IAUDIO_ENDPOINT_VOLUME,
                        CLSCTX_ALL_VAL,
                        null(),
                        &mut raw_epv,
                    ) >= 0
                    {
                        if let Some(epv) =
                            ComRef::from_raw(raw_epv as *mut ComObj<IAudioEndpointVolumeVtbl>)
                        {
                            let _ = ((*(*epv.as_ptr()).lp_vtbl).set_mute)(
                                epv.as_ptr(),
                                target_mute,
                                null(),
                            );
                        }
                    }
                }
            }
        }
    }

    Ok(target_mute != 0)
}

/// Samples the DualSense USB microphone (preferred when connected) or Windows default capture mic.
pub fn sample_default_microphone_level(duration_ms: u64) -> Result<MicLevelReading, String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;

    // FIX #51: Prefer the DualSense / Wireless Controller capture endpoint over the PC's headset mic.
    let mut chosen_mic: Option<ComRef<ImmDeviceVtbl>> = None;
    let mut raw_coll: *mut ComObj<ImmDeviceCollectionVtbl> = null_mut();
    if unsafe {
        ((*(*enumerator.as_ptr()).lp_vtbl).enum_audio_endpoints)(
            enumerator.as_ptr(),
            EDATAFLOW_CAPTURE,
            DEVICE_STATE_ACTIVE_VAL,
            &mut raw_coll,
        )
    } >= 0
    {
        if let Some(coll) = ComRef::from_raw(raw_coll) {
            let mut count = 0u32;
            unsafe {
                let _ = ((*(*coll.as_ptr()).lp_vtbl).get_count)(coll.as_ptr(), &mut count);
            }
            for idx in 0..count {
                let mut raw_item: *mut ComObj<ImmDeviceVtbl> = null_mut();
                if unsafe { ((*(*coll.as_ptr()).lp_vtbl).item)(coll.as_ptr(), idx, &mut raw_item) }
                    >= 0
                {
                    if let Some(dev) = ComRef::from_raw(raw_item) {
                        let (_, friendly) = read_device_id_and_name(&dev);
                        if is_dualsense_audio_name(&friendly) {
                            chosen_mic = Some(dev);
                            break;
                        }
                    }
                }
            }
        }
    }

    let mic = if let Some(ds_mic) = chosen_mic {
        ds_mic
    } else {
        let mut raw_mic: *mut ComObj<ImmDeviceVtbl> = null_mut();
        if unsafe {
            ((*(*enumerator.as_ptr()).lp_vtbl).get_default_audio_endpoint)(
                enumerator.as_ptr(),
                EDATAFLOW_CAPTURE,
                0,
                &mut raw_mic,
            )
        } < 0
        {
            return Err("No active capture microphone".to_string());
        }
        ComRef::from_raw(raw_mic).ok_or_else(|| "Null capture microphone".to_string())?
    };

    let mut raw_ac: *mut c_void = null_mut();
    if unsafe {
        ((*(*mic.as_ptr()).lp_vtbl).activate)(
            mic.as_ptr(),
            &IID_IAUDIO_CLIENT,
            CLSCTX_ALL_VAL,
            null(),
            &mut raw_ac,
        )
    } < 0
    {
        return Err("Failed to activate microphone IAudioClient".to_string());
    }
    let Some(ac) = ComRef::from_raw(raw_ac as *mut ComObj<IAudioClientVtbl>) else {
        return Err("Null microphone IAudioClient".to_string());
    };

    let mut fmt_ptr: *mut u8 = null_mut();
    if unsafe { ((*(*ac.as_ptr()).lp_vtbl).get_mix_format)(ac.as_ptr(), &mut fmt_ptr) } < 0
        || fmt_ptr.is_null()
    {
        return Err("GetMixFormat failed on microphone".to_string());
    }
    let parsed = unsafe { parse_wave_format_ptr(fmt_ptr) };
    let init_hr = unsafe {
        ((*(*ac.as_ptr()).lp_vtbl).initialize)(
            ac.as_ptr(),
            AUDCLNT_SHAREMODE_SHARED,
            0,
            1_000_000, // 100 ms in 100-ns units
            0,
            fmt_ptr,
            null(),
        )
    };
    unsafe {
        CoTaskMemFree(fmt_ptr as *const c_void);
    }
    if init_hr < 0 {
        return Err(format!("Mic Initialize failed (0x{:08X})", init_hr as u32));
    }

    let mut raw_cap: *mut c_void = null_mut();
    if unsafe {
        ((*(*ac.as_ptr()).lp_vtbl).get_service)(
            ac.as_ptr(),
            &IID_IAUDIO_CAPTURE_CLIENT,
            &mut raw_cap,
        )
    } < 0
    {
        return Err("GetService(IAudioCaptureClient) failed".to_string());
    }
    let Some(cap) = ComRef::from_raw(raw_cap as *mut ComObj<IAudioCaptureClientVtbl>) else {
        return Err("Null IAudioCaptureClient".to_string());
    };

    unsafe {
        let _ = ((*(*ac.as_ptr()).lp_vtbl).start)(ac.as_ptr());
    }

    let mut collected: Vec<f32> = Vec::with_capacity(4_800);
    let start = Instant::now();
    let limit = Duration::from_millis(duration_ms.clamp(30, 500));

    while start.elapsed() < limit {
        thread::sleep(Duration::from_millis(10));
        loop {
            let mut next_frames = 0u32;
            if unsafe {
                ((*(*cap.as_ptr()).lp_vtbl).get_next_packet_size)(cap.as_ptr(), &mut next_frames)
            } < 0
                || next_frames == 0
            {
                break;
            }
            let mut data_ptr: *mut u8 = null_mut();
            let mut frames_read = 0u32;
            let mut flags = 0u32;
            let mut dev_pos = 0u64;
            let mut qpc_pos = 0u64;
            if unsafe {
                ((*(*cap.as_ptr()).lp_vtbl).get_buffer)(
                    cap.as_ptr(),
                    &mut data_ptr,
                    &mut frames_read,
                    &mut flags,
                    &mut dev_pos,
                    &mut qpc_pos,
                )
            } < 0
            {
                break;
            }

            if (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data_ptr.is_null() {
                collected.extend(std::iter::repeat(0.0).take(frames_read as usize));
            } else {
                extract_mono_f32(data_ptr, frames_read as usize, parsed, &mut collected);
            }
            unsafe {
                let _ = ((*(*cap.as_ptr()).lp_vtbl).release_buffer)(cap.as_ptr(), frames_read);
            }
        }
    }

    unsafe {
        let _ = ((*(*ac.as_ptr()).lp_vtbl).stop)(ac.as_ptr());
    }
    Ok(measure_mic_pcm_f32(&collected))
}

fn extract_mono_f32(
    data_ptr: *const u8,
    frames: usize,
    fmt: ParsedWaveFormat,
    out: &mut Vec<f32>,
) {
    let ch = (fmt.channels.max(1)) as usize;
    let step = (fmt.block_align as usize).max(ch * 2);
    for f in 0..frames {
        let base = f * step;
        let sample = if fmt.is_float && fmt.bits_per_sample == 32 {
            let b = unsafe { std::slice::from_raw_parts(data_ptr.add(base), 4) };
            f32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else if fmt.bits_per_sample == 16 {
            let b = unsafe { std::slice::from_raw_parts(data_ptr.add(base), 2) };
            (i16::from_le_bytes([b[0], b[1]]) as f32) / 32768.0
        } else {
            0.0
        };
        out.push(sample);
    }
}

// ---------------- WINDOWS 11 PER-PROCESS WASAPI LOOPBACK & 4-CH VCM ENGINE ----------------

#[repr(C)]
struct AudioClientProcessLoopbackParams {
    target_process_id: u32,
    process_loopback_mode: u32, // 0 = INCLUDE_TARGET_PROCESS_TREE
}

#[repr(C)]
struct AudioClientActivationParams {
    activation_type: u32, // 1 = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
    loopback_params: AudioClientProcessLoopbackParams,
}

#[repr(C)]
struct ActivateHandlerVtbl {
    query_interface:
        unsafe extern "system" fn(*mut ActivateHandler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ActivateHandler) -> u32,
    release: unsafe extern "system" fn(*mut ActivateHandler) -> u32,
    activate_completed: unsafe extern "system" fn(
        *mut ActivateHandler,
        *mut ComObj<IActivateAsyncOpVtbl>,
    ) -> i32,
}

// FIX #45: Keep AudioClientActivationParams heap-owned inside ref-counted ActivateHandler so a
// timeout never leaves Windows holding a dangling stack pointer, and release any late IAudioClient.
#[repr(C)]
struct ActivateHandler {
    lp_vtbl: *const ActivateHandlerVtbl,
    ref_count: AtomicU32,
    abandoned: AtomicBool,
    done_event: *mut c_void,
    params: AudioClientActivationParams,
    hr_result: Mutex<i32>,
    activated_client: Mutex<usize>,
}

static ACTIVATE_HANDLER_VTBL: ActivateHandlerVtbl = ActivateHandlerVtbl {
    query_interface: handler_qi,
    add_ref: handler_add_ref,
    release: handler_release,
    activate_completed: handler_completed,
};

unsafe extern "system" fn handler_qi(
    this: *mut ActivateHandler,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if ppv.is_null() || riid.is_null() {
        return E_NOINTERFACE_HR;
    }
    let id = *riid;
    // Windows 11 ActivateAudioInterfaceAsync requires IAgileObject alongside IActivateAudioInterfaceCompletionHandler!
    if id == IID_IUNKNOWN || id == IID_ACTIVATE_COMPLETION_HANDLER || id == IID_IAGILE_OBJECT {
        *ppv = this as *mut c_void;
        handler_add_ref(this);
        0
    } else {
        *ppv = null_mut();
        E_NOINTERFACE_HR
    }
}

unsafe extern "system" fn handler_add_ref(this: *mut ActivateHandler) -> u32 {
    (*this).ref_count.fetch_add(1, Ordering::SeqCst) + 1
}

unsafe extern "system" fn handler_release(this: *mut ActivateHandler) -> u32 {
    let prev = (*this).ref_count.fetch_sub(1, Ordering::SeqCst);
    if prev == 1 {
        let boxed = Box::from_raw(this);
        if let Ok(mut guard) = boxed.activated_client.lock() {
            let leftover = *guard;
            *guard = 0;
            if leftover != 0 {
                let _drop_late = ComRef::from_raw(leftover as *mut ComObj<IAudioClientVtbl>);
            }
        }
        if !boxed.done_event.is_null() {
            CloseHandle(boxed.done_event);
        }
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn handler_completed(
    this: *mut ActivateHandler,
    op: *mut ComObj<IActivateAsyncOpVtbl>,
) -> i32 {
    if !op.is_null() {
        let mut act_hr: i32 = -1;
        let mut iface: *mut c_void = null_mut();
        let hr = ((*(*op).lp_vtbl).get_activate_result)(op, &mut act_hr, &mut iface);
        if let Ok(mut h_lock) = (*this).hr_result.lock() {
            *h_lock = if hr < 0 { hr } else { act_hr };
        }
        if (*this).abandoned.load(Ordering::SeqCst) {
            if !iface.is_null() {
                let _drop_late = ComRef::from_raw(iface as *mut ComObj<IAudioClientVtbl>);
            }
        } else if let Ok(mut c_lock) = (*this).activated_client.lock() {
            if (*this).abandoned.load(Ordering::SeqCst) {
                if !iface.is_null() {
                    let _drop_late = ComRef::from_raw(iface as *mut ComObj<IAudioClientVtbl>);
                }
            } else {
                *c_lock = iface as usize;
            }
        }
    }
    if !(*this).done_event.is_null() {
        SetEvent((*this).done_event);
    }
    0
}

type ActivateAudioInterfaceAsyncFn = unsafe extern "system" fn(
    device_interface_path: *const u16,
    riid: *const Guid,
    activation_params: *const PropVariant,
    completion_handler: *mut ActivateHandler,
    activation_operation: *mut *mut ComObj<IActivateAsyncOpVtbl>,
) -> i32;

static ACTIVATE_AUDIO_FN_CACHE: OnceLock<Option<usize>> = OnceLock::new();

fn get_activate_audio_interface_async() -> Result<ActivateAudioInterfaceAsyncFn, String> {
    let addr_opt = *ACTIVATE_AUDIO_FN_CACHE.get_or_init(|| {
        let dll_w = to_wide_z("mmdevapi.dll");
        let h_mod = unsafe { LoadLibraryW(dll_w.as_ptr()) };
        if h_mod.is_null() {
            return None;
        }
        let fn_ptr =
            unsafe { GetProcAddress(h_mod, b"ActivateAudioInterfaceAsync\0".as_ptr()) };
        if fn_ptr.is_null() {
            None
        } else {
            Some(fn_ptr as usize)
        }
    });
    let addr = addr_opt.ok_or_else(|| "ActivateAudioInterfaceAsync unavailable".to_string())?;
    Ok(unsafe { std::mem::transmute::<usize, ActivateAudioInterfaceAsyncFn>(addr) })
}

/// Attempts Windows 11 Per-Process Loopback (`VAD\Process_Loopback`) for `target_pid` (48 kHz Stereo Float).
fn open_win11_process_loopback_client(
    target_pid: u32,
) -> Result<(ComRef<IAudioClientVtbl>, ParsedWaveFormat), String> {
    if target_pid == 0 {
        return Err("PID 0 is not valid for process loopback".to_string());
    }

    let activate_fn = get_activate_audio_interface_async()?;

    let ev = unsafe { CreateEventW(null(), 1, 0, null()) };
    if ev.is_null() {
        return Err("CreateEventW failed".to_string());
    }

    let handler_ptr = Box::into_raw(Box::new(ActivateHandler {
        lp_vtbl: &ACTIVATE_HANDLER_VTBL,
        ref_count: AtomicU32::new(1),
        abandoned: AtomicBool::new(false),
        done_event: ev,
        params: AudioClientActivationParams {
            activation_type: 1, // AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
            loopback_params: AudioClientProcessLoopbackParams {
                target_process_id: target_pid,
                process_loopback_mode: 0, // INCLUDE_TARGET_PROCESS_TREE
            },
        },
        hr_result: Mutex::new(-1),
        activated_client: Mutex::new(0),
    }));

    let pv = PropVariant {
        vt: VT_BLOB_VAL,
        w_reserved1: 0,
        w_reserved2: 0,
        w_reserved3: 0,
        data0: size_of::<AudioClientActivationParams>(),
        data1: unsafe { (&(*handler_ptr).params as *const AudioClientActivationParams) as usize },
    };

    let vad_w = to_wide_z(r"VAD\Process_Loopback");
    let mut async_op: *mut ComObj<IActivateAsyncOpVtbl> = null_mut();
    let hr = unsafe {
        activate_fn(
            vad_w.as_ptr(),
            &IID_IAUDIO_CLIENT,
            &pv,
            handler_ptr,
            &mut async_op,
        )
    };

    if hr < 0 {
        unsafe {
            (*handler_ptr).abandoned.store(true, Ordering::SeqCst);
            handler_release(handler_ptr);
        }
        return Err(format!(
            "ActivateAudioInterfaceAsync failed (0x{:08X})",
            hr as u32
        ));
    }
    let _op_guard = ComRef::from_raw(async_op);

    let wait_rc = unsafe { WaitForSingleObject(ev, 1_500) };
    if wait_rc != 0 {
        unsafe {
            (*handler_ptr).abandoned.store(true, Ordering::SeqCst);
            handler_release(handler_ptr);
        }
        return Err(format!("Process loopback activation timed out (wait={wait_rc})"));
    }

    let client_usize = unsafe {
        (*handler_ptr)
            .activated_client
            .lock()
            .map(|mut g| {
                let ptr = *g;
                *g = 0;
                ptr
            })
            .unwrap_or(0)
    };
    let act_hr = unsafe { (*handler_ptr).hr_result.lock().map(|g| *g).unwrap_or(-1) };
    unsafe {
        handler_release(handler_ptr);
    }

    let ac_opt = ComRef::from_raw(client_usize as *mut ComObj<IAudioClientVtbl>);
    if act_hr < 0 || ac_opt.is_none() {
        return Err(format!(
            "Process loopback activation incomplete (hr=0x{:08X})",
            act_hr as u32
        ));
    }
    let ac = ac_opt.unwrap();

    let fmt_bytes = build_pcm_float_stereo_48k_waveformat();
    let init_hr = unsafe {
        ((*(*ac.as_ptr()).lp_vtbl).initialize)(
            ac.as_ptr(),
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            200_000, // 20 ms low-latency buffer
            0,
            fmt_bytes.as_ptr(),
            null(),
        )
    };
    if init_hr < 0 {
        return Err(format!(
            "Process loopback Initialize failed (0x{:08X})",
            init_hr as u32
        ));
    }

    Ok((
        ac,
        ParsedWaveFormat {
            channels: 2,
            sample_rate_hz: 48_000,
            bits_per_sample: 32,
            block_align: 8,
            is_float: true,
        },
    ))
}

fn open_system_loopback_client() -> Result<(ComRef<IAudioClientVtbl>, ParsedWaveFormat), String> {
    let enumerator = create_enumerator()?;
    let mut raw_def: *mut ComObj<ImmDeviceVtbl> = null_mut();
    if unsafe {
        ((*(*enumerator.as_ptr()).lp_vtbl).get_default_audio_endpoint)(
            enumerator.as_ptr(),
            EDATAFLOW_RENDER,
            0,
            &mut raw_def,
        )
    } < 0
    {
        return Err("No default render endpoint for system loopback".to_string());
    }
    let Some(def_dev) = ComRef::from_raw(raw_def) else {
        return Err("Null default render endpoint".to_string());
    };

    let mut raw_ac: *mut c_void = null_mut();
    if unsafe {
        ((*(*def_dev.as_ptr()).lp_vtbl).activate)(
            def_dev.as_ptr(),
            &IID_IAUDIO_CLIENT,
            CLSCTX_ALL_VAL,
            null(),
            &mut raw_ac,
        )
    } < 0
    {
        return Err("Activate(IAudioClient) failed on render endpoint".to_string());
    }
    let Some(ac) = ComRef::from_raw(raw_ac as *mut ComObj<IAudioClientVtbl>) else {
        return Err("Null system loopback IAudioClient".to_string());
    };

    let mut fmt_ptr: *mut u8 = null_mut();
    if unsafe { ((*(*ac.as_ptr()).lp_vtbl).get_mix_format)(ac.as_ptr(), &mut fmt_ptr) } < 0
        || fmt_ptr.is_null()
    {
        return Err("GetMixFormat failed on default render".to_string());
    }
    let parsed = unsafe { parse_wave_format_ptr(fmt_ptr) };
    let init_hr = unsafe {
        ((*(*ac.as_ptr()).lp_vtbl).initialize)(
            ac.as_ptr(),
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            200_000,
            0,
            fmt_ptr,
            null(),
        )
    };
    unsafe {
        CoTaskMemFree(fmt_ptr as *const c_void);
    }
    if init_hr < 0 {
        return Err(format!(
            "System loopback Initialize failed (0x{:08X})",
            init_hr as u32
        ));
    }
    Ok((ac, parsed))
}

struct DualSenseQuadOut {
    ac: ComRef<IAudioClientVtbl>,
    render: ComRef<IAudioRenderClientVtbl>,
    buf_frames: u32,
    fmt: ParsedWaveFormat,
}

fn try_open_dualsense_quad_render() -> Option<DualSenseQuadOut> {
    let enumerator = create_enumerator().ok()?;
    let mut raw_coll: *mut ComObj<ImmDeviceCollectionVtbl> = null_mut();
    if unsafe {
        ((*(*enumerator.as_ptr()).lp_vtbl).enum_audio_endpoints)(
            enumerator.as_ptr(),
            EDATAFLOW_RENDER,
            DEVICE_STATE_ACTIVE_VAL,
            &mut raw_coll,
        )
    } < 0
    {
        return None;
    }
    let coll = ComRef::from_raw(raw_coll)?;
    let mut count = 0u32;
    unsafe {
        let _ = ((*(*coll.as_ptr()).lp_vtbl).get_count)(coll.as_ptr(), &mut count);
    }

    for idx in 0..count {
        let mut raw_item: *mut ComObj<ImmDeviceVtbl> = null_mut();
        if unsafe { ((*(*coll.as_ptr()).lp_vtbl).item)(coll.as_ptr(), idx, &mut raw_item) } < 0 {
            continue;
        }
        let Some(dev) = ComRef::from_raw(raw_item) else {
            continue;
        };
        let (_, name) = read_device_id_and_name(&dev);
        if !is_dualsense_audio_name(&name) {
            continue;
        }

        let mut raw_ac: *mut c_void = null_mut();
        if unsafe {
            ((*(*dev.as_ptr()).lp_vtbl).activate)(
                dev.as_ptr(),
                &IID_IAUDIO_CLIENT,
                CLSCTX_ALL_VAL,
                null(),
                &mut raw_ac,
            )
        } < 0
        {
            continue;
        }
        let Some(ac) = ComRef::from_raw(raw_ac as *mut ComObj<IAudioClientVtbl>) else {
            continue;
        };

        let mut fmt_ptr: *mut u8 = null_mut();
        if unsafe { ((*(*ac.as_ptr()).lp_vtbl).get_mix_format)(ac.as_ptr(), &mut fmt_ptr) } < 0
            || fmt_ptr.is_null()
        {
            continue;
        }
        let parsed = unsafe { parse_wave_format_ptr(fmt_ptr) };
        let init_hr = unsafe {
            ((*(*ac.as_ptr()).lp_vtbl).initialize)(
                ac.as_ptr(),
                AUDCLNT_SHAREMODE_SHARED,
                0,
                300_000, // 30 ms shared buffer
                0,
                fmt_ptr,
                null(),
            )
        };
        unsafe {
            CoTaskMemFree(fmt_ptr as *const c_void);
        }
        if init_hr < 0 {
            continue;
        }

        let mut buf_frames = 0u32;
        unsafe {
            let _ = ((*(*ac.as_ptr()).lp_vtbl).get_buffer_size)(ac.as_ptr(), &mut buf_frames);
        }
        let mut raw_ren: *mut c_void = null_mut();
        if unsafe {
            ((*(*ac.as_ptr()).lp_vtbl).get_service)(
                ac.as_ptr(),
                &IID_IAUDIO_RENDER_CLIENT,
                &mut raw_ren,
            )
        } < 0
        {
            continue;
        }
        let Some(render) = ComRef::from_raw(raw_ren as *mut ComObj<IAudioRenderClientVtbl>) else {
            continue;
        };
        unsafe {
            let _ = ((*(*ac.as_ptr()).lp_vtbl).start)(ac.as_ptr());
        }
        return Some(DualSenseQuadOut {
            ac,
            render,
            buf_frames,
            fmt: parsed,
        });
    }
    None
}

/// Lock-free background Audio-to-Haptics controller (spawns worker ONLY while active or testing speaker).
pub struct AudioHapticsEngine {
    cfg: Arc<Mutex<AudioHapticsConfig>>,
    target_pid: Arc<AtomicU32>,
    chirp_request_ms: Arc<AtomicU32>,
    bt_left_motor: Arc<AtomicU8>,
    bt_right_motor: Arc<AtomicU8>,
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Default for AudioHapticsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioHapticsEngine {
    pub fn new() -> Self {
        Self {
            cfg: Arc::new(Mutex::new(AudioHapticsConfig::default())),
            target_pid: Arc::new(AtomicU32::new(0)),
            chirp_request_ms: Arc::new(AtomicU32::new(0)),
            bt_left_motor: Arc::new(AtomicU8::new(0)),
            bt_right_motor: Arc::new(AtomicU8::new(0)),
            running: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    pub fn update_config(&mut self, new_cfg: AudioHapticsConfig) {
        let enable = new_cfg.enabled;
        if let Ok(mut c) = self.cfg.lock() {
            *c = new_cfg;
        }
        if enable {
            self.ensure_worker_started();
        } else if self.chirp_request_ms.load(Ordering::Relaxed) == 0 {
            self.stop();
        }
    }

    /// Sets the foreground game `PID` (`0` = capture full system output; `> 0` = Win11 Process Loopback).
    pub fn set_target_game_pid(&self, pid: u32) {
        self.target_pid.store(pid, Ordering::Relaxed);
    }

    /// Plays a 48 kHz diagnostic chirp on DualSense USB Speaker Channels `1–2`.
    pub fn trigger_speaker_chirp(&mut self, duration_ms: u32) {
        self.chirp_request_ms
            .store(duration_ms.clamp(100, 3_000), Ordering::SeqCst);
        self.ensure_worker_started();
    }

    /// Lock-free read of the current Bluetooth `0x31` audio-driven actuator pair `(left_u8, right_u8)`.
    pub fn bluetooth_haptic_motors(&self) -> (u8, u8) {
        (
            self.bt_left_motor.load(Ordering::Relaxed),
            self.bt_right_motor.load(Ordering::Relaxed),
        )
    }

    fn ensure_worker_started(&mut self) {
        if self.running.load(Ordering::Relaxed) {
            return;
        }
        if let Some(jh) = self.worker.take() {
            let _ = jh.join();
        }
        self.running.store(true, Ordering::SeqCst);
        let cfg = Arc::clone(&self.cfg);
        let pid = Arc::clone(&self.target_pid);
        let chirp = Arc::clone(&self.chirp_request_ms);
        let bt_l = Arc::clone(&self.bt_left_motor);
        let bt_r = Arc::clone(&self.bt_right_motor);
        let run = Arc::clone(&self.running);

        self.worker = Some(thread::spawn(move || {
            run_audio_haptics_loop(cfg, pid, chirp, bt_l, bt_r, run);
        }));
    }

    pub fn stop(&mut self) {
        if self.running.swap(false, Ordering::SeqCst) {
            if let Some(jh) = self.worker.take() {
                let _ = jh.join();
            }
        }
        self.bt_left_motor.store(0, Ordering::Relaxed);
        self.bt_right_motor.store(0, Ordering::Relaxed);
    }
}

impl Drop for AudioHapticsEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_audio_haptics_loop(
    cfg_lock: Arc<Mutex<AudioHapticsConfig>>,
    target_pid: Arc<AtomicU32>,
    chirp_req: Arc<AtomicU32>,
    bt_l: Arc<AtomicU8>,
    bt_r: Arc<AtomicU8>,
    running: Arc<AtomicBool>,
) {
    let Ok(_com) = ComGuard::init() else {
        running.store(false, Ordering::SeqCst);
        return;
    };

    let mut active_pid = u32::MAX;
    let mut cap_pair: Option<(
        ComRef<IAudioClientVtbl>,
        ComRef<IAudioCaptureClientVtbl>,
        ParsedWaveFormat,
    )> = None;
    let mut ds_out = try_open_dualsense_quad_render();
    let mut last_ds_probe = Instant::now();
    let mut dsp = HapticAudioProcessor::new(48_000);
    let mut chirp_gen: Option<SpeakerTestToneGenerator> = None;

    while running.load(Ordering::Relaxed) {
        let cfg = cfg_lock.lock().map(|g| *g).unwrap_or_default();
        let req_chirp = chirp_req.swap(0, Ordering::Relaxed);
        if req_chirp > 0 {
            let sr = ds_out
                .as_ref()
                .map(|o| o.fmt.sample_rate_hz)
                .unwrap_or(48_000);
            chirp_gen = Some(SpeakerTestToneGenerator::new_chirp(sr, req_chirp));
        }

        if !cfg.enabled && chirp_gen.is_none() {
            bt_l.store(0, Ordering::Relaxed);
            bt_r.store(0, Ordering::Relaxed);
            if chirp_req.load(Ordering::Relaxed) == 0 {
                // FIX #51: Exit audio thread cleanly once a one-shot Speaker Chirp finishes.
                running.store(false, Ordering::SeqCst);
                break;
            }
            continue;
        }

        if ds_out.is_none() && last_ds_probe.elapsed() >= Duration::from_secs(3) {
            last_ds_probe = Instant::now();
            ds_out = try_open_dualsense_quad_render();
        }

        let want_pid = target_pid.load(Ordering::Relaxed);
        if cap_pair.is_none() || want_pid != active_pid {
            active_pid = want_pid;
            let opened = if want_pid > 0 {
                open_win11_process_loopback_client(want_pid)
                    .or_else(|_| open_system_loopback_client())
            } else {
                open_system_loopback_client()
            };
            cap_pair = opened.ok().and_then(|(ac, fmt)| {
                let mut raw_cap: *mut c_void = null_mut();
                if unsafe {
                    ((*(*ac.as_ptr()).lp_vtbl).get_service)(
                        ac.as_ptr(),
                        &IID_IAUDIO_CAPTURE_CLIENT,
                        &mut raw_cap,
                    )
                } >= 0
                {
                    let cap = ComRef::from_raw(raw_cap as *mut ComObj<IAudioCaptureClientVtbl>)?;
                    unsafe {
                        let _ = ((*(*ac.as_ptr()).lp_vtbl).start)(ac.as_ptr());
                    }
                    if dsp.sample_rate_hz() != fmt.sample_rate_hz {
                        dsp = HapticAudioProcessor::new(fmt.sample_rate_hz);
                    }
                    Some((ac, cap, fmt))
                } else {
                    None
                }
            });
        }

        let mut quad_staging: Vec<[f32; 4]> = Vec::with_capacity(960);

        if let Some((_, cap, fmt)) = &cap_pair {
            loop {
                let mut next_frames = 0u32;
                if unsafe {
                    ((*(*cap.as_ptr()).lp_vtbl).get_next_packet_size)(
                        cap.as_ptr(),
                        &mut next_frames,
                    )
                } < 0
                    || next_frames == 0
                {
                    break;
                }
                let mut data_ptr: *mut u8 = null_mut();
                let mut frames_read = 0u32;
                let mut flags = 0u32;
                let mut p0 = 0u64;
                let mut p1 = 0u64;
                if unsafe {
                    ((*(*cap.as_ptr()).lp_vtbl).get_buffer)(
                        cap.as_ptr(),
                        &mut data_ptr,
                        &mut frames_read,
                        &mut flags,
                        &mut p0,
                        &mut p1,
                    )
                } < 0
                {
                    break;
                }

                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data_ptr.is_null();
                let ch = (fmt.channels.max(1)) as usize;
                let step = (fmt.block_align as usize).max(ch * 2);

                for f in 0..(frames_read as usize) {
                    let (l, r) = if silent {
                        (0.0, 0.0)
                    } else {
                        read_stereo_pair(data_ptr, f * step, *fmt)
                    };
                    let mut q = dsp.process_stereo_frame(l, r, &cfg);
                    if let Some(cg) = chirp_gen.as_mut() {
                        let tone = cg.next_sample();
                        q[0] = (q[0] + tone).clamp(-1.0, 1.0);
                        q[1] = (q[1] + tone).clamp(-1.0, 1.0);
                    }
                    quad_staging.push(q);
                }

                unsafe {
                    let _ =
                        ((*(*cap.as_ptr()).lp_vtbl).release_buffer)(cap.as_ptr(), frames_read);
                }
            }
        }

        // FIX #51: Generate chirp frames even when PC audio is completely silent (0 WASAPI loopback packets).
        if quad_staging.is_empty() {
            if let Some(cg) = chirp_gen.as_mut() {
                let sr = ds_out
                    .as_ref()
                    .map(|o| o.fmt.sample_rate_hz)
                    .unwrap_or(48_000);
                let chunk_frames = ((sr / 100).max(240)) as usize;
                for _ in 0..chunk_frames {
                    let t = cg.next_sample();
                    quad_staging.push([t, t, 0.0, 0.0]);
                }
            }
        }

        if chirp_gen.as_ref().map(|g| g.is_finished()).unwrap_or(false) {
            chirp_gen = None;
        }

        let (ml, mr) = dsp.current_bluetooth_motors(&cfg);
        bt_l.store(ml, Ordering::Relaxed);
        bt_r.store(mr, Ordering::Relaxed);

        if let Some(out) = &ds_out {
            if !quad_staging.is_empty() && !write_quad_to_dualsense(out, &quad_staging) {
                ds_out = None;
            }
        }

        thread::sleep(Duration::from_millis(5));
    }

    if let Some((ac, _, _)) = cap_pair {
        unsafe {
            let _ = ((*(*ac.as_ptr()).lp_vtbl).stop)(ac.as_ptr());
        }
    }
    if let Some(out) = ds_out {
        unsafe {
            let _ = ((*(*out.ac.as_ptr()).lp_vtbl).stop)(out.ac.as_ptr());
        }
    }
}

fn read_stereo_pair(data_ptr: *const u8, byte_off: usize, fmt: ParsedWaveFormat) -> (f32, f32) {
    if fmt.is_float && fmt.bits_per_sample == 32 {
        let l = unsafe {
            let s = std::slice::from_raw_parts(data_ptr.add(byte_off), 4);
            f32::from_le_bytes([s[0], s[1], s[2], s[3]])
        };
        let r = if fmt.channels >= 2 {
            unsafe {
                let s = std::slice::from_raw_parts(data_ptr.add(byte_off + 4), 4);
                f32::from_le_bytes([s[0], s[1], s[2], s[3]])
            }
        } else {
            l
        };
        (l, r)
    } else if fmt.bits_per_sample == 16 {
        let l = unsafe {
            let s = std::slice::from_raw_parts(data_ptr.add(byte_off), 2);
            (i16::from_le_bytes([s[0], s[1]]) as f32) / 32768.0
        };
        let r = if fmt.channels >= 2 {
            unsafe {
                let s = std::slice::from_raw_parts(data_ptr.add(byte_off + 2), 2);
                (i16::from_le_bytes([s[0], s[1]]) as f32) / 32768.0
            }
        } else {
            l
        };
        (l, r)
    } else {
        (0.0, 0.0)
    }
}

fn write_quad_to_dualsense(out: &DualSenseQuadOut, frames: &[[f32; 4]]) -> bool {
    let mut padding = 0u32;
    if unsafe {
        ((*(*out.ac.as_ptr()).lp_vtbl).get_current_padding)(out.ac.as_ptr(), &mut padding)
    } < 0
    {
        return false;
    }
    let avail = out.buf_frames.saturating_sub(padding) as usize;
    let to_write = frames.len().min(avail);
    if to_write == 0 {
        return true;
    }

    let mut dst_ptr: *mut u8 = null_mut();
    if unsafe {
        ((*(*out.render.as_ptr()).lp_vtbl).get_buffer)(
            out.render.as_ptr(),
            to_write as u32,
            &mut dst_ptr,
        )
    } < 0
        || dst_ptr.is_null()
    {
        return false;
    }

    let ch = (out.fmt.channels.max(2)) as usize;
    let step = out.fmt.block_align as usize;

    for (idx, q) in frames.iter().take(to_write).enumerate() {
        let base = idx * step;
        for c in 0..ch {
            let val = if c < 4 { q[c] } else { 0.0 };
            if out.fmt.is_float && out.fmt.bits_per_sample == 32 {
                let bytes = val.to_le_bytes();
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst_ptr.add(base + c * 4), 4);
                }
            } else if out.fmt.bits_per_sample == 16 {
                let pcm = (val.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                let bytes = pcm.to_le_bytes();
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst_ptr.add(base + c * 2), 2);
                }
            }
        }
    }

    unsafe {
        ((*(*out.render.as_ptr()).lp_vtbl).release_buffer)(out.render.as_ptr(), to_write as u32, 0)
            >= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coreaudio_topology_doctor_probes_safely_without_mutating_system_audio() {
        let report = inspect_usb_audio_topology()
            .expect("USB Audio Topology Doctor should succeed via Windows CoreAudio");
        assert!(!report.actionable_summary.is_empty());

        // Read-only mic mute check (succeeds if a mic exists, or returns descriptive Err on headless/no-mic rigs)
        let _ = get_windows_default_mic_mute();
    }

    #[test]
    fn heap_activate_handler_survives_async_ref_after_caller_timeout() {
        for _ in 0..50 {
            let ev = unsafe { CreateEventW(null(), 1, 0, null()) };
            assert!(!ev.is_null());
            let ptr = Box::into_raw(Box::new(ActivateHandler {
                lp_vtbl: &ACTIVATE_HANDLER_VTBL,
                ref_count: AtomicU32::new(1),
                abandoned: AtomicBool::new(false),
                done_event: ev,
                params: AudioClientActivationParams {
                    activation_type: 1,
                    loopback_params: AudioClientProcessLoopbackParams {
                        target_process_id: 9999,
                        process_loopback_mode: 0,
                    },
                },
                hr_result: Mutex::new(-1),
                activated_client: Mutex::new(0),
            }));
            unsafe {
                // Simulate COM worker holding an extra AddRef while caller times out and releases first
                assert_eq!(handler_add_ref(ptr), 2);
                (*ptr).abandoned.store(true, Ordering::SeqCst);
                assert_eq!(handler_release(ptr), 1);
                assert_eq!((*ptr).params.loopback_params.target_process_id, 9999);
                assert_eq!(handler_release(ptr), 0);
            }
        }
    }
}