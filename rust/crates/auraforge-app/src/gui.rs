//! Unslopped Native Rust Workspace UI (`auraforge-app::gui`):
//! - Follows `.unslop-anything/chart.md`: zero nested cards, hairline dividers, tabular
//!   monospace telemetry, honest `Untested` defaults, full Tab focus safety, and 1 user-chosen accent.

use std::path::PathBuf;

use auraforge_audio::AudioHapticsConfig;
use auraforge_engine::qc_reports::{evaluate_guided_test_steps, RepairShopMetadata};
use auraforge_engine::supervisor::{
    DiagnosticGrade, EngineCommand, EngineUiSnapshot, SlotSnapshot, StickCalibCommand,
};
use auraforge_protocol::dualsense::MicLedMode;
use auraforge_protocol::triggers::{TriggerEffect, TriggerIntensity};
use egui::{Color32, Panel, RichText, ScrollArea, Stroke, Ui};

use crate::theme::{hairline_frame, AccentChoice, Palette, SurfacePreset, UiThemeConfig};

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

#[derive(Debug, Default)]
pub struct AppUiState {
    pub active_tab: WorkspaceTab,
    pub selected_slot: usize,
    pub new_profile_name: String,
    pub custom_hex_draft: String,
    pub shop_name: String,
    pub technician: String,
    pub ticket_id: String,
    pub second_nvs_confirm: bool,
    pub nickname_drafts: std::collections::BTreeMap<String, String>,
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

// FIX #13: Use egui 0.38.1 unified `egui::Panel::top` / `Panel::left` and `show(root_ui, ...)` inside `Context::run_ui`.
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
                    render_calibration_tab(ui, pal, active_slot, supervisor, state)
                }
                WorkspaceTab::Triggers => {
                    render_triggers_tab(ui, pal, snap, active_slot, supervisor)
                }
                WorkspaceTab::Audio => render_audio_tab(ui, pal, snap, supervisor),
                WorkspaceTab::QcReports => {
                    render_qc_tab(ui, pal, active_slot, supervisor, state)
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
    hairline_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            if let Some(s) = slot {
                ui.heading(&s.display_name);
                ui.monospace(format!(
                    "{} | {} | Bat {}%",
                    if s.is_bluetooth { "BT 0x31" } else { "USB 0x02" },
                    s.board_revision,
                    s.battery_pct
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
                        "Connect DualSense, DualSense Edge, or DualShock 4 via USB or Bluetooth.",
                    )
                    .color(pal.text_secondary),
                );
            }
        });
    });

    ui.add_space(10.0);

    hairline_frame(pal).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Profile:");
            let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
            let cur_idx = slot.map(|s| s.active_profile_idx).unwrap_or(0);
            let cur_name = snap
                .profiles
                .get(cur_idx)
                .map(|p| p.name.as_str())
                .unwrap_or("Default");
            egui::ComboBox::from_id_salt("profile_combo")
                .selected_text(cur_name)
                .show_ui(ui, |ui| {
                    for (idx, p) in snap.profiles.iter().enumerate() {
                        if ui.selectable_label(idx == cur_idx, &p.name).clicked() {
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
        });

        if let Some(prof) = snap
            .profiles
            .get(slot.map(|s| s.active_profile_idx).unwrap_or(0))
        {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.monospace(format!("Output: {:?}", prof.output_target));
                ui.separator();
                ui.monospace(format!("Gyro: {:?}", prof.gyro.mode));
                ui.separator();
                ui.monospace(format!("Touchpad: {:?}", prof.touchpad_mode));
                ui.separator();
                ui.monospace(format!("Lightbar: {:?}", prof.lightbar_mode));
            });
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
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("2-Stage Hardware Stick Calibration & 3.0s Drift Check");
        if let Some(s) = slot {
            ui.horizontal(|ui| {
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

            ui.add_space(8.0);
            ui.monospace(format!(
                "Stage: {:?} | Rec DZ: {}% | IMU Drift: {:.2} dps ({})",
                s.stick_calibration_stage,
                s.recommended_deadzone_pct,
                s.rest_gyro_drift_dps,
                s.gyro_grade.as_str()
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
                "Confirm permanent NVS flash write (USB only; blocked on Edge)",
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
                RichText::new("Connect a controller over USB to calibrate.")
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
        ui.heading("17-Mode Adaptive Triggers & Lightbar");
        let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
        let cur_prof = snap
            .profiles
            .get(slot.map(|s| s.active_profile_idx).unwrap_or(0))
            .cloned()
            .unwrap_or_default();

        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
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
        ui.horizontal(|ui| {
            let mut cfg: AudioHapticsConfig = snap.audio_haptics;
            if ui
                .checkbox(&mut cfg.enabled, "Enable Game Audio Haptics")
                .changed()
            {
                supervisor.send_command(EngineCommand::SetAudioHapticsConfig(cfg));
            }
            if ui.button("Run Audio Doctor").clicked() {
                supervisor.send_command(EngineCommand::RefreshAudioDoctor);
            }
            if ui.button("1-Click Audio Doctor Fix").clicked() {
                supervisor.send_command(EngineCommand::RunAudioDoctorFix);
            }
            if ui.button("Speaker Chirp (48kHz)").clicked() {
                supervisor.send_command(EngineCommand::TriggerSpeakerTestChirp { duration_ms: 450 });
            }
            if ui.button("Toggle Win Mic Mute (B16)").clicked() {
                supervisor.send_command(EngineCommand::ToggleWindowsMicMute);
            }
        });
        ui.add_space(6.0);
        ui.monospace(format!(
            "Mic Meter: {:.1} dBFS | System Mic Muted: {:?}",
            snap.mic_level.db_fs, snap.windows_mic_muted
        ));
    });
}

fn render_qc_tab(
    ui: &mut Ui,
    pal: Palette,
    slot: Option<&SlotSnapshot>,
    supervisor: &auraforge_engine::EngineSupervisor,
    state: &mut AppUiState,
) {
    hairline_frame(pal).show(ui, |ui| {
        ui.heading("Offline SVG QC Certificates & Guided Bench");
        ui.horizontal(|ui| {
            ui.label("Shop:");
            ui.text_edit_singleline(&mut state.shop_name);
            ui.label("Tech:");
            ui.text_edit_singleline(&mut state.technician);
            ui.label("Ticket:");
            ui.text_edit_singleline(&mut state.ticket_id);
        });
        ui.add_space(6.0);
        let slot_idx = slot.map(|s| s.slot_index).unwrap_or(0);
        ui.horizontal(|ui| {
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
        });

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
        for rec in &snap.known_controllers {
            let draft = state
                .nickname_drafts
                .entry(rec.id_key.clone())
                .or_insert_with(|| rec.nickname.clone());
            ui.horizontal(|ui| {
                ui.monospace(&rec.id_key);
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