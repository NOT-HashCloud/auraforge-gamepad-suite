//! DSX v2 / v3.1 Compatible UDP Game Mod Server (`auraforge-engine::dsx_udp`):
//! - Listens on `127.0.0.1:6969` (or custom port / ephemeral port `0` in tests).
//! - Writes both `C:\Temp\DualSenseX\DualSenseX_PortNumber.txt` (DSX v2 mods) and
//!   `%LOCALAPPDATA%\DSX\DSX_UDP_PortNumber.txt` (DSX v3.1+ mods) for automatic mod discovery.
//! - Parses case-insensitive numeric & string DSX JSON packets (`TriggerUpdate`, `RGBUpdate`,
//!   `PlayerLED`, `TriggerThreshold`, `MicLED`, `PlayerLEDNewRevision`, `ResetToUserSettings`).
//! - Sends the expected JSON status acknowledgment packet back to bidirectional mods.
//! - Auto-expires game overrides after `1.5s` of UDP silence so triggers & LEDs revert to user profile.

use std::fs;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;
use auraforge_protocol::dualsense::MicLedMode;
use auraforge_protocol::triggers::TriggerEffect;
use serde::Serialize;
use serde_json::Value;

use crate::supervisor::MAX_CONTROLLER_SLOTS;

pub const DEFAULT_DSX_UDP_PORT: u16 = 6969;
pub const DEFAULT_MOD_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DsxTriggerSide {
    Left,
    Right,
    Both,
}

/// Decoded single instruction inside a DSX UDP JSON packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DsxInstruction {
    TriggerUpdate {
        pad_index: usize,
        side: DsxTriggerSide,
        effect: TriggerEffect,
    },
    RgbUpdate {
        pad_index: usize,
        rgb: [u8; 3],
    },
    PlayerLed {
        pad_index: usize,
        led_count: u8,
    },
    TriggerThreshold {
        pad_index: usize,
        side: DsxTriggerSide,
        threshold: u8,
    },
    MicLed {
        pad_index: usize,
        mode: MicLedMode,
    },
    ResetToUserSettings {
        pad_index: usize,
    },
}

/// Active temporary override state applied by a running DSX game mod on one controller slot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DsxSlotOverride {
    pub active: bool,
    pub l2_effect: Option<TriggerEffect>,
    pub r2_effect: Option<TriggerEffect>,
    pub rgb: Option<[u8; 3]>,
    pub player_leds_count: Option<u8>,
    pub mic_led: Option<MicLedMode>,
    pub l2_threshold_u8: Option<u8>,
    pub r2_threshold_u8: Option<u8>,
    pub last_packet_at: Option<Instant>,
}

impl DsxSlotOverride {
    pub fn is_live(&self, now: Instant, timeout: Duration) -> bool {
        self.active
            && self
                .last_packet_at
                .map(|ts| now.saturating_duration_since(ts) <= timeout)
                .unwrap_or(false)
    }
}

/// Immutable 4-slot DSX override snapshot shared lock-free via `ArcSwap`.
#[derive(Debug, Clone, Default)]
pub struct DsxOverrideSnapshot {
    pub slots: [DsxSlotOverride; MAX_CONTROLLER_SLOTS],
    pub packets_received: u64,
}

impl DsxOverrideSnapshot {
    pub fn any_live(&self, now: Instant, timeout: Duration) -> bool {
        self.slots.iter().any(|s| s.is_live(now, timeout))
    }
}

#[derive(Debug, Serialize)]
struct DsxUdpReply<'a> {
    #[serde(rename = "Status")]
    status: &'a str,
    #[serde(rename = "TimeReceived")]
    time_received: String,
    #[serde(rename = "isControllerConnected")]
    is_controller_connected: bool,
    #[serde(rename = "BatteryLevel")]
    battery_level: u8,
}

/// Background non-blocking DSX UDP Game Mod listener.
pub struct DsxUdpServer {
    bound_port: u16,
    overrides: Arc<ArcSwap<DsxOverrideSnapshot>>,
    pad_connected: Arc<AtomicBool>,
    pad_battery_pct: Arc<AtomicU8>,
    watchdog_timeout: Duration,
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl DsxUdpServer {
    /// Starts the DSX UDP server on `127.0.0.1:<port>` (`6969` default; `0` binds an OS ephemeral port).
    pub fn start(
        port: u16,
        write_discovery_files: bool,
        watchdog_timeout: Duration,
    ) -> Result<Self, String> {
        let socket = UdpSocket::bind(("127.0.0.1", port))
            .map_err(|e| format!("Failed to bind DSX UDP 127.0.0.1:{port}: {e}"))?;
        let actual_port = socket
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(port);
        socket
            .set_read_timeout(Some(Duration::from_millis(75)))
            .map_err(|e| format!("UDP set_read_timeout failed: {e}"))?;

        if write_discovery_files {
            write_dsx_port_discovery_files(actual_port);
        }

        let overrides = Arc::new(ArcSwap::from_pointee(DsxOverrideSnapshot::default()));
        let pad_connected = Arc::new(AtomicBool::new(false));
        let pad_battery_pct = Arc::new(AtomicU8::new(100));
        let running = Arc::new(AtomicBool::new(true));

        let ov_clone = Arc::clone(&overrides);
        let conn_clone = Arc::clone(&pad_connected);
        let bat_clone = Arc::clone(&pad_battery_pct);
        let run_clone = Arc::clone(&running);

        let worker = thread::spawn(move || {
            run_udp_loop(
                socket,
                ov_clone,
                conn_clone,
                bat_clone,
                watchdog_timeout,
                run_clone,
            );
        });

        Ok(Self {
            bound_port: actual_port,
            overrides,
            pad_connected,
            pad_battery_pct,
            watchdog_timeout,
            running,
            worker: Some(worker),
        })
    }

    pub fn port(&self) -> u16 {
        self.bound_port
    }

    pub fn watchdog_timeout(&self) -> Duration {
        self.watchdog_timeout
    }

    /// Lock-free read of current mod overrides across all 4 controller slots.
    pub fn snapshot(&self) -> Arc<DsxOverrideSnapshot> {
        self.overrides.load_full()
    }

    /// Updates live controller presence & battery percentage reported back to bidirectional DSX mods.
    pub fn sync_telemetry_for_replies(&self, connected: bool, battery_pct: u8) {
        self.pad_connected.store(connected, Ordering::Relaxed);
        self.pad_battery_pct
            .store(battery_pct.min(100), Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        if self.running.swap(false, Ordering::SeqCst) {
            if let Some(jh) = self.worker.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for DsxUdpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Writes DSX v2 (`C:\Temp\DualSenseX\DualSenseX_PortNumber.txt`) and v3.1 (`%LOCALAPPDATA%\DSX\DSX_UDP_PortNumber.txt`) port files.
pub fn write_dsx_port_discovery_files(port: u16) {
    let port_txt = port.to_string();

    // 1. DSX v2 legacy discovery path
    let legacy_dir = PathBuf::from(r"C:\Temp\DualSenseX");
    if fs::create_dir_all(&legacy_dir).is_ok() {
        let _ = fs::write(legacy_dir.join("DualSenseX_PortNumber.txt"), &port_txt);
    }

    // 2. DSX v3.1+ discovery path
    if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
        let v3_dir = PathBuf::from(local_appdata).join("DSX");
        if fs::create_dir_all(&v3_dir).is_ok() {
            let _ = fs::write(v3_dir.join("DSX_UDP_PortNumber.txt"), &port_txt);
        }
    }
}

fn run_udp_loop(
    socket: UdpSocket,
    overrides_swap: Arc<ArcSwap<DsxOverrideSnapshot>>,
    pad_connected: Arc<AtomicBool>,
    pad_battery: Arc<AtomicU8>,
    watchdog_timeout: Duration,
    running: Arc<AtomicBool>,
) {
    let mut state = DsxOverrideSnapshot::default();
    let mut recv_buf = [0u8; 8192];

    while running.load(Ordering::Relaxed) {
        match socket.recv_from(&mut recv_buf) {
            Ok((n, peer)) if n > 0 => {
                let now = Instant::now();
                if let Ok(txt) = std::str::from_utf8(&recv_buf[..n]) {
                    if let Ok(instructions) = parse_dsx_packet_json(txt) {
                        state.packets_received = state.packets_received.saturating_add(1);
                        apply_instructions(&mut state, &instructions, now);
                        overrides_swap.store(Arc::new(state.clone()));

                        let unix_sec = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let reply = DsxUdpReply {
                            status: "DSX Received UDP Instructions",
                            time_received: format!("unix:{unix_sec}"),
                            is_controller_connected: pad_connected.load(Ordering::Relaxed),
                            battery_level: pad_battery.load(Ordering::Relaxed),
                        };
                        if let Ok(reply_json) = serde_json::to_string(&reply) {
                            let _ = socket.send_to(reply_json.as_bytes(), peer);
                        }
                    }
                }
            }
            Ok(_) => {}
            Err(_) => {
                // Read timeout: check if any active slot override expired past `watchdog_timeout`
                let now = Instant::now();
                let mut expired_any = false;
                for slot in &mut state.slots {
                    if slot.active && !slot.is_live(now, watchdog_timeout) {
                        *slot = DsxSlotOverride::default();
                        expired_any = true;
                    }
                }
                if expired_any {
                    overrides_swap.store(Arc::new(state.clone()));
                }
            }
        }
    }
}

fn apply_instructions(
    state: &mut DsxOverrideSnapshot,
    instructions: &[DsxInstruction],
    now: Instant,
) {
    for inst in instructions {
        match *inst {
            DsxInstruction::TriggerUpdate {
                pad_index,
                side,
                effect,
            } => {
                if let Some(slot) = state.slots.get_mut(pad_index) {
                    slot.active = true;
                    slot.last_packet_at = Some(now);
                    match side {
                        DsxTriggerSide::Left => slot.l2_effect = Some(effect),
                        DsxTriggerSide::Right => slot.r2_effect = Some(effect),
                        DsxTriggerSide::Both => {
                            slot.l2_effect = Some(effect);
                            slot.r2_effect = Some(effect);
                        }
                    }
                }
            }
            DsxInstruction::RgbUpdate { pad_index, rgb } => {
                if let Some(slot) = state.slots.get_mut(pad_index) {
                    slot.active = true;
                    slot.last_packet_at = Some(now);
                    slot.rgb = Some(rgb);
                }
            }
            DsxInstruction::PlayerLed {
                pad_index,
                led_count,
            } => {
                if let Some(slot) = state.slots.get_mut(pad_index) {
                    slot.active = true;
                    slot.last_packet_at = Some(now);
                    slot.player_leds_count = Some(led_count.min(5));
                }
            }
            DsxInstruction::TriggerThreshold {
                pad_index,
                side,
                threshold,
            } => {
                if let Some(slot) = state.slots.get_mut(pad_index) {
                    slot.active = true;
                    slot.last_packet_at = Some(now);
                    match side {
                        DsxTriggerSide::Left => slot.l2_threshold_u8 = Some(threshold),
                        DsxTriggerSide::Right => slot.r2_threshold_u8 = Some(threshold),
                        DsxTriggerSide::Both => {
                            slot.l2_threshold_u8 = Some(threshold);
                            slot.r2_threshold_u8 = Some(threshold);
                        }
                    }
                }
            }
            DsxInstruction::MicLed { pad_index, mode } => {
                if let Some(slot) = state.slots.get_mut(pad_index) {
                    slot.active = true;
                    slot.last_packet_at = Some(now);
                    slot.mic_led = Some(mode);
                }
            }
            DsxInstruction::ResetToUserSettings { pad_index } => {
                if let Some(slot) = state.slots.get_mut(pad_index) {
                    *slot = DsxSlotOverride::default();
                }
            }
        }
    }
}

fn val_to_u8(v: &Value) -> Option<u8> {
    if let Some(n) = v.as_u64() {
        Some(n.min(255) as u8)
    } else if let Some(i) = v.as_i64() {
        Some(i.clamp(0, 255) as u8)
    } else if let Some(b) = v.as_bool() {
        Some(u8::from(b))
    } else if let Some(s) = v.as_str() {
        s.trim().parse::<u16>().ok().map(|n| n.min(255) as u8)
    } else {
        None
    }
}

fn parse_trigger_side(v: &Value) -> Option<DsxTriggerSide> {
    if let Some(n) = val_to_u8(v) {
        return match n {
            1 => Some(DsxTriggerSide::Left),
            2 => Some(DsxTriggerSide::Right),
            3 => Some(DsxTriggerSide::Both),
            _ => None,
        };
    }
    let s = v.as_str()?.trim().to_ascii_lowercase();
    match s.as_str() {
        "left" | "l2" => Some(DsxTriggerSide::Left),
        "right" | "r2" => Some(DsxTriggerSide::Right),
        "both" | "all" => Some(DsxTriggerSide::Both),
        _ => None,
    }
}

/// Parses a DSX UDP JSON packet into validated `DsxInstruction` commands.
pub fn parse_dsx_packet_json(json_str: &str) -> Result<Vec<DsxInstruction>, String> {
    let root: Value =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid DSX UDP JSON: {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| "DSX packet root must be a JSON object".to_string())?;

    let arr = obj
        .get("instructions")
        .or_else(|| obj.get("Instructions"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Missing 'instructions' array".to_string())?;

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(iobj) = item.as_object() else {
            continue;
        };
        let Some(kind_val) = iobj.get("type").or_else(|| iobj.get("Type")) else {
            continue;
        };
        let params = iobj
            .get("parameters")
            .or_else(|| iobj.get("Parameters"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let pad_index = params
            .first()
            .and_then(val_to_u8)
            .unwrap_or(0)
            .min((MAX_CONTROLLER_SLOTS - 1) as u8) as usize;

        let kind_id: u8 = if let Some(n) = val_to_u8(kind_val) {
            n
        } else if let Some(s) = kind_val.as_str() {
            match s.trim().to_ascii_lowercase().as_str() {
                "triggerupdate" => 1,
                "rgbupdate" => 2,
                "playerled" => 3,
                "triggerthreshold" => 4,
                "micled" => 5,
                "playerlednewrevision" => 6,
                "resettousersettings" => 7,
                _ => 0,
            }
        } else {
            0
        };

        match kind_id {
            1 => {
                // TriggerUpdate: [padIndex, triggerSide, triggerMode, ...effectParams]
                if params.len() < 3 {
                    continue;
                }
                let Some(side) = parse_trigger_side(&params[1]) else {
                    continue;
                };
                let extra: Vec<u8> = params.iter().skip(3).filter_map(val_to_u8).collect();
                let effect = if let Some(mode_id) = val_to_u8(&params[2]) {
                    TriggerEffect::from_dsx_udp(mode_id, &extra)
                } else if let Some(mode_str) = params[2].as_str() {
                    if mode_str.trim().eq_ignore_ascii_case("CustomTriggerValue") {
                        TriggerEffect::from_dsx_udp(12, &extra)
                    } else {
                        TriggerEffect::preset_by_name(mode_str)
                    }
                } else {
                    TriggerEffect::Off
                };
                out.push(DsxInstruction::TriggerUpdate {
                    pad_index,
                    side,
                    effect,
                });
            }
            2 => {
                // RGBUpdate: [padIndex, r, g, b]
                if params.len() >= 4 {
                    let r = val_to_u8(&params[1]).unwrap_or(0);
                    let g = val_to_u8(&params[2]).unwrap_or(0);
                    let b = val_to_u8(&params[3]).unwrap_or(0);
                    out.push(DsxInstruction::RgbUpdate {
                        pad_index,
                        rgb: [r, g, b],
                    });
                }
            }
            3 => {
                // PlayerLED: either [padIndex, b0, b1, b2, b3, b4] or [padIndex, count]
                let led_count = if params.len() >= 6 {
                    params[1..6]
                        .iter()
                        .filter(|v| val_to_u8(v).unwrap_or(0) > 0)
                        .count() as u8
                } else {
                    params.get(1).and_then(val_to_u8).unwrap_or(1).min(5)
                };
                out.push(DsxInstruction::PlayerLed {
                    pad_index,
                    led_count,
                });
            }
            4 => {
                if params.len() >= 3 {
                    if let Some(side) = parse_trigger_side(&params[1]) {
                        let threshold = val_to_u8(&params[2]).unwrap_or(0);
                        out.push(DsxInstruction::TriggerThreshold {
                            pad_index,
                            side,
                            threshold,
                        });
                    }
                }
            }
            5 => {
                // MicLED: [padIndex, 0=Off | 1=On | 2=Pulse]
                if let Some(mv) = params.get(1) {
                    let mode = if let Some(n) = val_to_u8(mv) {
                        match n {
                            1 => MicLedMode::SolidOrange,
                            2 => MicLedMode::PulseOrange,
                            _ => MicLedMode::Off,
                        }
                    } else if let Some(s) = mv.as_str() {
                        match s.trim().to_ascii_lowercase().as_str() {
                            "on" | "solid" => MicLedMode::SolidOrange,
                            "pulse" => MicLedMode::PulseOrange,
                            _ => MicLedMode::Off,
                        }
                    } else {
                        MicLedMode::Off
                    };
                    out.push(DsxInstruction::MicLed { pad_index, mode });
                }
            }
            6 => {
                // PlayerLEDNewRevision: 0=One .. 4=Five, 5=AllOff
                if let Some(rev) = params.get(1).and_then(val_to_u8) {
                    let led_count = if rev >= 5 { 0 } else { rev + 1 };
                    out.push(DsxInstruction::PlayerLed {
                        pad_index,
                        led_count,
                    });
                }
            }
            7 => {
                out.push(DsxInstruction::ResetToUserSettings { pad_index });
            }
            _ => {}
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsx_udp_server_roundtrips_json_replies_and_auto_expires_on_watchdog() {
        let mut server = DsxUdpServer::start(0, false, Duration::from_millis(160))
            .expect("bind ephemeral DSX UDP server");
        server.sync_telemetry_for_replies(true, 85);

        let client = UdpSocket::bind("127.0.0.1:0").expect("bind UDP test client");
        client
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();

        let pkt = r#"{
            "Instructions": [
                { "type": 1, "parameters": [0, 2, 16, 2, 6, 8] },
                { "type": "RGBUpdate", "parameters": [0, 255, 40, 10] },
                { "type": 5, "parameters": [0, "Pulse"] }
            ]
        }"#;
        client
            .send_to(pkt.as_bytes(), ("127.0.0.1", server.port()))
            .expect("send DSX UDP packet");

        let mut reply_buf = [0u8; 1024];
        let (n, _) = client
            .recv_from(&mut reply_buf)
            .expect("receive DSX UDP JSON reply");
        let reply_str = std::str::from_utf8(&reply_buf[..n]).unwrap();
        assert!(reply_str.contains("\"isControllerConnected\":true"));
        assert!(reply_str.contains("\"BatteryLevel\":85"));

        let snap = server.snapshot();
        assert_eq!(snap.packets_received, 1);
        let slot0 = &snap.slots[0];
        assert!(slot0.active);
        assert_eq!(
            slot0.r2_effect.as_ref().map(|e| e.mode_name()),
            Some("Weapon")
        );
        assert_eq!(slot0.rgb, Some([255, 40, 10]));
        assert_eq!(slot0.mic_led, Some(MicLedMode::PulseOrange));

        // Wait past 160 ms watchdog -> override auto-expires back to user profile
        thread::sleep(Duration::from_millis(290));
        let expired = server.snapshot();
        assert!(!expired.slots[0].active);

        server.stop();
    }
}