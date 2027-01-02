//! Event-Driven Win32 Foreground Game & USB/BT Hot-Plug Watcher (`auraforge-engine::game_watcher`):
//! - Hooks `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` + `EVENT_SYSTEM_MINIMIZEEND` on a dedicated
//!   zero-polling Win32 message-pump thread (0% CPU when idle).
//! - Hosts a tiny hidden top-level window on the same thread to receive Win32 `WM_DEVICECHANGE`
//!   hot-plug broadcasts even when `auraforge-app` is in 0-VRAM Window-Destroy Tray Mode (#53).

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};

type HwinEventHook = *mut c_void;
type Hwnd = *mut c_void;

type WinEventProc = Option<
    unsafe extern "system" fn(
        h_win_event_hook: HwinEventHook,
        event: u32,
        hwnd: Hwnd,
        id_object: i32,
        id_child: i32,
        id_event_thread: u32,
        dwms_event_time: u32,
    ),
>;

type WndProcFn =
    Option<unsafe extern "system" fn(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize>;

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: WndProcFn,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        hmod_win_event_proc: *mut c_void,
        pfn_win_event_proc: WinEventProc,
        id_process: u32,
        id_thread: u32,
        dw_flags: u32,
    ) -> HwinEventHook;
    fn UnhookWinEvent(h_win_event_hook: HwinEventHook) -> i32;
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowThreadProcessId(h_wnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
    fn GetMessageW(
        lp_msg: *mut Msg,
        h_wnd: Hwnd,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    fn PeekMessageW(
        lp_msg: *mut Msg,
        h_wnd: Hwnd,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
        w_remove_msg: u32,
    ) -> i32;
    fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: Hwnd,
        h_menu: *mut c_void,
        h_instance: *mut c_void,
        lp_param: *mut c_void,
    ) -> Hwnd;
    fn DestroyWindow(h_wnd: Hwnd) -> i32;
    fn DefWindowProcW(h_wnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn EnumWindows(
        lp_enum_func: Option<unsafe extern "system" fn(hwnd: Hwnd, l_param: isize) -> i32>,
        l_param: isize,
    ) -> i32;
    fn IsWindowVisible(h_wnd: Hwnd) -> i32;
    fn GetWindowTextLengthW(h_wnd: Hwnd) -> i32;
    fn GetWindowTextW(h_wnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32)
        -> *mut c_void;
    fn QueryFullProcessImageNameW(
        h_process: *mut c_void,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const WM_QUIT: u32 = 0x0012;
const WM_DEVICECHANGE: u32 = 0x0219;
const DBT_DEVNODES_CHANGED: usize = 0x0007;
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
const PM_NOREMOVE: u32 = 0x0000;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

/// Event emitted whenever a new foreground window/game takes focus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForegroundAppEvent {
    pub pid: u32,
    pub exe_name: String,
    pub full_path: String,
}

thread_local! {
    static THREAD_CALLBACK: RefCell<Option<Box<dyn FnMut(ForegroundAppEvent)>>> = const { RefCell::new(None) };
    static THREAD_DEVICE_CALLBACK: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    static LAST_EMITTED_PID: RefCell<u32> = const { RefCell::new(0) };
}

pub fn extract_exe_filename(full_path: &str) -> String {
    full_path
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn resolve_window_process(hwnd: Hwnd) -> Option<ForegroundAppEvent> {
    if hwnd.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == 0 || pid == std::process::id() {
        return None;
    }

    let h_proc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h_proc.is_null() {
        return None;
    }

    let mut wide_buf = [0u16; 1024];
    let mut len = wide_buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h_proc, 0, wide_buf.as_mut_ptr(), &mut len) };
    unsafe {
        CloseHandle(h_proc);
    }

    if ok == 0 || len == 0 {
        return None;
    }
    let full_path = String::from_utf16_lossy(&wide_buf[..(len as usize)]);
    let exe_name = extract_exe_filename(&full_path);
    if exe_name.is_empty() {
        return None;
    }

    Some(ForegroundAppEvent {
        pid,
        exe_name,
        full_path,
    })
}

pub fn inspect_current_foreground_window() -> Option<ForegroundAppEvent> {
    let hwnd = unsafe { GetForegroundWindow() };
    resolve_window_process(hwnd)
}

/// FIX #67: Visible running desktop application/game candidate for 1-click `.exe` linking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningAppCandidate {
    pub exe_name: String,
    pub window_title: String,
    pub pid: u32,
}

fn is_shell_noise_executable(exe_name: &str) -> bool {
    matches!(
        exe_name.trim().to_ascii_lowercase().as_str(),
        ""
            | "explorer.exe"
            | "applicationframehost.exe"
            | "textinputhost.exe"
            | "searchhost.exe"
            | "startmenuexperiencehost.exe"
            | "shellexperiencehost.exe"
            | "systemsettings.exe"
            | "lockapp.exe"
            | "auraforge-app.exe"
            | "auraforge-cli.exe"
    )
}

unsafe extern "system" fn collect_visible_apps_proc(hwnd: Hwnd, l_param: isize) -> i32 {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 {
        return 1;
    }
    let mut title_buf = [0u16; 256];
    let copied = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
    if copied <= 0 {
        return 1;
    }
    let raw_title = String::from_utf16_lossy(&title_buf[..(copied as usize)]);
    let clean_title = raw_title.trim();
    if clean_title.is_empty() || clean_title.eq_ignore_ascii_case("Program Manager") {
        return 1;
    }
    let Some(ev) = resolve_window_process(hwnd) else {
        return 1;
    };
    if is_shell_noise_executable(&ev.exe_name) {
        return 1;
    }
    let short_title: String = if clean_title.chars().count() > 34 {
        let mut s: String = clean_title.chars().take(31).collect();
        s.push_str("...");
        s
    } else {
        clean_title.to_string()
    };

    let out = &mut *(l_param as *mut Vec<RunningAppCandidate>);
    out.push(RunningAppCandidate {
        exe_name: ev.exe_name,
        window_title: short_title,
        pid: ev.pid,
    });
    1
}

/// FIX #67: Returns visible running desktop applications/games (deduplicated & sorted by `.exe`,
/// containing zero full filesystem paths).
pub fn list_running_windowed_apps() -> Vec<RunningAppCandidate> {
    let mut raw: Vec<RunningAppCandidate> = Vec::new();
    let ptr = (&mut raw as *mut Vec<RunningAppCandidate>) as isize;
    unsafe {
        let _ = EnumWindows(Some(collect_visible_apps_proc), ptr);
    }
    raw.sort_by(|a, b| {
        a.exe_name
            .to_ascii_lowercase()
            .cmp(&b.exe_name.to_ascii_lowercase())
    });
    let mut deduped: Vec<RunningAppCandidate> = Vec::with_capacity(raw.len());
    for item in raw {
        if !deduped
            .iter()
            .any(|existing| existing.exe_name.eq_ignore_ascii_case(&item.exe_name))
        {
            deduped.push(item);
        }
    }
    deduped
}

unsafe extern "system" fn device_notify_wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    if msg == WM_DEVICECHANGE
        && matches!(
            w_param,
            DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE
        )
    {
        THREAD_DEVICE_CALLBACK.with(|slot| {
            if let Some(cb) = slot.borrow_mut().as_mut() {
                cb();
            }
        });
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

unsafe extern "system" fn win_event_proc(
    _h_hook: HwinEventHook,
    event: u32,
    hwnd: Hwnd,
    id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    if id_object != 0
        || (event != EVENT_SYSTEM_FOREGROUND && event != EVENT_SYSTEM_MINIMIZEEND)
    {
        return;
    }
    let Some(app_ev) = resolve_window_process(hwnd) else {
        return;
    };

    let changed = LAST_EMITTED_PID.with(|last| {
        let mut prev = last.borrow_mut();
        if *prev == app_ev.pid {
            false
        } else {
            *prev = app_ev.pid;
            true
        }
    });

    if changed {
        THREAD_CALLBACK.with(|slot| {
            if let Some(cb) = slot.borrow_mut().as_mut() {
                cb(app_ev);
            }
        });
    }
}

/// Zero-polling foreground game & `WM_DEVICECHANGE` watcher backed by a Win32 message thread.
pub struct ForegroundGameWatcher {
    worker_tid: u32,
    worker: Option<JoinHandle<()>>,
}

impl ForegroundGameWatcher {
    pub fn start<F>(on_change: F) -> Self
    where
        F: FnMut(ForegroundAppEvent) + Send + 'static,
    {
        Self::start_with_device_change(on_change, || {})
    }

    pub fn start_with_device_change<F, D>(mut on_change: F, on_device_change: D) -> Self
    where
        F: FnMut(ForegroundAppEvent) + Send + 'static,
        D: FnMut() + Send + 'static,
    {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<u32>(1);

        let worker = thread::spawn(move || {
            let tid = unsafe { GetCurrentThreadId() };
            let mut msg: Msg = unsafe { zeroed() };
            unsafe {
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            }

            if let Some(initial) = inspect_current_foreground_window() {
                LAST_EMITTED_PID.with(|last| *last.borrow_mut() = initial.pid);
                on_change(initial);
            }

            THREAD_CALLBACK.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(on_change));
            });
            THREAD_DEVICE_CALLBACK.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(on_device_change));
            });

            // FIX #53: Hidden top-level Win32 window receives WM_DEVICECHANGE even in 0-VRAM tray mode.
            let h_inst = unsafe { GetModuleHandleW(null()) };
            let cls_name = to_wide_z("AURAForgeDeviceNotifyWnd");
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(device_notify_wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: h_inst,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                lpsz_menu_name: null(),
                lpsz_class_name: cls_name.as_ptr(),
            };
            unsafe {
                let _ = RegisterClassW(&wc);
            }
            let notify_hwnd = unsafe {
                CreateWindowExW(
                    0,
                    cls_name.as_ptr(),
                    cls_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    h_inst,
                    null_mut(),
                )
            };

            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let hook_fg = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    null_mut(),
                    Some(win_event_proc),
                    0,
                    0,
                    flags,
                )
            };
            let hook_min = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_MINIMIZEEND,
                    EVENT_SYSTEM_MINIMIZEEND,
                    null_mut(),
                    Some(win_event_proc),
                    0,
                    0,
                    flags,
                )
            };

            let _ = ready_tx.send(tid);

            loop {
                let gm = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
                if gm <= 0 {
                    break;
                }
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            unsafe {
                if !hook_fg.is_null() {
                    UnhookWinEvent(hook_fg);
                }
                if !hook_min.is_null() {
                    UnhookWinEvent(hook_min);
                }
                if !notify_hwnd.is_null() {
                    DestroyWindow(notify_hwnd);
                }
            }
            THREAD_CALLBACK.with(|slot| {
                *slot.borrow_mut() = None;
            });
            THREAD_DEVICE_CALLBACK.with(|slot| {
                *slot.borrow_mut() = None;
            });
        });

        let worker_tid = ready_rx.recv().unwrap_or(0);
        Self {
            worker_tid,
            worker: Some(worker),
        }
    }

    pub fn stop(&mut self) {
        if let Some(jh) = self.worker.take() {
            if self.worker_tid != 0 {
                unsafe {
                    PostThreadMessageW(self.worker_tid, WM_QUIT, 0, 0);
                }
            }
            let _ = jh.join();
        }
    }
}

impl Drop for ForegroundGameWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_name_extraction_and_clean_win_event_hook_lifecycle() {
        assert_eq!(
            extract_exe_filename(
                r"C:\Program Files (x86)\Steam\steamapps\common\ELDEN RING\Game\eldenring.exe"
            ),
            "eldenring.exe"
        );
        assert_eq!(extract_exe_filename("Cyberpunk2077.exe"), "Cyberpunk2077.exe");

        let mut watcher = ForegroundGameWatcher::start_with_device_change(|_ev| {}, || {});
        assert_ne!(watcher.worker_tid, 0);
        watcher.stop();
    }

    #[test]
    fn running_windowed_apps_list_is_deduplicated_sorted_and_excludes_shell_noise() {
        assert!(is_shell_noise_executable("explorer.exe"));
        assert!(is_shell_noise_executable("AURAForge-App.exe"));
        assert!(!is_shell_noise_executable("eldenring.exe"));

        let apps = list_running_windowed_apps();
        for pair in apps.windows(2) {
            let a = pair[0].exe_name.to_ascii_lowercase();
            let b = pair[1].exe_name.to_ascii_lowercase();
            assert!(a < b, "Running apps must be strictly sorted and deduplicated: {a} vs {b}");
        }
        for app in &apps {
            assert!(!app.exe_name.contains('\\') && !app.exe_name.contains('/'));
            assert!(!is_shell_noise_executable(&app.exe_name));
        }
    }
}