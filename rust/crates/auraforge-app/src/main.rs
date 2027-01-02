//! `auraforge-app` — Native Rust v3.0 Desktop Entry Point (`winit 0.30` + `egui-wgpu` DX12 + `tray-icon`).
//! Supports normal GUI launch and `--tray` (starts directly in 0-VRAM Window-Destroy Tray Mode).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod battery_alerts;
mod controller_view;
mod gauges;
mod gui;
mod icon;
mod support_report;
mod theme;
mod tray_shell;
mod widgets;

fn main() {
    let start_tray = std::env::args().any(|a| a == "--tray" || a == "--minimized");
    if let Err(e) = tray_shell::run_tray_app(start_tray) {
        eprintln!("[ERROR] AURAForge GUI failed: {e}");
        std::process::exit(1);
    }
}