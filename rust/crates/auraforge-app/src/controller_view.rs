//! Interactive Vector DualSense Hero Visual (`auraforge-app::controller_view`):
//! - Sculpted PlayStation DualSense two-tone silhouette rendered natively via `egui::Painter`.
//! - Live RGB lightbar bloom, 5 white Player LED pips, orange Mic Mute LED, live L2/R2 trigger
//!   depth bars, animated 2D analog stick domes, crisp geometric △ ○ × □ face buttons,
//!   4-way D-Pad, and DualSense Edge back paddles (`Fn-L`, `Fn-R`, `Paddle-L`, `Paddle-R`).
//! - Click any control directly on the controller graphic to select it for remapping or testing.

use std::f32::consts::TAU;

use auraforge_engine::profiles::{ControllerProfile, LightbarMode, PhysicalButton};
use auraforge_engine::supervisor::SlotSnapshot;
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

use crate::theme::Palette;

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

fn is_button_pressed(slot: Option<&SlotSnapshot>, btn: PhysicalButton) -> bool {
    slot.and_then(|s| s.buttons.iter().find(|b| b.button == btn))
        .map(|b| b.pressed)
        .unwrap_or(false)
}

/// Renders the interactive DualSense controller centerpiece.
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
    let avail_w = ui.available_width().max(420.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, desired_height), Sense::click());
    let p = ui.painter_at(rect);

    // Background stage with subtle ambient lightbar glow
    p.rect_filled(rect, CornerRadius::same(10), pal.sidebar);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, pal.hairline),
        StrokeKind::Inside,
    );

    let [lr, lg, lb] = active_lightbar_rgb(profile, slot);
    let led_col = Color32::from_rgb(lr, lg, lb);

    // Scale controller cleanly to fit any window width
    let scale = ((rect.width() / 560.0).min(rect.height() / 320.0)).clamp(0.68, 1.18);
    let cx = rect.center().x;
    let cy = rect.center().y - 6.0 * scale;
    let pt = |x: f32, y: f32| Pos2::new(cx + x * scale, cy + y * scale);

    // Soft ambient radial bloom behind touchpad
    for (rad, alpha) in [(135.0, 12u8), (95.0, 20u8), (60.0, 30u8)] {
        p.circle_filled(
            pt(0.0, -32.0),
            rad * scale,
            Color32::from_rgba_unmultiplied(lr, lg, lb, alpha),
        );
    }

    // Two-tone DualSense palette (clean pearl-graphite on dark themes, matte slate on light themes)
    let (shell_outer, shell_shade, shell_core, btn_well) = if pal.is_light {
        (
            Color32::from_rgb(236, 240, 247),
            Color32::from_rgb(206, 214, 228),
            Color32::from_rgb(30, 36, 48),
            Color32::from_rgb(218, 225, 236),
        )
    } else {
        (
            Color32::from_rgb(228, 234, 244),
            Color32::from_rgb(176, 186, 204),
            Color32::from_rgb(24, 28, 38),
            Color32::from_rgb(34, 40, 54),
        )
    };

    let l2_val = slot
        .and_then(|s| s.axes.get(4))
        .map(|a| a.current.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let r2_val = slot
        .and_then(|s| s.axes.get(5))
        .map(|a| a.current.clamp(0.0, 1.0))
        .unwrap_or(0.0);

    // 1. L2 / R2 Rear Trigger Housings (top shoulders)
    let l2_rect = Rect::from_center_size(pt(-114.0, -96.0), Vec2::new(52.0 * scale, 22.0 * scale));
    let r2_rect = Rect::from_center_size(pt(114.0, -96.0), Vec2::new(52.0 * scale, 22.0 * scale));
    draw_trigger_cap(&p, l2_rect, l2_val, "L2", pal, selected_btn == Some(PhysicalButton::L2), scale);
    draw_trigger_cap(&p, r2_rect, r2_val, "R2", pal, selected_btn == Some(PhysicalButton::R2), scale);

    // 2. L1 / R1 Shoulder Bumpers
    let l1_rect = Rect::from_center_size(pt(-114.0, -72.0), Vec2::new(68.0 * scale, 18.0 * scale));
    let r1_rect = Rect::from_center_size(pt(114.0, -72.0), Vec2::new(68.0 * scale, 18.0 * scale));
    draw_bumper(
        &p,
        l1_rect,
        "L1",
        is_button_pressed(slot, PhysicalButton::L1),
        selected_btn == Some(PhysicalButton::L1),
        profile.get_binding(PhysicalButton::L1).is_some(),
        pal,
        scale,
    );
    draw_bumper(
        &p,
        r1_rect,
        "R1",
        is_button_pressed(slot, PhysicalButton::R1),
        selected_btn == Some(PhysicalButton::R1),
        profile.get_binding(PhysicalButton::R1).is_some(),
        pal,
        scale,
    );

    // 3. Sculpted DualSense Grips & Body (Layered smooth primitives)
    // Left & Right grip drop shadows
    p.line_segment(
        [pt(-132.0, -24.0), pt(-176.0, 96.0)],
        Stroke::new(62.0 * scale, Color32::from_rgba_unmultiplied(0, 0, 0, 70)),
    );
    p.line_segment(
        [pt(132.0, -24.0), pt(176.0, 96.0)],
        Stroke::new(62.0 * scale, Color32::from_rgba_unmultiplied(0, 0, 0, 70)),
    );

    // Outer satin white/silver shell wings + angled ergonomic handles
    p.line_segment([pt(-132.0, -26.0), pt(-174.0, 92.0)], Stroke::new(56.0 * scale, shell_outer));
    p.line_segment([pt(132.0, -26.0), pt(174.0, 92.0)], Stroke::new(56.0 * scale, shell_outer));
    p.circle_filled(pt(-174.0, 92.0), 28.0 * scale, shell_outer);
    p.circle_filled(pt(174.0, 92.0), 28.0 * scale, shell_outer);
    p.circle_filled(pt(-118.0, -26.0), 54.0 * scale, shell_outer);
    p.circle_filled(pt(118.0, -26.0), 54.0 * scale, shell_outer);

    // Upper body bridge
    let upper_body = Rect::from_center_size(pt(0.0, -26.0), Vec2::new(244.0 * scale, 96.0 * scale));
    p.rect_filled(upper_body, CornerRadius::same((24.0 * scale) as u8), shell_outer);

    // Signature DualSense lower matte-black core chin
    let chin_poly = vec![
        pt(-92.0, -2.0),
        pt(92.0, -2.0),
        pt(112.0, 56.0),
        pt(70.0, 64.0),
        pt(-70.0, 64.0),
        pt(-112.0, 56.0),
    ];
    p.add(Shape::convex_polygon(
        chin_poly,
        shell_core,
        Stroke::new(1.2, shell_shade.linear_multiply(0.5)),
    ));

    // Inner grip accent contours
    p.line_segment(
        [pt(-114.0, 12.0), pt(-152.0, 100.0)],
        Stroke::new(2.0 * scale, shell_shade),
    );
    p.line_segment(
        [pt(114.0, 12.0), pt(152.0, 100.0)],
        Stroke::new(2.0 * scale, shell_shade),
    );

    // 4. Center Capacitive Touchpad + Dual Glowing Lightbar Strips
    let tp_rect = Rect::from_center_size(pt(0.0, -40.0), Vec2::new(118.0 * scale, 56.0 * scale));
    // Left & Right glowing LED strips framing the touchpad
    for side in [-1.0f32, 1.0] {
        let x0 = side * 62.0;
        let x1 = side * 56.0;
        p.line_segment(
            [pt(x0, -64.0), pt(x1, -14.0)],
            Stroke::new(7.5 * scale, Color32::from_rgba_unmultiplied(lr, lg, lb, 75)),
        );
        p.line_segment(
            [pt(x0, -64.0), pt(x1, -14.0)],
            Stroke::new(3.2 * scale, led_col),
        );
    }
    let tp_sel = selected_btn == Some(PhysicalButton::TouchClick);
    let tp_down = is_button_pressed(slot, PhysicalButton::TouchClick);
    p.rect_filled(
        tp_rect,
        CornerRadius::same((8.0 * scale) as u8),
        if tp_down { pal.accent_soft } else { Color32::from_rgb(20, 24, 34) },
    );
    p.rect_stroke(
        tp_rect,
        CornerRadius::same((8.0 * scale) as u8),
        Stroke::new(
            if tp_sel { 2.0 } else { 1.2 },
            if tp_sel { pal.accent } else { Color32::from_rgb(56, 66, 86) },
        ),
        StrokeKind::Inside,
    );

    // Live capacitive finger dots on the touchpad
    if let Some(s) = slot {
        for &(_id, nx, ny) in &s.touch_points {
            let fx = tp_rect.min.x + nx.clamp(0.0, 1.0) * tp_rect.width();
            let fy = tp_rect.min.y + ny.clamp(0.0, 1.0) * tp_rect.height();
            p.circle_filled(Pos2::new(fx, fy), 5.0 * scale, pal.pass);
        }
    }

    // 5 White Player Indicator LED Pips right below the touchpad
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
        let px = -20.0 + (i as f32) * 10.0;
        let col = if lit {
            Color32::from_rgb(245, 248, 255)
        } else {
            Color32::from_rgb(50, 56, 70)
        };
        p.circle_filled(pt(px, -4.0), 2.1 * scale, col);
    }

    // 5. Create (Share) & Options Pill Buttons
    let share_rect = Rect::from_center_size(pt(-76.0, -54.0), Vec2::new(11.0 * scale, 22.0 * scale));
    let opt_rect = Rect::from_center_size(pt(76.0, -54.0), Vec2::new(11.0 * scale, 22.0 * scale));
    draw_small_pill(
        &p,
        share_rect,
        is_button_pressed(slot, PhysicalButton::Share),
        selected_btn == Some(PhysicalButton::Share),
        pal,
    );
    draw_small_pill(
        &p,
        opt_rect,
        is_button_pressed(slot, PhysicalButton::Options),
        selected_btn == Some(PhysicalButton::Options),
        pal,
    );

    // 6. PS Home Button & Mic Mute Button + Orange Mic LED
    let ps_center = pt(0.0, 24.0);
    let ps_down = is_button_pressed(slot, PhysicalButton::Ps);
    let ps_sel = selected_btn == Some(PhysicalButton::Ps);
    p.circle_filled(
        ps_center,
        12.0 * scale,
        if ps_down { pal.accent } else { Color32::from_rgb(38, 44, 58) },
    );
    p.circle_stroke(
        ps_center,
        12.0 * scale,
        Stroke::new(if ps_sel { 2.0 } else { 1.0 }, if ps_sel { pal.accent } else { Color32::from_rgb(84, 94, 114) }),
    );
    p.text(
        ps_center,
        Align2::CENTER_CENTER,
        "PS",
        FontId::proportional(9.5 * scale),
        Color32::from_rgb(225, 232, 244),
    );

    let mic_rect = Rect::from_center_size(pt(0.0, 46.0), Vec2::new(22.0 * scale, 7.5 * scale));
    let mic_down = is_button_pressed(slot, PhysicalButton::MicMute);
    let mic_sel = selected_btn == Some(PhysicalButton::MicMute);
    p.rect_filled(
        mic_rect,
        CornerRadius::same(3),
        if mic_down { pal.warn } else { Color32::from_rgb(48, 54, 68) },
    );
    if mic_sel {
        p.rect_stroke(mic_rect, CornerRadius::same(3), Stroke::new(1.8, pal.accent), StrokeKind::Outside);
    }

    // 7. 4-Way D-Pad (Left wing)
    let dpad_c = pt(-118.0, -24.0);
    let dpad_arms = [
        (PhysicalButton::DUp, Vec2::new(0.0, -22.0), Vec2::new(18.0, 20.0)),
        (PhysicalButton::DDown, Vec2::new(0.0, 22.0), Vec2::new(18.0, 20.0)),
        (PhysicalButton::DLeft, Vec2::new(-22.0, 0.0), Vec2::new(20.0, 18.0)),
        (PhysicalButton::DRight, Vec2::new(22.0, 0.0), Vec2::new(20.0, 18.0)),
    ];
    p.circle_filled(dpad_c, 12.0 * scale, Color32::from_rgb(26, 31, 42));
    let mut click_targets: Vec<(Rect, PhysicalButton)> = vec![
        (l2_rect, PhysicalButton::L2),
        (r2_rect, PhysicalButton::R2),
        (l1_rect, PhysicalButton::L1),
        (r1_rect, PhysicalButton::R1),
        (tp_rect, PhysicalButton::TouchClick),
        (share_rect.expand(5.0), PhysicalButton::Share),
        (opt_rect.expand(5.0), PhysicalButton::Options),
        (Rect::from_center_size(ps_center, Vec2::splat(26.0 * scale)), PhysicalButton::Ps),
        (mic_rect.expand(5.0), PhysicalButton::MicMute),
    ];

    for (btn, off, sz) in dpad_arms {
        let r = Rect::from_center_size(dpad_c + off * scale, sz * scale);
        let down = is_button_pressed(slot, btn);
        let sel = selected_btn == Some(btn);
        let bound = profile.get_binding(btn).is_some();
        let fill = if down {
            pal.accent
        } else if bound {
            Color32::from_rgb(44, 62, 92)
        } else {
            Color32::from_rgb(36, 42, 56)
        };
        p.rect_filled(r, CornerRadius::same((4.0 * scale) as u8), fill);
        p.rect_stroke(
            r,
            CornerRadius::same((4.0 * scale) as u8),
            Stroke::new(if sel { 2.0 } else { 1.0 }, if sel { pal.accent } else { Color32::from_rgb(72, 82, 102) }),
            StrokeKind::Inside,
        );
        click_targets.push((r, btn));
    }

    // 8. Geometric PlayStation Face Buttons (△ ○ × □ on Right wing)
    let face_c = pt(118.0, -24.0);
    let face_defs = [
        (PhysicalButton::Triangle, Vec2::new(0.0, -26.0), Color32::from_rgb(45, 212, 191)),
        (PhysicalButton::Circle, Vec2::new(26.0, 0.0), Color32::from_rgb(248, 113, 113)),
        (PhysicalButton::Cross, Vec2::new(0.0, 26.0), Color32::from_rgb(96, 165, 250)),
        (PhysicalButton::Square, Vec2::new(-26.0, 0.0), Color32::from_rgb(232, 121, 249)),
    ];
    for (btn, off, sym_col) in face_defs {
        let bc = face_c + off * scale;
        let rad = 13.0 * scale;
        let down = is_button_pressed(slot, btn);
        let sel = selected_btn == Some(btn);
        let bound = profile.get_binding(btn).is_some();

        p.circle_filled(
            bc,
            rad,
            if down {
                pal.accent
            } else if bound {
                Color32::from_rgb(40, 56, 84)
            } else {
                Color32::from_rgb(30, 35, 48)
            },
        );
        p.circle_stroke(
            bc,
            rad,
            Stroke::new(
                if sel { 2.2 } else { 1.1 },
                if sel { pal.accent } else { Color32::from_rgb(78, 88, 110) },
            ),
        );

        let glyph_col = if down { Color32::WHITE } else { sym_col };
        draw_ps_symbol(&p, bc, btn, 5.5 * scale, glyph_col);
        click_targets.push((Rect::from_center_size(bc, Vec2::splat(rad * 2.1)), btn));
    }

    // 9. Dual Analog Sticks (Live 2D displacement + L3/R3 click highlight)
    let (lx, ly, rx, ry) = match slot {
        Some(s) => (
            s.left_radar.raw_x,
            s.left_radar.raw_y,
            s.right_radar.raw_x,
            s.right_radar.raw_y,
        ),
        None => (0.0, 0.0, 0.0, 0.0),
    };
    let ls_c = pt(-58.0, 26.0);
    let rs_c = pt(58.0, 26.0);
    draw_analog_stick(
        &p,
        ls_c,
        lx,
        ly,
        is_button_pressed(slot, PhysicalButton::L3),
        selected_btn == Some(PhysicalButton::L3),
        btn_well,
        pal,
        scale,
    );
    draw_analog_stick(
        &p,
        rs_c,
        rx,
        ry,
        is_button_pressed(slot, PhysicalButton::R3),
        selected_btn == Some(PhysicalButton::R3),
        btn_well,
        pal,
        scale,
    );
    click_targets.push((Rect::from_center_size(ls_c, Vec2::splat(48.0 * scale)), PhysicalButton::L3));
    click_targets.push((Rect::from_center_size(rs_c, Vec2::splat(48.0 * scale)), PhysicalButton::R3));

    // 10. DualSense Edge Back Paddles & Fn Buttons (bottom deck pills)
    let edge_defs = [
        (PhysicalButton::EdgeFnLeft, "Fn-L", pt(-84.0, 96.0)),
        (PhysicalButton::EdgePaddleLeft, "Paddle-L", pt(-32.0, 108.0)),
        (PhysicalButton::EdgePaddleRight, "Paddle-R", pt(32.0, 108.0)),
        (PhysicalButton::EdgeFnRight, "Fn-R", pt(84.0, 96.0)),
    ];
    for (btn, lbl, center_p) in edge_defs {
        let r = Rect::from_center_size(center_p, Vec2::new(54.0 * scale, 22.0 * scale));
        let down = is_button_pressed(slot, btn);
        let sel = selected_btn == Some(btn);
        let bound = profile.get_binding(btn).is_some();
        let fill = if down {
            pal.accent
        } else if bound {
            pal.accent_soft
        } else {
            pal.well
        };
        p.rect_filled(r, CornerRadius::same(6), fill);
        p.rect_stroke(
            r,
            CornerRadius::same(6),
            Stroke::new(if sel { 1.8 } else { 1.0 }, if sel || bound { pal.accent } else { pal.hairline }),
            StrokeKind::Inside,
        );
        p.text(
            center_p,
            Align2::CENTER_CENTER,
            lbl,
            FontId::proportional(10.5 * scale),
            if down { Color32::WHITE } else { pal.text_primary },
        );
        click_targets.push((r, btn));
    }

    // Caption badge at top-left & bottom
    let mode_tag = if let Some(s) = slot {
        format!(
            "LIVE HARDWARE  •  {}  •  {}",
            s.model_name,
            if s.is_bluetooth { "Bluetooth 0x31" } else { "Wired USB" }
        )
    } else if interactive_remapper {
        "INTERACTIVE MAP  •  Click any button, trigger, stick, or Edge paddle to remap".to_string()
    } else {
        "STANDBY PREVIEW  •  Connect DualSense, Edge, or DualShock 4 via USB or Bluetooth".to_string()
    };
    p.text(
        Pos2::new(rect.min.x + 14.0, rect.min.y + 12.0),
        Align2::LEFT_TOP,
        mode_tag,
        FontId::proportional(11.5),
        pal.text_secondary,
    );

    // Handle hover & click hit-testing across all 23 controls
    if let Some(pos) = resp.hover_pos() {
        for (hit_rect, btn) in &click_targets {
            if hit_rect.contains(pos) {
                p.rect_stroke(
                    hit_rect.expand(2.0),
                    CornerRadius::same(6),
                    Stroke::new(1.5, pal.accent),
                    StrokeKind::Outside,
                );
                if resp.clicked() {
                    out.clicked_button = Some(*btn);
                }
                break;
            }
        }
    }

    out
}

fn draw_trigger_cap(
    p: &egui::Painter,
    rect: Rect,
    pull: f32,
    label: &str,
    pal: Palette,
    selected: bool,
    scale: f32,
) {
    p.rect_filled(rect, CornerRadius::same((6.0 * scale) as u8), pal.well);
    if pull > 0.02 {
        let fill_rect = Rect::from_min_size(
            rect.min,
            Vec2::new(rect.width() * pull.clamp(0.0, 1.0), rect.height()),
        );
        p.rect_filled(fill_rect, CornerRadius::same((6.0 * scale) as u8), pal.accent);
    }
    p.rect_stroke(
        rect,
        CornerRadius::same((6.0 * scale) as u8),
        Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { pal.accent } else { pal.hairline }),
        StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.5 * scale),
        if pull > 0.45 { Color32::WHITE } else { pal.text_primary },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_bumper(
    p: &egui::Painter,
    rect: Rect,
    label: &str,
    down: bool,
    selected: bool,
    bound: bool,
    pal: Palette,
    scale: f32,
) {
    let fill = if down {
        pal.accent
    } else if bound {
        pal.accent_soft
    } else {
        Color32::from_rgb(36, 42, 56)
    };
    p.rect_filled(rect, CornerRadius::same((7.0 * scale) as u8), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same((7.0 * scale) as u8),
        Stroke::new(if selected { 2.0 } else { 1.0 }, if selected || bound { pal.accent } else { Color32::from_rgb(76, 86, 106) }),
        StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.5 * scale),
        Color32::from_rgb(236, 241, 248),
    );
}

fn draw_small_pill(p: &egui::Painter, rect: Rect, down: bool, selected: bool, pal: Palette) {
    p.rect_filled(
        rect,
        CornerRadius::same(4),
        if down { pal.accent } else { Color32::from_rgb(56, 64, 82) },
    );
    if selected {
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.8, pal.accent), StrokeKind::Outside);
    }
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
    pressed: bool,
    selected: bool,
    _well_col: Color32,
    pal: Palette,
    scale: f32,
) {
    let outer_r = 25.0 * scale;
    let cap_r = 16.5 * scale;
    p.circle_filled(center, outer_r, Color32::from_rgb(16, 19, 27));
    p.circle_stroke(
        center,
        outer_r,
        Stroke::new(if selected { 2.0 } else { 1.2 }, if selected { pal.accent } else { Color32::from_rgb(66, 76, 98) }),
    );

    let dx = x.clamp(-1.0, 1.0) * (outer_r - cap_r * 0.65);
    let dy = y.clamp(-1.0, 1.0) * (outer_r - cap_r * 0.65);
    let cap_c = Pos2::new(center.x + dx, center.y + dy);

    p.circle_filled(
        cap_c,
        cap_r,
        if pressed { pal.accent } else { Color32::from_rgb(44, 51, 66) },
    );
    p.circle_stroke(cap_c, cap_r, Stroke::new(1.5, Color32::from_rgb(92, 104, 128)));
    p.circle_stroke(cap_c, cap_r * 0.62, Stroke::new(1.0, Color32::from_rgb(64, 74, 94)));
    let _ = TAU;
}