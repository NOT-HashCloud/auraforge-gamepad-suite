//! Commercial Native Windows 11 Companion Workspace (`auraforge-app::gui`):
//! - 7 focused workspaces with crisp sidebar icons, interactive DualSense hero visual,
//!   KPI metric tiles, pill toggle switches, segmented controls, and human-friendly labels
//!   (zero raw Rust enum dumps, zero cramped debug walls).

use std::ffi::c_void;
use std::path::PathBuf;

use auraforge_audio::AudioHapticsConfig;
use auraforge_drivers::send_input::{KeyTarget, MouseButton};
use auraforge_drivers::vigem_ioctl::VigemTargetKind;
use auraforge_engine::profiles::{
    BindingModifier, ButtonBinding, GyroAxisMix, GyroMode, LightbarMode, MicButtonAction,
    PhysicalButton, RemapTarget, TouchpadMode, TransportPreference,
};
use auraforge_protocol::math::HapticBalanceMode;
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
use crate::battery_alerts::{format_tray_tooltip, send_windows_low_battery_notification};
use crate::support_report::{
    export_support_report_to_default_dir, get_support_reports_dir, open_folder_in_explorer,
};
use crate::theme::{
    build_palette, contrast_ratio, show_card, show_well, well_frame, AccentChoice,
    ControllerShellColorway, ControllerVisualStyle, LightbarGlowLevel, Palette, PromptGlyphStyle,
    StandbyOverviewMode, SurfacePreset, UiDensity, UiThemeConfig,
};
use crate::widgets::{
    danger_button, draw_sidebar_brand, labeled_slider, labeled_switch, metric_tile,
    nav_rail_button, primary_button, section_header, section_header_with_actions,
    segmented_control, status_pill, NavIcon,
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
    pub last_scroll_content_rect: egui::Rect,
    pub last_panel_max_x: f32,
    pub last_support_report_status: Option<String>,
    pub last_battery_test_status: Option<String>,
    pub settings_preview_standby: bool,
    pub pending_profile_export_idx: Option<usize>,
    pub running_apps_cache: Vec<auraforge_engine::game_watcher::RunningAppCandidate>,
    pub running_apps_loaded_once: bool,
    pub selected_running_exe: String,
    pub gyro_360_countdown_until: Option<std::time::Instant>,
    pub gyro_360_observed_deg: f64,
    pub gyro_calc_preset: auraforge_engine::profiles::GyroGamePreset,
    pub gyro_calc_game_sens: f64,
    pub gyro_calc_cm_per_360: f64,
    pub gyro_calc_dpi: f64,
    pub macro_selected_event_idx: usize,
    pub macro_add_catalog_idx: usize,
    pub macro_preview_started_at: Option<std::time::Instant>,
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
            last_scroll_content_rect: egui::Rect::NOTHING,
            last_panel_max_x: 0.0,
            last_support_report_status: None,
            last_battery_test_status: None,
            settings_preview_standby: false,
            pending_profile_export_idx: None,
            running_apps_cache: Vec::new(),
            running_apps_loaded_once: false,
            selected_running_exe: String::new(),
            gyro_360_countdown_until: None,
            gyro_360_observed_deg: 360.0,
            gyro_calc_preset: auraforge_engine::profiles::GyroGamePreset::Cs2ApexSource,
            gyro_calc_game_sens: 2.0,
            gyro_calc_cm_per_360: 30.0,
            gyro_calc_dpi: 800.0,
            macro_selected_event_idx: 0,
            macro_add_catalog_idx: 6, // L2 Trigger by default
            macro_preview_started_at: None,
            nickname_drafts: std::collections::BTreeMap::new(),
        }
    }
}

pub struct UiFrameResult {
    pub close_to_tray_requested: bool,
    pub theme_changed: bool,
    pub pending_profile_import_xml: Option<bool>,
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
        pending_profile_import_xml: None,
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
                        .width(170.0)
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

            // FIX #59 & #61: Use floating overlay scrollbar and match ScrollArea width 1:1 with
            // CentralPanel so cards align pixel-flush with the top header and shrink immediately.
            state.last_panel_max_x = ui.max_rect().max.x;
            ui.spacing_mut().scroll.floating = true;
            let outer_panel_w = ui.available_width().max(240.0);
            ScrollArea::vertical()
                .id_salt((state.active_tab as u8) * 10 + (state.diag_sub_tab as u8))
                .max_width(outer_panel_w)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(outer_panel_w);
                    ui.set_min_width(outer_panel_w);
                    match state.active_tab {
                        WorkspaceTab::Overview => {
                            render_overview_tab(
                                ui,
                                pal,
                                snap,
                                active_slot,
                                cur_prof_idx,
                                supervisor,
                                state,
                            );
                        }
                        WorkspaceTab::SticksGyro => {
                            render_sticks_gyro_tab(
                                ui,
                                pal,
                                snap,
                                active_slot,
                                cur_prof_idx,
                                supervisor,
                                state,
                            );
                        }
                        WorkspaceTab::Remapper => {
                            render_remapper_tab(
                                ui,
                                pal,
                                snap,
                                active_slot,
                                cur_prof_idx,
                                supervisor,
                                state,
                            );
                        }
                        WorkspaceTab::Triggers => {
                            render_triggers_tab(
                                ui,
                                pal,
                                snap,
                                active_slot,
                                cur_prof_idx,
                                supervisor,
                            );
                        }
                        WorkspaceTab::Audio => {
                            render_audio_tab(ui, pal, snap, cur_prof_idx, supervisor);
                        }
                        WorkspaceTab::Diagnostics => {
                            render_diagnostics_tab(ui, pal, snap, active_slot, supervisor, state);
                        }
                        WorkspaceTab::Settings => {
                            let (th_changed, import_req) = render_settings_tab(
                                ui,
                                pal,
                                snap,
                                cur_prof_idx,
                                supervisor,
                                theme_cfg,
                                state,
                            );
                            result.theme_changed = th_changed;
                            result.pending_profile_import_xml = import_req;
                        }
                    }
                    state.last_scroll_content_rect = ui.min_rect();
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

    // FIX #59: Hero Row sized to exact available width (`left_w + gap + right_w == total_w`)
    // with matched 364px height so both hero cards align top-to-bottom at every window size.
    let hero_h = 364.0;
    ui.horizontal_top(|ui| {
        let total_w = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let right_w = (total_w * 0.38).clamp(300.0, 420.0).min(total_w * 0.46);
        let left_w = (total_w - right_w - gap).max(240.0);

        ui.allocate_ui_with_layout(
            Vec2::new(left_w, hero_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(left_w);
                let res = draw_dualsense_hero(ui, pal, &prof, slot, None, false, hero_h);
                if let Some(btn) = res.clicked_button {
                    state.selected_remap_btn = btn;
                    state.active_tab = WorkspaceTab::Remapper;
                }
            },
        );

        ui.allocate_ui_with_layout(
            Vec2::new(right_w, hero_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(right_w);
                show_card(ui, pal, |ui| {
                    ui.set_min_height(hero_h - 34.0);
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
                            "Start (Connect Pad)"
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
                    ui.label(RichText::new("Quick Lightbar Color & Picker").size(12.0).color(pal.text_secondary));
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
                        if ui.color_edit_button_srgb(&mut prof.lightbar_rgb).changed() {
                            prof.lightbar_mode = LightbarMode::ManualRgb;
                            dirty = true;
                            supervisor.send_command(EngineCommand::SetLeds {
                                slot: slot_idx,
                                rgb: Some(prof.lightbar_rgb),
                                player_leds: None,
                                mic_led: None,
                            });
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

    // FIX #59: Equal 4-column KPI Metric Row spanning 100% of Overview width.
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
    let (hz_val, hz_sub) = match slot {
        Some(s) if s.polling.avg_hz > 0.0 => (
            format!("{:.0} Hz", s.polling.avg_hz),
            format!(
                "Jitter {:.2} ms • Clock {:.2} ms",
                s.polling.host_jitter_ms, s.polling.sensor_clock_mean_ms
            ),
        ),
        _ => ("—".to_string(), "Waiting for HID packets".to_string()),
    };
    let fg_val = if snap.foreground_exe.is_empty() {
        "Desktop".to_string()
    } else {
        snap.foreground_exe.clone()
    };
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
            "Run bundled ViGEmBus setup".to_string(),
            pal.warn,
        )
    };
    ui.columns(4, |cols| {
        metric_tile(&mut cols[0], pal, "POWER & HARDWARE", &bat_val, &bat_sub, bat_col);
        metric_tile(&mut cols[1], pal, "POLLING & LATENCY", &hz_val, &hz_sub, pal.accent);
        metric_tile(
            &mut cols[2],
            pal,
            "FOREGROUND WATCHER",
            &fg_val,
            "Auto-switches linked profiles",
            pal.text_primary,
        );
        metric_tile(&mut cols[3], pal, "KERNEL DRIVERS", &drv_val, &drv_sub, drv_col);
    });

    if let Some(s) = slot {
        if !s.transport_hint.is_empty() {
            ui.add_space(12.0);
            show_card(ui, pal, |ui| {
                ui.add(egui::Label::new(RichText::new(&s.transport_hint).color(pal.warn)).wrap());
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
    state: &mut AppUiState,
) {
    let Some(base_prof) = snap.profiles.get(prof_idx) else {
        return;
    };
    let mut prof = base_prof.clone();
    let mut dirty = false;

    ui.columns(2, |cols| {
        if render_stick_shaping_card(
            &mut cols[0],
            pal,
            "Left Analog Stick",
            "Radial deadzone, anti-deadzone & response curve.",
            "LS",
            &mut prof.left_stick,
        ) {
            dirty = true;
        }
        if render_stick_shaping_card(
            &mut cols[1],
            pal,
            "Right Analog Stick",
            "Precision camera shaping & anti-deadzone.",
            "RS",
            &mut prof.right_stick,
        ) {
            dirty = true;
        }
    });

    ui.add_space(14.0);

    show_card(ui, pal, |ui| {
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
        ui.label(RichText::new("Horizontal Gyro Axis Mix").size(12.0).color(pal.text_secondary));
        if segmented_control(
            ui,
            pal,
            &mut prof.gyro.axis_mix,
            &[
                ("Yaw Only", GyroAxisMix::YawOnly),
                ("Roll Only", GyroAxisMix::RollOnly),
                ("Combined Yaw + Roll", GyroAxisMix::CombinedYawRoll),
            ],
        ) {
            dirty = true;
        }

        ui.add_space(10.0);
        // FIX #59: 2-column grid with `labeled_slider` so sliders never overflow narrow or zoomed windows.
        ui.columns(2, |cols| {
            if labeled_slider(
                &mut cols[0],
                pal,
                "Natural Scale (RWS)",
                &mut prof.gyro.natural_scale,
                0.5..=8.0,
            ) {
                dirty = true;
            }
            if labeled_slider(
                &mut cols[0],
                pal,
                "Stillness Deadzone (rad/s)",
                &mut prof.gyro.deadzone_rad_s,
                0.0..=0.08,
            ) {
                dirty = true;
            }
            cols[0].add_space(4.0);
            if labeled_switch(
                &mut cols[0],
                pal,
                "Enable Right-Stick Flick Stick",
                &mut prof.gyro.flick_stick_enabled,
            ) {
                dirty = true;
            }

            if labeled_slider(
                &mut cols[1],
                pal,
                "In-Game 360 Counts",
                &mut prof.gyro.counts_per_360,
                500.0..=16_000.0,
            ) {
                dirty = true;
            }
            if prof.gyro.flick_stick_enabled
                && labeled_slider(
                    &mut cols[1],
                    pal,
                    "Flick Snap Duration (ms)",
                    &mut prof.gyro.flick_stick_time_ms,
                    40.0..=250.0,
                )
            {
                dirty = true;
            }
            cols[1].add_space(4.0);
            if labeled_switch(&mut cols[1], pal, "Invert Pitch (Y)", &mut prof.gyro.invert_y) {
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
        if prof.touchpad_mode == TouchpadMode::MouseAndScroll {
            ui.add_space(6.0);
            if labeled_slider(
                ui,
                pal,
                "Touchpad Cursor Speed",
                &mut prof.touchpad_sensitivity,
                0.4..=3.5,
            ) {
                dirty = true;
            }
        }
    });

    ui.add_space(14.0);

    // FIX #69: Guided Gyro 360 Setup (live 3s delayed 360 spin + observed angle correction + game calculator).
    show_card(ui, pal, |ui| {
        use auraforge_engine::profiles::{
            calibrate_counts_from_observed_turn, GyroGamePreset, GYRO_COUNTS_MAX, GYRO_COUNTS_MIN,
        };
        use std::time::{Duration, Instant};

        section_header(
            ui,
            pal,
            "Guided Gyro 360\u{00B0} Setup",
            "Calibrate exact In-Game 360 Counts via a delayed 360\u{00B0} test spin or game sensitivity calculator.",
        );

        let phys_turn_deg = 360.0 / prof.gyro.natural_scale.max(0.1);
        show_well(ui, pal, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Active 360 Counts: {:.0} px  \u{2022}  Natural Scale: {:.2}x RWS  \u{2022}  Physical Pad Turn for 360\u{00B0}: {:.1}\u{00B0}",
                        prof.gyro.counts_per_360,
                        prof.gyro.natural_scale,
                        phys_turn_deg
                    ))
                    .monospace()
                    .size(11.5)
                    .color(pal.text_primary),
                )
                .wrap(),
            );
        });

        ui.add_space(10.0);
        ui.columns(2, |cols| {
            let left_ui = &mut cols[0];
            left_ui.add(
                egui::Label::new(
                    RichText::new("1. Live In-Game 360\u{00B0} Spin Test")
                        .strong()
                        .size(12.5)
                        .color(pal.text_primary),
                )
                .wrap(),
            );
            left_ui.add(
                egui::Label::new(
                    RichText::new(
                        "Aim at a doorway or corner in-game, start the 3s timer, focus your game, and check where your camera stops.",
                    )
                    .size(11.5)
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            left_ui.add_space(6.0);

            let active_rem = state.gyro_360_countdown_until.and_then(|deadline| {
                let now = Instant::now();
                (deadline > now).then(|| deadline.duration_since(now).as_secs_f32())
            });
            if active_rem.is_none() {
                state.gyro_360_countdown_until = None;
            }

            if let Some(rem_sec) = active_rem {
                let lbl = format!("Cancel Spin ({rem_sec:.1}s)");
                if danger_button(left_ui, pal, &lbl).clicked() {
                    state.gyro_360_countdown_until = None;
                    supervisor.send_command(EngineCommand::CancelGyro360TestSpin);
                }
            } else if primary_button(left_ui, pal, "Fire 360\u{00B0} Test Spin (3s)").clicked() {
                state.gyro_360_countdown_until =
                    Some(Instant::now() + Duration::from_millis(3350));
                supervisor.send_command(EngineCommand::TriggerGyro360TestSpin {
                    counts: prof.gyro.counts_per_360,
                    delay_ms: 3000,
                    duration_ms: 350,
                });
            }

            left_ui.add_space(8.0);
            left_ui.add(
                egui::Label::new(
                    RichText::new("Quick Nudge After Test Spin")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            left_ui.horizontal_wrapped(|ui| {
                for (lbl, mult) in [
                    ("Undershot (+10%)", 1.10_f64),
                    ("Short (+2%)", 1.02_f64),
                    ("Past (-2%)", 0.98_f64),
                    ("Overshot (-10%)", 0.90_f64),
                ] {
                    if ui.button(lbl).clicked() {
                        prof.gyro.counts_per_360 = (prof.gyro.counts_per_360 * mult)
                            .round()
                            .clamp(GYRO_COUNTS_MIN, GYRO_COUNTS_MAX);
                        dirty = true;
                    }
                }
            });

            left_ui.add_space(6.0);
            let _ = labeled_slider(
                left_ui,
                pal,
                "Observed Turn (deg)",
                &mut state.gyro_360_observed_deg,
                90.0..=720.0,
            );
            if left_ui.button("Apply Observed Turn").clicked() {
                prof.gyro.counts_per_360 = calibrate_counts_from_observed_turn(
                    prof.gyro.counts_per_360,
                    state.gyro_360_observed_deg,
                );
                state.gyro_360_observed_deg = 360.0;
                dirty = true;
            }

            let right_ui = &mut cols[1];
            right_ui.add(
                egui::Label::new(
                    RichText::new("2. Game Sensitivity Calculator")
                        .strong()
                        .size(12.5)
                        .color(pal.text_primary),
                )
                .wrap(),
            );
            right_ui.add(
                egui::Label::new(
                    RichText::new(
                        "Pick your game engine (or physical cm/360 + DPI) to compute exact 360\u{00B0} counts directly.",
                    )
                    .size(11.5)
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            right_ui.add_space(6.0);

            let prev_preset = state.gyro_calc_preset;
            let combo_w = (right_ui.available_width() - 8.0).max(110.0);
            egui::ComboBox::from_id_salt("gyro_360_game_preset_picker")
                .width(combo_w)
                .selected_text(state.gyro_calc_preset.label())
                .show_ui(right_ui, |ui| {
                    for p in GyroGamePreset::ALL {
                        ui.selectable_value(&mut state.gyro_calc_preset, p, p.label());
                    }
                });
            if state.gyro_calc_preset != prev_preset {
                if state.gyro_calc_preset == GyroGamePreset::CmPer360AtDpi {
                    state.gyro_calc_cm_per_360 = state.gyro_calc_preset.default_sensitivity();
                } else {
                    state.gyro_calc_game_sens = state.gyro_calc_preset.default_sensitivity();
                }
            }

            right_ui.add_space(6.0);
            let raw_calc = if state.gyro_calc_preset == GyroGamePreset::CmPer360AtDpi {
                let _ = labeled_slider(
                    right_ui,
                    pal,
                    "Target cm / 360\u{00B0}",
                    &mut state.gyro_calc_cm_per_360,
                    10.0..=90.0,
                );
                let _ = labeled_slider(
                    right_ui,
                    pal,
                    "Mouse Reference DPI",
                    &mut state.gyro_calc_dpi,
                    400.0..=6400.0,
                );
                state
                    .gyro_calc_preset
                    .compute_raw_counts_per_360(state.gyro_calc_cm_per_360, state.gyro_calc_dpi)
            } else {
                let range = state.gyro_calc_preset.sensitivity_range();
                state.gyro_calc_game_sens =
                    state.gyro_calc_game_sens.clamp(*range.start(), *range.end());
                let _ = labeled_slider(
                    right_ui,
                    pal,
                    "In-Game Mouse Sensitivity",
                    &mut state.gyro_calc_game_sens,
                    range,
                );
                state
                    .gyro_calc_preset
                    .compute_raw_counts_per_360(state.gyro_calc_game_sens, state.gyro_calc_dpi)
            };

            let clamped_calc = raw_calc.round().clamp(GYRO_COUNTS_MIN, GYRO_COUNTS_MAX);
            right_ui.add_space(6.0);
            let calc_note = if raw_calc > GYRO_COUNTS_MAX {
                format!("Computed: {raw_calc:.0} px (clamped to {GYRO_COUNTS_MAX:.0}; raise game sens slightly)")
            } else if raw_calc < GYRO_COUNTS_MIN {
                format!("Computed: {raw_calc:.0} px (clamped to {GYRO_COUNTS_MIN:.0}; lower game sens slightly)")
            } else {
                format!("Computed 360 Counts: {clamped_calc:.0} px")
            };
            right_ui.add(
                egui::Label::new(
                    RichText::new(calc_note)
                        .monospace()
                        .size(11.5)
                        .color(pal.accent),
                )
                .wrap(),
            );
            right_ui.add_space(6.0);
            if right_ui.button("Apply Calculated 360").clicked() {
                prof.gyro.counts_per_360 = clamped_calc;
                dirty = true;
            }
        });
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
        320.0,
    );
    if let Some(clicked) = res.clicked_button {
        state.selected_remap_btn = clicked;
    }

    ui.add_space(14.0);

    show_card(ui, pal, |ui| {
        let cur_bind = prof.get_binding(state.selected_remap_btn).cloned();
        let cur_macro = prof.get_macro(state.selected_remap_btn).cloned();
        let cur_desc = match &cur_bind {
            None => match &cur_macro {
                Some(m) => format!(
                    "Macro Timeline ({} blocks, {} ms, {})",
                    m.events.len(),
                    m.total_duration_ms(),
                    m.play_mode.label()
                ),
                None => "Default (1:1 Hardware Passthrough)".to_string(),
            },
            Some(b) => format!("{}  •  {}", human_target_label(&b.target), human_modifier_label(&b.modifier)),
        };

        ui.horizontal_top(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if (cur_bind.is_some() || cur_macro.is_some())
                    && ui.button("Reset to 1:1 Default").clicked()
                {
                    prof.set_binding(state.selected_remap_btn, None);
                    prof.set_macro(state.selected_remap_btn, None);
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
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(k).strong());
                    ui.label("->");
                    ui.label(format!(
                        "{} ({})",
                        human_target_label(&b.target),
                        human_modifier_label(&b.modifier)
                    ));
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

    ui.add_space(14.0);

    // FIX #70: Multi-Track Macro Timeline Editor (3 parallel lanes: Gamepad, Key/Mouse, Haptic Cue).
    show_card(ui, pal, |ui| {
        use auraforge_engine::profiles::{
            MacroEventAction, MacroPlayMode, MacroTimeline, MacroTrackEvent, MacroTrackKind,
        };
        use std::time::Instant;

        let target_btn = state.selected_remap_btn;
        section_header(
            ui,
            pal,
            "Multi-Track Macro Timeline Editor",
            "Layer parallel Gamepad, Keyboard/Mouse, and Haptic Rumble blocks on a millisecond timeline.",
        );

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("Target Control: {}", target_btn.id_str()))
                    .strong()
                    .size(13.0)
                    .color(pal.text_primary),
            );
            if ui.button("New Macro").clicked() {
                let starter = MacroTimeline {
                    name: format!("{} Macro", target_btn.id_str()),
                    play_mode: MacroPlayMode::OnceOnPress,
                    loop_gap_ms: 80,
                    events: vec![MacroTrackEvent {
                        action: MacroEventAction::GamepadButton(target_btn),
                        start_ms: 0,
                        duration_ms: 120,
                    }],
                };
                prof.set_macro(target_btn, Some(starter));
                state.macro_selected_event_idx = 0;
                dirty = true;
            }
            if ui.button("Quick-Scope").clicked() {
                prof.set_macro(target_btn, Some(MacroTimeline::preset_quick_scope()));
                state.macro_selected_event_idx = 0;
                dirty = true;
            }
            if ui.button("Slide-Jump").clicked() {
                prof.set_macro(target_btn, Some(MacroTimeline::preset_slide_jump()));
                state.macro_selected_event_idx = 0;
                dirty = true;
            }
            if prof.get_macro(target_btn).is_some() {
                if ui.button("Preview Playhead").clicked() {
                    state.macro_preview_started_at = Some(Instant::now());
                }
                if danger_button(ui, pal, "Clear Macro").clicked() {
                    prof.set_macro(target_btn, None);
                    state.macro_preview_started_at = None;
                    dirty = true;
                }
            }
        });

        if let Some(existing_tl) = prof.get_macro(target_btn).cloned() {
            let mut tl = existing_tl;
            let mut tl_dirty = false;
            if state.macro_selected_event_idx >= tl.events.len() {
                state.macro_selected_event_idx = tl.events.len().saturating_sub(1);
            }

            ui.add_space(8.0);
            ui.label(RichText::new("Playback Mode").size(12.0).color(pal.text_secondary));
            if segmented_control(
                ui,
                pal,
                &mut tl.play_mode,
                &[
                    ("Play Once", MacroPlayMode::OnceOnPress),
                    ("Loop While Held", MacroPlayMode::LoopWhileHeld),
                    ("Toggle Loop", MacroPlayMode::ToggleLoop),
                ],
            ) {
                tl_dirty = true;
            }

            let total_ms = tl.total_duration_ms().max(100);
            let cycle_ms = tl.cycle_period_ms().max(100);

            // Optional animated desktop preview playhead (runs one full cycle or loops for 3s)
            let preview_ms: Option<u32> = state.macro_preview_started_at.and_then(|t0| {
                let elapsed = t0.elapsed().as_millis() as u64;
                let limit = if tl.play_mode == MacroPlayMode::OnceOnPress {
                    total_ms as u64
                } else {
                    (cycle_ms as u64 * 3).min(4500)
                };
                if elapsed <= limit {
                    ui.ctx().request_repaint();
                    Some((elapsed % (cycle_ms as u64)) as u32)
                } else {
                    None
                }
            });
            if preview_ms.is_none() {
                state.macro_preview_started_at = None;
            }

            // 3-Track Visual Timeline Canvas (`egui::Painter`, clamped strictly to available_width)
            ui.add_space(8.0);
            let canvas_w = ui.available_width().max(180.0);
            let canvas_h = 132.0;
            let (canvas_rect, canvas_resp) =
                ui.allocate_exact_size(Vec2::new(canvas_w, canvas_h), egui::Sense::click());
            let p = ui.painter_at(canvas_rect);
            p.rect_filled(canvas_rect, CornerRadius::same(8), pal.sidebar);
            p.rect_stroke(
                canvas_rect,
                CornerRadius::same(8),
                Stroke::new(1.0, pal.hairline),
                StrokeKind::Inside,
            );

            let label_col_w = (canvas_w * 0.20).clamp(68.0, 96.0);
            let ruler_h = 22.0;
            let lane_x0 = canvas_rect.min.x + label_col_w;
            let lane_x1 = (canvas_rect.max.x - 10.0).max(lane_x0 + 40.0);
            let lane_w = (lane_x1 - lane_x0).max(40.0);
            let horizon_ms = (total_ms.max(cycle_ms) as f32 * 1.05).max(200.0);

            // Millisecond ruler ticks across the top
            p.line_segment(
                [
                    egui::Pos2::new(canvas_rect.min.x, canvas_rect.min.y + ruler_h),
                    egui::Pos2::new(canvas_rect.max.x, canvas_rect.min.y + ruler_h),
                ],
                Stroke::new(1.0, pal.hairline),
            );
            p.text(
                egui::Pos2::new(canvas_rect.min.x + 8.0, canvas_rect.min.y + 5.0),
                egui::Align2::LEFT_TOP,
                format!("{total_ms} ms"),
                egui::FontId::monospace(10.5),
                pal.text_secondary,
            );
            for tick_i in 0..=4 {
                let frac = (tick_i as f32) / 4.0;
                let tx = lane_x0 + frac * lane_w;
                let t_ms = (frac * horizon_ms).round() as u32;
                p.line_segment(
                    [
                        egui::Pos2::new(tx, canvas_rect.min.y + ruler_h - 4.0),
                        egui::Pos2::new(tx, canvas_rect.max.y),
                    ],
                    Stroke::new(
                        0.8,
                        Color32::from_rgba_unmultiplied(
                            pal.hairline.r(),
                            pal.hairline.g(),
                            pal.hairline.b(),
                            130,
                        ),
                    ),
                );
                let align = if tick_i == 4 {
                    egui::Align2::RIGHT_TOP
                } else {
                    egui::Align2::LEFT_TOP
                };
                p.text(
                    egui::Pos2::new(tx + if tick_i == 4 { -2.0 } else { 2.0 }, canvas_rect.min.y + 5.0),
                    align,
                    format!("{t_ms}"),
                    egui::FontId::monospace(9.5),
                    pal.text_secondary,
                );
            }

            let lane_h = (canvas_h - ruler_h - 6.0) / 3.0;
            for (row_i, tk) in MacroTrackKind::ALL.iter().enumerate() {
                let ly = canvas_rect.min.y + ruler_h + 2.0 + (row_i as f32) * lane_h;
                if row_i > 0 {
                    p.line_segment(
                        [
                            egui::Pos2::new(canvas_rect.min.x + 6.0, ly),
                            egui::Pos2::new(canvas_rect.max.x - 6.0, ly),
                        ],
                        Stroke::new(0.8, pal.hairline),
                    );
                }
                p.text(
                    egui::Pos2::new(canvas_rect.min.x + 8.0, ly + lane_h * 0.5),
                    egui::Align2::LEFT_CENTER,
                    tk.label(),
                    egui::FontId::proportional(11.0),
                    pal.text_secondary,
                );
            }

            // Draw timed blocks on their corresponding track & hit-test clicks
            let mut clicked_block_idx: Option<usize> = None;
            let click_pos = canvas_resp.clicked().then(|| canvas_resp.interact_pointer_pos()).flatten();

            for (ev_idx, ev) in tl.events.iter().enumerate() {
                let row_i = match ev.action.track() {
                    MacroTrackKind::Gamepad => 0,
                    MacroTrackKind::KeyboardMouse => 1,
                    MacroTrackKind::HapticCue => 2,
                };
                let ly = canvas_rect.min.y + ruler_h + 2.0 + (row_i as f32) * lane_h;
                let x0 = lane_x0 + ((ev.start_ms as f32) / horizon_ms).clamp(0.0, 0.98) * lane_w;
                let x1 = lane_x0 + ((ev.end_ms() as f32) / horizon_ms).clamp(0.02, 1.0) * lane_w;
                let block_rect = egui::Rect::from_min_max(
                    egui::Pos2::new(x0, ly + 4.0),
                    egui::Pos2::new(x1.max(x0 + 18.0).min(lane_x1), ly + lane_h - 4.0),
                );

                let is_sel = ev_idx == state.macro_selected_event_idx;
                let is_live = preview_ms
                    .is_some_and(|ms| ms >= ev.start_ms && ms < ev.end_ms());
                let base_col = match ev.action.track() {
                    MacroTrackKind::Gamepad => pal.accent,
                    MacroTrackKind::KeyboardMouse => pal.pass,
                    MacroTrackKind::HapticCue => pal.warn,
                };
                let fill_col = if is_live {
                    base_col
                } else {
                    Color32::from_rgba_unmultiplied(
                        base_col.r(),
                        base_col.g(),
                        base_col.b(),
                        if pal.is_light { 58 } else { 78 },
                    )
                };
                p.rect_filled(block_rect, CornerRadius::same(5), fill_col);
                p.rect_stroke(
                    block_rect,
                    CornerRadius::same(5),
                    Stroke::new(if is_sel { 2.0 } else { 1.0 }, if is_sel { pal.text_primary } else { base_col }),
                    StrokeKind::Inside,
                );
                if block_rect.width() >= 28.0 {
                    let lbl = ev.action.short_label();
                    let max_chars = ((block_rect.width() / 6.5) as usize).max(3);
                    let clipped: String = if lbl.chars().count() > max_chars {
                        lbl.chars().take(max_chars).collect()
                    } else {
                        lbl
                    };
                    p.text(
                        block_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        clipped,
                        egui::FontId::proportional(10.0),
                        if is_live { Color32::WHITE } else { pal.text_primary },
                    );
                }
                if let Some(cp) = click_pos {
                    if block_rect.contains(cp) {
                        clicked_block_idx = Some(ev_idx);
                    }
                }
            }
            if let Some(chosen_i) = clicked_block_idx {
                state.macro_selected_event_idx = chosen_i;
            }

            // Draw animated playhead line during preview
            if let Some(ms) = preview_ms {
                let px = lane_x0 + ((ms as f32) / horizon_ms).clamp(0.0, 1.0) * lane_w;
                p.line_segment(
                    [
                        egui::Pos2::new(px, canvas_rect.min.y + ruler_h - 4.0),
                        egui::Pos2::new(px, canvas_rect.max.y - 2.0),
                    ],
                    Stroke::new(2.0, pal.text_primary),
                );
            }

            ui.add_space(10.0);
            ui.columns(2, |cols| {
                // Left column: Add blocks to any track + Loop Gap
                let left_ui = &mut cols[0];
                left_ui.add(
                    egui::Label::new(
                        RichText::new("Add Block to Timeline")
                            .strong()
                            .size(12.0)
                            .color(pal.text_primary),
                    )
                    .wrap(),
                );
                let catalog = MacroEventAction::catalog();
                if state.macro_add_catalog_idx >= catalog.len() {
                    state.macro_add_catalog_idx = 0;
                }
                let chosen_action = catalog[state.macro_add_catalog_idx];
                let combo_w = (left_ui.available_width() - 8.0).max(95.0);
                egui::ComboBox::from_id_salt("macro_add_action_catalog")
                    .width(combo_w)
                    .selected_text(format!(
                        "[{}] {}",
                        chosen_action.track().label(),
                        chosen_action.short_label()
                    ))
                    .show_ui(left_ui, |ui| {
                        for (idx, act) in catalog.iter().enumerate() {
                            let row_lbl =
                                format!("[{}] {}", act.track().label(), act.short_label());
                            ui.selectable_value(&mut state.macro_add_catalog_idx, idx, row_lbl);
                        }
                    });
                left_ui.add_space(4.0);
                left_ui.horizontal_wrapped(|ui| {
                    if ui.button("Append on Track").clicked() {
                        let target_track = chosen_action.track();
                        let next_start = tl
                            .events
                            .iter()
                            .filter(|e| e.action.track() == target_track)
                            .map(MacroTrackEvent::end_ms)
                            .max()
                            .unwrap_or(0);
                        tl.events.push(MacroTrackEvent {
                            action: chosen_action,
                            start_ms: next_start.min(3000),
                            duration_ms: 100,
                        });
                        state.macro_selected_event_idx = tl.events.len() - 1;
                        tl_dirty = true;
                    }
                    if ui.button("Add at 0 ms").clicked() {
                        tl.events.push(MacroTrackEvent {
                            action: chosen_action,
                            start_ms: 0,
                            duration_ms: 120,
                        });
                        state.macro_selected_event_idx = tl.events.len() - 1;
                        tl_dirty = true;
                    }
                });
                if tl.play_mode != MacroPlayMode::OnceOnPress {
                    left_ui.add_space(6.0);
                    let mut gap_f = tl.loop_gap_ms as f64;
                    if labeled_slider(left_ui, pal, "Loop Tail Gap (ms)", &mut gap_f, 0.0..=1000.0)
                    {
                        tl.loop_gap_ms = gap_f.round().clamp(0.0, 1000.0) as u32;
                        tl_dirty = true;
                    }
                }

                // Right column: Selected block timing & strength inspector
                let right_ui = &mut cols[1];
                right_ui.add(
                    egui::Label::new(
                        RichText::new("Selected Block Timing")
                            .strong()
                            .size(12.0)
                            .color(pal.text_primary),
                    )
                    .wrap(),
                );
                if !tl.events.is_empty() {
                    let sel_i = state.macro_selected_event_idx.min(tl.events.len() - 1);
                    let sel_combo_w = (right_ui.available_width() - 8.0).max(95.0);
                    let cur_blk = &tl.events[sel_i];
                    egui::ComboBox::from_id_salt("macro_select_block_picker")
                        .width(sel_combo_w)
                        .selected_text(format!(
                            "#{} {} ({}..{} ms)",
                            sel_i + 1,
                            cur_blk.action.short_label(),
                            cur_blk.start_ms,
                            cur_blk.end_ms()
                        ))
                        .show_ui(right_ui, |ui| {
                            for (i, ev) in tl.events.iter().enumerate() {
                                let lbl = format!(
                                    "#{} [{}] {} ({}..{} ms)",
                                    i + 1,
                                    ev.action.track().label(),
                                    ev.action.short_label(),
                                    ev.start_ms,
                                    ev.end_ms()
                                );
                                ui.selectable_value(&mut state.macro_selected_event_idx, i, lbl);
                            }
                        });

                    let idx_mut = state.macro_selected_event_idx.min(tl.events.len() - 1);
                    let mut start_f = tl.events[idx_mut].start_ms as f64;
                    if labeled_slider(right_ui, pal, "Start Time (ms)", &mut start_f, 0.0..=3000.0)
                    {
                        tl.events[idx_mut].start_ms = start_f.round().clamp(0.0, 3000.0) as u32;
                        tl_dirty = true;
                    }
                    let mut dur_f = tl.events[idx_mut].duration_ms as f64;
                    if labeled_slider(right_ui, pal, "Hold Duration (ms)", &mut dur_f, 20.0..=1500.0)
                    {
                        tl.events[idx_mut].duration_ms = dur_f.round().clamp(20.0, 1500.0) as u32;
                        tl_dirty = true;
                    }
                    if let MacroEventAction::RumbleCue { strength_pct } = tl.events[idx_mut].action
                    {
                        let mut str_f = strength_pct as f64;
                        if labeled_slider(
                            right_ui,
                            pal,
                            "Rumble Strength (%)",
                            &mut str_f,
                            10.0..=100.0,
                        ) {
                            let pct = str_f.round().clamp(10.0, 100.0) as u8;
                            tl.events[idx_mut].action =
                                MacroEventAction::RumbleCue { strength_pct: pct };
                            tl_dirty = true;
                        }
                    }

                    right_ui.add_space(4.0);
                    right_ui.horizontal_wrapped(|ui| {
                        if ui.button("Duplicate Block").clicked() {
                            let mut copy = tl.events[idx_mut].clone();
                            copy.start_ms = (copy.end_ms() + 20).min(3000);
                            tl.events.push(copy);
                            state.macro_selected_event_idx = tl.events.len() - 1;
                            tl_dirty = true;
                        }
                        if tl.events.len() > 1 && danger_button(ui, pal, "Delete Block").clicked() {
                            tl.events.remove(idx_mut);
                            state.macro_selected_event_idx =
                                state.macro_selected_event_idx.min(tl.events.len() - 1);
                            tl_dirty = true;
                        }
                    });
                }
            });

            if tl_dirty {
                prof.set_macro(target_btn, Some(tl));
                dirty = true;
            }
        } else {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "No macro timeline assigned to this control yet. Click 'New Macro', 'Quick-Scope', or 'Slide-Jump' above to build a 3-track timeline.",
                    )
                    .size(11.5)
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
        }

        if !prof.macros.is_empty() {
            ui.add_space(10.0);
            ui.separator();
            ui.label(
                RichText::new("Active Profile Macro Timelines")
                    .size(12.0)
                    .color(pal.text_secondary),
            );
            let mut rm_macro_key: Option<String> = None;
            for (btn_key, m) in &prof.macros {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(btn_key).strong());
                    ui.label("->");
                    ui.label(format!(
                        "{} ({} blocks, {} ms, {})",
                        if m.name.is_empty() { "Macro" } else { &m.name },
                        m.events.len(),
                        m.total_duration_ms(),
                        m.play_mode.label()
                    ));
                    if let Some(pb) = PhysicalButton::from_name(btn_key) {
                        if ui.small_button("Edit").clicked() {
                            state.selected_remap_btn = pb;
                            state.macro_selected_event_idx = 0;
                        }
                    }
                    if ui.small_button("Remove").clicked() {
                        rm_macro_key = Some(btn_key.clone());
                    }
                });
            }
            if let Some(k) = rm_macro_key {
                prof.macros.remove(&k);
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
        show_card(&mut cols[0], pal, |ui| {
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

        show_card(&mut cols[1], pal, |ui| {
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

    show_card(ui, pal, |ui| {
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
            ui.separator();
            ui.label(RichText::new("Custom RGB:").size(12.5).color(pal.text_secondary));
            if ui.color_edit_button_srgb(&mut prof.lightbar_rgb).changed() {
                prof.lightbar_mode = LightbarMode::ManualRgb;
                prof_dirty = true;
                supervisor.send_command(EngineCommand::SetLeds {
                    slot: slot_idx,
                    rgb: Some(prof.lightbar_rgb),
                    player_leds: None,
                    mic_led: None,
                });
            }
        });
    });

    ui.add_space(14.0);

    // FIX #40, #53 & #59: 2-column Trigger/Rumble slider & haptics grid using `labeled_slider`.
    show_card(ui, pal, |ui| {
        section_header(
            ui,
            pal,
            "Analog Trigger Tuning, Rumble & Live Haptics",
            "Fine-tune L2/R2 hair-trigger zones, game rumble strength, and actuator feedback.",
        );
        ui.columns(2, |cols| {
            if labeled_slider(&mut cols[0], pal, "L2 Deadzone", &mut prof.l2_deadzone, 0.0..=0.40) {
                prof_dirty = true;
            }
            if labeled_slider(
                &mut cols[0],
                pal,
                "Trigger Sensitivity",
                &mut prof.trigger_sensitivity,
                0.50..=2.50,
            ) {
                prof_dirty = true;
            }
            cols[0].add_space(4.0);
            if labeled_switch(
                &mut cols[0],
                pal,
                "Mirror Game Rumble to Adaptive Triggers",
                &mut prof.mirror_rumble_to_triggers,
            ) {
                prof_dirty = true;
            }

            if labeled_slider(&mut cols[1], pal, "R2 Deadzone", &mut prof.r2_deadzone, 0.0..=0.40) {
                prof_dirty = true;
            }
            if labeled_slider(
                &mut cols[1],
                pal,
                "Rumble Strength",
                &mut prof.rumble_boost,
                0.0..=2.0,
            ) {
                prof_dirty = true;
            }
            cols[1].add_space(4.0);
            if labeled_switch(
                &mut cols[1],
                pal,
                "Live Trigger-Pull Haptics",
                &mut prof.trigger_haptics_enabled,
            ) {
                prof_dirty = true;
            }
            if prof.trigger_haptics_enabled {
                cols[1].add_space(4.0);
                if segmented_control(
                    &mut cols[1],
                    pal,
                    &mut prof.trigger_haptics_balance,
                    &[
                        ("Balanced", HapticBalanceMode::Balanced),
                        ("Split L/R", HapticBalanceMode::Split),
                    ],
                ) {
                    prof_dirty = true;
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
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
) {
    show_card(ui, pal, |ui| {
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
            show_well(ui, pal, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&doc.actionable_summary).color(pal.text_primary))
                        .wrap(),
                );
            });
        }
    });

    ui.add_space(14.0);

    ui.columns(2, |cols| {
        show_card(&mut cols[0], pal, |ui| {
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
            if labeled_slider(ui, pal, "Sub-Bass (25-95 Hz)", &mut cfg.bass_gain, 0.0..=3.0) {
                dirty = true;
            }
            if labeled_slider(
                ui,
                pal,
                "Impact Punch (110-420 Hz)",
                &mut cfg.mid_gain,
                0.0..=3.0,
            ) {
                dirty = true;
            }
            if labeled_slider(ui, pal, "Transient Attack", &mut cfg.transient_gain, 0.0..=3.0) {
                dirty = true;
            }
            if dirty {
                supervisor.send_command(EngineCommand::SetAudioHapticsConfig(cfg));
            }
        });

        show_card(&mut cols[1], pal, |ui| {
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

            // FIX #40: Physical DualSense B16 Mic Button Action selector.
            if let Some(base_prof) = snap.profiles.get(prof_idx) {
                let mut prof = base_prof.clone();
                let mut p_dirty = false;
                ui.add_space(10.0);
                ui.separator();
                ui.label(
                    RichText::new("Controller Mic Button (B16) Action")
                        .size(12.0)
                        .color(pal.text_secondary),
                );
                let mut mode_tag: u8 = match prof.b16_mic_action {
                    MicButtonAction::ControllerHardwareOnly => 0,
                    MicButtonAction::ToggleWindowsDefaultMicMute => 1,
                    MicButtonAction::PushToTalkKey(_) => 2,
                };
                if segmented_control(
                    ui,
                    pal,
                    &mut mode_tag,
                    &[
                        ("Pad Hardware Only", 0),
                        ("Mute Windows Mic", 1),
                        ("Push-to-Talk Key", 2),
                    ],
                ) {
                    prof.b16_mic_action = match mode_tag {
                        1 => MicButtonAction::ToggleWindowsDefaultMicMute,
                        2 => MicButtonAction::PushToTalkKey(KeyTarget::Ctrl),
                        _ => MicButtonAction::ControllerHardwareOnly,
                    };
                    p_dirty = true;
                }
                if let MicButtonAction::PushToTalkKey(cur_key) = prof.b16_mic_action {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("PTT Key:").size(12.0).color(pal.text_secondary));
                        egui::ComboBox::from_id_salt("b16_ptt_key_cb")
                            .selected_text(format!("{cur_key:?}"))
                            .show_ui(ui, |ui| {
                                for k in [
                                    KeyTarget::Ctrl,
                                    KeyTarget::Shift,
                                    KeyTarget::Space,
                                    KeyTarget::Tab,
                                    KeyTarget::E,
                                    KeyTarget::R,
                                    KeyTarget::F,
                                ] {
                                    if ui.selectable_label(cur_key == k, format!("{k:?}")).clicked()
                                    {
                                        prof.b16_mic_action = MicButtonAction::PushToTalkKey(k);
                                        p_dirty = true;
                                    }
                                }
                            });
                    });
                }
                if p_dirty {
                    supervisor.send_command(EngineCommand::UpdateProfile {
                        profile_idx: prof_idx,
                        profile: prof,
                    });
                }
            }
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
                show_card(ui, pal, |ui| {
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

                    if ui.available_width() >= 820.0 {
                        ui.horizontal_top(|ui| {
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
                    } else {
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
                        });
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            draw_center_drift_lens(ui, pal, s, dz);
                        });
                        ui.add_space(6.0);
                        draw_imu_horizon_and_touchpad(ui, pal, s);
                    }
                    ui.add_space(10.0);
                    ui.columns(2, |cols| {
                        draw_drift_oscilloscope(&mut cols[0], pal, s);
                        draw_polling_jitter_scope(&mut cols[1], pal, s);
                    });
                });
            } else {
                show_card(ui, pal, |ui| {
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
            show_card(ui, pal, |ui| {
                section_header(
                    ui,
                    pal,
                    "2-Stage Safe Sandbox Hardware Stick Calibration (USB Only)",
                    "Stage 1 writes to temporary RAM (reverts on unplug). Stage 2 commits permanent NVS flash after verification & double confirmation.",
                );
                if let Some(s) = slot {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Active Stage: {:?}  •  Recommended Deadzone: {}%  •  {}",
                                s.stick_calibration_stage,
                                s.recommended_deadzone_pct,
                                s.status_message
                            ))
                            .monospace(),
                        )
                        .wrap(),
                    );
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
            show_card(ui, pal, |ui| {
                section_header(
                    ui,
                    pal,
                    "Offline Vector SVG QC Certificates",
                    "Exports self-contained HTML5 + SVG Polar Radars, JSON, and TXT repair tickets.",
                );
                ui.columns(3, |cols| {
                    cols[0].label(RichText::new("Shop").size(12.0).color(pal.text_secondary));
                    let w0 = cols[0].available_width().max(70.0);
                    cols[0].add_sized(
                        Vec2::new(w0, 28.0),
                        egui::TextEdit::singleline(&mut state.shop_name),
                    );

                    cols[1].label(RichText::new("Technician").size(12.0).color(pal.text_secondary));
                    let w1 = cols[1].available_width().max(70.0);
                    cols[1].add_sized(
                        Vec2::new(w1, 28.0),
                        egui::TextEdit::singleline(&mut state.technician),
                    );

                    cols[2].label(RichText::new("Ticket / Customer").size(12.0).color(pal.text_secondary));
                    let w2 = cols[2].available_width().max(70.0);
                    cols[2].add_sized(
                        Vec2::new(w2, 28.0),
                        egui::TextEdit::singleline(&mut state.ticket_id),
                    );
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
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Latest Certificate: {path}")).monospace(),
                        )
                        .wrap(),
                    );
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

fn ui_font_scale(ui: &Ui) -> f32 {
    let body_sz = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(13.5);
    (body_sz / 13.5).clamp(0.85, 1.45)
}

fn render_stick_shaping_card(
    ui: &mut Ui,
    pal: Palette,
    title: &str,
    subtitle: &str,
    short_label: &str,
    stick: &mut auraforge_protocol::math::StickShapingParams,
) -> bool {
    let mut dirty = false;
    show_card(ui, pal, |ui| {
        section_header(ui, pal, title, subtitle);
        let inner_w = ui.available_width();
        let scale = ui_font_scale(ui);
        let curve_opts = [
            ("Linear", StickCurve::Linear),
            ("Enhanced", StickCurve::Enhanced),
            ("Quad", StickCurve::Quadratic),
            ("Instant", StickCurve::Instant),
        ];

        // FIX #59: Place transfer curve side-by-side when wide, or stack below on narrow / zoomed
        // windows, clamping the slider column strictly with `labeled_slider`.
        if inner_w >= 470.0 * scale {
            let left_col_w = (inner_w - 172.0).max(200.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(left_col_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(left_col_w);
                        if labeled_slider(ui, pal, "Deadzone", &mut stick.deadzone, 0.0..=0.40) {
                            dirty = true;
                        }
                        if labeled_slider(
                            ui,
                            pal,
                            "Anti-Deadzone",
                            &mut stick.anti_deadzone,
                            0.0..=0.35,
                        ) {
                            dirty = true;
                        }
                        if labeled_slider(ui, pal, "Sensitivity", &mut stick.sensitivity, 0.5..=2.0)
                        {
                            dirty = true;
                        }
                        if labeled_slider(ui, pal, "Max Zone", &mut stick.max_zone, 0.60..=1.0) {
                            dirty = true;
                        }
                        ui.add_space(4.0);
                        if segmented_control(ui, pal, &mut stick.curve, &curve_opts) {
                            dirty = true;
                        }
                    },
                );
                draw_stick_transfer_curve(ui, pal, short_label, stick);
            });
        } else {
            if labeled_slider(ui, pal, "Deadzone", &mut stick.deadzone, 0.0..=0.40) {
                dirty = true;
            }
            if labeled_slider(ui, pal, "Anti-Deadzone", &mut stick.anti_deadzone, 0.0..=0.35) {
                dirty = true;
            }
            if labeled_slider(ui, pal, "Sensitivity", &mut stick.sensitivity, 0.5..=2.0) {
                dirty = true;
            }
            if labeled_slider(ui, pal, "Max Zone", &mut stick.max_zone, 0.60..=1.0) {
                dirty = true;
            }
            ui.add_space(4.0);
            if segmented_control(ui, pal, &mut stick.curve, &curve_opts) {
                dirty = true;
            }
            ui.add_space(6.0);
            draw_stick_transfer_curve(ui, pal, short_label, stick);
        }
    });
    dirty
}

fn render_settings_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    prof_idx: usize,
    supervisor: &auraforge_engine::EngineSupervisor,
    theme_cfg: &mut UiThemeConfig,
    state: &mut AppUiState,
) -> (bool, Option<bool>) {
    let mut theme_changed = false;
    let mut pending_import_xml: Option<bool> = None;
    let scale = ui_font_scale(ui);

    ui.columns(2, |cols| {
        show_card(&mut cols[0], pal, |ui| {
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
                    let hex_w = (ui.available_width() - 82.0 * scale).max(70.0);
                    ui.add_sized(
                        Vec2::new(hex_w, 28.0),
                        egui::TextEdit::singleline(&mut state.custom_hex_draft),
                    );
                    if ui.button("Apply").clicked() {
                        theme_cfg.custom_accent_hex = state.custom_hex_draft.clone();
                        theme_changed = true;
                    }
                });
            }
            ui.add_space(8.0);
            if labeled_slider(ui, pal, "UI Scale", &mut theme_cfg.text_scale, 0.85..=1.30) {
                theme_changed = true;
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Layout Density").size(12.0).color(pal.text_secondary));
            if segmented_control(
                ui,
                pal,
                &mut theme_cfg.ui_density,
                &[
                    ("Standard", UiDensity::Standard),
                    ("Compact", UiDensity::Compact),
                ],
            ) {
                theme_changed = true;
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Contrast Verified: Text {:.1}:1  •  Accent {:.1}:1",
                        contrast_ratio(pal.text_primary, pal.panel),
                        contrast_ratio(pal.accent, pal.panel)
                    ))
                    .size(11.5)
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
        });

        show_card(&mut cols[1], pal, |ui| {
            section_header(
                ui,
                pal,
                "Profiles, Imports & Game Auto-Switching",
                "Create or import DS4Windows/DSX profiles and link game executables.",
            );
            ui.horizontal(|ui| {
                let edit_w = (ui.available_width() - 138.0 * scale).max(75.0);
                ui.add_sized(
                    Vec2::new(edit_w, 32.0),
                    egui::TextEdit::singleline(&mut state.new_profile_name),
                );
                if primary_button(ui, pal, "Create Profile").clicked() {
                    supervisor.send_command(EngineCommand::CreateProfile {
                        name: state.new_profile_name.clone(),
                    });
                    state.new_profile_name.clear();
                }
            });

            // FIX #39 & #60: Trigger modal Win32 file picker owned by AURAForge's main HWND.
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Import DS4Windows (.xml)").clicked() {
                    pending_import_xml = Some(true);
                }
                if ui.button("Import DSX / JSON (.json)").clicked() {
                    pending_import_xml = Some(false);
                }
                if ui.button("Export Profile (.json)").clicked() {
                    state.pending_profile_export_idx = Some(prof_idx);
                }
                if snap.profiles.len() > 1
                    && danger_button(ui, pal, "Delete Active Profile").clicked()
                {
                    supervisor.send_command(EngineCommand::DeleteProfile {
                        profile_idx: prof_idx,
                    });
                }
            });

            if let Some(base_prof) = snap.profiles.get(prof_idx) {
                let mut prof = base_prof.clone();
                let mut dirty = false;
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Auto-Switch Executables for '{}'", prof.name))
                            .size(12.0)
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
                if !state.running_apps_loaded_once {
                    state.running_apps_cache =
                        auraforge_engine::game_watcher::list_running_windowed_apps();
                    if state.selected_running_exe.is_empty() {
                        if let Some(first) = state.running_apps_cache.first() {
                            state.selected_running_exe = first.exe_name.clone();
                        }
                    }
                    state.running_apps_loaded_once = true;
                }

                ui.horizontal(|ui| {
                    let exe_w = (ui.available_width() - 98.0 * scale).max(75.0);
                    ui.add_sized(
                        Vec2::new(exe_w, 28.0),
                        egui::TextEdit::singleline(&mut state.linked_exe_draft),
                    );
                    if ui.button("Link .exe").clicked() {
                        let clean = state.linked_exe_draft.trim().to_string();
                        if !clean.is_empty()
                            && !prof
                                .linked_executables
                                .iter()
                                .any(|e| e.eq_ignore_ascii_case(&clean))
                        {
                            prof.linked_executables.push(clean);
                            state.linked_exe_draft.clear();
                            dirty = true;
                        }
                    }
                });

                // FIX #67: Pick a game/app directly from running Windows apps (aligned with Link .exe above).
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Pick from Running Apps")
                            .size(11.5)
                            .color(pal.text_secondary),
                    );
                    if ui.small_button("Refresh List").clicked() {
                        state.running_apps_cache =
                            auraforge_engine::game_watcher::list_running_windowed_apps();
                        if !state
                            .running_apps_cache
                            .iter()
                            .any(|a| a.exe_name.eq_ignore_ascii_case(&state.selected_running_exe))
                        {
                            state.selected_running_exe = state
                                .running_apps_cache
                                .first()
                                .map(|a| a.exe_name.clone())
                                .unwrap_or_default();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let combo_w = (ui.available_width() - 108.0 * scale).max(75.0);
                    let preview_txt: String = if state.selected_running_exe.is_empty() {
                        "(No open apps)".to_string()
                    } else if state.selected_running_exe.chars().count() > 22 {
                        let mut s: String = state.selected_running_exe.chars().take(19).collect();
                        s.push_str("...");
                        s
                    } else {
                        state.selected_running_exe.clone()
                    };
                    egui::ComboBox::from_id_salt("running_apps_exe_picker")
                        .width(combo_w)
                        .selected_text(preview_txt)
                        .show_ui(ui, |ui| {
                            for app in &state.running_apps_cache {
                                let label = format!("{}  ({})", app.exe_name, app.window_title);
                                ui.selectable_value(
                                    &mut state.selected_running_exe,
                                    app.exe_name.clone(),
                                    label,
                                );
                            }
                        });
                    if ui.button("Link App").clicked() {
                        let chosen = state.selected_running_exe.trim().to_string();
                        if !chosen.is_empty()
                            && !prof
                                .linked_executables
                                .iter()
                                .any(|e| e.eq_ignore_ascii_case(&chosen))
                        {
                            prof.linked_executables.push(chosen);
                            dirty = true;
                        }
                    }
                });
                if !prof.linked_executables.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let mut remove_idx: Option<usize> = None;
                        for (idx, exe) in prof.linked_executables.iter().enumerate() {
                            let badge = egui::Button::new(
                                RichText::new(format!("{exe}  x"))
                                    .size(12.0)
                                    .color(pal.text_primary),
                            )
                            .fill(pal.accent_soft)
                            .stroke(Stroke::new(1.0, pal.accent));
                            if ui.add(badge).clicked() {
                                remove_idx = Some(idx);
                            }
                        }
                        if let Some(rm) = remove_idx {
                            prof.linked_executables.remove(rm);
                            dirty = true;
                        }
                        if ui.small_button("Clear All").clicked() {
                            prof.linked_executables.clear();
                            dirty = true;
                        }
                    });
                }

                // FIX #34, #53, #59 & #68: Stack switches & `labeled_slider` vertically inside half-width card.
                ui.add_space(10.0);
                ui.separator();
                if labeled_switch(
                    ui,
                    pal,
                    "Start Virtual Pad with Game",
                    &mut prof.auto_start_virtual_pad_with_game,
                ) {
                    dirty = true;
                }
                if labeled_switch(
                    ui,
                    pal,
                    "PS + D-Pad In-Game Chords",
                    &mut prof.ps_chord_shortcuts,
                ) {
                    dirty = true;
                }
                if labeled_switch(
                    ui,
                    pal,
                    "Share + D-Pad Media Keys",
                    &mut prof.shift_share_media,
                ) {
                    dirty = true;
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Allowed Transport")
                        .size(12.0)
                        .color(pal.text_secondary),
                );
                if segmented_control(
                    ui,
                    pal,
                    &mut prof.transport_preference,
                    &[
                        ("Any (USB + BT)", TransportPreference::Any),
                        ("Wired USB Only", TransportPreference::UsbOnly),
                        ("Bluetooth Only", TransportPreference::BluetoothOnly),
                    ],
                ) {
                    dirty = true;
                }
                ui.add_space(6.0);
                if labeled_slider(
                    ui,
                    pal,
                    "BT Idle Auto-Off (minutes, 0 = Off)",
                    &mut prof.idle_disconnect_min,
                    0..=60,
                ) {
                    dirty = true;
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

    show_card(ui, pal, |ui| {
        section_header(
            ui,
            pal,
            "My Controllers (Remembered Hardware & Default Profiles)",
            "Save custom nicknames and distinct default profiles for Wired USB vs Bluetooth.",
        );
        if snap.known_controllers.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "No controllers registered yet. Connect any Sony controller once to configure its USB and Bluetooth defaults.",
                    )
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
        }
        for rec in &snap.known_controllers {
            let is_live_connected = snap.connected_slots.iter().any(|s| s.id_key == rec.id_key);
            let hw_tag = if rec.board_revision.is_empty()
                || rec.board_revision.eq_ignore_ascii_case("N/A")
                || rec.board_revision.eq_ignore_ascii_case("Unknown")
            {
                rec.last_transport.as_str()
            } else {
                rec.board_revision.as_str()
            };
            let draft = state
                .nickname_drafts
                .entry(rec.id_key.clone())
                .or_insert_with(|| rec.nickname.clone());

            show_well(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    ui.monospace(format!("{}  [{}]", rec.id_key, hw_tag));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !is_live_connected && ui.small_button("Forget").clicked() {
                            supervisor.send_command(EngineCommand::ForgetKnownController {
                                id_key: rec.id_key.clone(),
                            });
                        }
                    });
                });
                ui.add_space(4.0);
                ui.columns(3, |cols| {
                    cols[0].horizontal(|ui| {
                        let name_w = (ui.available_width() - 68.0 * scale).max(60.0);
                        ui.add_sized(
                            Vec2::new(name_w, 26.0),
                            egui::TextEdit::singleline(draft),
                        );
                        if ui.button("Save").clicked() {
                            supervisor.send_command(EngineCommand::RenameKnownController {
                                id_key: rec.id_key.clone(),
                                nickname: draft.clone(),
                            });
                        }
                    });

                    let cur_usb = rec.preferred_usb_profile.as_deref().unwrap_or("None");
                    cols[1].horizontal(|ui| {
                        ui.label(RichText::new("USB:").size(12.0).color(pal.text_secondary));
                        let cb_w = (ui.available_width() - 10.0).clamp(60.0, 185.0);
                        egui::ComboBox::from_id_salt(format!("usb_pref_{}", rec.id_key))
                            .width(cb_w)
                            .selected_text(cur_usb)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(rec.preferred_usb_profile.is_none(), "None")
                                    .clicked()
                                {
                                    supervisor.send_command(
                                        EngineCommand::SetControllerPreferredProfiles {
                                            id_key: rec.id_key.clone(),
                                            usb_profile: None,
                                            bt_profile: rec.preferred_bt_profile.clone(),
                                        },
                                    );
                                }
                                for p in &snap.profiles {
                                    let sel = rec.preferred_usb_profile.as_deref()
                                        == Some(p.name.as_str());
                                    if ui.selectable_label(sel, &p.name).clicked() {
                                        supervisor.send_command(
                                            EngineCommand::SetControllerPreferredProfiles {
                                                id_key: rec.id_key.clone(),
                                                usb_profile: Some(p.name.clone()),
                                                bt_profile: rec.preferred_bt_profile.clone(),
                                            },
                                        );
                                    }
                                }
                            });
                    });

                    let cur_bt = rec.preferred_bt_profile.as_deref().unwrap_or("None");
                    cols[2].horizontal(|ui| {
                        ui.label(RichText::new("BT:").size(12.0).color(pal.text_secondary));
                        let cb_w = (ui.available_width() - 10.0).clamp(60.0, 185.0);
                        egui::ComboBox::from_id_salt(format!("bt_pref_{}", rec.id_key))
                            .width(cb_w)
                            .selected_text(cur_bt)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(rec.preferred_bt_profile.is_none(), "None")
                                    .clicked()
                                {
                                    supervisor.send_command(
                                        EngineCommand::SetControllerPreferredProfiles {
                                            id_key: rec.id_key.clone(),
                                            usb_profile: rec.preferred_usb_profile.clone(),
                                            bt_profile: None,
                                        },
                                    );
                                }
                                for p in &snap.profiles {
                                    let sel = rec.preferred_bt_profile.as_deref()
                                        == Some(p.name.as_str());
                                    if ui.selectable_label(sel, &p.name).clicked() {
                                        supervisor.send_command(
                                            EngineCommand::SetControllerPreferredProfiles {
                                                id_key: rec.id_key.clone(),
                                                usb_profile: rec.preferred_usb_profile.clone(),
                                                bt_profile: Some(p.name.clone()),
                                            },
                                        );
                                    }
                                }
                            });
                    });
                });
            });
            ui.add_space(6.0);
        }
    });

    ui.add_space(14.0);

    // FIX #65: Controller Preview Styles & DSX/DS4Windows Customization Suite (live preview).
    show_card(ui, pal, |ui| {
        section_header(
            ui,
            pal,
            "Controller Visuals & Standby Preview Customization",
            "Pick your controller visual style, standby overview mode, DualSense colorway, prompt glyphs & overlays.",
        );

        let preview_prof = snap.profiles.get(prof_idx).cloned().unwrap_or_default();
        let preview_pal = build_palette(theme_cfg);

        ui.columns(2, |cols| {
            let left_ui = &mut cols[0];
            left_ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(!state.settings_preview_standby, "Controller Map")
                    .clicked()
                {
                    state.settings_preview_standby = false;
                }
                if ui
                    .selectable_label(state.settings_preview_standby, "Standby Card")
                    .clicked()
                {
                    state.settings_preview_standby = true;
                }
                if ui.button("Reset Visuals").clicked() {
                    theme_cfg.reset_controller_visual_defaults();
                    state.settings_preview_standby = false;
                    theme_changed = true;
                }
            });
            left_ui.add_space(6.0);

            let mut preview_pal_live = preview_pal;
            if state.settings_preview_standby {
                preview_pal_live.controller.standby_mode = StandbyOverviewMode::CleanStatusCard;
            }
            let _ = draw_dualsense_hero(
                left_ui,
                preview_pal_live,
                &preview_prof,
                None,
                Some(PhysicalButton::R1),
                !state.settings_preview_standby,
                288.0,
            );

            let right_ui = &mut cols[1];
            right_ui.add(
                egui::Label::new(
                    RichText::new("Controller Visual Style")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            right_ui.horizontal_wrapped(|ui| {
                for st in ControllerVisualStyle::ALL {
                    if ui
                        .selectable_label(theme_cfg.controller_style == st, st.label())
                        .clicked()
                    {
                        theme_cfg.controller_style = st;
                        state.settings_preview_standby = false;
                        theme_changed = true;
                    }
                }
            });

            right_ui.add_space(6.0);
            right_ui.add(
                egui::Label::new(
                    RichText::new("Standby Overview Mode (Idle)")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            right_ui.horizontal_wrapped(|ui| {
                for mode in StandbyOverviewMode::ALL {
                    if ui
                        .selectable_label(theme_cfg.standby_mode == mode, mode.label())
                        .clicked()
                    {
                        theme_cfg.standby_mode = mode;
                        state.settings_preview_standby =
                            mode == StandbyOverviewMode::CleanStatusCard;
                        theme_changed = true;
                    }
                }
            });

            right_ui.add_space(6.0);
            right_ui.add(
                egui::Label::new(
                    RichText::new("DualSense Shell Colorway (DSX)")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            right_ui.horizontal_wrapped(|ui| {
                for cw in ControllerShellColorway::ALL {
                    let sw = cw.swatch_color();
                    let selected = theme_cfg.shell_colorway == cw;
                    let resp = ui.selectable_label(selected, format!("   {}", cw.label()));
                    let dot_pos = egui::Pos2::new(resp.rect.min.x + 9.0, resp.rect.center().y);
                    ui.painter().circle_filled(dot_pos, 3.8, sw);
                    ui.painter()
                        .circle_stroke(dot_pos, 3.8, Stroke::new(0.8, pal.hairline));
                    if resp.clicked() {
                        theme_cfg.shell_colorway = cw;
                        state.settings_preview_standby = false;
                        theme_changed = true;
                    }
                }
            });

            right_ui.add_space(6.0);
            right_ui.add(
                egui::Label::new(
                    RichText::new("Button Prompt Labels")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            right_ui.horizontal_wrapped(|ui| {
                for gp in PromptGlyphStyle::ALL {
                    if ui
                        .selectable_label(theme_cfg.prompt_glyphs == gp, gp.label())
                        .clicked()
                    {
                        theme_cfg.prompt_glyphs = gp;
                        state.settings_preview_standby = false;
                        theme_changed = true;
                    }
                }
            });

            right_ui.add_space(6.0);
            right_ui.add(
                egui::Label::new(
                    RichText::new("Lightbar Ambient Glow")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            if segmented_control(
                right_ui,
                pal,
                &mut theme_cfg.lightbar_glow,
                &[
                    ("Off", LightbarGlowLevel::Off),
                    ("Subtle", LightbarGlowLevel::Subtle),
                    ("Vivid", LightbarGlowLevel::Vivid),
                ],
            ) {
                state.settings_preview_standby = false;
                theme_changed = true;
            }

            right_ui.add_space(8.0);
            if labeled_switch(
                right_ui,
                pal,
                "Show Edge Paddles",
                &mut theme_cfg.show_edge_paddles,
            ) {
                state.settings_preview_standby = false;
                theme_changed = true;
            }
            if labeled_switch(
                right_ui,
                pal,
                "Hover & Trigger Badges",
                &mut theme_cfg.show_controller_hud_badges,
            ) {
                theme_changed = true;
            }
            if labeled_switch(
                right_ui,
                pal,
                "Highlight Mapped Controls",
                &mut theme_cfg.show_mapped_badges,
            ) {
                state.settings_preview_standby = false;
                theme_changed = true;
            }
            if labeled_switch(
                right_ui,
                pal,
                "Stick Deadzone Rings",
                &mut theme_cfg.show_stick_deadzone_rings,
            ) {
                state.settings_preview_standby = false;
                theme_changed = true;
            }
        });
    });

    ui.add_space(14.0);

    // FIX #63: Low Battery Windows Notifications & Live System Tray Tooltip Battery Text.
    show_card(ui, pal, |ui| {
        section_header(
            ui,
            pal,
            "Battery Alerts & System Tray Tooltip",
            "Sends a non-blocking Windows notification at low battery and displays live battery % when hovering the tray icon.",
        );
        ui.columns(2, |cols| {
            let left_ui = &mut cols[0];
            if labeled_switch(
                left_ui,
                pal,
                "Low-Battery Windows Alerts",
                &mut theme_cfg.low_battery_alerts_enabled,
            ) {
                theme_changed = true;
            }
            left_ui.add_space(6.0);
            let mut thresh_f = (theme_cfg.low_battery_threshold_pct.clamp(10, 30)) as f32;
            if labeled_slider(left_ui, pal, "Alert Threshold (%)", &mut thresh_f, 10.0..=30.0) {
                theme_cfg.low_battery_threshold_pct = thresh_f.round().clamp(10.0, 30.0) as u8;
                theme_changed = true;
            }

            let right_ui = &mut cols[1];
            let live_tip = format_tray_tooltip(snap, theme_cfg.low_battery_threshold_pct);
            right_ui.add(
                egui::Label::new(
                    RichText::new("Live Tray Hover Text Preview")
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            right_ui.add_space(4.0);
            show_well(right_ui, pal, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(live_tip.replace('\n', "  |  "))
                            .monospace()
                            .size(11.0)
                            .color(pal.text_primary),
                    )
                    .wrap(),
                );
            });
            right_ui.add_space(8.0);
            if right_ui.button("Test Low-Battery Notification").clicked() {
                let pct = theme_cfg.low_battery_threshold_pct.clamp(10, 30);
                send_windows_low_battery_notification("DualSense (Test Preview)", pct);
                state.last_battery_test_status = Some(format!(
                    "Sent native Windows notification for {pct}% threshold."
                ));
            }
            if let Some(msg) = &state.last_battery_test_status {
                right_ui.add_space(4.0);
                right_ui.add(
                    egui::Label::new(
                        RichText::new(msg)
                            .size(11.5)
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
            }
        });
    });

    ui.add_space(14.0);

    // FIX #62: Privacy-safe Support Report exporter (drivers, controllers, audio & notices in one .txt).
    show_card(ui, pal, |ui| {
        section_header(
            ui,
            pal,
            "Support Report (Privacy-Safe)",
            "Export drivers, controllers, audio status & notices to one redacted .txt file (no usernames or full MACs).",
        );
        ui.horizontal_wrapped(|ui| {
            if primary_button(ui, pal, "Export Support Report (.txt)").clicked() {
                match export_support_report_to_default_dir(snap, theme_cfg) {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .and_then(|f| f.to_str())
                            .unwrap_or("AURAForge_Support.txt");
                        state.last_support_report_status =
                            Some(format!("Saved redacted report: {name}"));
                    }
                    Err(err) => {
                        state.last_support_report_status = Some(format!("Export failed: {err}"));
                    }
                }
            }
            if ui.button("Open Support Folder").clicked() {
                open_folder_in_explorer(&get_support_reports_dir());
            }
        });
        if let Some(msg) = &state.last_support_report_status {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(msg)
                        .monospace()
                        .size(11.5)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
        }
    });

    (theme_changed, pending_import_xml)
}

#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: *mut c_void,
    h_instance: *mut c_void,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    fn GetSaveFileNameW(lpofn: *mut OpenFileNameW) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
}

/// FIX #60: Opens the Win32 file picker modally on the UI thread with `hwnd_owner` set to
/// AURAForge's main `HWND`, giving the picker immediate foreground focus and blocking clicks
/// on AURAForge behind it until the user chooses a file or cancels.
pub fn open_modal_profile_import_dialog(owner_hwnd: *mut c_void, xml_mode: bool) -> Option<PathBuf> {
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_EXPLORER: u32 = 0x0008_0000;

    let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) };
    let filter_str = if xml_mode {
        "DS4Windows Profile (*.xml)\0*.xml\0All Files (*.*)\0*.*\0\0"
    } else {
        "DSX / AURAForge Profile (*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
    };
    let title_str = if xml_mode {
        "Import DS4Windows XML Profile\0"
    } else {
        "Import DSX or AURAForge JSON Profile\0"
    };
    let filter_w: Vec<u16> = filter_str.encode_utf16().collect();
    let title_w: Vec<u16> = title_str.encode_utf16().collect();
    let mut file_buf = vec![0u16; 1024];

    let mut ofn: OpenFileNameW = unsafe { std::mem::zeroed() };
    ofn.l_struct_size = std::mem::size_of::<OpenFileNameW>() as u32;
    ofn.hwnd_owner = owner_hwnd;
    ofn.lpstr_filter = filter_w.as_ptr();
    ofn.n_filter_index = 1;
    ofn.lpstr_file = file_buf.as_mut_ptr();
    ofn.n_max_file = file_buf.len() as u32;
    ofn.lpstr_title = title_w.as_ptr();
    ofn.flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR;

    let picked = unsafe { GetOpenFileNameW(&mut ofn) };
    let result = if picked != 0 {
        let end = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        (end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&file_buf[..end])))
    } else {
        None
    };

    if hr == 0 || hr == 1 {
        unsafe {
            CoUninitialize();
        }
    }
    result
}

/// FIX #66: Opens an HWND-owned modal Win32 Save As dialog to export one shareable profile `.json`.
pub fn open_modal_profile_export_dialog(
    owner_hwnd: *mut c_void,
    default_filename: &str,
) -> Option<PathBuf> {
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_EXPLORER: u32 = 0x0008_0000;

    let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) };
    let filter_w: Vec<u16> = "AURAForge Shareable Profile (*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title_w: Vec<u16> = "Export Active Profile (.json)\0".encode_utf16().collect();
    let def_ext_w: Vec<u16> = "json\0".encode_utf16().collect();
    let mut file_buf = vec![0u16; 1024];
    for (idx, code) in default_filename.encode_utf16().take(512).enumerate() {
        file_buf[idx] = code;
    }

    let mut ofn: OpenFileNameW = unsafe { std::mem::zeroed() };
    ofn.l_struct_size = std::mem::size_of::<OpenFileNameW>() as u32;
    ofn.hwnd_owner = owner_hwnd;
    ofn.lpstr_filter = filter_w.as_ptr();
    ofn.n_filter_index = 1;
    ofn.lpstr_file = file_buf.as_mut_ptr();
    ofn.n_max_file = file_buf.len() as u32;
    ofn.lpstr_title = title_w.as_ptr();
    ofn.lpstr_def_ext = def_ext_w.as_ptr();
    ofn.flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR;

    let saved = unsafe { GetSaveFileNameW(&mut ofn) };
    let result = if saved != 0 {
        let end = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        (end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&file_buf[..end])))
    } else {
        None
    };

    if hr == 0 || hr == 1 {
        unsafe {
            CoUninitialize();
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::apply_unslop_style;
    use auraforge_engine::qc_reports::QcCertificate;
    use auraforge_engine::supervisor::KnownControllerRecord;

    #[test]
    fn all_seven_tabs_and_subtabs_shrink_cleanly_at_100_and_125_ui_scale() {
        let tmp_dir = std::env::temp_dir().join("auraforge_gui_resize_all_tabs_test");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let mut sup = auraforge_engine::EngineSupervisor::start_with_appdata_dir(tmp_dir.clone());
        let mut snap = (*sup.snapshot()).clone();

        let mut dummy_slot =
            QcCertificate::build_untested_placeholder(RepairShopMetadata::default()).slot;
        dummy_slot.transport_hint =
            "USB & Bluetooth Both Enumerated: Toggle Bluetooth off briefly to switch.".to_string();
        snap.connected_slots = vec![dummy_slot];
        snap.known_controllers = vec![KnownControllerRecord {
            id_key: "02:00:11:22:33:01".to_string(),
            nickname: "Primary DualSense".to_string(),
            model_name: "Sony DualSense".to_string(),
            board_revision: "BDM-050".to_string(),
            firmware_str: "0x0110002A".to_string(),
            preferred_usb_profile: Some("Default (Xbox 360)".to_string()),
            preferred_bt_profile: None,
            last_transport: "USB".to_string(),
            last_battery_pct: 85,
            last_seen_unix_sec: 1,
        }];
        if let Some(p0) = snap.profiles.first_mut() {
            p0.gyro.flick_stick_enabled = true;
            p0.trigger_haptics_enabled = true;
            p0.b16_mic_action = MicButtonAction::PushToTalkKey(KeyTarget::Ctrl);
            p0.linked_executables =
                vec!["eldenring.exe".to_string(), "cyberpunk2077.exe".to_string()];
            p0.set_binding(
                PhysicalButton::EdgePaddleRight,
                Some(ButtonBinding {
                    target: RemapTarget::Keyboard(KeyTarget::Space),
                    modifier: BindingModifier::Hold,
                }),
            );
            p0.set_macro(
                PhysicalButton::EdgePaddleRight,
                Some(auraforge_engine::profiles::MacroTimeline::preset_quick_scope()),
            );
        }

        let ctx = egui::Context::default();
        let mut state = AppUiState::default();

        let all_views = [
            (WorkspaceTab::Overview, DiagSubTab::LiveBench),
            (WorkspaceTab::SticksGyro, DiagSubTab::LiveBench),
            (WorkspaceTab::Remapper, DiagSubTab::LiveBench),
            (WorkspaceTab::Triggers, DiagSubTab::LiveBench),
            (WorkspaceTab::Audio, DiagSubTab::LiveBench),
            (WorkspaceTab::Diagnostics, DiagSubTab::LiveBench),
            (WorkspaceTab::Diagnostics, DiagSubTab::HardwareCalib),
            (WorkspaceTab::Diagnostics, DiagSubTab::QcReports),
            (WorkspaceTab::Settings, DiagSubTab::LiveBench),
        ];

        for scale in [1.0_f32, 1.25_f32] {
            let mut theme_cfg = UiThemeConfig {
                text_scale: scale,
                ..UiThemeConfig::default()
            };
            let pal = apply_unslop_style(&ctx, &theme_cfg);

            for (tab, sub) in all_views {
                state.active_tab = tab;
                state.diag_sub_tab = sub;

                // Frame 1: Maximized (1920 x 1080)
                let mut raw_max = egui::RawInput::default();
                raw_max.screen_rect = Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1920.0, 1080.0),
                ));
                let mut out_max = ctx.run_ui(raw_max, |root_ui| {
                    let _ = render_workspace_ui(
                        root_ui,
                        pal,
                        &snap,
                        &sup,
                        &mut state,
                        &mut theme_cfg,
                    );
                });
                out_max.textures_delta.clear();

                // Frames 2 & 3: Restored immediately to minimum window size (1060 x 680)
                for pass in 1..=2 {
                    let mut raw_min = egui::RawInput::default();
                    raw_min.screen_rect = Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1060.0, 680.0),
                    ));
                    let mut out_min = ctx.run_ui(raw_min, |root_ui| {
                        let _ = render_workspace_ui(
                            root_ui,
                            pal,
                            &snap,
                            &sup,
                            &mut state,
                            &mut theme_cfg,
                        );
                    });
                    out_min.textures_delta.clear();

                    assert!(
                        state.last_scroll_content_rect.max.x <= state.last_panel_max_x + 1.0,
                        "View ({tab:?}, {sub:?}) at scale {scale} pass {pass} overflowed panel right edge: max.x={} > panel_max_x={}",
                        state.last_scroll_content_rect.max.x,
                        state.last_panel_max_x
                    );
                    assert!(
                        (state.last_scroll_content_rect.max.x - state.last_panel_max_x).abs() <= 2.0,
                        "View ({tab:?}, {sub:?}) at scale {scale} pass {pass} not flush with header right edge: max.x={} vs panel_max_x={}",
                        state.last_scroll_content_rect.max.x,
                        state.last_panel_max_x
                    );
                }
            }
        }

        sup.shutdown();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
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