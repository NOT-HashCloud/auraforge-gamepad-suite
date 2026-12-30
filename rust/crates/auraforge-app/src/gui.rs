//! Unslopped Native Rust Workspace UI (`auraforge-app::gui`):
//! - Follows `.unslop-anything/chart.md`: zero nested cards, hairline dividers, tabular
//!   monospace telemetry, honest `Untested` defaults, full Tab focus safety, and 1 user-chosen accent.
//! - Integrates live `egui::Painter` Vector Instruments (360° Polar Radars, 10× Center Lens,
//!   5s Drift & Sensor-Clock Jitter Oscilloscopes, Attitude Horizon, Capacitive Touchpad,
//!   Stick Transfer Curve preview, and 10-Zone Trigger Force Profiles).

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
use egui::{Color32, Panel, RichText, ScrollArea, Stroke, Ui};

use crate::gauges::{
    draw_center_drift_lens, draw_drift_oscilloscope, draw_imu_horizon_and_touchpad,
    draw_polling_jitter_scope, draw_stick_polar_radar, draw_stick_transfer_curve,
    draw_trigger_force_profile,
};
use crate::theme::{contrast_ratio, hairline_frame, AccentChoice, Palette, SurfacePreset, UiThemeConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkspaceTab {
    #[default]
    Controller,
    Calibration,
    Triggers,
    Audio,
    QcReports,
    Devices,
    Theme,
}

impl WorkspaceTab {
    pub const ALL: [WorkspaceTab; 7] = [
        Self::Controller,
        Self::Calibration,
        Self::Triggers,
        Self::Audio,
        Self::QcReports,
        Self::Devices,
        Self::Theme,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Controller => "Controller",
            Self::Calibration => "Calibration",
            Self::Triggers => "Triggers",
            Self::Audio => "Audio",
            Self::QcReports => "QC Reports",
            Self::Devices => "Devices",
            Self::Theme => "Theme",
        }
    }
}

#[derive(Debug)]
pub struct AppUiState {
    pub active_tab: WorkspaceTab,
    pub selected_slot: usize,
    pub selected_remap_btn: PhysicalButton,
    pub new_profile_name: String,
    pub linked_exe_draft: String,
    pub custom_hex_draft: String,
    pub shop_name: String,
    pub technician: String,
    pub ticket_id: String,
    pub second_nvs_confirm: bool,
    pub nickname_drafts: std::collections::BTreeMap<String, String>,
}

impl Default for AppUiState {
    fn default() -> Self {
        Self {
            active_tab: WorkspaceTab::Controller,
            selected_slot: 0,
            selected_remap_btn: PhysicalButton::EdgePaddleRight,
            new_profile_name: String::new(),
            linked_exe_draft: String::new(),
            custom_hex_draft: String::new(),
            shop_name: String::new(),
            technician: String::new(),
            ticket_id: String::new(),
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

    Panel::top("top_bar")
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.hairline))
                .inner_margin(egui::Margin::symmetric(14, 8)),
        )
        .show(root_ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("AURAFORGE v3.0").strong().color(pal.text_primary));
                ui.separator();
                let vigem_txt = if snap.driver_health.vigembus_ready {
                    "ViGEmBus: Ready"
                } else {
                    "ViGEmBus: Missing"
                };
                ui.monospace(vigem_txt);
                ui.separator();
                ui.monospace(format!("DSX UDP :{}", snap.dsx_udp_port));
                if snap.dsx_udp_override_active {
                    ui.label(RichText::new("MOD ACTIVE").monospace().color(pal.pass));
                }
                if !snap.foreground_exe.is_empty() {
                    ui.separator();
                    ui.monospace(format!("FG: {}", snap.foreground_exe));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close to Tray (0 VRAM)").clicked() {
                        result.close_to_tray_requested = true;
                    }
                    if ui.button("Re-Probe").clicked() {
                        supervisor.send_command(EngineCommand::ForceReprobeTransports);
                    }
                });
            });
        });

    Panel::left("nav_rail")
        .resizable(false)
        .exact_size(168.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.hairline))
                .inner_margin(egui::Margin::same(10)),
        )
        .show(root_ui, |ui| {
            ui.label(RichText::new("WORKSPACES").small().color(pal.text_secondary));
            ui.add_space(4.0);
            for tab in WorkspaceTab::ALL {
                let selected = state.active_tab == tab;
                let label = if selected {
                    RichText::new(tab.label()).strong().color(pal.accent)
                } else {
                    RichText::new(tab.label()).color(pal.text_primary)
                };
                if ui.selectable_label(selected, label).clicked() {
                    state.active_tab = tab;
                }
            }

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("CONNECTED PADS").small().color(pal.text_secondary));
            if snap.connected_slots.is_empty() {
                ui.label(RichText::new("None").monospace().color(pal.text_secondary));
            } else {
                for slot in &snap.connected_slots {
                    let sel = slot.slot_index == state.selected_slot;
                    let bus = if slot.is_bluetooth { "BT" } else { "USB" };
                    let txt = format!("#{} {} ({bus})", slot.slot_index + 1, slot.display_name);
                    if ui.selectable_label(sel, txt).clicked() {
                        state.selected_slot = slot.slot_index;
                        supervisor.send_command(EngineCommand::SelectActiveSlot(slot.slot_index));
                    }
                }
            }
        });

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(pal.canvas)
                .inner_margin(egui::Margin::same(16)),
        )
        .show(root_ui, |ui| {
            if !snap.driver_health.vigembus_ready {
                hairline_frame(pal).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("ViGEmBus kernel driver not detected")
                                .strong()
                                .color(pal.warn),
                        );
                        ui.label(
                            RichText::new(
                                "Install drivers\\ViGEmBus_Setup.exe to enable virtual X360/DS4 output.",
                            )
                            .color(pal.text_secondary),
                        );
                    });
                });
                ui.add_space(10.0);
            }

            let active_slot = snap
                .connected_slots
                .iter()
                .find(|s| s.slot_index == state.selected_slot)
                .or_else(|| snap.connected_slots.first());

            ScrollArea::vertical().show(ui, |ui| match state.active_tab {
                WorkspaceTab::Controller => {
                    render_controller_tab(ui, pal, snap, active_slot, supervisor, state)
                }
                WorkspaceTab::Calibration => {
                    render_calibration_tab(ui, pal, snap, active_slot, supervisor, state)
                }
                WorkspaceTab::Triggers => {
                    render_triggers_tab(ui, pal, snap, active_slot, supervisor)
                }
                WorkspaceTab::Audio => render_audio_tab(ui, pal, snap, supervisor),
                WorkspaceTab::QcReports => {
                    render_qc_tab(ui, pal, snap, active_slot, supervisor, state)
                }
                WorkspaceTab::Devices => render_devices_tab(ui, pal, snap, supervisor, state),
                WorkspaceTab::Theme => {
                    result.theme_changed = render_theme_tab(ui, pal, theme_cfg, state);
                }
            });

            if !snap.last_system_notice.is_empty() {
                ui.add_space(10.0);
                ui.separator();
                ui.monospace(&snap.last_system_notice);
            }
        });

    result
}

fn render_controller_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
    let cur_prof_idx = slot
        .map(|s| s.active_profile_idx)
        .unwrap_or(0)
        .min(snap.profiles.len().saturating_sub(1));

    hairline_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if let Some(s) = slot {
                ui.heading(&s.display_name);
                ui.monospace(format!(
                    "{} | {} | Bat {}% | {}",
                    if s.is_bluetooth { "BT 0x31" } else { "USB 0x02" },
                    s.board_revision,
                    s.battery_pct,
                    s.virtual_target_label
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_txt = if s.virtual_pad_active {
                        "Stop Virtual Pad"
                    } else {
                        "Start Virtual Pad"
                    };
                    if ui.button(btn_txt).clicked() {
                        supervisor.send_command(EngineCommand::SetVirtualPadActive {
                            slot: s.slot_index,
                            active: !s.virtual_pad_active,
                        });
                    }
                    if ui.button("Pulse Haptics").clicked() {
                        supervisor.send_command(EngineCommand::PulseWirelessHaptics {
                            slot: s.slot_index,
                            duration_ms: 400,
                        });
                    }
                });
            } else {
                ui.heading("No Controller Connected");
                ui.label(
                    RichText::new(
                        "Connect DualSense, DualSense Edge, or DualShock 4 via USB or Bluetooth. Profiles can still be configured below.",
                    )
                    .color(pal.text_secondary),
                );
            }
        });
        if let Some(s) = slot {
            if !s.transport_hint.is_empty() {
                ui.add_space(4.0);
                ui.colored_label(pal.warn, &s.transport_hint);
            }
        }
    });

    ui.add_space(10.0);

    if let Some(s) = slot {
        let ls_dz = snap
            .profiles
            .get(cur_prof_idx)
            .map(|p| p.left_stick.deadzone as f32)
            .unwrap_or(0.08);
        let rs_dz = snap
            .profiles
            .get(cur_prof_idx)
            .map(|p| p.right_stick.deadzone as f32)
            .unwrap_or(0.08);

        hairline_frame(pal).show(ui, |ui| {
            ui.label(
                RichText::new("LIVE VECTOR INSTRUMENTS (RAW vs SHAPED)")
                    .small()
                    .color(pal.text_secondary),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                draw_stick_polar_radar(
                    ui,
                    pal,
                    "L3",
                    "LEFT STICK",
                    s.left_radar.raw_x,
                    s.left_radar.raw_y,
                    s.left_radar.shaped_x,
                    s.left_radar.shaped_y,
                    &s.left_radar.bins_36,
                    &s.left_radar.trace_points,
                    ls_dz,
                );
                draw_stick_polar_radar(
                    ui,
                    pal,
                    "R3",
                    "RIGHT STICK",
                    s.right_radar.raw_x,
                    s.right_radar.raw_y,
                    s.right_radar.shaped_x,
                    s.right_radar.shaped_y,
                    &s.right_radar.bins_36,
                    &s.right_radar.trace_points,
                    rs_dz,
                );
                ui.vertical(|ui| {
                    draw_center_drift_lens(ui, pal, s, ls_dz.max(rs_dz));
                    ui.add_space(6.0);
                    draw_imu_horizon_and_touchpad(ui, pal, s);
                });
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                draw_drift_oscilloscope(ui, pal, s);
                draw_polling_jitter_scope(ui, pal, s);
            });
        });
        ui.add_space(10.0);
    }

    hairline_frame(pal).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Profile:");
            let cur_name = snap
                .profiles
                .get(cur_prof_idx)
                .map(|p| p.name.as_str())
                .unwrap_or("Default");
            egui::ComboBox::from_id_salt("profile_combo")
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

            ui.text_edit_singleline(&mut state.new_profile_name);
            if ui.button("New Profile").clicked() {
                supervisor.send_command(EngineCommand::CreateProfile {
                    name: state.new_profile_name.clone(),
                });
                state.new_profile_name.clear();
            }
            if snap.profiles.len() > 1 && ui.button("Delete Profile").clicked() {
                supervisor.send_command(EngineCommand::DeleteProfile {
                    profile_idx: cur_prof_idx,
                });
            }
        });

        if let Some(base_prof) = snap.profiles.get(cur_prof_idx) {
            let mut prof = base_prof.clone();
            let mut dirty = false;

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Virtual Output:");
                if ui
                    .selectable_label(prof.output_target == VigemTargetKind::Xbox360Wired, "Xbox 360")
                    .clicked()
                {
                    prof.output_target = VigemTargetKind::Xbox360Wired;
                    dirty = true;
                }
                if ui
                    .selectable_label(
                        prof.output_target == VigemTargetKind::DualShock4Wired,
                        "DualShock 4 (Touch+IMU)",
                    )
                    .clicked()
                {
                    prof.output_target = VigemTargetKind::DualShock4Wired;
                    dirty = true;
                }
                ui.separator();
                if ui
                    .checkbox(&mut prof.auto_cloak_hidhide, "HidHide Auto-Cloak")
                    .changed()
                {
                    dirty = true;
                }
            });

            // FIX #17: Balanced 2-column stick shaping so both LS and RS transfer curves fit cleanly in 1240px.
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                cols[0].label(RichText::new("LEFT STICK SHAPING").small().color(pal.text_secondary));
                cols[0].horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        if ui
                            .add(egui::Slider::new(&mut prof.left_stick.deadzone, 0.0..=0.40).text("LS DZ"))
                            .changed()
                        {
                            dirty = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut prof.left_stick.anti_deadzone, 0.0..=0.35)
                                    .text("LS Anti-DZ"),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        ui.horizontal_wrapped(|ui| {
                            for c in StickCurve::ALL {
                                if ui
                                    .selectable_label(prof.left_stick.curve == c, c.as_str())
                                    .clicked()
                                {
                                    prof.left_stick.curve = c;
                                    dirty = true;
                                }
                            }
                        });
                    });
                    draw_stick_transfer_curve(ui, pal, "LS", &prof.left_stick);
                });

                cols[1].label(RichText::new("RIGHT STICK SHAPING").small().color(pal.text_secondary));
                cols[1].horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        if ui
                            .add(egui::Slider::new(&mut prof.right_stick.deadzone, 0.0..=0.40).text("RS DZ"))
                            .changed()
                        {
                            dirty = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut prof.right_stick.anti_deadzone, 0.0..=0.35)
                                    .text("RS Anti-DZ"),
                            )
                            .changed()
                        {
                            dirty = true;
                        }
                        ui.horizontal_wrapped(|ui| {
                            for c in StickCurve::ALL {
                                if ui
                                    .selectable_label(prof.right_stick.curve == c, c.as_str())
                                    .clicked()
                                {
                                    prof.right_stick.curve = c;
                                    dirty = true;
                                }
                            }
                        });
                    });
                    draw_stick_transfer_curve(ui, pal, "RS", &prof.right_stick);
                });
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Gyro Mode:");
                for (lbl, mode) in [
                    ("Off", GyroMode::Off),
                    ("Always", GyroMode::AlwaysOnMouse),
                    ("L2 Aim", GyroMode::AimOnL2),
                    ("Touch On", GyroMode::TouchpadRatchetTouchOn),
                    ("Touch Pause", GyroMode::TouchpadRatchetTouchPause),
                    ("Steer LX", GyroMode::SteeringWheelLx),
                ] {
                    if ui.selectable_label(prof.gyro.mode == mode, lbl).clicked() {
                        prof.gyro.mode = mode;
                        dirty = true;
                    }
                }
                if ui
                    .checkbox(&mut prof.gyro.flick_stick_enabled, "Flick Stick")
                    .changed()
                {
                    dirty = true;
                }
                if ui
                    .add(
                        egui::Slider::new(&mut prof.gyro.natural_scale, 0.5..=8.0)
                            .text("Natural Scale"),
                    )
                    .changed()
                {
                    dirty = true;
                }
            });

            ui.horizontal_wrapped(|ui| {
                ui.label("Touchpad:");
                for (lbl, tm) in [
                    ("Mouse+Scroll", TouchpadMode::MouseAndScroll),
                    ("DS4 Pass", TouchpadMode::Ds4Passthrough),
                    ("Swipes", TouchpadMode::SwipeShortcuts),
                    ("Ratchet Surface", TouchpadMode::GyroRatchetSurfaceOnly),
                    ("Off", TouchpadMode::Disabled),
                ] {
                    if ui.selectable_label(prof.touchpad_mode == tm, lbl).clicked() {
                        prof.touchpad_mode = tm;
                        dirty = true;
                    }
                }
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Auto-Switch Game .exe:");
                ui.text_edit_singleline(&mut state.linked_exe_draft);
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
                if !prof.linked_executables.is_empty() {
                    ui.monospace(prof.linked_executables.join(", "));
                    if ui.button("Clear Links").clicked() {
                        prof.linked_executables.clear();
                        dirty = true;
                    }
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.label(
                RichText::new("23-BUTTON & DUALSENSE EDGE REMAPPER (HOLD / TOGGLE / TURBO)")
                    .small()
                    .color(pal.text_secondary),
            );
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("remap_src_btn")
                    .selected_text(state.selected_remap_btn.id_str())
                    .show_ui(ui, |ui| {
                        for b in PhysicalButton::ALL {
                            if ui
                                .selectable_label(state.selected_remap_btn == b, b.id_str())
                                .clicked()
                            {
                                state.selected_remap_btn = b;
                            }
                        }
                    });

                let cur_bind = prof.get_binding(state.selected_remap_btn).cloned();
                let summary = match &cur_bind {
                    None => "Default (1:1)".to_string(),
                    Some(b) => format!("{:?} [{:?}]", b.target, b.modifier),
                };
                ui.monospace(summary);

                for (lbl, target) in [
                    ("1:1 Default", None),
                    ("Key: Space", Some(RemapTarget::Keyboard(KeyTarget::Space))),
                    ("Key: R", Some(RemapTarget::Keyboard(KeyTarget::R))),
                    ("Key: E", Some(RemapTarget::Keyboard(KeyTarget::E))),
                    ("Mouse L", Some(RemapTarget::MouseClick(MouseButton::Left))),
                    ("Gyro Ratchet", Some(RemapTarget::GyroRatchetHold)),
                    ("Circle / B", Some(RemapTarget::GamepadButton(PhysicalButton::Circle))),
                ] {
                    if ui.button(lbl).clicked() {
                        match target {
                            None => prof.set_binding(state.selected_remap_btn, None),
                            Some(t) => {
                                let modifier = cur_bind
                                    .as_ref()
                                    .map(|b| b.modifier.clone())
                                    .unwrap_or(BindingModifier::Hold);
                                prof.set_binding(
                                    state.selected_remap_btn,
                                    Some(ButtonBinding {
                                        target: t,
                                        modifier,
                                    }),
                                );
                            }
                        }
                        dirty = true;
                    }
                }

                for (lbl, modifier) in [
                    ("Hold", BindingModifier::Hold),
                    ("Toggle", BindingModifier::Toggle),
                    ("Turbo 15Hz", BindingModifier::Turbo { hz: 15 }),
                ] {
                    if ui.button(lbl).clicked() {
                        let target = cur_bind
                            .as_ref()
                            .map(|b| b.target.clone())
                            .unwrap_or(RemapTarget::GamepadButton(state.selected_remap_btn));
                        prof.set_binding(
                            state.selected_remap_btn,
                            Some(ButtonBinding { target, modifier }),
                        );
                        dirty = true;
                    }
                }
            });

            if dirty {
                supervisor.send_command(EngineCommand::UpdateProfile {
                    profile_idx: cur_prof_idx,
                    profile: prof,
                });
            }
        }
    });

    if let Some(s) = slot {
        ui.add_space(10.0);
        hairline_frame(pal).show(ui, |ui| {
            ui.label(
                RichText::new("AXES & HONEST TELEMETRY")
                    .small()
                    .color(pal.text_secondary),
            );
            for ax in &s.axes {
                ui.horizontal(|ui| {
                    ui.monospace(format!("{:<3}", ax.label));
                    ui.add(
                        egui::ProgressBar::new(((ax.current + 1.0) * 0.5).clamp(0.0, 1.0))
                            .desired_width(180.0),
                    );
                    ui.monospace(format!("drift {:>5.2}%", ax.resting_drift_pct));
                    ui.colored_label(grade_color(ax.grade, pal), ax.grade.as_str());
                });
            }
        });
    }
}

fn render_calibration_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("2-Stage Hardware Stick Calibration & 3.0s Drift Check");
        if let Some(s) = slot {
            let dz = snap
                .profiles
                .get(s.active_profile_idx)
                .map(|p| p.left_stick.deadzone as f32)
                .unwrap_or(0.08);
            ui.horizontal_wrapped(|ui| {
                draw_stick_polar_radar(
                    ui,
                    pal,
                    "L3",
                    "LEFT CAL",
                    s.left_radar.raw_x,
                    s.left_radar.raw_y,
                    s.left_radar.shaped_x,
                    s.left_radar.shaped_y,
                    &s.left_radar.bins_36,
                    &s.left_radar.trace_points,
                    dz,
                );
                draw_stick_polar_radar(
                    ui,
                    pal,
                    "R3",
                    "RIGHT CAL",
                    s.right_radar.raw_x,
                    s.right_radar.raw_y,
                    s.right_radar.shaped_x,
                    s.right_radar.shaped_y,
                    &s.right_radar.bins_36,
                    &s.right_radar.trace_points,
                    dz,
                );
                draw_center_drift_lens(ui, pal, s, dz);
            });

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("3.0s Hands-Off Check").clicked() {
                    supervisor.send_command(EngineCommand::StartHandsOffCalibration {
                        slot: s.slot_index,
                    });
                }
                if ui.button("Apply Rec Deadzone").clicked() {
                    supervisor.send_command(EngineCommand::ApplyRecommendedDeadzoneToProfile {
                        slot: s.slot_index,
                    });
                }
                if ui.button("Reset Session").clicked() {
                    supervisor.send_command(EngineCommand::ResetDiagnostics {
                        slot: s.slot_index,
                    });
                }
            });

            ui.add_space(6.0);
            ui.monospace(format!(
                "Stage: {:?} | Rec DZ: {}% | IMU Drift: {:.2} dps ({}) | Status: {}",
                s.stick_calibration_stage,
                s.recommended_deadzone_pct,
                s.rest_gyro_drift_dps,
                s.gyro_grade.as_str(),
                s.status_message
            ));

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for (lbl, act) in [
                    ("1. Arm USB Session", StickCalibCommand::StartUsbSession),
                    ("2. Center Sample", StickCalibCommand::BeginCenterSampling),
                    ("3. RAM Center", StickCalibCommand::ApplyCenterToTempRam),
                    ("4. Range Sweep", StickCalibCommand::BeginRangeSampling),
                    ("5. RAM Sandbox", StickCalibCommand::ApplyRangeToTempRam),
                    ("6. Arm NVS #1", StickCalibCommand::ArmFirstNvsConfirmation),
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
            ui.checkbox(
                &mut state.second_nvs_confirm,
                "Confirm permanent NVS flash write (USB only; blocked on DualSense Edge 0x0DF2)",
            );
            if ui.button("7. Commit Permanent NVS").clicked() {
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
                    "Connect a DualSense or DualShock 4 over wired USB to run hardware calibration.",
                )
                .color(pal.text_secondary),
            );
        }
    });
}

fn render_triggers_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("17-Mode Adaptive Triggers & Lightbar Lab");
        let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
        let prof_idx = slot
            .map(|s| s.active_profile_idx)
            .unwrap_or(0)
            .min(snap.profiles.len().saturating_sub(1));
        let cur_prof = snap.profiles.get(prof_idx).cloned().unwrap_or_default();

        ui.horizontal_wrapped(|ui| {
            draw_trigger_force_profile(
                ui,
                pal,
                "L2",
                cur_prof.l2_effect,
                cur_prof.trigger_intensity,
            );
            draw_trigger_force_profile(
                ui,
                pal,
                "R2",
                cur_prof.r2_effect,
                cur_prof.trigger_intensity,
            );
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("L2 Preset:");
            egui::ComboBox::from_id_salt("l2_preset")
                .selected_text(cur_prof.l2_effect.mode_name())
                .show_ui(ui, |ui| {
                    for &name in &TriggerEffect::PRESET_NAMES {
                        if ui
                            .selectable_label(cur_prof.l2_effect.mode_name() == name, name)
                            .clicked()
                        {
                            supervisor.send_command(EngineCommand::SetAdaptiveTriggers {
                                slot: slot_idx,
                                l2: Some(TriggerEffect::preset_by_name(name)),
                                r2: None,
                                intensity: None,
                            });
                        }
                    }
                });

            ui.label("R2 Preset:");
            egui::ComboBox::from_id_salt("r2_preset")
                .selected_text(cur_prof.r2_effect.mode_name())
                .show_ui(ui, |ui| {
                    for &name in &TriggerEffect::PRESET_NAMES {
                        if ui
                            .selectable_label(cur_prof.r2_effect.mode_name() == name, name)
                            .clicked()
                        {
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

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Intensity:");
            for (lbl, int_v) in [
                ("Off", TriggerIntensity::Off),
                ("Weak", TriggerIntensity::Weak),
                ("Medium", TriggerIntensity::Medium),
                ("Strong", TriggerIntensity::Strong),
                ("Full", TriggerIntensity::Full),
            ] {
                if ui
                    .selectable_label(cur_prof.trigger_intensity == int_v, lbl)
                    .clicked()
                {
                    supervisor.send_command(EngineCommand::SetAdaptiveTriggers {
                        slot: slot_idx,
                        l2: None,
                        r2: None,
                        intensity: Some(int_v),
                    });
                }
            }
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Lightbar Mode:");
            let mut updated = cur_prof.clone();
            let mut lb_dirty = false;
            for (lbl, lm) in [
                ("Manual", LightbarMode::ManualRgb),
                ("Battery", LightbarMode::BatteryGradient),
                ("Blue", LightbarMode::ProfileBlue),
                ("Rainbow", LightbarMode::RainbowCycle),
                ("Off", LightbarMode::Off),
            ] {
                if ui.selectable_label(updated.lightbar_mode == lm, lbl).clicked() {
                    updated.lightbar_mode = lm;
                    lb_dirty = true;
                }
            }
            if lb_dirty {
                supervisor.send_command(EngineCommand::UpdateProfile {
                    profile_idx: prof_idx,
                    profile: updated,
                });
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Quick RGB:");
            for (lbl, rgb) in [
                ("Cobalt", [37, 99, 235]),
                ("Emerald", [16, 185, 129]),
                ("Amber", [245, 158, 11]),
                ("Crimson", [220, 38, 38]),
                ("White", [235, 235, 240]),
            ] {
                if ui.button(lbl).clicked() {
                    supervisor.send_command(EngineCommand::SetLeds {
                        slot: slot_idx,
                        rgb: Some(rgb),
                        player_leds: None,
                        mic_led: None,
                    });
                }
            }
            ui.separator();
            for (lbl, mode) in [
                ("Mic Off", MicLedMode::Off),
                ("Mic Solid", MicLedMode::SolidOrange),
                ("Mic Pulse", MicLedMode::PulseOrange),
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
}

fn render_audio_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    supervisor: &auraforge_engine::EngineSupervisor,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("Win11 Per-Process Audio-to-Haptics & USB Audio Doctor");
        if let Some(doc) = &snap.audio_doctor {
            ui.monospace(&doc.actionable_summary);
        }
        ui.add_space(6.0);
        let mut cfg: AudioHapticsConfig = snap.audio_haptics;
        let mut cfg_dirty = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut cfg.enabled, "Enable Game Audio Haptics")
                .changed()
            {
                cfg_dirty = true;
            }
            if ui
                .checkbox(&mut cfg.passthrough_speaker_ch1_2, "Mirror to USB Ch 1-2 Speaker")
                .changed()
            {
                cfg_dirty = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(egui::Slider::new(&mut cfg.bass_gain, 0.0..=3.0).text("Sub-Bass"))
                .changed()
            {
                cfg_dirty = true;
            }
            if ui
                .add(egui::Slider::new(&mut cfg.mid_gain, 0.0..=3.0).text("Mid Punch"))
                .changed()
            {
                cfg_dirty = true;
            }
            if ui
                .add(egui::Slider::new(&mut cfg.transient_gain, 0.0..=3.0).text("Transients"))
                .changed()
            {
                cfg_dirty = true;
            }
        });
        if cfg_dirty {
            supervisor.send_command(EngineCommand::SetAudioHapticsConfig(cfg));
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Run Audio Doctor").clicked() {
                supervisor.send_command(EngineCommand::RefreshAudioDoctor);
            }
            if ui.button("1-Click Audio Doctor Fix").clicked() {
                supervisor.send_command(EngineCommand::RunAudioDoctorFix);
            }
            if ui.button("Speaker Chirp (48kHz)").clicked() {
                supervisor.send_command(EngineCommand::TriggerSpeakerTestChirp { duration_ms: 450 });
            }
            if ui.button("Sample Mic Level").clicked() {
                supervisor.send_command(EngineCommand::SampleMicrophoneLevel { duration_ms: 150 });
            }
            if ui.button("Toggle Win Mic Mute (B16)").clicked() {
                supervisor.send_command(EngineCommand::ToggleWindowsMicMute);
            }
        });
        ui.add_space(6.0);
        ui.monospace(format!(
            "Mic Meter: {:.1} dBFS ({}) | System Mic Muted: {:?}",
            snap.mic_level.db_fs,
            if snap.mic_level.signal_present {
                "Signal"
            } else {
                "Quiet"
            },
            snap.windows_mic_muted
        ));
    });
}

fn render_qc_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("Offline SVG QC Certificates & Guided Bench");
        ui.horizontal_wrapped(|ui| {
            ui.label("Shop:");
            ui.text_edit_singleline(&mut state.shop_name);
            ui.label("Tech:");
            ui.text_edit_singleline(&mut state.technician);
            ui.label("Ticket:");
            ui.text_edit_singleline(&mut state.ticket_id);
        });
        ui.add_space(6.0);
        let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Capture Before-Repair Baseline").clicked() {
                supervisor
                    .send_command(EngineCommand::CaptureBeforeRepairBaseline { slot: slot_idx });
            }
            if ui.button("Export SVG HTML + JSON + TXT").clicked() {
                let out_dir = PathBuf::from(r"C:\Users\FK\Desktop\ControllerLab\controller_reports");
                supervisor.send_command(EngineCommand::ExportQcCertificate {
                    slot: slot_idx,
                    metadata: RepairShopMetadata {
                        shop_name: state.shop_name.clone(),
                        technician: state.technician.clone(),
                        ticket_or_customer: state.ticket_id.clone(),
                        notes: String::new(),
                    },
                    out_dir,
                });
            }
            if snap.has_before_repair_baseline {
                ui.colored_label(pal.pass, "Before-Repair Baseline Armed");
            }
        });

        if let Some(html_path) = &snap.last_exported_qc_html {
            ui.add_space(4.0);
            ui.monospace(format!("Last Certificate: {html_path}"));
        }

        if let Some(s) = slot {
            ui.add_space(8.0);
            for step in evaluate_guided_test_steps(s) {
                ui.horizontal(|ui| {
                    ui.monospace(format!("Step {}:", step.step_number));
                    ui.label(step.title);
                    ui.colored_label(grade_color(step.grade, pal), step.grade.as_str());
                });
            }
        }
    });
}

fn render_devices_tab(
    ui: &mut Ui,
    pal: Palette,
    snap: &EngineUiSnapshot,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("My Controllers (Offline Registry)");
        if snap.known_controllers.is_empty() {
            ui.label(
                RichText::new(
                    "No controllers remembered yet. Connect any Sony pad once to register its MAC & nickname.",
                )
                .color(pal.text_secondary),
            );
        }
        for rec in &snap.known_controllers {
            let draft = state
                .nickname_drafts
                .entry(rec.id_key.clone())
                .or_insert_with(|| rec.nickname.clone());
            ui.horizontal(|ui| {
                ui.monospace(format!("{} [{}]", rec.id_key, rec.board_revision));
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
}

fn render_theme_tab(
    ui: &mut Ui,
    pal: Palette,
    theme_cfg: &mut UiThemeConfig,
    state: &mut AppUiState,
) -> bool {
    let mut changed = false;
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("Theme & Single-Accent Settings (>= 4.5:1 Contrast)");
        ui.monospace(format!(
            "Verified Contrast Ratios -> Text {:.1}:1 | Accent {:.1}:1",
            contrast_ratio(pal.text_primary, pal.panel),
            contrast_ratio(pal.accent, pal.panel)
        ));
        ui.add_space(6.0);
        ui.label("Surface Preset:");
        ui.horizontal_wrapped(|ui| {
            for preset in SurfacePreset::ALL {
                if ui
                    .selectable_label(theme_cfg.surface == preset, preset.label())
                    .clicked()
                {
                    theme_cfg.surface = preset;
                    changed = true;
                }
            }
        });

        ui.add_space(8.0);
        ui.label("Functional Accent Color:");
        ui.horizontal_wrapped(|ui| {
            for acc in AccentChoice::ALL {
                if ui
                    .selectable_label(theme_cfg.accent_choice == acc, acc.label())
                    .clicked()
                {
                    theme_cfg.accent_choice = acc;
                    changed = true;
                }
            }
        });

        if theme_cfg.accent_choice == AccentChoice::CustomHex {
            ui.horizontal(|ui| {
                ui.label("Hex:");
                ui.text_edit_singleline(&mut state.custom_hex_draft);
                if ui.button("Apply Hex").clicked() {
                    theme_cfg.custom_accent_hex = state.custom_hex_draft.clone();
                    changed = true;
                }
            });
        }

        ui.add_space(8.0);
        if ui
            .add(egui::Slider::new(&mut theme_cfg.text_scale, 0.85..=1.35).text("Text Scale"))
            .changed()
        {
            changed = true;
        }
    });
    changed
}