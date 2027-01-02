//! Low-Battery Windows Alerts & Live Tray Tooltip Formatter (`auraforge-app::battery_alerts`, FIX #63):
//! - Formats connected controller battery levels into a concise Win32 tray hover tooltip (<= 120 chars).
//! - Tracks per-controller low-battery alerts with anti-spam hysteresis (fires once at <= threshold
//!   while discharging; resets on charging, disconnect, or recovery above threshold + 5%).
//! - Sends native non-blocking Windows 11 notifications via `Shell_NotifyIconW` (`NIF_INFO`) without
//!   spawning external shells or stealing fullscreen game focus.

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use auraforge_engine::supervisor::{EngineUiSnapshot, SlotSnapshot};

const WIN32_TOOLTIP_MAX_CHARS: usize = 120;
const HYSTERESIS_RECOVERY_MARGIN: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowBatteryEvent {
    pub controller_key: String,
    pub controller_label: String,
    pub battery_pct: u8,
    pub is_bluetooth: bool,
}

fn is_charging_or_full(battery_state: &str) -> bool {
    let low = battery_state.trim().to_ascii_lowercase();
    if low.contains("discharg") || low.contains("not charg") {
        return false;
    }
    low.contains("charg") || low.contains("full")
}

fn is_unknown_zero_packet(pct: u8, battery_state: &str) -> bool {
    if pct > 0 {
        return false;
    }
    let low = battery_state.trim().to_ascii_lowercase();
    low.is_empty() || low.contains("unknown") || low.contains("init")
}

fn short_model_name(slot: &SlotSnapshot) -> String {
    let name = if !slot.display_name.trim().is_empty() {
        slot.display_name.trim()
    } else if !slot.model_name.trim().is_empty() {
        slot.model_name.trim()
    } else {
        "Controller"
    };
    let compact = name
        .replace("Sony ", "")
        .replace("Wireless Controller", "Controller");
    compact.trim().to_string()
}

fn clamp_tooltip(mut s: String) -> String {
    if s.chars().count() <= WIN32_TOOLTIP_MAX_CHARS {
        return s;
    }
    s = s.chars().take(WIN32_TOOLTIP_MAX_CHARS - 3).collect();
    s.push_str("...");
    s
}

/// Builds the live system tray hover text (shows battery %, transport & LOW marker when <= threshold).
pub fn format_tray_tooltip(snap: &EngineUiSnapshot, low_threshold_pct: u8) -> String {
    let thresh = low_threshold_pct.clamp(5, 50);
    if snap.connected_slots.is_empty() {
        return "AURAForge v3.0 - Standby (No Controller)\nLeft-click: Open | Right-click: Menu"
            .to_string();
    }

    if snap.connected_slots.len() == 1 {
        let s = &snap.connected_slots[0];
        let name = short_model_name(s);
        let link = if s.is_bluetooth { "BT" } else { "USB" };
        let charging = is_charging_or_full(&s.battery_state);
        let low_tag = if !charging
            && !is_unknown_zero_packet(s.battery_pct, &s.battery_state)
            && s.battery_pct <= thresh
        {
            " LOW"
        } else {
            ""
        };
        let state_txt = if charging {
            "Charging"
        } else if !low_tag.is_empty() {
            "Low Battery"
        } else {
            "Active"
        };
        return clamp_tooltip(format!(
            "AURAForge - {name}: {}%{low_tag} ({link}, {state_txt})\nLeft-click: Open | Right-click: Menu",
            s.battery_pct
        ));
    }

    let mut parts = Vec::with_capacity(snap.connected_slots.len());
    for s in &snap.connected_slots {
        let name = short_model_name(s);
        let link = if s.is_bluetooth { "BT" } else { "USB" };
        let charging = is_charging_or_full(&s.battery_state);
        let tag = if charging {
            "+"
        } else if !is_unknown_zero_packet(s.battery_pct, &s.battery_state)
            && s.battery_pct <= thresh
        {
            " LOW"
        } else {
            ""
        };
        parts.push(format!(
            "P{} {name}: {}%{tag} ({link})",
            s.slot_index + 1,
            s.battery_pct
        ));
    }
    clamp_tooltip(format!("AURAForge - {}", parts.join(" | ")))
}

#[derive(Debug, Default)]
pub struct BatteryAlertMonitor {
    alerted_keys: HashSet<String>,
}

impl BatteryAlertMonitor {
    /// Evaluates current controller battery levels and returns newly triggered low-battery events.
    pub fn evaluate(
        &mut self,
        snap: &EngineUiSnapshot,
        enabled: bool,
        threshold_pct: u8,
    ) -> Vec<LowBatteryEvent> {
        let thresh = threshold_pct.clamp(5, 50);
        let recovery = thresh.saturating_add(HYSTERESIS_RECOVERY_MARGIN);

        let mut active_keys = HashSet::with_capacity(snap.connected_slots.len());
        let mut events = Vec::new();

        for s in &snap.connected_slots {
            let key = if !s.id_key.trim().is_empty() {
                s.id_key.clone()
            } else {
                format!("slot_{}", s.slot_index)
            };
            active_keys.insert(key.clone());

            let charging = is_charging_or_full(&s.battery_state);
            if charging || s.battery_pct > recovery {
                self.alerted_keys.remove(&key);
                continue;
            }

            if !enabled || is_unknown_zero_packet(s.battery_pct, &s.battery_state) {
                continue;
            }

            if s.battery_pct <= thresh && self.alerted_keys.insert(key.clone()) {
                events.push(LowBatteryEvent {
                    controller_key: key,
                    controller_label: format!(
                        "{} (Slot {})",
                        short_model_name(s),
                        s.slot_index + 1
                    ),
                    battery_pct: s.battery_pct,
                    is_bluetooth: s.is_bluetooth,
                });
            }
        }

        // Clear disconnected controllers so they can alert again if reconnected still low later
        self.alerted_keys.retain(|k| active_keys.contains(k));
        events
    }
}

// ---------------- NATIVE WIN32 NON-BLOCKING BALLOON/TOAST NOTIFICATION ----------------

const NIM_ADD: u32 = 0x0000_0000;
const NIM_DELETE: u32 = 0x0000_0002;
const NIF_ICON: u32 = 0x0000_0002;
const NIF_TIP: u32 = 0x0000_0004;
const NIF_INFO: u32 = 0x0000_0010;
const NIIF_WARNING: u32 = 0x0000_0002;
const IDI_WARNING: *const u16 = 32515 as *const u16;

static NEXT_NOTIFY_ID: AtomicU32 = AtomicU32::new(0xAF63);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    h_wnd: *mut c_void,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: *mut c_void,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: WinGuid,
    h_balloon_icon: *mut c_void,
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: *mut c_void,
        h_menu: *mut c_void,
        h_instance: *mut c_void,
        lp_param: *mut c_void,
    ) -> *mut c_void;
    fn DestroyWindow(h_wnd: *mut c_void) -> i32;
    fn LoadIconW(h_instance: *mut c_void, lp_icon_name: *const u16) -> *mut c_void;
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide_trunc<const N: usize>(src: &str, dst: &mut [u16; N]) {
    dst.fill(0);
    for (i, u) in src.encode_utf16().take(N.saturating_sub(1)).enumerate() {
        dst[i] = u;
    }
}

/// Spawns a lightweight background worker to display a native Windows 11 notification
/// without blocking the UI or stealing focus from fullscreen games.
pub fn send_windows_low_battery_notification(controller_label: &str, battery_pct: u8) {
    let title = "AURAForge - Low Controller Battery".to_string();
    let body = format!(
        "{controller_label} is at {battery_pct}% battery. Connect a USB-C cable soon to avoid disconnect."
    );
    let notify_id = NEXT_NOTIFY_ID.fetch_add(1, Ordering::Relaxed);

    let _ = thread::Builder::new()
        .name("auraforge-win-notify".to_string())
        .spawn(move || {
            let class_w = wide_z("STATIC");
            let win_w = wide_z("AURAForge_BatteryNotify");
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_w.as_ptr(),
                    win_w.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if hwnd.is_null() {
                return;
            }

            let h_icon = unsafe { LoadIconW(null_mut(), IDI_WARNING) };
            let mut nid = NotifyIconDataW {
                cb_size: std::mem::size_of::<NotifyIconDataW>() as u32,
                h_wnd: hwnd,
                u_id: notify_id,
                u_flags: NIF_ICON | NIF_TIP | NIF_INFO,
                u_callback_message: 0,
                h_icon,
                sz_tip: [0; 128],
                dw_state: 0,
                dw_state_mask: 0,
                sz_info: [0; 256],
                u_timeout_or_version: 8_000,
                sz_info_title: [0; 64],
                dw_info_flags: NIIF_WARNING,
                guid_item: WinGuid::default(),
                h_balloon_icon: null_mut(),
            };
            copy_wide_trunc("AURAForge Battery Alert", &mut nid.sz_tip);
            copy_wide_trunc(&title, &mut nid.sz_info_title);
            copy_wide_trunc(&body, &mut nid.sz_info);

            let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid as *const NotifyIconDataW) };
            if added != 0 {
                // Keep the icon registered briefly so Windows 11 Action Center finishes showing the toast
                thread::sleep(Duration::from_secs(9));
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid as *const NotifyIconDataW);
                }
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use auraforge_engine::qc_reports::{QcCertificate, RepairShopMetadata};

    fn make_slot(slot_index: usize, id_key: &str, name: &str, pct: u8, state: &str, bt: bool) -> SlotSnapshot {
        let mut s = QcCertificate::build_untested_placeholder(RepairShopMetadata::default()).slot;
        s.slot_index = slot_index;
        s.id_key = id_key.to_string();
        s.display_name = name.to_string();
        s.model_name = name.to_string();
        s.battery_pct = pct;
        s.battery_state = state.to_string();
        s.is_bluetooth = bt;
        s
    }

    #[test]
    fn notify_icon_data_w_matches_win64_abi_size() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<NotifyIconDataW>(), 976);
    }

    #[test]
    fn tray_tooltip_formats_standby_single_and_multi_pad_within_win32_limit() {
        let mut snap = EngineUiSnapshot::default();
        let standby = format_tray_tooltip(&snap, 20);
        assert!(standby.contains("Standby"));
        assert!(standby.chars().count() <= WIN32_TOOLTIP_MAX_CHARS);

        snap.connected_slots = vec![make_slot(0, "pad_a", "Sony DualSense", 75, "Discharging", true)];
        let single = format_tray_tooltip(&snap, 20);
        assert!(single.contains("DualSense: 75%"));
        assert!(single.contains("BT"));
        assert!(!single.contains("LOW"));
        assert!(single.chars().count() <= WIN32_TOOLTIP_MAX_CHARS);

        snap.connected_slots = vec![
            make_slot(0, "pad_a", "Sony DualSense Edge", 18, "Discharging", true),
            make_slot(1, "pad_b", "Sony DualShock 4", 90, "Charging", false),
            make_slot(2, "pad_c", "Sony DualSense Custom Long Name", 55, "Discharging", true),
        ];
        let multi = format_tray_tooltip(&snap, 20);
        assert!(multi.contains("18% LOW"));
        assert!(multi.contains("90%+"));
        assert!(multi.chars().count() <= WIN32_TOOLTIP_MAX_CHARS);
    }

    #[test]
    fn low_battery_monitor_triggers_once_and_resets_on_charge_recovery_or_disconnect() {
        assert!(!is_charging_or_full("Discharging"));
        assert!(!is_charging_or_full("Not Charging"));
        assert!(is_charging_or_full("Charging"));
        assert!(is_charging_or_full("Full"));

        let mut mon = BatteryAlertMonitor::default();
        let mut snap = EngineUiSnapshot::default();

        // 1. Healthy battery (50%) -> no alert
        snap.connected_slots = vec![make_slot(0, "pad_1", "Sony DualSense", 50, "Discharging", true)];
        assert!(mon.evaluate(&snap, true, 20).is_empty());

        // 2. Drops to 20% -> fires exactly once
        snap.connected_slots[0].battery_pct = 20;
        let ev1 = mon.evaluate(&snap, true, 20);
        assert_eq!(ev1.len(), 1);
        assert_eq!(ev1[0].battery_pct, 20);

        // 3. Stays at 18% and fluctuates to 22% (within hysteresis 25%) -> does not spam
        snap.connected_slots[0].battery_pct = 18;
        assert!(mon.evaluate(&snap, true, 20).is_empty());
        snap.connected_slots[0].battery_pct = 22;
        assert!(mon.evaluate(&snap, true, 20).is_empty());

        // 4. Plugged in to charge -> resets latch; later drops back to 19% discharging -> fires again
        snap.connected_slots[0].battery_state = "Charging".to_string();
        assert!(mon.evaluate(&snap, true, 20).is_empty());
        snap.connected_slots[0].battery_state = "Discharging".to_string();
        snap.connected_slots[0].battery_pct = 19;
        let ev2 = mon.evaluate(&snap, true, 20);
        assert_eq!(ev2.len(), 1);
        assert_eq!(ev2[0].battery_pct, 19);

        // 5. Disconnect resets latch; reconnecting while alerts disabled does not fire
        snap.connected_slots.clear();
        assert!(mon.evaluate(&snap, true, 20).is_empty());
        snap.connected_slots = vec![make_slot(0, "pad_1", "Sony DualSense", 15, "Discharging", true)];
        assert!(mon.evaluate(&snap, false, 20).is_empty());
        assert_eq!(mon.evaluate(&snap, true, 20).len(), 1);
    }

    #[test]
    fn low_battery_monitor_ignores_unknown_zero_percent_boot_packet() {
        let mut mon = BatteryAlertMonitor::default();
        let mut snap = EngineUiSnapshot::default();
        snap.connected_slots = vec![make_slot(0, "pad_boot", "Sony DualSense", 0, "Unknown", true)];
        assert!(mon.evaluate(&snap, true, 20).is_empty());
    }
}