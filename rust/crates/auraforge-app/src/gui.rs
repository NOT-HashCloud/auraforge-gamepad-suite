//! Commercial Native Windows 11 Companion Workspace (`auraforge-app::gui`):
//! - 7 focused workspaces with crisp sidebar icons, interactive DualSense hero visual,
//!   KPI metric tiles, pill toggle switches, segmented controls, and human-friendly labels
//!   (zero raw Rust enum dumps, zero cramped debug walls).

use std::path::PathBuf;

use auraforge_audio::AudioHapticsConfig;
use auraforge_drivers::send_input::{KeyTarget, MouseButton};
use auraforge_drivers::vigem_ioctl::VigemTargetKind;
use auraforge_engine::profiles::{
    BindingModifier, ButtonBinding, GyroMode, LightbarMode, PhysicalButton, RemapTarget,
    TouchpadMode,
};
use auraforge_engine::qc_reports::{evaluate_guided_test_steps, RepairShopMetadata};
use auraforge_engine::supervisor::{
    DiagnosticGrade, EngineCommand, EngineUiSnapshot, SlotSnapshot, StickCalibCommand,
};
use auraforge_protocol::dualsense::MicLedMode;
use auraforge_protocol::math::StickCurve;
use auraforge_protocol::triggers::{TriggerEffect, TriggerIntensity};
use egui::{Color32, CornerRadius, Margin, Panel, RichText, ScrollArea, Stroke, StrokeKind, Ui, Vec2};

use crate::controller_view::draw_dualsense_hero;
use crate::gauges::{
    draw_center_drift_lens, draw_drift_oscilloscope, draw_imu_horizon_and_touchpad,
    draw_polling_jitter_scope, draw_stick_polar_radar, draw_stick_transfer_curve,
    draw_trigger_force_profile,
};
use crate::theme::{
    card_frame, contrast_ratio, well_frame, AccentChoice, Palette, SurfacePreset, UiThemeConfig,
};
use crate::widgets::{
    danger_button, draw_sidebar_brand, labeled_switch, metric_tile, nav_rail_button,
    primary_button, section_header, section_header_with_actions, segmented_control, status_pill,
    NavIcon,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspaceTab {
    #[default]
    Overview,
    SticksGyro,
    Remapper,
    Triggers,
    Audio,
    Diagnostics,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiagSubTab {
    #[default]
    LiveBench,
    HardwareCalib,
    QcReports,
}

#[derive(Debug)]
pub struct AppUiState {
    pub active_tab: WorkspaceTab,
    pub diag_sub_tab: DiagSubTab,
    pub selected_slot: usize,
    pub selected_remap_btn: PhysicalButton,
    pub new_profile_name: String,
    pub linked_exe_draft: String,
    pub custom_hex_draft: String,
    pub shop_name: String,
    pub technician: String,
    pub ticket_id: String,
    pub mask_qc_mac: bool,
    pub second_nvs_confirm: bool,
    pub nickname_drafts: std::collections::BTreeMap<String, String>,
}

impl Default for AppUiState {
    fn default() -> Self {
        Self {
            active_tab: WorkspaceTab::Overview,
            diag_sub_tab: DiagSubTab::LiveBench,
            selected_slot: 0,
            selected_remap_btn: PhysicalButton::EdgePaddleRight,
            new_profile_name: String::new(),
            linked_exe_draft: String::new(),
            custom_hex_draft: String::new(),
            shop_name: String::new(),
            technician: String::new(),
            ticket_id: String::new(),
            mask_qc_mac: true,
            second_nvs_confirm: false,
            nickname_drafts: std::collections::BTreeMap::new(),
        }
    }
}

pub struct UiFrameResult {
    pub close_to_tray_requested: bool,
    pub theme_changed: bool,
}

fn grade_color(g: DiagnosticGrade, pal: Palette) -> Color32 {
    match g {
        DiagnosticGrade::Untested => pal.untested,
        DiagnosticGrade::Pass => pal.pass,
        DiagnosticGrade::Warn => pal.warn,
        DiagnosticGrade::Fail => pal.fail,
    }
}

fn human_target_label(t: &RemapTarget) -> String {
    match t {
        RemapTarget::Passthrough => "Default (1:1)".to_string(),
        RemapTarget::GamepadButton(b) => format!("Controller: {}", b.id_str()),
        RemapTarget::Keyboard(k) => format!("Keyboard: {k:?}"),
        RemapTarget::MouseClick(MouseButton::Left) => "Mouse: Left Click".to_string(),
        RemapTarget::MouseClick(MouseButton::Right) => "Mouse: Right Click".to_string(),
        RemapTarget::MouseClick(MouseButton::Middle) => "Mouse: Middle Click".to_string(),
        RemapTarget::GyroRatchetHold => "Hold to Ratchet Gyro".to_string(),
        RemapTarget::Disabled => "Disabled".to_string(),
    }
}

fn human_modifier_label(m: &BindingModifier) -> &'static str {
    match m {
        BindingModifier::Hold => "Hold",
        BindingModifier::Toggle => "Toggle",
        BindingModifier::Turbo { .. } => "Turbo 15 Hz",
        BindingModifier::Cycle { .. } => "Cycle",
    }
}

pub fn render_workspace_ui(
    root_ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
    theme_cfg: &mut UiThemeConfig,
) -> UiFrameResult {
    let mut result = UiFrameResult {
        close_to_tray_requested: false,
        theme_changed: false,
    };

    if state.custom_hex_draft.is_empty() {
        state.custom_hex_draft = theme_cfg.custom_accent_hex.clone();
    }

    // 1. Sleek Left Navigation Sidebar (PlayStation Accessories / G-Helper style)
    Panel::left("nav_rail")
        .resizable(false)
        .exact_size(220.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.sidebar)
                .stroke(Stroke::new(1.0, pal.hairline))
                .inner_margin(Margin::symmetric(14, 16)),
        )
        .show(root_ui, |ui| {
            draw_sidebar_brand(ui, pal);
            ui.add_space(18.0);

            let nav_items = [
                (WorkspaceTab::Overview, NavIcon::Overview, "Overview"),
                (WorkspaceTab::SticksGyro, NavIcon::SticksGyro, "Sticks & Gyro"),
                (WorkspaceTab::Remapper, NavIcon::Remapper, "Button Remapper"),
                (WorkspaceTab::Triggers, NavIcon::Triggers, "Triggers & RGB"),
                (WorkspaceTab::Audio, NavIcon::Audio, "Audio & Haptics"),
                (WorkspaceTab::Diagnostics, NavIcon::Diagnostics, "Diagnostics & QC"),
                (WorkspaceTab::Settings, NavIcon::Settings, "Profiles & Theme"),
            ];
            for (tab, icon, label) in nav_items {
                if nav_rail_button(ui, pal, icon, label, state.active_tab == tab).clicked() {
                    state.active_tab = tab;
                }
            }

            ui.add_space(16.0);
            ui.separator();
            ui.add_space(10.0);

            ui.label(
                RichText::new("ACTIVE CONTROLLERS")
                    .size(10.5)
                    .strong()
                    .color(pal.text_secondary),
            );
            ui.add_space(4.0);
            if snap.connected_slots.is_empty() {
                well_frame(pal).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Standby Mode").strong().size(12.5).color(pal.text_primary));
                    ui.label(
                        RichText::new("Plug in USB-C or connect Bluetooth")
                            .size(11.0)
                            .color(pal.text_secondary),
                    );
                });
            } else {
                for slot in &snap.connected_slots {
                    let sel = slot.slot_index == state.selected_slot;
                    let bus = if slot.is_bluetooth { "Bluetooth" } else { "USB-C" };
                    let frame = egui::Frame::new()
                        .fill(if sel { pal.accent_soft } else { pal.well })
                        .stroke(Stroke::new(1.0, if sel { pal.accent } else { pal.hairline }))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8));
                    let resp = frame
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(&slot.display_name).strong().size(12.5));
                            ui.label(
                                RichText::new(format!("{bus}  •  {}% Battery", slot.battery_pct))
                                    .size(11.0)
                                    .color(pal.text_secondary),
                            );
                        })
                        .response
                        .interact(egui::Sense::click());
                    if resp.clicked() {
                        state.selected_slot = slot.slot_index;
                        supervisor.send_command(EngineCommand::SelectActiveSlot(slot.slot_index));
                    }
                    ui.add_space(4.0);
                }
            }

            // Bottom tray action pinned cleanly inside sidebar
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                if ui
                    .add_sized(
                        Vec2::new(ui.available_width(), 32.0),
                        egui::Button::new("Hide to Tray (0 MB VRAM)"),
                    )
                    .clicked()
                {
                    result.close_to_tray_requested = true;
                }
                ui.add_space(6.0);
                if ui
                    .add_sized(
                        Vec2::new(ui.available_width(), 30.0),
                        egui::Button::new("Scan for Controllers"),
                    )
                    .clicked()
                {
                    supervisor.send_command(EngineCommand::ForceReprobeTransports);
                }
            });
        });

    // 2. Main Canvas Area
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(pal.canvas)
                .inner_margin(Margin::symmetric(24, 20)),
        )
        .show(root_ui, |ui| {
            let active_slot = snap
                .connected_slots
                .iter()
                .find(|s| s.slot_index == state.selected_slot)
                .or_else(|| snap.connected_slots.first());

            let slot_idx = active_slot.map(|s| s.slot_index).unwrap_or(0);
            let cur_prof_idx = active_slot
                .map(|s| s.active_profile_idx)
                .unwrap_or(snap.standby_profile_idx)
                .min(snap.profiles.len().saturating_sub(1));

            // Clean Top Workspace Header
            ui.horizontal(|ui| {
                let page_title = match state.active_tab {
                    WorkspaceTab::Overview => "Controller Overview",
                    WorkspaceTab::SticksGyro => "Analog Sticks & Pro Gyroscope",
                    WorkspaceTab::Remapper => "Interactive Button Remapper",
                    WorkspaceTab::Triggers => "Adaptive Triggers & Lighting",
                    WorkspaceTab::Audio => "Audio Haptics & Topology Doctor",
                    WorkspaceTab::Diagnostics => "Hardware Diagnostics & QC Lab",
                    WorkspaceTab::Settings => "Profiles, Devices & Appearance",
                };
                ui.heading(RichText::new(page_title).size(21.0).strong().color(pal.text_primary));

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Active Profile Picker right in the workspace header
                    let cur_name = snap
                        .profiles
                        .get(cur_prof_idx)
                        .map(|p| p.name.as_str())
                        .unwrap_or("Default");
                    egui::ComboBox::from_id_salt("hdr_profile_combo")
                        .width(190.0)
                        .selected_text(cur_name)
                        .show_ui(ui, |ui| {
                            for (idx, p) in snap.profiles.iter().enumerate() {
                                if ui.selectable_label(idx == cur_prof_idx, &p.name).clicked() {
                                    supervisor.send_command(EngineCommand::SelectProfile {
                                        slot: slot_idx,
                                        profile_idx: idx,
                                    });
                                }
                            }
                        });
                    ui.label(RichText::new("Active Profile").size(12.0).color(pal.text_secondary));

                    if snap.dsx_udp_override_active {
                        status_pill(ui, pal, "DSX Mod Live", pal.pass);
                    } else if snap.dsx_udp_port != 0 {
                        status_pill(
                            ui,
                            pal,
                            &format!("DSX UDP :{}", snap.dsx_udp_port),
                            pal.accent,
                        );
                    }
                });
            });

            ui.add_space(14.0);

            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match state.active_tab {
                    WorkspaceTab::Overview => {
                        render_overview_tab(ui, pal, snap, active_slot, cur_prof_idx, supervisor, state)
                    }
                    WorkspaceTab::SticksGyro => {
                        render_sticks_gyro_tab(ui, pal, snap, active_slot, cur_prof_idx, supervisor)
                    }
                    WorkspaceTab::Remapper => {
                        render_remapper_tab(ui, pal, snap, active_slot, cur_prof_idx, supervisor, state)
                    }
                    WorkspaceTab::Triggers => {
                        render_triggers_tab(ui, pal, snap, active_slot, cur_prof_idx, supervisor)
                    }
                    WorkspaceTab::Audio => render_audio_tab(ui, pal, snap, supervisor),
                    WorkspaceTab::Diagnostics => {
                        render_diagnostics_tab(ui, pal, snap, active_slot, supervisor, state)
                    }
                    WorkspaceTab::Settings => {
                        result.theme_changed =
                            render_settings_tab(ui, pal, snap, cur_prof_idx, supervisor, theme_cfg, state);
                    }
                });

            if !snap.last_system_notice.is_empty() {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Status:").size(11.5).strong().color(pal.text_secondary));
                    ui.label(RichText::new(&snap.last_system_notice).size(11.5).color(pal.text_primary));
                });
            }
        });

    result
}

fn render_overview_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
    let base_prof = snap.profiles.get(prof_idx).cloned().unwrap_or_default();
    let mut prof = base_prof.clone();
    let mut dirty = false;

    // Hero Row: Interactive DualSense Visual (Left 63%) + Quick Controls Card (Right 37%)
    ui.horizontal_top(|ui| {
        let total_w = ui.available_width();
        let right_w = 310.0f32.min(total_w * 0.40);
        let left_w = (total_w - right_w - 14.0).max(380.0);

        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 332.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let res = draw_dualsense_hero(ui, pal, &prof, slot, None, false, 332.0);
                if let Some(btn) = res.clicked_button {
                    state.selected_remap_btn = btn;
                    state.active_tab = WorkspaceTab::Remapper;
                }
            },
        );

        ui.add_space(4.0);

        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 332.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                card_frame(pal).show(ui, |ui| {
                    ui.set_min_height(300.0);
                    ui.set_width(ui.available_width());
                    section_header(
                        ui,
                        pal,
                        "Virtual Controller Engine",
                        "Emulate Xbox 360 or DualShock 4 with zero-DLL kernel drivers.",
                    );

                    // Primary Start / Stop CTA
                    let vpad_on = slot.map(|s| s.virtual_pad_active).unwrap_or(false);
                    if vpad_on {
                        if danger_button(ui, pal, "Stop Virtual Controller").clicked() {
                            supervisor.send_command(EngineCommand::SetVirtualPadActive {
                                slot: slot_idx,
                                active: false,
                            });
                        }
                    } else if primary_button(
                        ui,
                        pal,
                        if slot.is_some() {
                            "Start Virtual Controller"
                        } else {
                            "Connect Controller to Start"
                        },
                    )
                    .clicked()
                        && slot.is_some()
                    {
                        supervisor.send_command(EngineCommand::SetVirtualPadActive {
                            slot: slot_idx,
                            active: true,
                        });
                    }

                    ui.add_space(10.0);
                    ui.label(RichText::new("Virtual Output Target").size(12.0).color(pal.text_secondary));
                    if segmented_control(
                        ui,
                        pal,
                        &mut prof.output_target,
                        &[
                            ("Xbox 360", VigemTargetKind::Xbox360Wired),
                            ("DualShock 4", VigemTargetKind::DualShock4Wired),
                        ],
                    ) {
                        dirty = true;
                    }

                    ui.add_space(8.0);
                    if labeled_switch(ui, pal, "Hide physical pad (HidHide)", &mut prof.auto_cloak_hidhide)
                    {
                        dirty = true;
                    }

                    ui.add_space(10.0);
                    ui.label(RichText::new("Quick Lightbar Color").size(12.0).color(pal.text_secondary));
                    ui.horizontal_wrapped(|ui| {
                        for rgb in [
                            [59, 130, 246],
                            [16, 185, 129],
                            [245, 158, 11],
                            [239, 68, 68],
                            [168, 85, 247],
                            [240, 244, 250],
                        ] {
                            let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
                            let active = prof.lightbar_mode == LightbarMode::ManualRgb && prof.lightbar_rgb == rgb;
                            ui.painter_at(r).circle_filled(r.center(), 10.0, c);
                            if active {
                                ui.painter_at(r).circle_stroke(r.center(), 11.5, Stroke::new(2.0, pal.text_primary));
                            }
                            if resp.clicked() {
                                prof.lightbar_mode = LightbarMode::ManualRgb;
                                prof.lightbar_rgb = rgb;
                                dirty = true;
                                supervisor.send_command(EngineCommand::SetLeds {
                                    slot: slot_idx,
                                    rgb: Some(rgb),
                                    player_leds: None,
                                    mic_led: None,
                                });
                            }
                        }
                    });

                    ui.add_space(10.0);
                    if ui
                        .add_sized(
                            Vec2::new(ui.available_width(), 30.0),
                            egui::Button::new("Test Haptic Pulse"),
                        )
                        .clicked()
                    {
                        supervisor.send_command(EngineCommand::PulseWirelessHaptics {
                            slot: slot_idx,
                            duration_ms: 420,
                        });
                    }
                });
            },
        );
    });

    if dirty {
        supervisor.send_command(EngineCommand::UpdateProfile {
            profile_idx: prof_idx,
            profile: prof,
        });
    }

    ui.add_space(14.0);

    // Bottom 4 KPI Metric Tiles
    ui.horizontal_wrapped(|ui| {
        let (bat_val, bat_sub, bat_col) = match slot {
            Some(s) => (
                format!("{}%", s.battery_pct),
                format!("{} • {}", s.battery_state, s.board_revision),
                if s.battery_pct >= 30 { pal.pass } else { pal.warn },
            ),
            None => (
                "Standby".to_string(),
                "No controller attached".to_string(),
                pal.text_secondary,
            ),
        };
        metric_tile(ui, pal, "POWER & HARDWARE", &bat_val, &bat_sub, bat_col);

        let (hz_val, hz_sub) = match slot {
            Some(s) if s.polling.avg_hz > 0.0 => (
                format!("{:.0} Hz", s.polling.avg_hz),
                format!("Jitter {:.2} ms • Clock {:.2} ms", s.polling.host_jitter_ms, s.polling.sensor_clock_mean_ms),
            ),
            _ => (
                "—".to_string(),
                "Waiting for HID packets".to_string(),
            ),
        };
        metric_tile(ui, pal, "POLLING & LATENCY", &hz_val, &hz_sub, pal.accent);

        let fg_val = if snap.foreground_exe.is_empty() {
            "Desktop".to_string()
        } else {
            snap.foreground_exe.clone()
        };
        metric_tile(
            ui,
            pal,
            "FOREGROUND WATCHER",
            &fg_val,
            "Auto-switches linked profiles",
            pal.text_primary,
        );

        let (drv_val, drv_sub, drv_col) = if snap.driver_health.vigembus_ready {
            (
                "ViGEmBus Ready".to_string(),
                if snap.driver_health.hidhide_installed {
                    "HidHide Active".to_string()
                } else {
                    "HidHide Optional".to_string()
                },
                pal.pass,
            )
        } else {
            (
                "ViGEmBus Missing".to_string(),
                "Install drivers\\ViGEmBus_Setup.exe".to_string(),
                pal.warn,
            )
        };
        metric_tile(ui, pal, "KERNEL DRIVERS", &drv_val, &drv_sub, drv_col);
    });

    if let Some(s) = slot {
        if !s.transport_hint.is_empty() {
            ui.add_space(12.0);
            card_frame(pal).show(ui, |ui| {
                ui.colored_label(pal.warn, &s.transport_hint);
            });
        }
    }
}

fn render_sticks_gyro_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    _slot: Option<&SlotSnapshot>,
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
) {
    let Some(base_prof) = snap.profiles.get(prof_idx) else {
        return;
    };
    let mut prof = base_prof.clone();
    let mut dirty = false;

    ui.columns(2, |cols| {
        card_frame(pal).show(&mut cols[0], |ui| {
            section_header(ui, pal, "Left Analog Stick", "Radial deadzone, anti-deadzone & response curve.");
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    if ui
                        .add(egui::Slider::new(&mut prof.left_stick.deadzone, 0.0..=0.40).text("Deadzone"))
                        .changed()
                    {
                        dirty = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut prof.left_stick.anti_deadzone, 0.0..=0.35).text("Anti-DZ"))
                        .changed()
                    {
                        dirty = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut prof.left_stick.sensitivity, 0.5..=2.0).text("Sensitivity"))
                        .changed()
                    {
                        dirty = true;
                    }
                    ui.add_space(4.0);
                    if segmented_control(
                        ui,
                        pal,
                        &mut prof.left_stick.curve,
                        &[
                            ("Linear", StickCurve::Linear),
                            ("Enhanced", StickCurve::Enhanced),
                            ("Quad", StickCurve::Quadratic),
                            ("Instant", StickCurve::Instant),
                        ],
                    ) {
                        dirty = true;
                    }
                });
                draw_stick_transfer_curve(ui, pal, "LS", &prof.left_stick);
            });
        });

        card_frame(pal).show(&mut cols[1], |ui| {
            section_header(ui, pal, "Right Analog Stick", "Precision camera shaping & anti-deadzone.");
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    if ui
                        .add(egui::Slider::new(&mut prof.right_stick.deadzone, 0.0..=0.40).text("Deadzone"))
                        .changed()
                    {
                        dirty = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut prof.right_stick.anti_deadzone, 0.0..=0.35).text("Anti-DZ"))
                        .changed()
                    {
                        dirty = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut prof.right_stick.sensitivity, 0.5..=2.0).text("Sensitivity"))
                        .changed()
                    {
                        dirty = true;
                    }
                    ui.add_space(4.0);
                    if segmented_control(
                        ui,
                        pal,
                        &mut prof.right_stick.curve,
                        &[
                            ("Linear", StickCurve::Linear),
                            ("Enhanced", StickCurve::Enhanced),
                            ("Quad", StickCurve::Quadratic),
                            ("Instant", StickCurve::Instant),
                        ],
                    ) {
                        dirty = true;
                    }
                });
                draw_stick_transfer_curve(ui, pal, "RS", &prof.right_stick);
            });
        });
    });

    ui.add_space(14.0);

    card_frame(pal).show(ui, |ui| {
        section_header(
            ui,
            pal,
            "Pro 6-Axis Gyroscope & Capacitive Touchpad",
            "Natural Real-World Gyro sensitivity integrated on the 0.33µs hardware sensor clock.",
        );

        ui.label(RichText::new("Gyro Activation Mode").size(12.0).color(pal.text_secondary));
        if segmented_control(
            ui,
            pal,
            &mut prof.gyro.mode,
            &[
                ("Off", GyroMode::Off),
                ("Always On", GyroMode::AlwaysOnMouse),
                ("Hold L2", GyroMode::AimOnL2),
                ("Touchpad On", GyroMode::TouchpadRatchetTouchOn),
                ("Touchpad Pause", GyroMode::TouchpadRatchetTouchPause),
                ("Steering Wheel", GyroMode::SteeringWheelLx),
            ],
        ) {
            dirty = true;
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if labeled_switch(ui, pal, "Enable Right-Stick Flick Stick", &mut prof.gyro.flick_stick_enabled) {
                dirty = true;
            }
            ui.add_space(12.0);
            if labeled_switch(ui, pal, "Invert Pitch (Y)", &mut prof.gyro.invert_y) {
                dirty = true;
            }
            ui.add_space(12.0);
            if ui
                .add(egui::Slider::new(&mut prof.gyro.natural_scale, 0.5..=8.0).text("Natural Scale (RWS)"))
                .changed()
            {
                dirty = true;
            }
        });

        ui.add_space(12.0);
        ui.label(RichText::new("Capacitive Touchpad Behavior").size(12.0).color(pal.text_secondary));
        if segmented_control(
            ui,
            pal,
            &mut prof.touchpad_mode,
            &[
                ("Mouse & Scroll", TouchpadMode::MouseAndScroll),
                ("DS4 Passthrough", TouchpadMode::Ds4Passthrough),
                ("Media Swipes", TouchpadMode::SwipeShortcuts),
                ("Gyro Ratchet Only", TouchpadMode::GyroRatchetSurfaceOnly),
                ("Disabled", TouchpadMode::Disabled),
            ],
        ) {
            dirty = true;
        }
    });

    if dirty {
        supervisor.send_command(EngineCommand::UpdateProfile {
            profile_idx: prof_idx,
            profile: prof,
        });
    }
}

fn render_remapper_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    let Some(base_prof) = snap.profiles.get(prof_idx) else {
        return;
    };
    let mut prof = base_prof.clone();
    let mut dirty = false;

    let res = draw_dualsense_hero(
        ui,
        pal,
        &prof,
        slot,
        Some(state.selected_remap_btn),
        true,
        290.0,
    );
    if let Some(clicked) = res.clicked_button {
        state.selected_remap_btn = clicked;
    }

    ui.add_space(14.0);

    card_frame(pal).show(ui, |ui| {
        let cur_bind = prof.get_binding(state.selected_remap_btn).cloned();
        let cur_desc = match &cur_bind {
            None => "Default (1:1 Hardware Passthrough)".to_string(),
            Some(b) => format!("{}  •  {}", human_target_label(&b.target), human_modifier_label(&b.modifier)),
        };

        ui.horizontal_top(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if cur_bind.is_some() && ui.button("Reset to 1:1 Default").clicked() {
                    prof.set_binding(state.selected_remap_btn, None);
                    dirty = true;
                }
                let rem_w = ui.available_rect_before_wrap().width().max(160.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(rem_w, 36.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(rem_w);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "Selected Input: {}",
                                    state.selected_remap_btn.id_str()
                                ))
                                .strong()
                                .size(16.0)
                                .color(pal.text_primary),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(cur_desc).size(12.5).color(pal.accent))
                                .wrap(),
                        );
                    },
                );
            });
        });

        ui.add_space(10.0);
        ui.label(RichText::new("Activation Behavior").size(12.0).color(pal.text_secondary));
        let mut mod_idx: u8 = match cur_bind.as_ref().map(|b| &b.modifier) {
            Some(BindingModifier::Toggle) => 1,
            Some(BindingModifier::Turbo { .. }) => 2,
            _ => 0,
        };
        if segmented_control(ui, pal, &mut mod_idx, &[("Hold (Normal)", 0), ("Toggle Latch", 1), ("Turbo 15 Hz", 2)]) {
            let target = cur_bind
                .as_ref()
                .map(|b| b.target.clone())
                .unwrap_or(RemapTarget::GamepadButton(state.selected_remap_btn));
            let modifier = match mod_idx {
                1 => BindingModifier::Toggle,
                2 => BindingModifier::Turbo { hz: 15 },
                _ => BindingModifier::Hold,
            };
            prof.set_binding(state.selected_remap_btn, Some(ButtonBinding { target, modifier }));
            dirty = true;
        }

        ui.add_space(10.0);
        ui.label(RichText::new("Assign Action").size(12.0).color(pal.text_secondary));
        ui.horizontal_wrapped(|ui| {
            for (lbl, target) in [
                ("Key: Space", RemapTarget::Keyboard(KeyTarget::Space)),
                ("Key: Shift", RemapTarget::Keyboard(KeyTarget::Shift)),
                ("Key: Ctrl", RemapTarget::Keyboard(KeyTarget::Ctrl)),
                ("Key: E", RemapTarget::Keyboard(KeyTarget::E)),
                ("Key: R", RemapTarget::Keyboard(KeyTarget::R)),
                ("Key: F", RemapTarget::Keyboard(KeyTarget::F)),
                ("Key: Tab", RemapTarget::Keyboard(KeyTarget::Tab)),
                ("Key: Esc", RemapTarget::Keyboard(KeyTarget::Esc)),
                ("Mouse Left", RemapTarget::MouseClick(MouseButton::Left)),
                ("Mouse Right", RemapTarget::MouseClick(MouseButton::Right)),
                ("Gyro Ratchet Hold", RemapTarget::GyroRatchetHold),
                ("Cross / A", RemapTarget::GamepadButton(PhysicalButton::Cross)),
                ("Circle / B", RemapTarget::GamepadButton(PhysicalButton::Circle)),
                ("Square / X", RemapTarget::GamepadButton(PhysicalButton::Square)),
                ("Triangle / Y", RemapTarget::GamepadButton(PhysicalButton::Triangle)),
                ("L3 Click", RemapTarget::GamepadButton(PhysicalButton::L3)),
                ("R3 Click", RemapTarget::GamepadButton(PhysicalButton::R3)),
                ("Disable Button", RemapTarget::Disabled),
            ] {
                let is_cur = cur_bind.as_ref().map(|b| &b.target) == Some(&target);
                let btn = egui::Button::new(
                    RichText::new(lbl).color(if is_cur { Color32::WHITE } else { pal.text_primary }),
                )
                .fill(if is_cur { pal.accent } else { pal.well });
                if ui.add(btn).clicked() {
                    let modifier = cur_bind
                        .as_ref()
                        .map(|b| b.modifier.clone())
                        .unwrap_or(BindingModifier::Hold);
                    prof.set_binding(
                        state.selected_remap_btn,
                        Some(ButtonBinding { target, modifier }),
                    );
                    dirty = true;
                }
            }
        });

        if !prof.bindings.is_empty() {
            ui.add_space(12.0);
            ui.separator();
            ui.label(RichText::new("Active Custom Bindings").size(12.0).color(pal.text_secondary));
            let mut to_clear: Option<String> = None;
            for (k, b) in &prof.bindings {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).strong());
                    ui.label("->");
                    ui.label(format!("{} ({})", human_target_label(&b.target), human_modifier_label(&b.modifier)));
                    if ui.small_button("Remove").clicked() {
                        to_clear = Some(k.clone());
                    }
                });
            }
            if let Some(rm) = to_clear {
                prof.bindings.remove(&rm);
                dirty = true;
            }
        }
    });

    if dirty {
        supervisor.send_command(EngineCommand::UpdateProfile {
            profile_idx: prof_idx,
            profile: prof,
        });
    }
}

fn render_triggers_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
) {
    let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
    let mut prof = snap.profiles.get(prof_idx).cloned().unwrap_or_default();
    let mut prof_dirty = false;

    ui.columns(2, |cols| {
        card_frame(pal).show(&mut cols[0], |ui| {
            section_header(ui, pal, "Left Trigger (L2)", "DualSense motorized resistance profile.");
            draw_trigger_force_profile(ui, pal, "L2", prof.l2_effect, prof.trigger_intensity);
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("l2_preset_cb")
                .width(220.0)
                .selected_text(prof.l2_effect.mode_name())
                .show_ui(ui, |ui| {
                    for &name in &TriggerEffect::PRESET_NAMES {
                        if ui.selectable_label(prof.l2_effect.mode_name() == name, name).clicked() {
                            supervisor.send_command(EngineCommand::SetAdaptiveTriggers {
                                slot: slot_idx,
                                l2: Some(TriggerEffect::preset_by_name(name)),
                                r2: None,
                                intensity: None,
                            });
                        }
                    }
                });
        });

        card_frame(pal).show(&mut cols[1], |ui| {
            section_header(ui, pal, "Right Trigger (R2)", "Weapon break, bow tension, recoil, or slope.");
            draw_trigger_force_profile(ui, pal, "R2", prof.r2_effect, prof.trigger_intensity);
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("r2_preset_cb")
                .width(220.0)
                .selected_text(prof.r2_effect.mode_name())
                .show_ui(ui, |ui| {
                    for &name in &TriggerEffect::PRESET_NAMES {
                        if ui.selectable_label(prof.r2_effect.mode_name() == name, name).clicked() {
                            supervisor.send_command(EngineCommand::SetAdaptiveTriggers {
                                slot: slot_idx,
                                l2: None,
                                r2: Some(TriggerEffect::preset_by_name(name)),
                                intensity: None,
                            });
                        }
                    }
                });
        });
    });

    ui.add_space(14.0);

    card_frame(pal).show(ui, |ui| {
        section_header(ui, pal, "Motor Force, Lightbar & Indicator LEDs", "");
        ui.label(RichText::new("Global Trigger Force Intensity").size(12.0).color(pal.text_secondary));
        let mut int_val = prof.trigger_intensity;
        if segmented_control(
            ui,
            pal,
            &mut int_val,
            &[
                ("Off", TriggerIntensity::Off),
                ("Weak", TriggerIntensity::Weak),
                ("Medium", TriggerIntensity::Medium),
                ("Strong", TriggerIntensity::Strong),
                ("Full", TriggerIntensity::Full),
            ],
        ) {
            supervisor.send_command(EngineCommand::SetAdaptiveTriggers {
                slot: slot_idx,
                l2: None,
                r2: None,
                intensity: Some(int_val),
            });
        }

        ui.add_space(12.0);
        ui.label(RichText::new("Lightbar Mode").size(12.0).color(pal.text_secondary));
        if segmented_control(
            ui,
            pal,
            &mut prof.lightbar_mode,
            &[
                ("Manual RGB", LightbarMode::ManualRgb),
                ("Battery Health", LightbarMode::BatteryGradient),
                ("Cobalt Blue", LightbarMode::ProfileBlue),
                ("Rainbow", LightbarMode::RainbowCycle),
                ("DS4 Game", LightbarMode::Ds4GamePassthrough),
                ("Off", LightbarMode::Off),
            ],
        ) {
            prof_dirty = true;
        }

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Player Indicator LEDs:").size(12.5).color(pal.text_secondary));
            for n in 0..=5u8 {
                if ui.selectable_label(prof.player_leds == n, format!("{n}")).clicked() {
                    prof.player_leds = n;
                    prof_dirty = true;
                    supervisor.send_command(EngineCommand::SetLeds {
                        slot: slot_idx,
                        rgb: None,
                        player_leds: Some(n),
                        mic_led: None,
                    });
                }
            }
            ui.separator();
            ui.label(RichText::new("Mic LED:").size(12.5).color(pal.text_secondary));
            for (lbl, mode) in [
                ("Off", MicLedMode::Off),
                ("Solid Orange", MicLedMode::SolidOrange),
                ("Pulse", MicLedMode::PulseOrange),
            ] {
                if ui.button(lbl).clicked() {
                    supervisor.send_command(EngineCommand::SetLeds {
                        slot: slot_idx,
                        rgb: None,
                        player_leds: None,
                        mic_led: Some(mode),
                    });
                }
            }
        });
    });

    if prof_dirty {
        supervisor.send_command(EngineCommand::UpdateProfile {
            profile_idx: prof_idx,
            profile: prof,
        });
    }
}

fn render_audio_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    supervisor: &auraforge_engine::EngineSupervisor,
) {
    card_frame(pal).show(ui, |ui| {
        section_header_with_actions(
            ui,
            pal,
            "USB Audio Topology Doctor",
            "Detects 2-channel Stereo collapse & restores PC speakers when DualSense hijacks default audio.",
            560.0,
            |ui| {
                if primary_button(ui, pal, "1-Click Audio Doctor Fix").clicked() {
                    supervisor.send_command(EngineCommand::RunAudioDoctorFix);
                }
                if ui.button("Re-Scan Audio").clicked() {
                    supervisor.send_command(EngineCommand::RefreshAudioDoctor);
                }
            },
        );

        if let Some(doc) = &snap.audio_doctor {
            well_frame(pal).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(&doc.actionable_summary).color(pal.text_primary));
            });
        }
    });

    ui.add_space(14.0);

    ui.columns(2, |cols| {
        card_frame(pal).show(&mut cols[0], |ui| {
            section_header(
                ui,
                pal,
                "Per-Process Audio-to-Haptics",
                "Isolates active game audio via Win11 WASAPI Process Loopback (ignores Discord & browser).",
            );
            let mut cfg: AudioHapticsConfig = snap.audio_haptics;
            let mut dirty = false;
            if labeled_switch(ui, pal, "Enable Game Audio Haptics", &mut cfg.enabled) {
                dirty = true;
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Audio Capture Source").size(12.0).color(pal.text_secondary));
            if segmented_control(
                ui,
                pal,
                &mut cfg.game_only_process_loopback,
                &[
                    ("Linked Game Only", true),
                    ("Full PC System Audio", false),
                ],
            ) {
                dirty = true;
            }
            ui.add_space(4.0);
            if labeled_switch(
                ui,
                pal,
                "Mirror Audio to Pad Speaker (USB Ch 1-2)",
                &mut cfg.passthrough_speaker_ch1_2,
            ) {
                dirty = true;
            }
            ui.add_space(8.0);
            if ui.add(egui::Slider::new(&mut cfg.bass_gain, 0.0..=3.0).text("Sub-Bass (25-95 Hz)")).changed() {
                dirty = true;
            }
            if ui.add(egui::Slider::new(&mut cfg.mid_gain, 0.0..=3.0).text("Impact Punch (110-420 Hz)")).changed() {
                dirty = true;
            }
            if ui.add(egui::Slider::new(&mut cfg.transient_gain, 0.0..=3.0).text("Transient Attack")).changed() {
                dirty = true;
            }
            if dirty {
                supervisor.send_command(EngineCommand::SetAudioHapticsConfig(cfg));
            }
        });

        card_frame(pal).show(&mut cols[1], |ui| {
            section_header(
                ui,
                pal,
                "Speaker & Microphone Bench",
                "Test DualSense 48 kHz speaker output and bind B16 to Windows Mic Mute.",
            );
            ui.horizontal_wrapped(|ui| {
                if ui.button("Play 48 kHz Chirp").clicked() {
                    supervisor.send_command(EngineCommand::TriggerSpeakerTestChirp { duration_ms: 450 });
                }
                if ui.button("Sample Mic Level").clicked() {
                    supervisor.send_command(EngineCommand::SampleMicrophoneLevel { duration_ms: 150 });
                }
                if ui.button("Toggle System Mic Mute").clicked() {
                    supervisor.send_command(EngineCommand::ToggleWindowsMicMute);
                }
            });
            ui.add_space(12.0);
            let norm = ((snap.mic_level.db_fs + 96.0) / 96.0).clamp(0.0, 1.0);
            draw_bar(ui, pal, "Microphone Input Level", norm, &format!("{:.1} dBFS", snap.mic_level.db_fs));
            ui.add_space(8.0);
            let mic_txt = match snap.windows_mic_muted {
                Some(true) => "Windows Default Mic: Muted",
                Some(false) => "Windows Default Mic: Live",
                None => "Windows Default Mic: Unavailable",
            };
            status_pill(
                ui,
                pal,
                mic_txt,
                if snap.windows_mic_muted == Some(true) { pal.warn } else { pal.pass },
            );
        });
    });
}

fn render_diagnostics_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    segmented_control(
        ui,
        pal,
        &mut state.diag_sub_tab,
        &[
            ("Live Vector Bench", DiagSubTab::LiveBench),
            ("Hardware Stick Calibration", DiagSubTab::HardwareCalib),
            ("QC Certificates & History", DiagSubTab::QcReports),
        ],
    );
    ui.add_space(12.0);

    match state.diag_sub_tab {
        DiagSubTab::LiveBench => {
            if let Some(s) = slot {
                let dz = snap
                    .profiles
                    .get(s.active_profile_idx)
                    .map(|p| p.left_stick.deadzone as f32)
                    .unwrap_or(0.08);
                card_frame(pal).show(ui, |ui| {
                    section_header_with_actions(
                        ui,
                        pal,
                        "Precision Stick & Jitter Instruments",
                        "Real-time polar circularity, 10x center lens, and 0.33µs sensor-clock jitter.",
                        650.0,
                        |ui| {
                            if primary_button(ui, pal, "3.0s Hands-Off Check").clicked() {
                                supervisor.send_command(EngineCommand::StartHandsOffCalibration { slot: s.slot_index });
                            }
                            if ui.button("Apply Rec DZ").clicked() {
                                supervisor.send_command(EngineCommand::ApplyRecommendedDeadzoneToProfile { slot: s.slot_index });
                            }
                            if ui.button("Reset Bench").clicked() {
                                supervisor.send_command(EngineCommand::ResetDiagnostics { slot: s.slot_index });
                            }
                        },
                    );

                    ui.horizontal_wrapped(|ui| {
                        draw_stick_polar_radar(
                            ui, pal, "L3", "LEFT STICK", s.left_radar.raw_x, s.left_radar.raw_y,
                            s.left_radar.shaped_x, s.left_radar.shaped_y, &s.left_radar.bins_36,
                            &s.left_radar.trace_points, dz,
                        );
                        draw_stick_polar_radar(
                            ui, pal, "R3", "RIGHT STICK", s.right_radar.raw_x, s.right_radar.raw_y,
                            s.right_radar.shaped_x, s.right_radar.shaped_y, &s.right_radar.bins_36,
                            &s.right_radar.trace_points, dz,
                        );
                        ui.vertical(|ui| {
                            draw_center_drift_lens(ui, pal, s, dz);
                            ui.add_space(6.0);
                            draw_imu_horizon_and_touchpad(ui, pal, s);
                        });
                    });
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        draw_drift_oscilloscope(ui, pal, s);
                        draw_polling_jitter_scope(ui, pal, s);
                    });
                });
            } else {
                card_frame(pal).show(ui, |ui| {
                    section_header(
                        ui,
                        pal,
                        "Connect a Controller to Start Live Telemetry",
                        "Honest telemetry stays Untested until a physical DualSense, Edge, or DualShock 4 streams HID packets.",
                    );
                });
            }
        }

        DiagSubTab::HardwareCalib => {
            card_frame(pal).show(ui, |ui| {
                section_header(
                    ui,
                    pal,
                    "2-Stage Safe Sandbox Hardware Stick Calibration (USB Only)",
                    "Stage 1 writes to temporary RAM (reverts on unplug). Stage 2 commits permanent NVS flash after verification & double confirmation.",
                );
                if let Some(s) = slot {
                    ui.monospace(format!(
                        "Active Stage: {:?}  •  Recommended Deadzone: {}%  •  {}",
                        s.stick_calibration_stage, s.recommended_deadzone_pct, s.status_message
                    ));
                    ui.add_space(10.0);
                    // FIX #36 & #42: Add missing Record Center Sample step and safety-lock permanent NVS flash.
                    ui.horizontal_wrapped(|ui| {
                        for (lbl, act) in [
                            ("1. Arm USB Session", StickCalibCommand::StartUsbSession),
                            ("2. Sample Center", StickCalibCommand::BeginCenterSampling),
                            ("2b. Record Center", StickCalibCommand::RecordCenterSample),
                            ("3. Apply RAM Center", StickCalibCommand::ApplyCenterToTempRam),
                            ("4. Sweep Range", StickCalibCommand::BeginRangeSampling),
                            ("5. Apply RAM Sandbox", StickCalibCommand::ApplyRangeToTempRam),
                            ("6. Verify Post-RAM Drift", StickCalibCommand::ArmFirstNvsConfirmation),
                            ("Abort", StickCalibCommand::AbortSession),
                        ] {
                            if ui.button(lbl).clicked() {
                                supervisor.send_command(EngineCommand::StepHardwareStickCalibration {
                                    slot: s.slot_index,
                                    action: act,
                                });
                            }
                        }
                    });
                    ui.add_space(8.0);
                    labeled_switch(
                        ui,
                        pal,
                        "Confirm permanent NVS flash write (safety-locked until USB report verification)",
                        &mut state.second_nvs_confirm,
                    );
                    ui.add_space(6.0);
                    if danger_button(ui, pal, "7. Commit Permanent NVS Flash (Safety-Locked)").clicked() {
                        supervisor.send_command(EngineCommand::StepHardwareStickCalibration {
                            slot: s.slot_index,
                            action: StickCalibCommand::CommitPermanentNvs {
                                second_confirm_checked: state.second_nvs_confirm,
                            },
                        });
                    }
                } else {
                    ui.label(
                        RichText::new(
                            "Plug in a DualSense or DualShock 4 over wired USB-C to unlock live calibration commands.",
                        )
                        .color(pal.text_secondary),
                    );
                    ui.add_space(8.0);
                    ui.add_enabled_ui(false, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for lbl in [
                                "1. Arm USB Session",
                                "2. Sample Center",
                                "2b. Record Center",
                                "3. Apply RAM Center",
                                "4. Sweep Range",
                                "5. Apply RAM Sandbox",
                                "6. Verify Post-RAM Drift",
                                "7. Commit Permanent NVS Flash (Safety-Locked)",
                            ] {
                                let _ = ui.button(lbl);
                            }
                        });
                    });
                }
            });
        }

        DiagSubTab::QcReports => {
            card_frame(pal).show(ui, |ui| {
                section_header(
                    ui,
                    pal,
                    "Offline Vector SVG QC Certificates",
                    "Exports self-contained HTML5 + SVG Polar Radars, JSON, and TXT repair tickets.",
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label("Shop:");
                    ui.text_edit_singleline(&mut state.shop_name);
                    ui.label("Tech:");
                    ui.text_edit_singleline(&mut state.technician);
                    ui.label("Ticket:");
                    ui.text_edit_singleline(&mut state.ticket_id);
                });
                ui.add_space(10.0);
                labeled_switch(
                    ui,
                    pal,
                    "Mask hardware MAC / Serial on exported certificate files",
                    &mut state.mask_qc_mac,
                );
                ui.add_space(6.0);
                let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, pal, "Export SVG HTML + JSON + TXT").clicked() {
                        let out_dir: PathBuf =
                            auraforge_engine::qc_reports::default_qc_reports_dir();
                        supervisor.send_command(EngineCommand::ExportQcCertificate {
                            slot: slot_idx,
                            metadata: RepairShopMetadata {
                                shop_name: state.shop_name.clone(),
                                technician: state.technician.clone(),
                                ticket_or_customer: state.ticket_id.clone(),
                                notes: String::new(),
                                mask_identifier: state.mask_qc_mac,
                            },
                            out_dir,
                        });
                    }
                    if ui.button("Open Reports Folder").clicked() {
                        let out_dir = auraforge_engine::qc_reports::default_qc_reports_dir();
                        let _ = std::fs::create_dir_all(&out_dir);
                        let _ = std::process::Command::new("explorer").arg(&out_dir).spawn();
                    }
                    if ui.button("Capture Before-Repair Baseline").clicked() {
                        supervisor.send_command(EngineCommand::CaptureBeforeRepairBaseline { slot: slot_idx });
                    }
                    if snap.has_before_repair_baseline {
                        status_pill(ui, pal, "Before-Repair Baseline Saved", pal.pass);
                    }
                });

                if let Some(path) = &snap.last_exported_qc_html {
                    ui.add_space(8.0);
                    ui.monospace(format!("Latest Certificate: {path}"));
                }

                if let Some(s) = slot {
                    ui.add_space(12.0);
                    ui.separator();
                    for step in evaluate_guided_test_steps(s) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("Step {}", step.step_number)).strong());
                            ui.label(step.title);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.colored_label(grade_color(step.grade, pal), step.grade.as_str());
                            });
                        });
                    }
                }
            });
        }
    }
}

fn render_settings_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
    theme_cfg: &mut UiThemeConfig,
    state: &mut AppUiState,
) -> bool {
    let mut theme_changed = false;

    ui.columns(2, |cols| {
        card_frame(pal).show(&mut cols[0], |ui| {
            section_header(
                ui,
                pal,
                "Appearance & Contrast Engine",
                "All surfaces enforce >= 4.5:1 text & accent readability.",
            );
            ui.label(RichText::new("Surface Theme").size(12.0).color(pal.text_secondary));
            for preset in SurfacePreset::ALL {
                if ui.selectable_label(theme_cfg.surface == preset, preset.label()).clicked() {
                    theme_cfg.surface = preset;
                    theme_changed = true;
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Accent Color").size(12.0).color(pal.text_secondary));
            ui.horizontal_wrapped(|ui| {
                for acc in AccentChoice::ALL {
                    if ui.selectable_label(theme_cfg.accent_choice == acc, acc.label()).clicked() {
                        theme_cfg.accent_choice = acc;
                        theme_changed = true;
                    }
                }
            });
            if theme_cfg.accent_choice == AccentChoice::CustomHex {
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut state.custom_hex_draft);
                    if ui.button("Apply").clicked() {
                        theme_cfg.custom_accent_hex = state.custom_hex_draft.clone();
                        theme_changed = true;
                    }
                });
            }
            ui.add_space(8.0);
            if ui.add(egui::Slider::new(&mut theme_cfg.text_scale, 0.85..=1.30).text("UI Scale")).changed() {
                theme_changed = true;
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Contrast Verified: Text {:.1}:1  •  Accent {:.1}:1",
                    contrast_ratio(pal.text_primary, pal.panel),
                    contrast_ratio(pal.accent, pal.panel)
                ))
                .size(11.5)
                .color(pal.text_secondary),
            );
        });

        card_frame(pal).show(&mut cols[1], |ui| {
            section_header(
                ui,
                pal,
                "Profiles & Game Auto-Switching",
                "Create profiles and link game executables (e.g. eldenring.exe).",
            );
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut state.new_profile_name);
                if primary_button(ui, pal, "Create Profile").clicked() {
                    supervisor.send_command(EngineCommand::CreateProfile {
                        name: state.new_profile_name.clone(),
                    });
                    state.new_profile_name.clear();
                }
            });
            if snap.profiles.len() > 1 {
                ui.add_space(6.0);
                if danger_button(ui, pal, "Delete Active Profile").clicked() {
                    supervisor.send_command(EngineCommand::DeleteProfile { profile_idx: prof_idx });
                }
            }

            if let Some(base_prof) = snap.profiles.get(prof_idx) {
                let mut prof = base_prof.clone();
                let mut dirty = false;
                ui.add_space(12.0);
                ui.label(
                    RichText::new(format!("Auto-Switch Executables for '{}'", prof.name))
                        .size(12.0)
                        .color(pal.text_secondary),
                );
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut state.linked_exe_draft);
                    if ui.button("Link .exe").clicked() {
                        let clean = state.linked_exe_draft.trim().to_string();
                        if !clean.is_empty()
                            && !prof.linked_executables.iter().any(|e| e.eq_ignore_ascii_case(&clean))
                        {
                            prof.linked_executables.push(clean);
                            state.linked_exe_draft.clear();
                            dirty = true;
                        }
                    }
                });
                if !prof.linked_executables.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for exe in &prof.linked_executables {
                            status_pill(ui, pal, exe, pal.accent);
                        }
                        if ui.small_button("Clear").clicked() {
                            prof.linked_executables.clear();
                            dirty = true;
                        }
                    });
                }
                if dirty {
                    supervisor.send_command(EngineCommand::UpdateProfile {
                        profile_idx: prof_idx,
                        profile: prof,
                    });
                }
            }
        });
    });

    ui.add_space(14.0);

    card_frame(pal).show(ui, |ui| {
        section_header(
            ui,
            pal,
            "My Controllers (Remembered Hardware)",
            "Custom nicknames persist offline by controller MAC address.",
        );
        if snap.known_controllers.is_empty() {
            ui.label(
                RichText::new("No controllers registered yet. Connect any Sony controller once to save its profile.")
                    .color(pal.text_secondary),
            );
        }
        for rec in &snap.known_controllers {
            let draft = state
                .nickname_drafts
                .entry(rec.id_key.clone())
                .or_insert_with(|| rec.nickname.clone());
            ui.horizontal(|ui| {
                ui.monospace(format!("{}  [{}]", rec.id_key, rec.board_revision));
                ui.text_edit_singleline(draft);
                if ui.button("Save Name").clicked() {
                    supervisor.send_command(EngineCommand::RenameKnownController {
                        id_key: rec.id_key.clone(),
                        nickname: draft.clone(),
                    });
                }
            });
        }
    });

    theme_changed
}

fn draw_bar(ui: &mut Ui, pal: Palette, label: &str, frac: f32, value_txt: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(pal.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.monospace(value_txt);
        });
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(4), pal.well);
    let fill_w = rect.width() * frac.clamp(0.0, 1.0);
    if fill_w > 1.0 {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height())),
            CornerRadius::same(4),
            pal.accent,
        );
    }
    p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, pal.hairline), StrokeKind::Inside);
}