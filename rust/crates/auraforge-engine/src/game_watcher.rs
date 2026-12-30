//! Event-Driven Win32 Foreground Game Watcher (`auraforge-engine::game_watcher`):
//! - Hooks `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` + `EVENT_SYSTEM_MINIMIZEEND` on a dedicated
//!   zero-polling Win32 message-pump thread (0% CPU when not switching windows).
//! - Queries process path via `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` +
//!   `QueryFullProcessImageNameW` so elevated/anti-cheat games identify cleanly from an `asInvoker` app.
//! - Delivers both `pid` (for Windows 11 Per-Process Game Audio Loopback) and `exe_name` (for
//!   automatic per-game profile switching).

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::null_mut;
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
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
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
    static LAST_EMITTED_PID: RefCell<u32> = const { RefCell::new(0) };
}

/// Extracts the bare `.exe` filename from a Windows NT or Win32 full path.
pub fn extract_exe_filename(full_path: &str) -> String {
    full_path
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Resolves `(pid, exe_name, full_path)` for an arbitrary Win32 `HWND`.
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
    let ok =
        unsafe { QueryFullProcessImageNameW(h_proc, 0, wide_buf.as_mut_ptr(), &mut len) };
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

/// Read-only query of the currently active Windows foreground executable.
pub fn inspect_current_foreground_window() -> Option<ForegroundAppEvent> {
    let hwnd = unsafe { GetForegroundWindow() };
    resolve_window_process(hwnd)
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
    // OBJID_WINDOW == 0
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

/// Zero-polling foreground game watcher backed by `SetWinEventHook` and clean `WM_QUIT` teardown.
pub struct ForegroundGameWatcher {
    worker_tid: u32,
    worker: Option<JoinHandle<()>>,
}

impl ForegroundGameWatcher {
    pub fn start<F>(mut on_change: F) -> Self
    where
        F: FnMut(ForegroundAppEvent) + Send + 'static,
    {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<u32>(1);

        let worker = thread::spawn(move || {
            let tid = unsafe { GetCurrentThreadId() };
            let mut msg: Msg = unsafe { zeroed() };
            // Force-create this thread's Win32 message queue BEFORE signaling `ready_tx` so
            // `PostThreadMessageW(tid, WM_QUIT, ...)` can never race with queue creation.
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
            }
            THREAD_CALLBACK.with(|slot| {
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

        let mut watcher = ForegroundGameWatcher::start(|_ev| {});
        assert_ne!(watcher.worker_tid, 0);
        watcher.stop();
    }
}