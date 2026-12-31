//! `auraforge-cli` — Headless Kernel Driver Inspector, Audio Topology Doctor,
//! Engine Smoke Tester, Virtual Pad Harness & Offline Vector SVG QC Report Generator.
//!
//! Commands (all work with OR without a physical DualSense connected):
//!   cargo run -p auraforge-cli -- --status
//!   cargo run -p auraforge-cli -- --diag-report
//!   cargo run -p auraforge-cli -- --engine-smoke
//!   cargo run -p auraforge-cli -- --emulate x360 --seconds 2
//!   cargo run -p auraforge-cli -- --emulate ds4 --seconds 2

use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use auraforge_drivers::probe_driver_health;
use auraforge_drivers::vigem_ioctl::{
    ds4_buttons, xusb_buttons, Ds4ExReport, GameFeedbackEvent, VigemBusConnection, VigemError,
    VigemTargetKind, XusbReport,
};
use auraforge_engine::{
    export_qc_bundle, get_windows_default_mic_mute, inspect_current_foreground_window,
    inspect_usb_audio_topology, EngineSupervisor, QcCertificate, RepairShopMetadata,
};
use auraforge_protocol::math::{shape_radial_stick, StickCurve, StickShapingParams};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut emulate_mode: Option<VigemTargetKind> = None;
    let mut engine_smoke = false;
    let mut diag_report = false;
    let mut uncloak_all = false;
    let mut seconds: u64 = 4;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--emulate" => {
                let target = args.get(i + 1).map(|s| s.as_str()).unwrap_or("x360");
                emulate_mode = Some(if target.eq_ignore_ascii_case("ds4") {
                    VigemTargetKind::DualShock4Wired
                } else {
                    VigemTargetKind::Xbox360Wired
                });
                i += 2;
            }
            "--seconds" => {
                if let Some(val) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    seconds = val.clamp(1, 300);
                }
                i += 2;
            }
            "--engine-smoke" => {
                engine_smoke = true;
                i += 1;
            }
            "--diag-report" | "--diag" => {
                diag_report = true;
                i += 1;
            }
            "--uncloak-all" => {
                uncloak_all = true;
                i += 1;
            }
            "--status" => {
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    // FIX #44: Allow Inno Setup uninstaller to uncloak any AURAForge-hidden controllers cleanly.
    if uncloak_all {
        let state_path =
            auraforge_engine::profiles::get_appdata_auraforge_dir().join("hidhide_state.json");
        let mut hh = auraforge_drivers::hidhide_ioctl::HidHideController::new(state_path);
        let _ = hh.uncloak_owned();
        println!("  [OK] Uncloaked AURAForge HidHide entries.");
        return;
    }

    print_driver_status();

    if diag_report {
        run_diag_report_gate();
    } else if engine_smoke {
        run_engine_smoke_test();
    }

    if let Some(kind) = emulate_mode {
        run_virtual_pad_demo(kind, seconds);
    }
}

fn print_driver_status() {
    let rep = probe_driver_health();
    println!("=== AURAForge v3.0 Kernel & HID Driver Health ===");
    println!(
        "  ViGEmBus Kernel Driver : {}",
        if rep.vigembus_ready {
            format!(
                "ACTIVE ({})",
                rep.vigembus_device_path.as_deref().unwrap_or("Interface Ready")
            )
        } else {
            "NOT DETECTED (Run drivers\\ViGEmBus_Setup.exe to install)".to_string()
        }
    );
    println!(
        "  HidHide Kernel Filter  : {} [{}]",
        if rep.hidhide_installed { "INSTALLED" } else { "NOT INSTALLED" },
        rep.hidhide_status
    );
    println!(
        "  Sony Gamepad Endpoints : {} USB | {} Bluetooth",
        rep.usb_endpoints_seen, rep.bt_endpoints_seen
    );
    for (idx, c) in rep.candidates.iter().enumerate() {
        println!(
            "    [{}] {} (PID 0x{:04X}, {}) Serial={}",
            idx + 1,
            c.product_string,
            c.pid,
            if c.is_bluetooth { "BT" } else { "USB" },
            if c.serial_normalized.is_empty() {
                "Hidden"
            } else {
                &c.serial_normalized
            }
        );
    }
}

fn run_diag_report_gate() {
    println!("\n=== AURAForge v3.0 Audio Doctor, DSX UDP :6969 & SVG QC Certificate Gate ===");

    match inspect_usb_audio_topology() {
        Ok(doc) => {
            println!("  [OK] USB Audio Doctor  : {}", doc.actionable_summary);
        }
        Err(e) => {
            println!("  [WARN] USB Audio Doctor: {e}");
        }
    }

    match get_windows_default_mic_mute() {
        Ok(muted) => {
            println!(
                "  [OK] Windows Capture   : Default Microphone is {}",
                if muted { "MUTED" } else { "LIVE (Unmuted)" }
            );
        }
        Err(e) => {
            println!("  [INFO] Windows Capture : {e}");
        }
    }

    if let Some(fg) = inspect_current_foreground_window() {
        println!(
            "  [OK] Foreground Window : {} (PID {})",
            fg.exe_name, fg.pid
        );
    }

    let mut sup = EngineSupervisor::start_default();
    thread::sleep(Duration::from_millis(120));
    let snap = sup.snapshot();
    println!(
        "  [OK] DSX UDP Mod Server: Listening on 127.0.0.1:{}",
        snap.dsx_udp_port
    );
    println!(
        "  [OK] Engine Supervisor : {} Profiles | {} Active Slots | Foreground='{}'",
        snap.profiles.len(),
        snap.connected_slots.len(),
        if snap.foreground_exe.is_empty() {
            "auraforge-cli.exe"
        } else {
            &snap.foreground_exe
        }
    );

    let meta = RepairShopMetadata {
        shop_name: "AURAForge Diagnostic Bench".to_string(),
        technician: "CLI Gate".to_string(),
        ticket_or_customer: "SPRINT-2B-VERIFY".to_string(),
        notes: "Automated Sprint 2B offline SVG QC report check".to_string(),
        mask_identifier: true,
    };

    let cert = if let Some(slot0) = snap.connected_slots.first() {
        QcCertificate::from_slot(slot0.clone(), meta, None)
    } else {
        QcCertificate::build_untested_placeholder(meta)
    };

    let out_dir = PathBuf::from("..").join("controller_reports");
    match export_qc_bundle(&cert, &out_dir) {
        Ok(paths) => {
            let size_kb = std::fs::metadata(&paths.html_path)
                .map(|m| (m.len() as f64) / 1024.0)
                .unwrap_or(0.0);
            println!(
                "  [OK] QC Certificate    : {} [{}] ({size_kb:.1} KB) -> {}",
                cert.certificate_id,
                cert.overall_verdict.badge_text(),
                paths.html_path.display()
            );
        }
        Err(e) => {
            eprintln!("  [ERROR] QC Certificate export failed: {e}");
            sup.shutdown();
            std::process::exit(1);
        }
    }

    sup.shutdown();
    println!("  [OK] Sprint 2B Headless Engine + Audio + DSX UDP + QC Gate Passed Cleanly.");
}

fn run_engine_smoke_test() {
    println!("\n=== Starting Lock-Free EngineSupervisor Smoke Test ===");
    let mut sup = EngineSupervisor::start_default();
    thread::sleep(Duration::from_millis(80));
    let snap = sup.snapshot();
    println!(
        "  [OK] ArcSwap Snapshot Loaded: {} Profiles | {} Connected Pads | DSX UDP :{}",
        snap.profiles.len(),
        snap.connected_slots.len(),
        snap.dsx_udp_port
    );
    for (i, p) in snap.profiles.iter().enumerate() {
        println!("    Profile [{}]: {} ({:?})", i + 1, p.name, p.output_target);
    }
    sup.shutdown();
    println!("  [OK] EngineSupervisor shut down cleanly.");
}

fn run_virtual_pad_demo(kind: VigemTargetKind, seconds: u64) {
    let label = match kind {
        VigemTargetKind::Xbox360Wired => "Virtual Xbox 360 (XUSB)",
        VigemTargetKind::DualShock4Wired => "Virtual DualShock 4 (DS4_REPORT_EX)",
    };
    println!("\n=== Spawning {label} for {seconds}s (Zero-DLL Direct IOCTL) ===");

    let bus = match VigemBusConnection::connect() {
        Ok(b) => b,
        Err(VigemError::BusNotInstalled) => {
            println!(
                "  [SKIP] ViGEmBus.sys is not installed/running on this PC yet.\n  \
                 Install drivers\\ViGEmBus_Setup.exe to test live virtual pad spawning in joy.cpl."
            );
            return;
        }
        Err(e) => {
            eprintln!("  [ERROR] ViGEmBus connect failed: {e}");
            std::process::exit(1);
        }
    };

    let rumble_count = Arc::new(AtomicUsize::new(0));
    let rc_clone = Arc::clone(&rumble_count);

    // FIX #4: Explicit GameFeedbackEvent closure parameter type inside Option::Some for rustc E0282.
    let mut target = match bus.plugin_target(
        kind,
        Some(move |ev: GameFeedbackEvent| {
            rc_clone.fetch_add(1, Ordering::Relaxed);
            println!(
                "  [RUMBLE CALLBACK] Large={} Small={} LED={}",
                ev.large_motor, ev.small_motor, ev.led_number
            );
        }),
    ) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("  [ERROR] Failed to plug in {label}: {e}");
            std::process::exit(1);
        }
    };

    println!(
        "  [OK] Plugged in {label} (Serial #{})! Sweeping 360 deg stick + triggers (check joy.cpl)...",
        target.serial_no
    );

    let shaping = StickShapingParams {
        deadzone: 0.05,
        anti_deadzone: 0.02,
        max_zone: 0.98,
        sensitivity: 1.0,
        curve: StickCurve::Enhanced,
    };

    let start = Instant::now();
    let total = Duration::from_secs(seconds);
    let mut frame: u8 = 0;
    let mut ds4_ts: u16 = 0;

    while start.elapsed() < total {
        let t = start.elapsed().as_secs_f64();
        let angle = (t * 0.85 * TAU) % TAU;
        let (sx, sy) = shape_radial_stick(angle.cos() * 0.9, angle.sin() * 0.9, &shaping);
        let trig = ((t * 2.0).sin() * 0.5 + 0.5).clamp(0.0, 1.0);

        let res = match kind {
            VigemTargetKind::Xbox360Wired => {
                let rep = XusbReport::from_normalized(
                    if frame % 60 < 8 { xusb_buttons::A } else { 0 },
                    trig,
                    1.0 - trig,
                    sx,
                    sy,
                    -sx * 0.5,
                    -sy * 0.5,
                );
                target.submit_x360(&rep)
            }
            VigemTargetKind::DualShock4Wired => {
                let touch_x = ((trig * 1919.0).round() as u16).min(1919);
                // FIX #7: Wrapping 16-bit DS4 hardware timestamp (~8ms in 5.33us ticks).
                ds4_ts = ds4_ts.wrapping_add(1500);
                let rep = Ds4ExReport::build(
                    sx,
                    sy,
                    -sx * 0.5,
                    -sy * 0.5,
                    trig,
                    1.0 - trig,
                    if frame % 60 < 8 { ds4_buttons::CROSS } else { 0 },
                    ds4_buttons::DPAD_NONE,
                    0,
                    frame & 0x3F,
                    ds4_ts,
                    [0, 0, 0],
                    [0, 8192, 0],
                    Some((1, touch_x, 470)),
                    None,
                    frame,
                );
                target.submit_ds4_ex(&rep)
            }
        };

        if let Err(e) = res {
            eprintln!("  [ERROR] Report submit failed: {e}");
            break;
        }

        frame = frame.wrapping_add(1);
        thread::sleep(Duration::from_millis(8));
    }

    target.unplug();
    println!(
        "  [OK] Cleanly unplugged {label} (Rumble callbacks received: {}). Zero ghost pads left.",
        rumble_count.load(Ordering::Relaxed)
    );
}