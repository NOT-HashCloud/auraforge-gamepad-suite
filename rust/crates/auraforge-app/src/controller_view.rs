//! Interactive Vector DualSense Hero Visual (`auraforge-app::controller_view`, FIX #64 & #65):
//! - Supports 4 visual styles: Sculpted Two-Tone (with 8 DSX DualSense colorways), Blueprint CAD
//!   wireframe, Midnight Stealth obsidian shell, and Hardware X-Ray translucent repair-bench view.
//! - Supports Clean Standby Status Card mode on Overview when idle (auto-switches to live pad).
//! - Supports PlayStation, Xbox (A/B/X/Y + LB/RB/LT/RT), and Dual prompt labels, Lightbar glow
//!   intensity, stick deadzone rings, mapped-control highlights, and Edge paddle visibility.

use auraforge_engine::profiles::{ControllerProfile, LightbarMode, PhysicalButton};
use auraforge_engine::supervisor::SlotSnapshot;
use auraforge_protocol::triggers::TriggerEffect;
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

use crate::theme::{
    ControllerShellColorway, ControllerVisualStyle, LightbarGlowLevel, Palette, PromptGlyphStyle,
    StandbyOverviewMode,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct ControllerViewOutput {
    pub clicked_button: Option<PhysicalButton>,
}

fn active_lightbar_rgb(profile: &ControllerProfile, slot: Option<&SlotSnapshot>) -> [u8; 3] {
    match profile.lightbar_mode {
        LightbarMode::ManualRgb => profile.lightbar_rgb,
        LightbarMode::ProfileBlue => [59, 130, 246],
        LightbarMode::Off => [36, 40, 52],
        LightbarMode::BatteryGradient => {
            let pct = slot.map(|s| s.battery_pct).unwrap_or(80);
            if pct >= 65 {
                [34, 197, 94]
            } else if pct >= 30 {
                [245, 158, 11]
            } else {
                [239, 68, 68]
            }
        }
        LightbarMode::RainbowCycle => [99, 102, 241],
        LightbarMode::Ds4GamePassthrough => slot
            .and_then(|s| s.game_ds4_lightbar_rgb)
            .unwrap_or([59, 130, 246]),
    }
}

fn lightbar_mode_label(mode: LightbarMode) -> &'static str {
    match mode {
        LightbarMode::ManualRgb => "Manual RGB",
        LightbarMode::ProfileBlue => "Profile Blue",
        LightbarMode::Off => "Off",
        LightbarMode::BatteryGradient => "Battery Gradient",
        LightbarMode::RainbowCycle => "Rainbow Cycle",
        LightbarMode::Ds4GamePassthrough => "DS4 Game Sync",
    }
}

fn is_button_pressed(slot: Option<&SlotSnapshot>, btn: PhysicalButton) -> bool {
    slot.and_then(|s| s.buttons.iter().find(|b| b.button == btn))
        .map(|b| b.pressed)
        .unwrap_or(false)
}

fn short_button_name(btn: PhysicalButton, glyphs: PromptGlyphStyle) -> &'static str {
    match (btn, glyphs) {
        (PhysicalButton::Cross, PromptGlyphStyle::Xbox) => "A Button",
        (PhysicalButton::Circle, PromptGlyphStyle::Xbox) => "B Button",
        (PhysicalButton::Square, PromptGlyphStyle::Xbox) => "X Button",
        (PhysicalButton::Triangle, PromptGlyphStyle::Xbox) => "Y Button",
        (PhysicalButton::L1, PromptGlyphStyle::Xbox) => "LB Bumper",
        (PhysicalButton::R1, PromptGlyphStyle::Xbox) => "RB Bumper",
        (PhysicalButton::L2, PromptGlyphStyle::Xbox) => "LT Trigger",
        (PhysicalButton::R2, PromptGlyphStyle::Xbox) => "RT Trigger",
        (PhysicalButton::L3, PromptGlyphStyle::Xbox) => "LS Click",
        (PhysicalButton::R3, PromptGlyphStyle::Xbox) => "RS Click",
        (PhysicalButton::Share, PromptGlyphStyle::Xbox) => "View",
        (PhysicalButton::Options, PromptGlyphStyle::Xbox) => "Menu",
        (PhysicalButton::Cross, _) => "Cross / A",
        (PhysicalButton::Circle, _) => "Circle / B",
        (PhysicalButton::Square, _) => "Square / X",
        (PhysicalButton::Triangle, _) => "Triangle / Y",
        (PhysicalButton::L1, _) => "L1 / LB Bumper",
        (PhysicalButton::R1, _) => "R1 / RB Bumper",
        (PhysicalButton::L2, _) => "L2 / LT Trigger",
        (PhysicalButton::R2, _) => "R2 / RT Trigger",
        (PhysicalButton::L3, _) => "L3 Stick Click",
        (PhysicalButton::R3, _) => "R3 Stick Click",
        (PhysicalButton::DUp, _) => "D-Pad Up",
        (PhysicalButton::DDown, _) => "D-Pad Down",
        (PhysicalButton::DLeft, _) => "D-Pad Left",
        (PhysicalButton::DRight, _) => "D-Pad Right",
        (PhysicalButton::Share, _) => "Create / Share",
        (PhysicalButton::Options, _) => "Options",
        (PhysicalButton::Ps, _) => "PS Button",
        (PhysicalButton::TouchClick, _) => "Touchpad Click",
        (PhysicalButton::MicMute, _) => "Mic Mute",
        (PhysicalButton::EdgeFnLeft, _) => "Edge Fn-L",
        (PhysicalButton::EdgeFnRight, _) => "Edge Fn-R",
        (PhysicalButton::EdgePaddleLeft, _) => "Edge Paddle-L",
        (PhysicalButton::EdgePaddleRight, _) => "Edge Paddle-R",
    }
}

fn shoulder_labels(glyphs: PromptGlyphStyle) -> (&'static str, &'static str, &'static str, &'static str) {
    match glyphs {
        PromptGlyphStyle::PlayStation => ("L2", "R2", "L1", "R1"),
        PromptGlyphStyle::Xbox => ("LT", "RT", "LB", "RB"),
        PromptGlyphStyle::Dual => ("L2/LT", "R2/RT", "L1/LB", "R1/RB"),
    }
}

fn chaikin_closed(pts: &[(f32, f32)], iterations: usize) -> Vec<(f32, f32)> {
    let mut cur = pts.to_vec();
    for _ in 0..iterations {
        let n = cur.len();
        if n < 3 {
            break;
        }
        let mut next = Vec::with_capacity(n * 2);
        for i in 0..n {
            let (x0, y0) = cur[i];
            let (x1, y1) = cur[(i + 1) % n];
            next.push((0.75 * x0 + 0.25 * x1, 0.75 * y0 + 0.25 * y1));
            next.push((0.25 * x0 + 0.75 * x1, 0.25 * y0 + 0.75 * y1));
        }
        cur = next;
    }
    cur
}

fn mirror_x_ccw(pts: &[(f32, f32)]) -> Vec<(f32, f32)> {
    pts.iter().rev().map(|&(x, y)| (-x, y)).collect()
}

fn rounded_ellipse_pts(cx: f32, cy: f32, rx: f32, ry: f32, segments: usize) -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(segments);
    for i in 0..segments {
        let ang = (i as f32) * std::f32::consts::TAU / (segments as f32);
        pts.push((cx + rx * ang.cos(), cy + ry * ang.sin()));
    }
    pts
}

struct ShellColors {
    outer: Color32,
    highlight: Color32,
    shade: Color32,
    core: Color32,
    core_edge: Color32,
    grip_trim: Color32,
    bumper_idle: Color32,
    bumper_stroke: Color32,
    shell_stroke: Stroke,
}

fn resolve_shell_colors(
    pal: Palette,
    style: ControllerVisualStyle,
    colorway: ControllerShellColorway,
) -> ShellColors {
    match style {
        ControllerVisualStyle::BlueprintCad => {
            let line = Color32::from_rgba_unmultiplied(
                pal.accent.r(),
                pal.accent.g(),
                pal.accent.b(),
                if pal.is_light { 195 } else { 175 },
            );
            let fill = Color32::from_rgba_unmultiplied(
                pal.accent.r(),
                pal.accent.g(),
                pal.accent.b(),
                if pal.is_light { 18 } else { 22 },
            );
            ShellColors {
                outer: fill,
                highlight: line,
                shade: line.linear_multiply(0.7),
                core: Color32::from_rgba_unmultiplied(
                    pal.sidebar.r(),
                    pal.sidebar.g(),
                    pal.sidebar.b(),
                    220,
                ),
                core_edge: line,
                grip_trim: Color32::from_rgba_unmultiplied(
                    pal.accent.r(),
                    pal.accent.g(),
                    pal.accent.b(),
                    95,
                ),
                bumper_idle: Color32::from_rgba_unmultiplied(
                    pal.accent.r(),
                    pal.accent.g(),
                    pal.accent.b(),
                    34,
                ),
                bumper_stroke: line,
                shell_stroke: Stroke::new(1.35, line),
            }
        }
        ControllerVisualStyle::MidnightStealth => ShellColors {
            outer: if pal.is_light {
                Color32::from_rgb(38, 44, 58)
            } else {
                Color32::from_rgb(28, 33, 45)
            },
            highlight: Color32::from_rgb(76, 88, 112),
            shade: Color32::from_rgb(16, 19, 27),
            core: Color32::from_rgb(14, 17, 24),
            core_edge: Color32::from_rgb(66, 76, 98),
            grip_trim: Color32::from_rgb(48, 56, 74),
            bumper_idle: Color32::from_rgb(24, 29, 40),
            bumper_stroke: Color32::from_rgb(78, 90, 116),
            shell_stroke: Stroke::new(1.1, Color32::from_rgb(56, 66, 86)),
        },
        ControllerVisualStyle::HardwareXRay => {
            let sw = colorway.swatch_color();
            let tint = Color32::from_rgba_unmultiplied(
                sw.r(),
                sw.g(),
                sw.b(),
                if pal.is_light { 120 } else { 78 },
            );
            let edge = Color32::from_rgba_unmultiplied(120, 190, 235, if pal.is_light { 190 } else { 155 });
            ShellColors {
                outer: tint,
                highlight: edge,
                shade: Color32::from_rgba_unmultiplied(80, 140, 185, 110),
                core: Color32::from_rgba_unmultiplied(18, 24, 34, 165),
                core_edge: edge,
                grip_trim: Color32::from_rgba_unmultiplied(110, 170, 215, 90),
                bumper_idle: Color32::from_rgba_unmultiplied(30, 42, 58, 200),
                bumper_stroke: edge,
                shell_stroke: Stroke::new(1.2, edge),
            }
        }
        ControllerVisualStyle::SculptedTwoTone => match colorway {
            ControllerShellColorway::ClassicWhite => ShellColors {
                outer: if pal.is_light {
                    Color32::from_rgb(240, 244, 250)
                } else {
                    Color32::from_rgb(230, 236, 245)
                },
                highlight: Color32::from_rgb(248, 251, 255),
                shade: Color32::from_rgb(174, 184, 204),
                core: Color32::from_rgb(22, 26, 35),
                core_edge: Color32::from_rgb(54, 62, 78),
                grip_trim: Color32::from_rgb(190, 200, 218),
                bumper_idle: Color32::from_rgb(36, 43, 58),
                bumper_stroke: Color32::from_rgb(92, 104, 128),
                shell_stroke: Stroke::NONE,
            },
            ControllerShellColorway::MidnightBlack => ShellColors {
                outer: Color32::from_rgb(42, 47, 58),
                highlight: Color32::from_rgb(76, 84, 100),
                shade: Color32::from_rgb(24, 27, 35),
                core: Color32::from_rgb(18, 21, 28),
                core_edge: Color32::from_rgb(66, 74, 92),
                grip_trim: Color32::from_rgb(58, 65, 80),
                bumper_idle: Color32::from_rgb(28, 32, 42),
                bumper_stroke: Color32::from_rgb(84, 94, 114),
                shell_stroke: Stroke::new(1.0, Color32::from_rgb(64, 72, 88)),
            },
            ControllerShellColorway::CosmicRed => ShellColors {
                outer: Color32::from_rgb(164, 34, 62),
                highlight: Color32::from_rgb(212, 78, 104),
                shade: Color32::from_rgb(112, 20, 42),
                core: Color32::from_rgb(26, 20, 28),
                core_edge: Color32::from_rgb(86, 46, 62),
                grip_trim: Color32::from_rgb(134, 26, 52),
                bumper_idle: Color32::from_rgb(38, 28, 38),
                bumper_stroke: Color32::from_rgb(122, 68, 86),
                shell_stroke: Stroke::NONE,
            },
            ControllerShellColorway::StarlightBlue => ShellColors {
                outer: Color32::from_rgb(78, 152, 206),
                highlight: Color32::from_rgb(132, 194, 236),
                shade: Color32::from_rgb(48, 106, 154),
                core: Color32::from_rgb(20, 28, 40),
                core_edge: Color32::from_rgb(62, 92, 124),
                grip_trim: Color32::from_rgb(58, 124, 174),
                bumper_idle: Color32::from_rgb(30, 42, 58),
                bumper_stroke: Color32::from_rgb(88, 132, 168),
                shell_stroke: Stroke::NONE,
            },
            ControllerShellColorway::GalacticPurple => ShellColors {
                outer: Color32::from_rgb(104, 64, 174),
                highlight: Color32::from_rgb(152, 114, 214),
                shade: Color32::from_rgb(68, 38, 124),
                core: Color32::from_rgb(24, 20, 36),
                core_edge: Color32::from_rgb(78, 60, 114),
                grip_trim: Color32::from_rgb(84, 50, 146),
                bumper_idle: Color32::from_rgb(34, 28, 52),
                bumper_stroke: Color32::from_rgb(108, 88, 150),
                shell_stroke: Stroke::NONE,
            },
            ControllerShellColorway::CobaltBlue => ShellColors {
                outer: Color32::from_rgb(42, 84, 186),
                highlight: Color32::from_rgb(92, 134, 224),
                shade: Color32::from_rgb(24, 52, 128),
                core: Color32::from_rgb(18, 24, 40),
                core_edge: Color32::from_rgb(54, 78, 132),
                grip_trim: Color32::from_rgb(32, 66, 154),
                bumper_idle: Color32::from_rgb(26, 36, 62),
                bumper_stroke: Color32::from_rgb(80, 112, 178),
                shell_stroke: Stroke::NONE,
            },
            ControllerShellColorway::SterlingSilver => ShellColors {
                outer: Color32::from_rgb(186, 195, 208),
                highlight: Color32::from_rgb(226, 232, 242),
                shade: Color32::from_rgb(134, 144, 160),
                core: Color32::from_rgb(26, 30, 39),
                core_edge: Color32::from_rgb(70, 78, 94),
                grip_trim: Color32::from_rgb(154, 164, 180),
                bumper_idle: Color32::from_rgb(38, 44, 56),
                bumper_stroke: Color32::from_rgb(102, 114, 134),
                shell_stroke: Stroke::NONE,
            },
            ControllerShellColorway::EdgePro => ShellColors {
                outer: Color32::from_rgb(238, 242, 249),
                highlight: Color32::from_rgb(255, 255, 255),
                shade: Color32::from_rgb(176, 184, 200),
                core: Color32::from_rgb(12, 15, 22),
                core_edge: pal.accent,
                grip_trim: Color32::from_rgb(194, 202, 218),
                bumper_idle: Color32::from_rgb(22, 26, 36),
                bumper_stroke: pal.accent,
                shell_stroke: Stroke::NONE,
            },
        },
    }
}

struct ControllerLayout {
    scale: f32,
    cx: f32,
    cy: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    shell_shoulder_top_y: f32,
    l2_rect: Rect,
    r2_rect: Rect,
    l1_rect: Rect,
    r1_rect: Rect,
    tp_rect: Rect,
    share_rect: Rect,
    opt_rect: Rect,
    ps_center: Pos2,
    mic_rect: Rect,
    dpad_center: Pos2,
    face_center: Pos2,
    ls_center: Pos2,
    rs_center: Pos2,
    edge_rects: [(PhysicalButton, &'static str, Rect); 4],
}

impl ControllerLayout {
    fn compute(rect: Rect) -> Self {
        let top_pad = 30.0;
        let bottom_pad = 22.0;
        let usable_h = (rect.height() - top_pad - bottom_pad).max(160.0);
        let usable_w = (rect.width() - 28.0).max(200.0);
        let scale = ((usable_w / 376.0).min(usable_h / 248.0)).clamp(0.55, 1.24);
        let cx = rect.center().x;
        let cy = rect.min.y + top_pad + usable_h * 0.475;
        let pt = |x: f32, y: f32| Pos2::new(cx + x * scale, cy + y * scale);

        let shell_shoulder_top_y = cy - 64.0 * scale;

        let l2_rect = Rect::from_center_size(pt(-114.0, -102.0), Vec2::new(58.0 * scale, 22.0 * scale));
        let r2_rect = Rect::from_center_size(pt(114.0, -102.0), Vec2::new(58.0 * scale, 22.0 * scale));

        let l1_rect = Rect::from_center_size(pt(-114.0, -75.0), Vec2::new(66.0 * scale, 20.0 * scale));
        let r1_rect = Rect::from_center_size(pt(114.0, -75.0), Vec2::new(66.0 * scale, 20.0 * scale));

        let tp_rect = Rect::from_center_size(pt(0.0, -39.0), Vec2::new(118.0 * scale, 52.0 * scale));
        let share_rect = Rect::from_center_size(pt(-74.0, -50.0), Vec2::new(10.5 * scale, 21.0 * scale));
        let opt_rect = Rect::from_center_size(pt(74.0, -50.0), Vec2::new(10.5 * scale, 21.0 * scale));
        let ps_center = pt(0.0, 24.0);
        let mic_rect = Rect::from_center_size(pt(0.0, 44.0), Vec2::new(22.0 * scale, 7.5 * scale));

        let dpad_center = pt(-114.0, -23.0);
        let face_center = pt(114.0, -23.0);
        let ls_center = pt(-55.0, 26.0);
        let rs_center = pt(55.0, 26.0);

        let edge_sz = Vec2::new(50.0 * scale, 21.0 * scale);
        let edge_rects = [
            (
                PhysicalButton::EdgeFnLeft,
                "Fn-L",
                Rect::from_center_size(pt(-82.0, 96.0), edge_sz),
            ),
            (
                PhysicalButton::EdgePaddleLeft,
                "Paddle-L",
                Rect::from_center_size(pt(-28.0, 112.0), edge_sz),
            ),
            (
                PhysicalButton::EdgePaddleRight,
                "Paddle-R",
                Rect::from_center_size(pt(28.0, 112.0), edge_sz),
            ),
            (
                PhysicalButton::EdgeFnRight,
                "Fn-R",
                Rect::from_center_size(pt(82.0, 96.0), edge_sz),
            ),
        ];

        Self {
            scale,
            cx,
            cy,
            shell_shoulder_top_y,
            l2_rect,
            r2_rect,
            l1_rect,
            r1_rect,
            tp_rect,
            share_rect,
            opt_rect,
            ps_center,
            mic_rect,
            dpad_center,
            face_center,
            ls_center,
            rs_center,
            edge_rects,
        }
    }

    fn pt(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.cx + x * self.scale, self.cy + y * self.scale)
    }

    fn map_pts(&self, pts: &[(f32, f32)], dx: f32, dy: f32) -> Vec<Pos2> {
        pts.iter()
            .map(|&(x, y)| self.pt(x + dx, y + dy))
            .collect()
    }
}

fn left_grip_control_pts() -> Vec<(f32, f32)> {
    vec![
        (-80.0, -64.0),
        (-126.0, -64.0),
        (-156.0, -34.0),
        (-171.0, 28.0),
        (-158.0, 102.0),
        (-142.0, 116.0),
        (-126.0, 106.0),
        (-102.0, 68.0),
        (-82.0, 16.0),
    ]
}

fn upper_bridge_control_pts() -> Vec<(f32, f32)> {
    vec![
        (-120.0, -64.0),
        (120.0, -64.0),
        (134.0, -38.0),
        (114.0, 32.0),
        (78.0, 48.0),
        (-78.0, 48.0),
        (-114.0, 32.0),
        (-134.0, -38.0),
    ]
}

fn black_center_chin_pts() -> Vec<(f32, f32)> {
    vec![
        (-72.0, -8.0),
        (72.0, -8.0),
        (84.0, 24.0),
        (68.0, 56.0),
        (44.0, 60.0),
        (-44.0, 60.0),
        (-68.0, 56.0),
        (-84.0, 24.0),
    ]
}

fn touchpad_control_pts() -> Vec<(f32, f32)> {
    vec![
        (-62.0, -64.0),
        (62.0, -64.0),
        (55.0, -14.0),
        (-55.0, -14.0),
    ]
}

fn left_bumper_control_pts() -> Vec<(f32, f32)> {
    vec![
        (-146.0, -70.0),
        (-140.0, -84.0),
        (-88.0, -85.0),
        (-81.0, -74.0),
        (-84.0, -65.0),
        (-142.0, -64.0),
    ]
}

fn trigger_force_preview_ratio(eff: TriggerEffect) -> f32 {
    match eff {
        TriggerEffect::Off => 0.08,
        TriggerEffect::Soft => 0.35,
        TriggerEffect::Medium | TriggerEffect::Pulse | TriggerEffect::Choppy => 0.62,
        TriggerEffect::Resistance { force, .. } | TriggerEffect::Section { force, .. } => {
            ((force as f32) / 255.0).clamp(0.25, 1.0)
        }
        TriggerEffect::Weapon { .. }
        | TriggerEffect::Bow { .. }
        | TriggerEffect::Strong
        | TriggerEffect::Rigid => 0.92,
        _ => 0.72,
    }
}

/// Option 5: Clean Standby Status Card on Overview when no controller is connected.
fn draw_standby_status_card(
    p: &egui::Painter,
    rect: Rect,
    pal: Palette,
    profile: &ControllerProfile,
) {
    let [lr, lg, lb] = active_lightbar_rgb(profile, None);
    let led_col = Color32::from_rgb(lr, lg, lb);

    p.rect_filled(rect, CornerRadius::same(10), pal.sidebar);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, pal.hairline),
        StrokeKind::Inside,
    );

    let bar_rect = Rect::from_min_size(
        Pos2::new(rect.min.x + 14.0, rect.min.y + 8.0),
        Vec2::new((rect.width() - 28.0).max(40.0), 3.0),
    );
    if pal.controller.lightbar_glow != LightbarGlowLevel::Off {
        let glow_alpha = if pal.controller.lightbar_glow == LightbarGlowLevel::Vivid {
            65
        } else {
            34
        };
        p.rect_filled(
            bar_rect.expand2(Vec2::new(0.0, 3.0)),
            CornerRadius::same(3),
            Color32::from_rgba_unmultiplied(lr, lg, lb, glow_alpha),
        );
    }
    p.rect_filled(bar_rect, CornerRadius::same(2), led_col);

    let pad = 16.0;
    let inner_w = (rect.width() - pad * 2.0).max(160.0);
    let mut y = rect.min.y + 20.0;

    p.text(
        Pos2::new(rect.min.x + pad, y),
        Align2::LEFT_TOP,
        "STANDBY STATUS  \u{2022}  READY FOR CONTROLLER",
        FontId::proportional(11.5),
        pal.accent,
    );
    p.text(
        Pos2::new(rect.max.x - pad, y),
        Align2::RIGHT_TOP,
        format!("Style: {}", pal.controller.visual_style.label()),
        FontId::proportional(11.0),
        pal.text_secondary,
    );
    y += 22.0;

    p.text(
        Pos2::new(rect.min.x + pad, y),
        Align2::LEFT_TOP,
        format!("Active Standby Profile: {}", profile.name),
        FontId::proportional(15.5),
        pal.text_primary,
    );
    y += 26.0;

    let led_well_h = 54.0;
    let led_well = Rect::from_min_size(Pos2::new(rect.min.x + pad, y), Vec2::new(inner_w, led_well_h));
    p.rect_filled(led_well, CornerRadius::same(8), pal.panel);
    p.rect_stroke(
        led_well,
        CornerRadius::same(8),
        Stroke::new(1.0, pal.hairline),
        StrokeKind::Inside,
    );
    p.text(
        Pos2::new(led_well.min.x + 12.0, led_well.min.y + 8.0),
        Align2::LEFT_TOP,
        format!(
            "Lightbar Preview ({})  \u{2022}  RGB({}, {}, {})",
            lightbar_mode_label(profile.lightbar_mode),
            lr,
            lg,
            lb
        ),
        FontId::proportional(11.5),
        pal.text_secondary,
    );
    let swatch_bar = Rect::from_min_size(
        Pos2::new(led_well.min.x + 12.0, led_well.min.y + 30.0),
        Vec2::new((inner_w - 110.0).max(60.0), 12.0),
    );
    p.rect_filled(swatch_bar, CornerRadius::same(6), led_col);
    p.rect_stroke(
        swatch_bar,
        CornerRadius::same(6),
        Stroke::new(1.0, pal.hairline),
        StrokeKind::Inside,
    );

    let pip_count = profile.player_leds.min(5);
    let pip_mask: [bool; 5] = match pip_count {
        1 => [false, false, true, false, false],
        2 => [false, true, false, true, false],
        3 => [true, false, true, false, true],
        4 => [true, true, false, true, true],
        5 => [true, true, true, true, true],
        _ => [false; 5],
    };
    for (i, &lit) in pip_mask.iter().enumerate() {
        let px = led_well.max.x - 74.0 + (i as f32) * 14.0;
        let py = led_well.min.y + 36.0;
        p.circle_filled(
            Pos2::new(px, py),
            3.2,
            if lit {
                Color32::from_rgb(245, 248, 255)
            } else {
                pal.well
            },
        );
        p.circle_stroke(Pos2::new(px, py), 3.2, Stroke::new(1.0, pal.hairline));
    }
    y += led_well_h + 10.0;

    let gap = 10.0;
    let half_w = ((inner_w - gap) * 0.5).max(80.0);
    let trig_h = 56.0;
    let (l2_lbl, r2_lbl, _, _) = shoulder_labels(pal.controller.prompt_glyphs);
    for (idx, (lbl, eff)) in [(l2_lbl, profile.l2_effect), (r2_lbl, profile.r2_effect)]
        .iter()
        .enumerate()
    {
        let tx = rect.min.x + pad + (idx as f32) * (half_w + gap);
        let tr = Rect::from_min_size(Pos2::new(tx, y), Vec2::new(half_w, trig_h));
        p.rect_filled(tr, CornerRadius::same(8), pal.panel);
        p.rect_stroke(
            tr,
            CornerRadius::same(8),
            Stroke::new(1.0, pal.hairline),
            StrokeKind::Inside,
        );
        p.text(
            Pos2::new(tr.min.x + 10.0, tr.min.y + 8.0),
            Align2::LEFT_TOP,
            format!("{lbl} Trigger"),
            FontId::proportional(11.0),
            pal.text_secondary,
        );
        p.text(
            Pos2::new(tr.max.x - 10.0, tr.min.y + 8.0),
            Align2::RIGHT_TOP,
            eff.mode_name(),
            FontId::proportional(11.5),
            pal.text_primary,
        );
        let track = Rect::from_min_size(
            Pos2::new(tr.min.x + 10.0, tr.min.y + 34.0),
            Vec2::new((half_w - 20.0).max(30.0), 10.0),
        );
        p.rect_filled(track, CornerRadius::same(5), pal.well);
        let ratio = trigger_force_preview_ratio(*eff);
        let fill = Rect::from_min_size(track.min, Vec2::new(track.width() * ratio, track.height()));
        p.rect_filled(
            fill,
            CornerRadius::same(5),
            if matches!(eff, TriggerEffect::Off) {
                pal.hairline
            } else {
                pal.accent
            },
        );
    }
    y += trig_h + 10.0;

    let remaining_h = (rect.max.y - y - 26.0).max(0.0);
    if remaining_h >= 46.0 {
        let guide_h = remaining_h.min(68.0);
        for (idx, (title, line1)) in [
            ("Wired USB-C", "1000 Hz  |  4-ch VCM HD Haptics"),
            ("Bluetooth", "0x31 Biquad Haptics  |  USB Upgrade"),
        ]
        .iter()
        .enumerate()
        {
            let gx = rect.min.x + pad + (idx as f32) * (half_w + gap);
            let gr = Rect::from_min_size(Pos2::new(gx, y), Vec2::new(half_w, guide_h));
            p.rect_filled(gr, CornerRadius::same(8), pal.well);
            p.rect_stroke(
                gr,
                CornerRadius::same(8),
                Stroke::new(1.0, pal.hairline),
                StrokeKind::Inside,
            );
            p.text(
                Pos2::new(gr.min.x + 10.0, gr.min.y + 9.0),
                Align2::LEFT_TOP,
                *title,
                FontId::proportional(12.0),
                pal.text_primary,
            );
            p.text(
                Pos2::new(gr.min.x + 10.0, gr.min.y + 28.0),
                Align2::LEFT_TOP,
                *line1,
                FontId::proportional(10.5),
                pal.text_secondary,
            );
        }
    }

    p.text(
        Pos2::new(rect.min.x + pad, rect.max.y - 14.0),
        Align2::LEFT_CENTER,
        format!(
            "LS DZ {:.0}%  \u{2022}  RS DZ {:.0}%  \u{2022}  Prompts: {}",
            profile.left_stick.deadzone * 100.0,
            profile.right_stick.deadzone * 100.0,
            pal.controller.prompt_glyphs.label()
        ),
        FontId::monospace(10.5),
        pal.text_secondary,
    );
}

fn draw_blueprint_grid(p: &egui::Painter, rect: Rect, pal: Palette, lay: &ControllerLayout) {
    let dot_col = Color32::from_rgba_unmultiplied(
        pal.accent.r(),
        pal.accent.g(),
        pal.accent.b(),
        if pal.is_light { 42 } else { 32 },
    );
    let step = (18.0 * lay.scale).max(12.0);
    let mut x = rect.min.x + 14.0;
    while x < rect.max.x - 10.0 {
        let mut y = rect.min.y + 28.0;
        while y < rect.max.y - 10.0 {
            p.circle_filled(Pos2::new(x, y), 1.0, dot_col);
            y += step;
        }
        x += step;
    }
    let axis_col = Color32::from_rgba_unmultiplied(
        pal.accent.r(),
        pal.accent.g(),
        pal.accent.b(),
        if pal.is_light { 45 } else { 35 },
    );
    p.line_segment(
        [Pos2::new(lay.cx, rect.min.y + 26.0), Pos2::new(lay.cx, rect.max.y - 10.0)],
        Stroke::new(1.0, axis_col),
    );
    p.line_segment(
        [Pos2::new(rect.min.x + 12.0, lay.cy), Pos2::new(rect.max.x - 12.0, lay.cy)],
        Stroke::new(1.0, axis_col),
    );
}

fn draw_xray_internals(
    p: &egui::Painter,
    lay: &ControllerLayout,
    pal: Palette,
    profile: &ControllerProfile,
    slot: Option<&SlotSnapshot>,
) {
    let scale = lay.scale;
    let trace_col = Color32::from_rgba_unmultiplied(96, 185, 240, 105);
    let (rumble_l, rumble_r) = slot
        .map(|s| (s.game_rumble_motors[0], s.game_rumble_motors[1]))
        .unwrap_or((0, 0));

    for side in [-1.0f32, 1.0] {
        p.line_segment(
            [lay.pt(side * 24.0, -34.0), lay.pt(side * 114.0, -68.0)],
            Stroke::new(1.2 * scale, trace_col),
        );
        p.line_segment(
            [lay.pt(side * 18.0, -20.0), lay.pt(side * 55.0, 26.0)],
            Stroke::new(1.2 * scale, trace_col),
        );
        p.line_segment(
            [lay.pt(side * 55.0, 42.0), lay.pt(side * 136.0, 74.0)],
            Stroke::new(1.3 * scale, trace_col),
        );
    }

    let mcu_rect = Rect::from_center_size(lay.pt(0.0, -38.0), Vec2::new(34.0 * scale, 22.0 * scale));
    p.rect_stroke(
        mcu_rect,
        CornerRadius::same(3),
        Stroke::new(1.0, trace_col),
        StrokeKind::Inside,
    );

    for (side, motor_val) in [(-1.0f32, rumble_l), (1.0f32, rumble_r)] {
        let active = motor_val > 10;
        let motor_col = if active {
            pal.warn
        } else {
            Color32::from_rgba_unmultiplied(120, 196, 245, 130)
        };
        let motor_fill = if active {
            Color32::from_rgba_unmultiplied(245, 158, 11, 70)
        } else {
            Color32::from_rgba_unmultiplied(50, 95, 135, 55)
        };
        let c1 = lay.pt(side * 132.0, 62.0);
        let c2 = lay.pt(side * 144.0, 96.0);
        p.line_segment([c1, c2], Stroke::new(18.0 * scale, motor_fill));
        p.circle_stroke(c1, 9.5 * scale, Stroke::new(1.2, motor_col));
        p.circle_stroke(c2, 11.0 * scale, Stroke::new(1.4, motor_col));
        p.circle_filled(c2, 4.0 * scale, motor_col);
    }

    for (side, eff) in [(-1.0f32, profile.l2_effect), (1.0f32, profile.r2_effect)] {
        let engaged = !matches!(eff, TriggerEffect::Off);
        let gear_col = if engaged {
            pal.accent
        } else {
            Color32::from_rgba_unmultiplied(110, 175, 225, 110)
        };
        let gr = Rect::from_center_size(lay.pt(side * 114.0, -56.0), Vec2::new(36.0 * scale, 9.0 * scale));
        p.rect_stroke(gr, CornerRadius::same(2), Stroke::new(1.1, gear_col), StrokeKind::Inside);
        for tick in -2..=2 {
            let tx = gr.center().x + (tick as f32) * 6.0 * scale;
            p.line_segment(
                [Pos2::new(tx, gr.min.y + 1.5), Pos2::new(tx, gr.max.y - 1.5)],
                Stroke::new(1.0, gear_col),
            );
        }
    }

    for center in [lay.ls_center, lay.rs_center] {
        p.circle_stroke(center, 31.0 * scale, Stroke::new(1.0, trace_col));
        p.line_segment(
            [
                Pos2::new(center.x - 34.0 * scale, center.y),
                Pos2::new(center.x + 34.0 * scale, center.y),
            ],
            Stroke::new(0.8, trace_col),
        );
        p.line_segment(
            [
                Pos2::new(center.x, center.y - 34.0 * scale),
                Pos2::new(center.x, center.y + 34.0 * scale),
            ],
            Stroke::new(0.8, trace_col),
        );
    }
}

pub fn draw_dualsense_hero(
    ui: &mut Ui,
    pal: Palette,
    profile: &ControllerProfile,
    slot: Option<&SlotSnapshot>,
    selected_btn: Option<PhysicalButton>,
    interactive_remapper: bool,
    desired_height: f32,
) -> ControllerViewOutput {
    let mut out = ControllerViewOutput::default();
    let avail_w = ui.available_width().max(240.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, desired_height), Sense::click());
    let p = ui.painter_at(rect);

    let cfg = pal.controller;
    if !interactive_remapper
        && slot.is_none()
        && cfg.standby_mode == StandbyOverviewMode::CleanStatusCard
    {
        draw_standby_status_card(&p, rect, pal, profile);
        return out;
    }

    let lay = ControllerLayout::compute(rect);
    let scale = lay.scale;
    let is_blueprint = cfg.visual_style == ControllerVisualStyle::BlueprintCad;
    let is_xray = cfg.visual_style == ControllerVisualStyle::HardwareXRay;
    let sh = resolve_shell_colors(pal, cfg.visual_style, cfg.colorway);

    p.rect_filled(rect, CornerRadius::same(10), pal.sidebar);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, pal.hairline),
        StrokeKind::Inside,
    );

    if is_blueprint {
        draw_blueprint_grid(&p, rect, pal, &lay);
    }

    let [lr, lg, lb] = active_lightbar_rgb(profile, slot);
    let led_col = Color32::from_rgb(lr, lg, lb);

    let glow_mult = match cfg.lightbar_glow {
        LightbarGlowLevel::Off => 0.0,
        LightbarGlowLevel::Subtle => 1.0,
        LightbarGlowLevel::Vivid => 2.1,
    };
    if glow_mult > 0.0 {
        for (rad, base_a) in [(148.0, 9.0f32), (104.0, 16.0), (64.0, 24.0)] {
            let alpha = (base_a * glow_mult).clamp(0.0, 92.0) as u8;
            p.circle_filled(
                lay.pt(0.0, -26.0),
                rad * scale,
                Color32::from_rgba_unmultiplied(lr, lg, lb, alpha),
            );
        }
    }

    let left_grip_smooth = chaikin_closed(&left_grip_control_pts(), 2);
    let right_grip_smooth = mirror_x_ccw(&left_grip_smooth);
    let upper_bridge_smooth = chaikin_closed(&upper_bridge_control_pts(), 2);

    if !is_blueprint {
        let shadow_col = Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_light { 36 } else { 86 });
        p.add(Shape::convex_polygon(
            lay.map_pts(&left_grip_smooth, -2.0, 8.0),
            shadow_col,
            Stroke::NONE,
        ));
        p.add(Shape::convex_polygon(
            lay.map_pts(&right_grip_smooth, 2.0, 8.0),
            shadow_col,
            Stroke::NONE,
        ));
        p.add(Shape::convex_polygon(
            lay.map_pts(&upper_bridge_smooth, 0.0, 8.0),
            shadow_col,
            Stroke::NONE,
        ));
    }

    p.add(Shape::convex_polygon(
        lay.map_pts(&left_grip_smooth, 0.0, 0.0),
        sh.outer,
        sh.shell_stroke,
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&right_grip_smooth, 0.0, 0.0),
        sh.outer,
        sh.shell_stroke,
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&upper_bridge_smooth, 0.0, 0.0),
        sh.outer,
        sh.shell_stroke,
    ));

    p.line_segment(
        [lay.pt(-126.0, -61.5), lay.pt(-64.0, -61.5)],
        Stroke::new(1.4 * scale, sh.highlight),
    );
    p.line_segment(
        [lay.pt(64.0, -61.5), lay.pt(126.0, -61.5)],
        Stroke::new(1.4 * scale, sh.highlight),
    );
    p.line_segment(
        [lay.pt(-114.0, 20.0), lay.pt(-145.0, 102.0)],
        Stroke::new(1.5 * scale, sh.grip_trim),
    );
    p.line_segment(
        [lay.pt(114.0, 20.0), lay.pt(145.0, 102.0)],
        Stroke::new(1.5 * scale, sh.grip_trim),
    );

    if is_xray {
        draw_xray_internals(&p, &lay, pal, profile, slot);
    }

    let left_stick_lobe = rounded_ellipse_pts(-55.0, 26.0, 41.0, 34.0, 24);
    let right_stick_lobe = rounded_ellipse_pts(55.0, 26.0, 41.0, 34.0, 24);
    let chin_smooth = chaikin_closed(&black_center_chin_pts(), 2);

    p.add(Shape::convex_polygon(
        lay.map_pts(&left_stick_lobe, 0.0, 0.0),
        sh.core,
        if is_blueprint { sh.shell_stroke } else { Stroke::NONE },
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&right_stick_lobe, 0.0, 0.0),
        sh.core,
        if is_blueprint { sh.shell_stroke } else { Stroke::NONE },
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&chin_smooth, 0.0, 0.0),
        sh.core,
        if is_blueprint { sh.shell_stroke } else { Stroke::NONE },
    ));

    p.add(Shape::line(
        vec![
            lay.pt(-94.0, 18.0),
            lay.pt(-88.0, 46.0),
            lay.pt(-64.0, 58.0),
            lay.pt(0.0, 60.0),
            lay.pt(64.0, 58.0),
            lay.pt(88.0, 46.0),
            lay.pt(94.0, 18.0),
        ],
        Stroke::new(1.2 * scale, sh.core_edge),
    ));

    p.line_segment(
        [lay.pt(-146.0, 111.0), lay.pt(-133.0, 108.0)],
        Stroke::new(2.0 * scale, sh.shade),
    );
    p.line_segment(
        [lay.pt(146.0, 111.0), lay.pt(133.0, 108.0)],
        Stroke::new(2.0 * scale, sh.shade),
    );

    let l2_val = slot
        .and_then(|s| s.axes.get(4))
        .map(|a| a.current.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let r2_val = slot
        .and_then(|s| s.axes.get(5))
        .map(|a| a.current.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let (l2_lbl, r2_lbl, l1_lbl, r1_lbl) = shoulder_labels(cfg.prompt_glyphs);

    let is_mapped =
        |btn: PhysicalButton| cfg.show_mapped_badges && profile.has_custom_mapping(btn);

    draw_trigger_cap(
        &p,
        lay.l2_rect,
        l2_val,
        l2_lbl,
        pal,
        selected_btn == Some(PhysicalButton::L2),
        is_mapped(PhysicalButton::L2),
        is_blueprint,
        scale,
    );
    draw_trigger_cap(
        &p,
        lay.r2_rect,
        r2_val,
        r2_lbl,
        pal,
        selected_btn == Some(PhysicalButton::R2),
        is_mapped(PhysicalButton::R2),
        is_blueprint,
        scale,
    );

    let l1_poly = chaikin_closed(&left_bumper_control_pts(), 2);
    let r1_poly = mirror_x_ccw(&l1_poly);
    draw_bumper_poly(
        &p,
        lay.map_pts(&l1_poly, 0.0, 0.0),
        lay.l1_rect.center(),
        l1_lbl,
        is_button_pressed(slot, PhysicalButton::L1),
        selected_btn == Some(PhysicalButton::L1),
        is_mapped(PhysicalButton::L1),
        sh.bumper_idle,
        sh.bumper_stroke,
        pal,
        scale,
    );
    draw_bumper_poly(
        &p,
        lay.map_pts(&r1_poly, 0.0, 0.0),
        lay.r1_rect.center(),
        r1_lbl,
        is_button_pressed(slot, PhysicalButton::R1),
        selected_btn == Some(PhysicalButton::R1),
        is_mapped(PhysicalButton::R1),
        sh.bumper_idle,
        sh.bumper_stroke,
        pal,
        scale,
    );

    let tp_smooth = chaikin_closed(&touchpad_control_pts(), 2);
    for side in [-1.0f32, 1.0] {
        let top_x = side * 62.5;
        let bot_x = side * 55.5;
        if glow_mult > 0.0 {
            let halo_a = (68.0 * glow_mult).clamp(0.0, 150.0) as u8;
            p.line_segment(
                [lay.pt(top_x, -62.0), lay.pt(bot_x, -15.0)],
                Stroke::new(
                    (7.5 + 1.5 * glow_mult) * scale,
                    Color32::from_rgba_unmultiplied(lr, lg, lb, halo_a),
                ),
            );
        }
        p.line_segment(
            [lay.pt(top_x, -62.0), lay.pt(bot_x, -15.0)],
            Stroke::new(3.0 * scale, led_col),
        );
    }

    let tp_sel = selected_btn == Some(PhysicalButton::TouchClick);
    let tp_down = is_button_pressed(slot, PhysicalButton::TouchClick);
    let tp_bound = is_mapped(PhysicalButton::TouchClick);
    let tp_fill = if tp_down {
        pal.accent_soft
    } else if is_blueprint {
        Color32::from_rgba_unmultiplied(pal.sidebar.r(), pal.sidebar.g(), pal.sidebar.b(), 210)
    } else {
        Color32::from_rgb(20, 24, 34)
    };
    p.add(Shape::convex_polygon(
        lay.map_pts(&tp_smooth, 0.0, 0.0),
        tp_fill,
        Stroke::new(
            if tp_sel { 2.0 } else { 1.2 },
            if tp_sel || tp_bound {
                pal.accent
            } else if is_blueprint {
                sh.bumper_stroke
            } else {
                Color32::from_rgb(58, 68, 88)
            },
        ),
    ));

    if let Some(s) = slot {
        for &(_id, nx, ny) in &s.touch_points {
            let fx = lay.tp_rect.min.x + nx.clamp(0.0, 1.0) * lay.tp_rect.width();
            let fy = lay.tp_rect.min.y + ny.clamp(0.0, 1.0) * lay.tp_rect.height();
            p.circle_filled(Pos2::new(fx, fy), 5.0 * scale, pal.pass);
        }
    }

    let pip_count = profile.player_leds.min(5);
    let pip_mask: [bool; 5] = match pip_count {
        1 => [false, false, true, false, false],
        2 => [false, true, false, true, false],
        3 => [true, false, true, false, true],
        4 => [true, true, false, true, true],
        5 => [true, true, true, true, true],
        _ => [false; 5],
    };
    for (i, &lit) in pip_mask.iter().enumerate() {
        let px = -18.0 + (i as f32) * 9.0;
        let col = if lit {
            Color32::from_rgb(245, 248, 255)
        } else {
            Color32::from_rgb(52, 58, 72)
        };
        p.circle_filled(lay.pt(px, -8.5), 1.9 * scale, col);
    }

    for row in 0..3 {
        for col_i in 0..5 {
            let gx = -8.0 + (col_i as f32) * 4.0;
            let gy = 0.0 + (row as f32) * 3.6;
            p.circle_filled(lay.pt(gx, gy), 0.9 * scale, Color32::from_rgb(58, 66, 84));
        }
    }

    draw_small_pill(
        &p,
        lay.share_rect,
        is_button_pressed(slot, PhysicalButton::Share),
        selected_btn == Some(PhysicalButton::Share),
        is_mapped(PhysicalButton::Share),
        pal,
    );
    draw_small_pill(
        &p,
        lay.opt_rect,
        is_button_pressed(slot, PhysicalButton::Options),
        selected_btn == Some(PhysicalButton::Options),
        is_mapped(PhysicalButton::Options),
        pal,
    );

    let ps_down = is_button_pressed(slot, PhysicalButton::Ps);
    let ps_sel = selected_btn == Some(PhysicalButton::Ps);
    let ps_bound = is_mapped(PhysicalButton::Ps);
    p.circle_filled(
        lay.ps_center,
        11.5 * scale,
        if ps_down {
            pal.accent
        } else if is_blueprint {
            sh.bumper_idle
        } else {
            Color32::from_rgb(36, 42, 56)
        },
    );
    p.circle_stroke(
        lay.ps_center,
        11.5 * scale,
        Stroke::new(
            if ps_sel { 2.0 } else { 1.1 },
            if ps_sel || ps_bound {
                pal.accent
            } else {
                sh.bumper_stroke
            },
        ),
    );
    p.text(
        lay.ps_center,
        Align2::CENTER_CENTER,
        if cfg.prompt_glyphs == PromptGlyphStyle::Xbox {
            "G"
        } else {
            "PS"
        },
        FontId::proportional(9.0 * scale),
        Color32::from_rgb(230, 236, 246),
    );

    let mic_down = is_button_pressed(slot, PhysicalButton::MicMute);
    let mic_sel = selected_btn == Some(PhysicalButton::MicMute);
    let mic_bound = is_mapped(PhysicalButton::MicMute);
    p.rect_filled(
        lay.mic_rect,
        CornerRadius::same(3),
        if mic_down {
            pal.warn
        } else {
            Color32::from_rgb(46, 52, 66)
        },
    );
    if mic_sel || mic_bound {
        p.rect_stroke(
            lay.mic_rect,
            CornerRadius::same(3),
            Stroke::new(if mic_sel { 1.8 } else { 1.0 }, pal.accent),
            StrokeKind::Outside,
        );
    }
    let mic_led_rect = Rect::from_center_size(
        lay.pt(0.0, 51.5),
        Vec2::new(10.0 * scale, 2.2 * scale),
    );
    p.rect_filled(
        mic_led_rect,
        CornerRadius::same(1),
        if mic_down {
            Color32::from_rgb(255, 148, 36)
        } else {
            Color32::from_rgb(138, 78, 32)
        },
    );

    let mut click_targets: Vec<(Rect, PhysicalButton)> = vec![
        (lay.l2_rect, PhysicalButton::L2),
        (lay.r2_rect, PhysicalButton::R2),
        (lay.l1_rect, PhysicalButton::L1),
        (lay.r1_rect, PhysicalButton::R1),
        (lay.tp_rect, PhysicalButton::TouchClick),
        (lay.share_rect.expand(5.0), PhysicalButton::Share),
        (lay.opt_rect.expand(5.0), PhysicalButton::Options),
        (
            Rect::from_center_size(lay.ps_center, Vec2::splat(25.0 * scale)),
            PhysicalButton::Ps,
        ),
        (lay.mic_rect.expand(5.0), PhysicalButton::MicMute),
    ];

    if !is_blueprint {
        p.circle_filled(
            lay.dpad_center,
            35.0 * scale,
            Color32::from_rgba_unmultiplied(24, 30, 42, if pal.is_light { 24 } else { 36 }),
        );
        p.circle_filled(lay.dpad_center, 8.5 * scale, Color32::from_rgb(26, 31, 42));
    } else {
        p.circle_stroke(lay.dpad_center, 35.0 * scale, Stroke::new(0.9, sh.grip_trim));
    }

    let dpad_defs = [
        (PhysicalButton::DUp, (0.0f32, -1.0f32)),
        (PhysicalButton::DDown, (0.0f32, 1.0f32)),
        (PhysicalButton::DLeft, (-1.0f32, 0.0f32)),
        (PhysicalButton::DRight, (1.0f32, 0.0f32)),
    ];
    for (btn, (dx, dy)) in dpad_defs {
        let hit_r = draw_dpad_key(
            &p,
            lay.dpad_center,
            dx,
            dy,
            is_button_pressed(slot, btn),
            selected_btn == Some(btn),
            is_mapped(btn),
            is_blueprint,
            sh.bumper_stroke,
            pal,
            scale,
        );
        click_targets.push((hit_r, btn));
    }

    if !is_blueprint {
        p.circle_filled(
            lay.face_center,
            37.0 * scale,
            Color32::from_rgba_unmultiplied(24, 30, 42, if pal.is_light { 24 } else { 36 }),
        );
    } else {
        p.circle_stroke(lay.face_center, 37.0 * scale, Stroke::new(0.9, sh.grip_trim));
    }
    let face_defs = [
        (
            PhysicalButton::Triangle,
            Vec2::new(0.0, -25.0),
            Color32::from_rgb(45, 212, 191),
            Color32::from_rgb(245, 190, 45),
            "Y",
        ),
        (
            PhysicalButton::Circle,
            Vec2::new(25.0, 0.0),
            Color32::from_rgb(248, 113, 113),
            Color32::from_rgb(244, 78, 78),
            "B",
        ),
        (
            PhysicalButton::Cross,
            Vec2::new(0.0, 25.0),
            Color32::from_rgb(96, 165, 250),
            Color32::from_rgb(56, 206, 112),
            "A",
        ),
        (
            PhysicalButton::Square,
            Vec2::new(-25.0, 0.0),
            Color32::from_rgb(232, 121, 249),
            Color32::from_rgb(80, 156, 248),
            "X",
        ),
    ];
    for (btn, off, ps_col, xbox_col, xbox_lbl) in face_defs {
        let bc = lay.face_center + off * scale;
        let rad = 12.5 * scale;
        let down = is_button_pressed(slot, btn);
        let sel = selected_btn == Some(btn);
        let bound = is_mapped(btn);

        let fill = if down {
            pal.accent
        } else if bound {
            Color32::from_rgb(38, 54, 82)
        } else if is_blueprint {
            sh.bumper_idle
        } else {
            Color32::from_rgb(28, 33, 45)
        };
        p.circle_filled(bc, rad, fill);
        p.circle_stroke(
            bc,
            rad,
            Stroke::new(
                if sel { 2.2 } else { 1.1 },
                if sel || bound {
                    pal.accent
                } else {
                    sh.bumper_stroke
                },
            ),
        );

        match cfg.prompt_glyphs {
            PromptGlyphStyle::PlayStation => {
                let glyph_col = if down { Color32::WHITE } else { ps_col };
                draw_ps_symbol(&p, bc, btn, 5.2 * scale, glyph_col);
            }
            PromptGlyphStyle::Xbox => {
                let txt_col = if down { Color32::WHITE } else { xbox_col };
                p.text(
                    bc,
                    Align2::CENTER_CENTER,
                    xbox_lbl,
                    FontId::proportional(11.5 * scale),
                    txt_col,
                );
            }
            PromptGlyphStyle::Dual => {
                let glyph_col = if down { Color32::WHITE } else { ps_col };
                draw_ps_symbol(&p, bc, btn, 4.8 * scale, glyph_col);
                let sub_pos = if off.x == 0.0 {
                    Pos2::new(bc.x + 15.0 * scale, bc.y)
                } else {
                    Pos2::new(bc.x + off.x.signum() * 14.5 * scale, bc.y)
                };
                p.text(
                    sub_pos,
                    Align2::CENTER_CENTER,
                    xbox_lbl,
                    FontId::monospace(8.5 * scale),
                    if pal.is_light && !is_blueprint {
                        pal.text_primary
                    } else {
                        xbox_col
                    },
                );
            }
        }
        if bound && !down {
            p.circle_filled(
                Pos2::new(bc.x + rad * 0.65, bc.y - rad * 0.65),
                2.5 * scale,
                pal.accent,
            );
        }
        click_targets.push((Rect::from_center_size(bc, Vec2::splat(rad * 2.1)), btn));
    }

    let (lx, ly, rx, ry) = match slot {
        Some(s) => (
            s.left_radar.raw_x,
            s.left_radar.raw_y,
            s.right_radar.raw_x,
            s.right_radar.raw_y,
        ),
        None => (0.0, 0.0, 0.0, 0.0),
    };
    draw_analog_stick(
        &p,
        lay.ls_center,
        lx,
        ly,
        if cfg.show_stick_deadzone_rings {
            Some(profile.left_stick.deadzone as f32)
        } else {
            None
        },
        is_button_pressed(slot, PhysicalButton::L3),
        selected_btn == Some(PhysicalButton::L3),
        is_mapped(PhysicalButton::L3),
        is_blueprint,
        sh.bumper_stroke,
        pal,
        scale,
    );
    draw_analog_stick(
        &p,
        lay.rs_center,
        rx,
        ry,
        if cfg.show_stick_deadzone_rings {
            Some(profile.right_stick.deadzone as f32)
        } else {
            None
        },
        is_button_pressed(slot, PhysicalButton::R3),
        selected_btn == Some(PhysicalButton::R3),
        is_mapped(PhysicalButton::R3),
        is_blueprint,
        sh.bumper_stroke,
        pal,
        scale,
    );
    click_targets.push((
        Rect::from_center_size(lay.ls_center, Vec2::splat(48.0 * scale)),
        PhysicalButton::L3,
    ));
    click_targets.push((
        Rect::from_center_size(lay.rs_center, Vec2::splat(48.0 * scale)),
        PhysicalButton::R3,
    ));

    if cfg.show_edge_paddles {
        for (btn, lbl, r) in lay.edge_rects {
            let down = is_button_pressed(slot, btn);
            let sel = selected_btn == Some(btn);
            let bound = is_mapped(btn);
            let fill = if down {
                pal.accent
            } else if bound {
                pal.accent_soft
            } else if is_blueprint {
                sh.bumper_idle
            } else {
                pal.well
            };
            p.rect_filled(r, CornerRadius::same(6), fill);
            p.rect_stroke(
                r,
                CornerRadius::same(6),
                Stroke::new(
                    if sel { 1.8 } else { 1.0 },
                    if sel || bound {
                        pal.accent
                    } else if is_blueprint {
                        sh.bumper_stroke
                    } else {
                        pal.hairline
                    },
                ),
                StrokeKind::Inside,
            );
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                lbl,
                FontId::proportional(10.0 * scale),
                if down { Color32::WHITE } else { pal.text_primary },
            );
            click_targets.push((r, btn));
        }
    }

    let mut hovered_btn: Option<PhysicalButton> = None;
    if let Some(pos) = resp.hover_pos() {
        for (hit_rect, btn) in &click_targets {
            if hit_rect.contains(pos) {
                hovered_btn = Some(*btn);
                p.rect_stroke(
                    hit_rect.expand(2.0),
                    CornerRadius::same(6),
                    Stroke::new(1.6, pal.accent),
                    StrokeKind::Outside,
                );
                if resp.clicked() {
                    out.clicked_button = Some(*btn);
                }
                break;
            }
        }
    }

    let mode_tag = if let Some(s) = slot {
        format!(
            "LIVE HARDWARE  \u{2022}  {}  \u{2022}  {}",
            s.model_name,
            if s.is_bluetooth {
                "Bluetooth 0x31"
            } else {
                "Wired USB"
            }
        )
    } else if interactive_remapper {
        format!(
            "INTERACTIVE MAP  \u{2022}  {}",
            cfg.visual_style.label()
        )
    } else {
        format!(
            "STANDBY PREVIEW  \u{2022}  {}",
            cfg.visual_style.label()
        )
    };
    p.text(
        Pos2::new(rect.min.x + 14.0, rect.min.y + 10.0),
        Align2::LEFT_TOP,
        mode_tag,
        FontId::proportional(11.5),
        pal.text_secondary,
    );

    if cfg.show_hud_badges {
        let right_tag = if let Some(hb) = hovered_btn {
            if profile.get_macro(hb).is_some() {
                format!("{} (Macro)", short_button_name(hb, cfg.prompt_glyphs))
            } else if profile.get_binding(hb).is_some() {
                format!("{} (Mapped)", short_button_name(hb, cfg.prompt_glyphs))
            } else {
                format!("{} (Click to remap)", short_button_name(hb, cfg.prompt_glyphs))
            }
        } else {
            format!(
                "{}: {}  \u{2022}  {}: {}",
                l2_lbl,
                profile.l2_effect.mode_name(),
                r2_lbl,
                profile.r2_effect.mode_name()
            )
        };
        p.text(
            Pos2::new(rect.max.x - 14.0, rect.min.y + 10.0),
            Align2::RIGHT_TOP,
            right_tag,
            FontId::proportional(11.0),
            if hovered_btn.is_some() {
                pal.accent
            } else {
                pal.text_secondary
            },
        );
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn draw_trigger_cap(
    p: &egui::Painter,
    rect: Rect,
    pull: f32,
    label: &str,
    pal: Palette,
    selected: bool,
    bound: bool,
    is_blueprint: bool,
    scale: f32,
) {
    let base_fill = if is_blueprint {
        Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 26)
    } else {
        pal.well
    };
    p.rect_filled(rect, CornerRadius::same((6.0 * scale) as u8), base_fill);
    if pull > 0.02 {
        let fill_rect = Rect::from_min_size(
            rect.min,
            Vec2::new(rect.width() * pull.clamp(0.0, 1.0), rect.height()),
        );
        p.rect_filled(
            fill_rect,
            CornerRadius::same((6.0 * scale) as u8),
            pal.accent,
        );
    }
    p.rect_stroke(
        rect,
        CornerRadius::same((6.0 * scale) as u8),
        Stroke::new(
            if selected { 2.0 } else { 1.1 },
            if selected || bound || is_blueprint {
                pal.accent
            } else {
                pal.hairline
            },
        ),
        StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional((if label.len() > 3 { 8.8 } else { 10.5 }) * scale),
        if pull > 0.45 {
            Color32::WHITE
        } else {
            pal.text_primary
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_bumper_poly(
    p: &egui::Painter,
    poly: Vec<Pos2>,
    label_pos: Pos2,
    label: &str,
    down: bool,
    selected: bool,
    bound: bool,
    idle_fill: Color32,
    idle_stroke: Color32,
    pal: Palette,
    scale: f32,
) {
    let fill = if down {
        pal.accent
    } else if bound {
        Color32::from_rgb(40, 62, 96)
    } else {
        idle_fill
    };
    let stroke_col = if selected || bound {
        pal.accent
    } else {
        idle_stroke
    };
    p.add(Shape::convex_polygon(
        poly,
        fill,
        Stroke::new(if selected { 2.1 } else { 1.2 }, stroke_col),
    ));
    p.text(
        label_pos,
        Align2::CENTER_CENTER,
        label,
        FontId::proportional((if label.len() > 3 { 8.8 } else { 10.5 }) * scale),
        if pal.is_light && !down && !bound && idle_fill.a() < 100 {
            pal.text_primary
        } else {
            Color32::from_rgb(240, 244, 250)
        },
    );
}

fn draw_small_pill(
    p: &egui::Painter,
    rect: Rect,
    down: bool,
    selected: bool,
    bound: bool,
    pal: Palette,
) {
    p.rect_filled(
        rect,
        CornerRadius::same(4),
        if down {
            pal.accent
        } else if bound {
            Color32::from_rgb(46, 68, 102)
        } else {
            Color32::from_rgb(56, 64, 82)
        },
    );
    if selected || bound {
        p.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(if selected { 1.8 } else { 1.0 }, pal.accent),
            StrokeKind::Outside,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_dpad_key(
    p: &egui::Painter,
    center: Pos2,
    dir_x: f32,
    dir_y: f32,
    down: bool,
    selected: bool,
    bound: bool,
    is_blueprint: bool,
    idle_stroke: Color32,
    pal: Palette,
    scale: f32,
) -> Rect {
    let perp_x = -dir_y;
    let perp_y = dir_x;
    let pt = |along: f32, across: f32| {
        Pos2::new(
            center.x + (dir_x * along + perp_x * across) * scale,
            center.y + (dir_y * along + perp_y * across) * scale,
        )
    };
    let poly = vec![
        pt(9.0, 0.0),
        pt(16.0, 8.5),
        pt(31.0, 8.5),
        pt(31.0, -8.5),
        pt(16.0, -8.5),
    ];
    let fill = if down {
        pal.accent
    } else if bound {
        Color32::from_rgb(42, 60, 92)
    } else if is_blueprint {
        Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 28)
    } else {
        Color32::from_rgb(34, 40, 54)
    };
    let stroke_col = if selected || bound {
        pal.accent
    } else {
        idle_stroke
    };
    p.add(Shape::convex_polygon(
        poly,
        fill,
        Stroke::new(if selected { 2.0 } else { 1.1 }, stroke_col),
    ));

    let pip_col = if down {
        Color32::WHITE
    } else {
        Color32::from_rgb(138, 150, 172)
    };
    let chevron = vec![pt(24.5, 0.0), pt(19.5, 3.6), pt(19.5, -3.6)];
    p.add(Shape::convex_polygon(chevron, pip_col, Stroke::NONE));

    let mid = pt(20.5, 0.0);
    let sz = if dir_x.abs() > 0.5 {
        Vec2::new(23.0 * scale, 18.0 * scale)
    } else {
        Vec2::new(18.0 * scale, 23.0 * scale)
    };
    Rect::from_center_size(mid, sz)
}

fn draw_ps_symbol(p: &egui::Painter, c: Pos2, btn: PhysicalButton, r: f32, col: Color32) {
    let st = Stroke::new(1.75, col);
    match btn {
        PhysicalButton::Triangle => {
            let pts = vec![
                Pos2::new(c.x, c.y - r),
                Pos2::new(c.x + r * 0.92, c.y + r * 0.72),
                Pos2::new(c.x - r * 0.92, c.y + r * 0.72),
            ];
            p.add(Shape::closed_line(pts, st));
        }
        PhysicalButton::Circle => {
            p.circle_stroke(c, r * 0.88, st);
        }
        PhysicalButton::Cross => {
            let d = r * 0.78;
            p.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], st);
            p.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], st);
        }
        PhysicalButton::Square => {
            let d = r * 1.5;
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(d)),
                CornerRadius::same(1),
                st,
                StrokeKind::Inside,
            );
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_analog_stick(
    p: &egui::Painter,
    center: Pos2,
    x: f32,
    y: f32,
    deadzone_opt: Option<f32>,
    pressed: bool,
    selected: bool,
    bound: bool,
    is_blueprint: bool,
    idle_stroke: Color32,
    pal: Palette,
    scale: f32,
) {
    let outer_r = 24.5 * scale;
    let cap_r = 16.5 * scale;
    let well_fill = if is_blueprint {
        Color32::from_rgba_unmultiplied(pal.sidebar.r(), pal.sidebar.g(), pal.sidebar.b(), 200)
    } else {
        Color32::from_rgb(14, 17, 24)
    };
    p.circle_filled(center, outer_r, well_fill);
    p.circle_stroke(
        center,
        outer_r,
        Stroke::new(
            if selected { 2.0 } else { 1.2 },
            if selected || bound {
                pal.accent
            } else {
                idle_stroke
            },
        ),
    );

    if let Some(dz) = deadzone_opt {
        let dz_r = (outer_r * dz.clamp(0.03, 0.55)).max(3.5 * scale);
        p.circle_stroke(
            center,
            dz_r,
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 120),
            ),
        );
    }

    let dx = x.clamp(-1.0, 1.0) * (outer_r - cap_r * 0.65);
    let dy = y.clamp(-1.0, 1.0) * (outer_r - cap_r * 0.65);
    let cap_c = Pos2::new(center.x + dx, center.y + dy);

    let cap_fill = if pressed {
        pal.accent
    } else if is_blueprint {
        Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 32)
    } else {
        Color32::from_rgb(42, 49, 64)
    };
    p.circle_filled(cap_c, cap_r, cap_fill);
    p.circle_stroke(
        cap_c,
        cap_r,
        Stroke::new(1.5, if is_blueprint { idle_stroke } else { Color32::from_rgb(96, 108, 132) }),
    );
    p.circle_stroke(
        cap_c,
        cap_r * 0.64,
        Stroke::new(1.0, if is_blueprint { idle_stroke.linear_multiply(0.7) } else { Color32::from_rgb(64, 74, 96) }),
    );
    p.circle_filled(cap_c, 2.0 * scale, Color32::from_rgb(84, 96, 120));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{build_palette, UiThemeConfig};

    fn assert_strictly_convex(name: &str, pts: &[(f32, f32)]) {
        assert!(pts.len() >= 3, "{name} must have at least 3 vertices");
        let mut sign = 0.0f32;
        let n = pts.len();
        for i in 0..n {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % n];
            let (x2, y2) = pts[(i + 2) % n];
            let cross = (x1 - x0) * (y2 - y1) - (y1 - y0) * (x2 - x1);
            if cross.abs() > 1e-3 {
                if sign == 0.0 {
                    sign = cross.signum();
                } else {
                    assert_eq!(
                        cross.signum(),
                        sign,
                        "Polygon '{name}' is concave at vertex {i} (cross={cross})"
                    );
                }
            }
        }
    }

    #[test]
    fn all_dualsense_hull_polygons_are_strictly_convex() {
        assert_strictly_convex("left_grip", &chaikin_closed(&left_grip_control_pts(), 2));
        assert_strictly_convex(
            "right_grip",
            &mirror_x_ccw(&chaikin_closed(&left_grip_control_pts(), 2)),
        );
        assert_strictly_convex("upper_bridge", &chaikin_closed(&upper_bridge_control_pts(), 2));
        assert_strictly_convex("black_chin", &chaikin_closed(&black_center_chin_pts(), 2));
        assert_strictly_convex("touchpad", &chaikin_closed(&touchpad_control_pts(), 2));
        assert_strictly_convex("left_bumper", &chaikin_closed(&left_bumper_control_pts(), 2));
    }

    #[test]
    fn shoulder_bumpers_and_triggers_stay_above_shell_and_inside_stage() {
        for (w, h) in [(420.0_f32, 364.0_f32), (680.0, 364.0), (860.0, 320.0)] {
            let stage = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
            let lay = ControllerLayout::compute(stage);

            assert!(
                lay.l1_rect.center().y < lay.shell_shoulder_top_y,
                "L1 bumper buried behind shell at {w}x{h}: l1_y={} vs shell_y={}",
                lay.l1_rect.center().y,
                lay.shell_shoulder_top_y
            );
            assert!(lay.r1_rect.center().y < lay.shell_shoulder_top_y);
            assert!(lay.l2_rect.max.y <= lay.l1_rect.min.y + 0.5);
            assert!(lay.r2_rect.max.y <= lay.r1_rect.min.y + 0.5);
            assert!(lay.l2_rect.min.y >= stage.min.y + 24.0);

            for (_btn, lbl, er) in lay.edge_rects {
                assert!(
                    stage.contains_rect(er),
                    "Edge pill {lbl} overflowed stage {stage:?} at {w}x{h}: {er:?}"
                );
            }
        }
    }

    #[test]
    fn all_controller_styles_and_standby_card_render_cleanly() {
        let ctx = egui::Context::default();
        let prof = ControllerProfile::default();

        for style in ControllerVisualStyle::ALL {
            for mode in StandbyOverviewMode::ALL {
                for glyphs in PromptGlyphStyle::ALL {
                    let cfg = UiThemeConfig {
                        controller_style: style,
                        standby_mode: mode,
                        prompt_glyphs: glyphs,
                        ..UiThemeConfig::default()
                    };
                    let pal = build_palette(&cfg);
                    let mut raw = egui::RawInput::default();
                    raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 400.0)));
                    let mut out = ctx.run_ui(raw, |ui| {
                        let _ = draw_dualsense_hero(
                            ui,
                            pal,
                            &prof,
                            None,
                            Some(PhysicalButton::R1),
                            false,
                            340.0,
                        );
                    });
                    assert!(!out.shapes.is_empty());
                    out.textures_delta.clear();
                }
            }
        }
    }
}