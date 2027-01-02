//! Privacy-Safe Support Report Exporter (`auraforge-app::support_report`, FIX #62):
//! - Bundles kernel driver health, connected/remembered controllers, profiles, Audio Doctor,
//!   DSX UDP state, and recent notices into a single `.txt` file.
//! - Redacts Windows user-profile paths (`<USER_DIR>`), masks 6-byte MAC addresses to OUI-only
//!   (`AA:BB:CC:**:**:**`), and omits custom controller nicknames so reports are safe to share.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use auraforge_engine::supervisor::EngineUiSnapshot;

use crate::theme::UiThemeConfig;

pub fn get_support_reports_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Documents")
        .join("AURAForge")
        .join("Support_Reports")
}

pub fn open_folder_in_explorer(dir: &Path) {
    let _ = fs::create_dir_all(dir);
    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
}

/// Masks colon- or dash-separated 6-byte MAC addresses (`AA:BB:CC:DD:EE:FF` -> `AA:BB:CC:**:**:**`).
pub fn mask_mac_addresses_in_text(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0usize;

    while i < len {
        if i + 17 <= len {
            let sep = bytes[i + 2];
            if (sep == b':' || sep == b'-')
                && bytes[i + 5] == sep
                && bytes[i + 8] == sep
                && bytes[i + 11] == sep
                && bytes[i + 14] == sep
                && [0, 1, 3, 4, 6, 7, 9, 10, 12, 13, 15, 16]
                    .iter()
                    .all(|&off| bytes[i + off].is_ascii_hexdigit())
            {
                let prev_hex = i > 0 && bytes[i - 1].is_ascii_hexdigit();
                let next_hex = i + 17 < len && bytes[i + 17].is_ascii_hexdigit();
                if !prev_hex && !next_hex {
                    let oui = &input[i..i + 8].to_ascii_uppercase().replace('-', ":");
                    out.push_str(&oui);
                    out.push_str(":**:**:**");
                    i += 17;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Replaces Windows user-profile directory prefixes (`X:\Users\<name>` or `X:/Users/<name>`) with `<USER_DIR>`.
pub fn redact_user_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut i = 0usize;

    while i < n {
        if i + 9 <= n
            && chars[i].is_ascii_alphabetic()
            && chars[i + 1] == ':'
            && (chars[i + 2] == '\\' || chars[i + 2] == '/')
            && chars[i + 3].eq_ignore_ascii_case(&'u')
            && chars[i + 4].eq_ignore_ascii_case(&'s')
            && chars[i + 5].eq_ignore_ascii_case(&'e')
            && chars[i + 6].eq_ignore_ascii_case(&'r')
            && chars[i + 7].eq_ignore_ascii_case(&'s')
            && (chars[i + 8] == '\\' || chars[i + 8] == '/')
        {
            out.push_str("<USER_DIR>");
            i += 9;
            while i < n && chars[i] != '\\' && chars[i] != '/' && !chars[i].is_whitespace() {
                i += 1;
            }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn redact_personal_data(input: &str) -> String {
    let step1 = redact_user_paths(input);
    mask_mac_addresses_in_text(&step1)
}

pub fn mask_controller_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("Unavailable") {
        return "Unavailable".to_string();
    }
    let masked = redact_personal_data(trimmed);
    if masked.len() == 12 && masked.chars().all(|c| c.is_ascii_hexdigit()) {
        let up = masked.to_ascii_uppercase();
        return format!("{}:{}:{}:**:**:**", &up[0..2], &up[2..4], &up[4..6]);
    }
    masked
}

pub fn build_redacted_support_report(
    snap: &EngineUiSnapshot,
    theme_cfg: &UiThemeConfig,
    generated_unix_sec: u64,
) -> String {
    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        "================================================================"
    );
    let _ = writeln!(
        out,
        " AURAForge Gamepad Suite v{} - Support Report (Redacted)",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(
        out,
        "================================================================"
    );
    let _ = writeln!(out, "Generated (Unix UTC) : {}", generated_unix_sec);
    let _ = writeln!(
        out,
        "Platform / Arch      : {} / {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(
        out,
        "Renderer             : DirectX 12 (egui-wgpu, 0-VRAM Tray Shell)"
    );
    let _ = writeln!(
        out,
        "UI Theme / Scale     : {} | {} | {:.0}%",
        theme_cfg.surface.label(),
        theme_cfg.accent_choice.label(),
        theme_cfg.text_scale * 100.0
    );
    let _ = writeln!(out);

    let _ = writeln!(out, "[1] KERNEL DRIVERS & HID ENDPOINTS");
    let _ = writeln!(
        out,
        "  ViGEmBus           : {}",
        if snap.driver_health.vigembus_ready {
            "READY"
        } else {
            "MISSING"
        }
    );
    let _ = writeln!(
        out,
        "  HidHide            : {} ({})",
        if snap.driver_health.hidhide_installed {
            "INSTALLED"
        } else {
            "NOT INSTALLED"
        },
        redact_personal_data(&snap.driver_health.hidhide_status)
    );
    let _ = writeln!(
        out,
        "  Sony HID Endpoints : {} USB | {} Bluetooth",
        snap.driver_health.usb_endpoints_seen, snap.driver_health.bt_endpoints_seen
    );
    let _ = writeln!(out);

    let _ = writeln!(
        out,
        "[2] CONNECTED CONTROLLERS ({})",
        snap.connected_slots.len()
    );
    if snap.connected_slots.is_empty() {
        let _ = writeln!(out, "  (Standby Mode - no physical Sony controller attached)");
    } else {
        for s in &snap.connected_slots {
            let transport = if s.is_bluetooth { "Bluetooth" } else { "USB" };
            let _ = writeln!(
                out,
                "  - Slot {} | {} (PID 0x{:04X}) | {}",
                s.slot_index + 1,
                s.model_name,
                s.pid,
                transport
            );
            let _ = writeln!(
                out,
                "      ID / MAC       : {} / {}",
                mask_controller_id(&s.id_key),
                mask_controller_id(&s.mac_address)
            );
            let _ = writeln!(
                out,
                "      Hardware       : Board {} | FW {} | Battery {}% ({})",
                s.board_revision, s.firmware_str, s.battery_pct, s.battery_state
            );
            let _ = writeln!(
                out,
                "      Polling        : {:.1} Hz | Host Jitter {:.2} ms | Sensor Clock {:.2} ms",
                s.polling.avg_hz, s.polling.host_jitter_ms, s.polling.sensor_clock_mean_ms
            );
            let _ = writeln!(
                out,
                "      Virtual Pad    : {} ({}) | Profile: {}",
                if s.virtual_pad_active {
                    "ACTIVE"
                } else {
                    "STOPPED"
                },
                s.virtual_target_label,
                redact_personal_data(&s.active_profile_name)
            );
            let _ = writeln!(
                out,
                "      Calibration    : {:?} | Recommended DZ {}%",
                s.stick_calibration_stage, s.recommended_deadzone_pct
            );
            if !s.status_message.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "      Status         : {}",
                    redact_personal_data(&s.status_message)
                );
            }
            if !s.transport_hint.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "      Transport Hint : {}",
                    redact_personal_data(&s.transport_hint)
                );
            }
        }
    }
    let _ = writeln!(out);

    let _ = writeln!(
        out,
        "[3] REMEMBERED CONTROLLERS ({})",
        snap.known_controllers.len()
    );
    if snap.known_controllers.is_empty() {
        let _ = writeln!(out, "  (None registered yet)");
    } else {
        for rec in &snap.known_controllers {
            let _ = writeln!(
                out,
                "  - {} | {} [Board {}, FW {}] | Last {} ({}%) | USB Pref: {} | BT Pref: {}",
                mask_controller_id(&rec.id_key),
                rec.model_name,
                rec.board_revision,
                rec.firmware_str,
                rec.last_transport,
                rec.last_battery_pct,
                redact_personal_data(rec.preferred_usb_profile.as_deref().unwrap_or("None")),
                redact_personal_data(rec.preferred_bt_profile.as_deref().unwrap_or("None"))
            );
        }
    }
    let _ = writeln!(out);

    let standby_name = snap
        .profiles
        .get(snap.standby_profile_idx)
        .map(|p| p.name.as_str())
        .unwrap_or("None");
    let _ = writeln!(
        out,
        "[4] PROFILES ({}) | Standby Active: {}",
        snap.profiles.len(),
        redact_personal_data(standby_name)
    );
    for (idx, p) in snap.profiles.iter().enumerate() {
        let linked = if p.linked_executables.is_empty() {
            "None".to_string()
        } else {
            redact_personal_data(&p.linked_executables.join(", "))
        };
        let _ = writeln!(
            out,
            "  - [{}] {} | Transport: {:?} | BT Idle Off: {} min | Linked EXEs: {}",
            idx + 1,
            redact_personal_data(&p.name),
            p.transport_preference,
            p.idle_disconnect_min,
            linked
        );
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "[5] AUDIO HAPTICS, DSX UDP & FOREGROUND WATCHER");
    let _ = writeln!(
        out,
        "  Audio Haptics      : {}",
        redact_personal_data(&format!("{:?}", snap.audio_haptics))
    );
    let _ = writeln!(
        out,
        "  USB Audio Doctor   : {}",
        match &snap.audio_doctor {
            Some(doc) => redact_personal_data(&doc.actionable_summary),
            None => "Not scanned yet".to_string(),
        }
    );
    let _ = writeln!(
        out,
        "  Windows Mic Muted  : {}",
        match snap.windows_mic_muted {
            Some(true) => "Muted",
            Some(false) => "Unmuted",
            None => "Unknown",
        }
    );
    let _ = writeln!(
        out,
        "  DSX UDP Server     : Port {} | Packets {} | Override Active: {}",
        snap.dsx_udp_port, snap.dsx_udp_packets, snap.dsx_udp_override_active
    );
    let _ = writeln!(
        out,
        "  Foreground App     : {}",
        if snap.foreground_exe.trim().is_empty() {
            "Desktop".to_string()
        } else {
            redact_personal_data(&snap.foreground_exe)
        }
    );
    let _ = writeln!(
        out,
        "  Chatter Filter     : {}",
        redact_personal_data(&format!("{:?}", snap.chatter_config))
    );
    let _ = writeln!(out);

    let _ = writeln!(out, "[6] RECENT NOTICE & QC STATE");
    let _ = writeln!(
        out,
        "  Last System Notice : {}",
        if snap.last_system_notice.trim().is_empty() {
            "(none)".to_string()
        } else {
            redact_personal_data(&snap.last_system_notice)
        }
    );
    let _ = writeln!(
        out,
        "  Repair Baseline    : {}",
        if snap.has_before_repair_baseline {
            "Present"
        } else {
            "None"
        }
    );
    let _ = writeln!(
        out,
        "  Last QC Export     : {}",
        match &snap.last_exported_qc_html {
            Some(p) => redact_personal_data(p),
            None => "None".to_string(),
        }
    );
    let _ = writeln!(
        out,
        "================================================================"
    );
    out
}

pub fn export_support_report_to_dir(
    dir: &Path,
    snap: &EngineUiSnapshot,
    theme_cfg: &UiThemeConfig,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Failed to create support folder: {e}"))?;
    let unix_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let body = build_redacted_support_report(snap, theme_cfg, unix_sec);
    let filename = format!("AURAForge_Support_{unix_sec}.txt");
    let final_path = dir.join(&filename);
    let tmp_path = dir.join(format!("{filename}.tmp"));

    fs::write(&tmp_path, body.as_bytes())
        .map_err(|e| format!("Failed to write temporary support report: {e}"))?;
    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&tmp_path, &final_path)
        .map_err(|e| format!("Failed to finalize support report: {e}"))?;
    Ok(final_path)
}

pub fn export_support_report_to_default_dir(
    snap: &EngineUiSnapshot,
    theme_cfg: &UiThemeConfig,
) -> Result<PathBuf, String> {
    let dir = get_support_reports_dir();
    export_support_report_to_dir(&dir, snap, theme_cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use auraforge_engine::qc_reports::{QcCertificate, RepairShopMetadata};
    use auraforge_engine::supervisor::KnownControllerRecord;

    #[test]
    fn support_report_redacts_user_paths_mac_addresses_and_nicknames() {
        let mut snap = EngineUiSnapshot::default();
        snap.driver_health.vigembus_ready = true;
        snap.driver_health.hidhide_installed = true;
        let sample_hidhide_path =
            ["C:", "Users", "SamplePerson", "AppData", "Local", "HidHide"].join("\\");
        let sample_qc_path = [
            "C:",
            "Users",
            "SamplePerson",
            "Documents",
            "AURAForge",
            "QC_Reports",
            "AF-01.html",
        ]
        .join("\\");
        let sample_notice_path =
            ["D:", "Users", "AnotherPerson", "Desktop", "pad.json"].join("/");
        snap.driver_health.hidhide_status = format!("Active config at {sample_hidhide_path}");
        snap.last_exported_qc_html = Some(sample_qc_path);
        snap.last_system_notice = format!(
            "Imported profile from {sample_notice_path} for mac 12-34-56-AB-CD-EF"
        );

        let mut slot =
            QcCertificate::build_untested_placeholder(RepairShopMetadata::default()).slot;
        slot.id_key = "02:00:11:AA:BB:CC".to_string();
        slot.mac_address = "02:00:11:AA:BB:CC".to_string();
        slot.display_name = "PrivateNicknameShouldNotAppear".to_string();
        snap.connected_slots = vec![slot];
        snap.known_controllers = vec![KnownControllerRecord {
            id_key: "020011DDEEFF".to_string(),
            nickname: "AnotherPrivateNickname".to_string(),
            model_name: "Sony DualSense".to_string(),
            board_revision: "BDM-050".to_string(),
            firmware_str: "0x0110002A".to_string(),
            preferred_usb_profile: Some("Default (Xbox 360)".to_string()),
            preferred_bt_profile: None,
            last_transport: "BT".to_string(),
            last_battery_pct: 60,
            last_seen_unix_sec: 100,
        }];

        let report =
            build_redacted_support_report(&snap, &UiThemeConfig::default(), 1_798_850_000);

        assert!(report.contains("AURAForge Gamepad Suite"));
        assert!(report.contains("ViGEmBus           : READY"));
        assert!(report.contains("02:00:11:**:**:**"));
        assert!(report.contains("12:34:56:**:**:**"));
        assert!(report.contains("<USER_DIR>"));

        assert!(!report.contains("SamplePerson"));
        assert!(!report.contains("AnotherPerson"));
        assert!(!report.contains("AA:BB:CC"));
        assert!(!report.contains("AB-CD-EF"));
        assert!(!report.contains("DDEEFF"));
        assert!(!report.contains("PrivateNicknameShouldNotAppear"));
        assert!(!report.contains("AnotherPrivateNickname"));
    }

    #[test]
    fn support_report_exports_txt_file_to_isolated_temp_dir() {
        let tmp_dir = std::env::temp_dir().join("auraforge_fix62_support_report_test");
        let _ = fs::remove_dir_all(&tmp_dir);

        let snap = EngineUiSnapshot::default();
        let path = export_support_report_to_dir(&tmp_dir, &snap, &UiThemeConfig::default())
            .expect("support report export should succeed");

        assert!(path.exists());
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("txt"));
        let content = fs::read_to_string(&path).expect("exported txt should be valid UTF-8");
        assert!(content.contains("[1] KERNEL DRIVERS & HID ENDPOINTS"));
        assert!(content.contains("[6] RECENT NOTICE & QC STATE"));

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}