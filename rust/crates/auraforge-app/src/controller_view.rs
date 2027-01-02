//! Interactive Vector DualSense Hero Visual (`auraforge-app::controller_view`, FIX #64):
//! - Sculpted PlayStation DualSense two-tone silhouette built from Chaikin-smoothed convex curves.
//! - L1/R1 curved shoulder bumpers and L2/R2 analog trigger caps sit cleanly above the top shoulder
//!   edge (never buried behind the shell), with mathematical unit tests enforcing clearance.
//! - Tapered capacitive touchpad with dual glowing RGB lightbar strips, 5 white Player LED pips,
//!   speaker grille micro-dots, orange Mic Mute LED, sculpted 4-way PlayStation D-Pad, crisp
//!   Triangle/Circle/Cross/Square face buttons, live 2D analog sticks, DualSense Edge back paddles,
//!   live hover inspection, and standby trigger-preset badges.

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

fn short_button_name(btn: PhysicalButton) -> &'static str {
    match btn {
        PhysicalButton::Cross => "Cross / A",
        PhysicalButton::Circle => "Circle / B",
        PhysicalButton::Square => "Square / X",
        PhysicalButton::Triangle => "Triangle / Y",
        PhysicalButton::L1 => "L1 Bumper",
        PhysicalButton::R1 => "R1 Bumper",
        PhysicalButton::L2 => "L2 Trigger",
        PhysicalButton::R2 => "R2 Trigger",
        PhysicalButton::L3 => "L3 Stick Click",
        PhysicalButton::R3 => "R3 Stick Click",
        PhysicalButton::DUp => "D-Pad Up",
        PhysicalButton::DDown => "D-Pad Down",
        PhysicalButton::DLeft => "D-Pad Left",
        PhysicalButton::DRight => "D-Pad Right",
        PhysicalButton::Share => "Create / Share",
        PhysicalButton::Options => "Options",
        PhysicalButton::Ps => "PS Button",
        PhysicalButton::TouchClick => "Touchpad Click",
        PhysicalButton::MicMute => "Mic Mute",
        PhysicalButton::EdgeFnLeft => "Edge Fn-L",
        PhysicalButton::EdgeFnRight => "Edge Fn-R",
        PhysicalButton::EdgePaddleLeft => "Edge Paddle-L",
        PhysicalButton::EdgePaddleRight => "Edge Paddle-R",
    }
}

/// Chaikin corner-cutting subdivision preserves strict convexity while turning coarse
/// control polygons into smooth organic DualSense shell and bumper contours.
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

struct ControllerLayout {
    scale: f32,
    cx: f32,
    cy: f32,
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
        let bottom_pad = 24.0;
        let usable_h = (rect.height() - top_pad - bottom_pad).max(160.0);
        let usable_w = (rect.width() - 28.0).max(200.0);
        // Model local extents: X in [-176, +176] (352u), Y in [-114, +126] (240u).
        let scale = ((usable_w / 376.0).min(usable_h / 248.0)).clamp(0.58, 1.24);
        let cx = rect.center().x;
        let cy = rect.min.y + top_pad + usable_h * 0.475;
        let pt = |x: f32, y: f32| Pos2::new(cx + x * scale, cy + y * scale);

        let shell_shoulder_top_y = cy - 64.0 * scale;

        // L2 / R2 rear trigger gauges cleanly above L1 / R1
        let l2_rect = Rect::from_center_size(pt(-114.0, -102.0), Vec2::new(56.0 * scale, 22.0 * scale));
        let r2_rect = Rect::from_center_size(pt(114.0, -102.0), Vec2::new(56.0 * scale, 22.0 * scale));

        // L1 / R1 curved bumpers sitting cleanly above the top shoulder edge (y = -85..-65)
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

/// Strictly convex control polygon for the sculpted left DualSense wing & tapered handle.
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

/// Strictly convex control polygon for the DualSense upper bridge between both wings.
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

/// Strictly convex control polygon for the matte-black lower center chin wrapping the PS/Mic deck.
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

/// Strictly convex control polygon for the tapered DualSense capacitive touchpad.
fn touchpad_control_pts() -> Vec<(f32, f32)> {
    vec![
        (-62.0, -64.0),
        (62.0, -64.0),
        (55.0, -14.0),
        (-55.0, -14.0),
    ]
}

/// Strictly convex control polygon for the curved L1 shoulder bumper sitting above the top edge.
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
    let avail_w = ui.available_width().max(240.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, desired_height), Sense::click());
    let p = ui.painter_at(rect);
    let lay = ControllerLayout::compute(rect);
    let scale = lay.scale;

    // Stage background + hairline border
    p.rect_filled(rect, CornerRadius::same(10), pal.sidebar);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, pal.hairline),
        StrokeKind::Inside,
    );

    let [lr, lg, lb] = active_lightbar_rgb(profile, slot);
    let led_col = Color32::from_rgb(lr, lg, lb);

    // Subtle ambient studio glow behind the controller
    for (rad, alpha) in [(148.0, 10u8), (104.0, 18u8), (64.0, 26u8)] {
        p.circle_filled(
            lay.pt(0.0, -26.0),
            rad * scale,
            Color32::from_rgba_unmultiplied(lr, lg, lb, alpha),
        );
    }

    // Two-tone DualSense material palette
    let (shell_outer, shell_highlight, shell_shade, shell_core, core_edge, inner_grip_trim) =
        if pal.is_light {
            (
                Color32::from_rgb(240, 244, 250),
                Color32::from_rgb(252, 254, 255),
                Color32::from_rgb(194, 204, 220),
                Color32::from_rgb(28, 33, 44),
                Color32::from_rgb(56, 65, 82),
                Color32::from_rgb(208, 216, 230),
            )
        } else {
            (
                Color32::from_rgb(230, 236, 245),
                Color32::from_rgb(246, 249, 254),
                Color32::from_rgb(168, 178, 198),
                Color32::from_rgb(22, 26, 35),
                Color32::from_rgb(52, 60, 76),
                Color32::from_rgb(184, 194, 212),
            )
        };

    let left_grip_smooth = chaikin_closed(&left_grip_control_pts(), 2);
    let right_grip_smooth = mirror_x_ccw(&left_grip_smooth);
    let upper_bridge_smooth = chaikin_closed(&upper_bridge_control_pts(), 2);

    // 1. Soft studio drop shadow beneath the sculpted controller
    let shadow_col = Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_light { 38 } else { 88 });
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

    // 2. Sculpted DualSense Outer Pearl-White Shell (3 seamless overlapping convex hulls)
    p.add(Shape::convex_polygon(
        lay.map_pts(&left_grip_smooth, 0.0, 0.0),
        shell_outer,
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&right_grip_smooth, 0.0, 0.0),
        shell_outer,
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&upper_bridge_smooth, 0.0, 0.0),
        shell_outer,
        Stroke::NONE,
    ));

    // Subtle upper rim highlight + outer grip contour lines
    p.line_segment(
        [lay.pt(-126.0, -61.5), lay.pt(-64.0, -61.5)],
        Stroke::new(1.4 * scale, shell_highlight),
    );
    p.line_segment(
        [lay.pt(64.0, -61.5), lay.pt(126.0, -61.5)],
        Stroke::new(1.4 * scale, shell_highlight),
    );
    p.line_segment(
        [lay.pt(-114.0, 20.0), lay.pt(-145.0, 102.0)],
        Stroke::new(1.6 * scale, inner_grip_trim),
    );
    p.line_segment(
        [lay.pt(114.0, 20.0), lay.pt(145.0, 102.0)],
        Stroke::new(1.6 * scale, inner_grip_trim),
    );

    // 3. Signature DualSense Curved Matte-Black Center Core (wraps around LS, RS, PS & Mic)
    let left_stick_lobe = rounded_ellipse_pts(-55.0, 26.0, 41.0, 34.0, 24);
    let right_stick_lobe = rounded_ellipse_pts(55.0, 26.0, 41.0, 34.0, 24);
    let chin_smooth = chaikin_closed(&black_center_chin_pts(), 2);

    p.add(Shape::convex_polygon(
        lay.map_pts(&left_stick_lobe, 0.0, 0.0),
        shell_core,
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&right_stick_lobe, 0.0, 0.0),
        shell_core,
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        lay.map_pts(&chin_smooth, 0.0, 0.0),
        shell_core,
        Stroke::NONE,
    ));

    // Clean V-contour accent seam between white shell wings and matte-black center collar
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
        Stroke::new(1.2 * scale, core_edge),
    ));

    // Lower grip subtle edge shading
    p.line_segment(
        [lay.pt(-146.0, 111.0), lay.pt(-133.0, 108.0)],
        Stroke::new(2.2 * scale, shell_shade),
    );
    p.line_segment(
        [lay.pt(146.0, 111.0), lay.pt(133.0, 108.0)],
        Stroke::new(2.2 * scale, shell_shade),
    );

    // 4. L2 / R2 Rear Trigger Housings & L1 / R1 Curved Shoulder Bumpers
    // Drawn AFTER the shell so L1/R1 always sit cleanly IN FRONT OF the top shoulder contour!
    let l2_val = slot
        .and_then(|s| s.axes.get(4))
        .map(|a| a.current.clamp(0.0, 1.0))
        .unwrap_or(0.0);
    let r2_val = slot
        .and_then(|s| s.axes.get(5))
        .map(|a| a.current.clamp(0.0, 1.0))
        .unwrap_or(0.0);

    draw_trigger_cap(
        &p,
        lay.l2_rect,
        l2_val,
        "L2",
        pal,
        selected_btn == Some(PhysicalButton::L2),
        profile.get_binding(PhysicalButton::L2).is_some(),
        scale,
    );
    draw_trigger_cap(
        &p,
        lay.r2_rect,
        r2_val,
        "R2",
        pal,
        selected_btn == Some(PhysicalButton::R2),
        profile.get_binding(PhysicalButton::R2).is_some(),
        scale,
    );

    let l1_poly = chaikin_closed(&left_bumper_control_pts(), 2);
    let r1_poly = mirror_x_ccw(&l1_poly);
    draw_bumper_poly(
        &p,
        lay.map_pts(&l1_poly, 0.0, 0.0),
        lay.l1_rect.center(),
        "L1",
        is_button_pressed(slot, PhysicalButton::L1),
        selected_btn == Some(PhysicalButton::L1),
        profile.get_binding(PhysicalButton::L1).is_some(),
        pal,
        scale,
    );
    draw_bumper_poly(
        &p,
        lay.map_pts(&r1_poly, 0.0, 0.0),
        lay.r1_rect.center(),
        "R1",
        is_button_pressed(slot, PhysicalButton::R1),
        selected_btn == Some(PhysicalButton::R1),
        profile.get_binding(PhysicalButton::R1).is_some(),
        pal,
        scale,
    );

    // 5. Tapered DualSense Capacitive Touchpad + Angled Glowing RGB Lightbar Strips
    let tp_smooth = chaikin_closed(&touchpad_control_pts(), 2);
    for side in [-1.0f32, 1.0] {
        let top_x = side * 62.5;
        let bot_x = side * 55.5;
        p.line_segment(
            [lay.pt(top_x, -62.0), lay.pt(bot_x, -15.0)],
            Stroke::new(8.0 * scale, Color32::from_rgba_unmultiplied(lr, lg, lb, 72)),
        );
        p.line_segment(
            [lay.pt(top_x, -62.0), lay.pt(bot_x, -15.0)],
            Stroke::new(3.0 * scale, led_col),
        );
    }

    let tp_sel = selected_btn == Some(PhysicalButton::TouchClick);
    let tp_down = is_button_pressed(slot, PhysicalButton::TouchClick);
    let tp_bound = profile.get_binding(PhysicalButton::TouchClick).is_some();
    p.add(Shape::convex_polygon(
        lay.map_pts(&tp_smooth, 0.0, 0.0),
        if tp_down {
            pal.accent_soft
        } else {
            Color32::from_rgb(20, 24, 34)
        },
        Stroke::new(
            if tp_sel { 2.0 } else { 1.2 },
            if tp_sel || tp_bound {
                pal.accent
            } else {
                Color32::from_rgb(58, 68, 88)
            },
        ),
    ));

    // Live capacitive finger dots on the touchpad
    if let Some(s) = slot {
        for &(_id, nx, ny) in &s.touch_points {
            let fx = lay.tp_rect.min.x + nx.clamp(0.0, 1.0) * lay.tp_rect.width();
            let fy = lay.tp_rect.min.y + ny.clamp(0.0, 1.0) * lay.tp_rect.height();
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
        let px = -18.0 + (i as f32) * 9.0;
        let col = if lit {
            Color32::from_rgb(245, 248, 255)
        } else {
            Color32::from_rgb(52, 58, 72)
        };
        p.circle_filled(lay.pt(px, -8.5), 1.9 * scale, col);
    }

    // Subtle built-in speaker pinhole grille between Player LEDs and PS button
    for row in 0..3 {
        for col_i in 0..5 {
            let gx = -8.0 + (col_i as f32) * 4.0;
            let gy = 0.0 + (row as f32) * 3.6;
            p.circle_filled(lay.pt(gx, gy), 0.9 * scale, Color32::from_rgb(58, 66, 84));
        }
    }

    // 6. Create (Share) & Options Pill Buttons
    draw_small_pill(
        &p,
        lay.share_rect,
        is_button_pressed(slot, PhysicalButton::Share),
        selected_btn == Some(PhysicalButton::Share),
        profile.get_binding(PhysicalButton::Share).is_some(),
        pal,
    );
    draw_small_pill(
        &p,
        lay.opt_rect,
        is_button_pressed(slot, PhysicalButton::Options),
        selected_btn == Some(PhysicalButton::Options),
        profile.get_binding(PhysicalButton::Options).is_some(),
        pal,
    );

    // 7. PS Home Button & Mic Mute Bar + Orange Mic LED
    let ps_down = is_button_pressed(slot, PhysicalButton::Ps);
    let ps_sel = selected_btn == Some(PhysicalButton::Ps);
    let ps_bound = profile.get_binding(PhysicalButton::Ps).is_some();
    p.circle_filled(
        lay.ps_center,
        11.5 * scale,
        if ps_down {
            pal.accent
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
                Color32::from_rgb(84, 94, 114)
            },
        ),
    );
    p.text(
        lay.ps_center,
        Align2::CENTER_CENTER,
        "PS",
        FontId::proportional(9.0 * scale),
        Color32::from_rgb(230, 236, 246),
    );

    let mic_down = is_button_pressed(slot, PhysicalButton::MicMute);
    let mic_sel = selected_btn == Some(PhysicalButton::MicMute);
    let mic_bound = profile.get_binding(PhysicalButton::MicMute).is_some();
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
    // Subtle orange Mic LED slit under the Mic Mute button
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

    // 8. Sculpted PlayStation 4-Way D-Pad (tapered directional keys pointing inward)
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

    // Subtle recessed circular well under the D-Pad
    p.circle_filled(
        lay.dpad_center,
        35.0 * scale,
        Color32::from_rgba_unmultiplied(24, 30, 42, if pal.is_light { 26 } else { 36 }),
    );
    p.circle_filled(lay.dpad_center, 8.5 * scale, Color32::from_rgb(26, 31, 42));

    let dpad_defs = [
        (PhysicalButton::DUp, (0.0f32, -1.0f32)),
        (PhysicalButton::DDown, (0.0f32, 1.0f32)),
        (PhysicalButton::DLeft, (-1.0f32, 0.0f32)),
        (PhysicalButton::DRight, (1.0f32, 0.0f32)),
    ];
    for (btn, (dx, dy)) in dpad_defs {
        let down = is_button_pressed(slot, btn);
        let sel = selected_btn == Some(btn);
        let bound = profile.get_binding(btn).is_some();
        let hit_r = draw_dpad_key(
            &p,
            lay.dpad_center,
            dx,
            dy,
            down,
            sel,
            bound,
            pal,
            scale,
        );
        click_targets.push((hit_r, btn));
    }

    // 9. Geometric PlayStation Face Buttons (Triangle, Circle, Cross, Square)
    p.circle_filled(
        lay.face_center,
        37.0 * scale,
        Color32::from_rgba_unmultiplied(24, 30, 42, if pal.is_light { 26 } else { 36 }),
    );
    let face_defs = [
        (
            PhysicalButton::Triangle,
            Vec2::new(0.0, -25.0),
            Color32::from_rgb(45, 212, 191),
        ),
        (
            PhysicalButton::Circle,
            Vec2::new(25.0, 0.0),
            Color32::from_rgb(248, 113, 113),
        ),
        (
            PhysicalButton::Cross,
            Vec2::new(0.0, 25.0),
            Color32::from_rgb(96, 165, 250),
        ),
        (
            PhysicalButton::Square,
            Vec2::new(-25.0, 0.0),
            Color32::from_rgb(232, 121, 249),
        ),
    ];
    for (btn, off, sym_col) in face_defs {
        let bc = lay.face_center + off * scale;
        let rad = 12.5 * scale;
        let down = is_button_pressed(slot, btn);
        let sel = selected_btn == Some(btn);
        let bound = profile.get_binding(btn).is_some();

        p.circle_filled(
            bc,
            rad,
            if down {
                pal.accent
            } else if bound {
                Color32::from_rgb(38, 54, 82)
            } else {
                Color32::from_rgb(28, 33, 45)
            },
        );
        p.circle_stroke(
            bc,
            rad,
            Stroke::new(
                if sel { 2.2 } else { 1.1 },
                if sel || bound {
                    pal.accent
                } else {
                    Color32::from_rgb(76, 86, 108)
                },
            ),
        );

        let glyph_col = if down { Color32::WHITE } else { sym_col };
        draw_ps_symbol(&p, bc, btn, 5.2 * scale, glyph_col);
        if bound && !down {
            p.circle_filled(
                Pos2::new(bc.x + rad * 0.65, bc.y - rad * 0.65),
                2.5 * scale,
                pal.accent,
            );
        }
        click_targets.push((Rect::from_center_size(bc, Vec2::splat(rad * 2.1)), btn));
    }

    // 10. Dual Analog Sticks (Live 2D displacement + L3/R3 click highlight)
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
        is_button_pressed(slot, PhysicalButton::L3),
        selected_btn == Some(PhysicalButton::L3),
        profile.get_binding(PhysicalButton::L3).is_some(),
        pal,
        scale,
    );
    draw_analog_stick(
        &p,
        lay.rs_center,
        rx,
        ry,
        is_button_pressed(slot, PhysicalButton::R3),
        selected_btn == Some(PhysicalButton::R3),
        profile.get_binding(PhysicalButton::R3).is_some(),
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

    // 11. DualSense Edge Back Paddles & Fn Buttons (bottom center arch, zero grip collision)
    for (btn, lbl, r) in lay.edge_rects {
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
            Stroke::new(
                if sel { 1.8 } else { 1.0 },
                if sel || bound { pal.accent } else { pal.hairline },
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

    // 12. Hover & Click Hit-Testing across all 23 controls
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

    // Top-left stage status caption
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
        "INTERACTIVE MAP  \u{2022}  Click any control to remap".to_string()
    } else {
        "STANDBY PREVIEW  \u{2022}  Connect DualSense, Edge, or DS4".to_string()
    };
    p.text(
        Pos2::new(rect.min.x + 14.0, rect.min.y + 10.0),
        Align2::LEFT_TOP,
        mode_tag,
        FontId::proportional(11.5),
        pal.text_secondary,
    );

    // Top-right live hover readout or active L2/R2 adaptive trigger preset summary
    let right_tag = if let Some(hb) = hovered_btn {
        if profile.get_binding(hb).is_some() {
            format!("{} (Mapped)", short_button_name(hb))
        } else {
            format!("{} (Click to remap)", short_button_name(hb))
        }
    } else {
        format!(
            "L2: {}  \u{2022}  R2: {}",
            profile.l2_effect.mode_name(),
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
    scale: f32,
) {
    p.rect_filled(rect, CornerRadius::same((6.0 * scale) as u8), pal.well);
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
            if selected || bound {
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
        FontId::proportional(10.5 * scale),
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
    pal: Palette,
    scale: f32,
) {
    let fill = if down {
        pal.accent
    } else if bound {
        Color32::from_rgb(40, 62, 96)
    } else {
        Color32::from_rgb(36, 43, 58)
    };
    let stroke_col = if selected || bound {
        pal.accent
    } else {
        Color32::from_rgb(92, 104, 128)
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
        FontId::proportional(10.5 * scale),
        Color32::from_rgb(240, 244, 250),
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
    pal: Palette,
    scale: f32,
) -> Rect {
    // Sculpted PlayStation D-Pad directional key (convex 5-point pentagon pointing toward center)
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
    } else {
        Color32::from_rgb(34, 40, 54)
    };
    let stroke_col = if selected || bound {
        pal.accent
    } else {
        Color32::from_rgb(76, 86, 108)
    };
    p.add(Shape::convex_polygon(
        poly,
        fill,
        Stroke::new(if selected { 2.0 } else { 1.1 }, stroke_col),
    ));

    // Tiny etched directional chevron inside each D-Pad cap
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
    pressed: bool,
    selected: bool,
    bound: bool,
    pal: Palette,
    scale: f32,
) {
    let outer_r = 24.5 * scale;
    let cap_r = 16.5 * scale;
    p.circle_filled(center, outer_r, Color32::from_rgb(14, 17, 24));
    p.circle_stroke(
        center,
        outer_r,
        Stroke::new(
            if selected { 2.0 } else { 1.2 },
            if selected || bound {
                pal.accent
            } else {
                Color32::from_rgb(66, 76, 98)
            },
        ),
    );

    let dx = x.clamp(-1.0, 1.0) * (outer_r - cap_r * 0.65);
    let dy = y.clamp(-1.0, 1.0) * (outer_r - cap_r * 0.65);
    let cap_c = Pos2::new(center.x + dx, center.y + dy);

    p.circle_filled(
        cap_c,
        cap_r,
        if pressed {
            pal.accent
        } else {
            Color32::from_rgb(42, 49, 64)
        },
    );
    p.circle_stroke(cap_c, cap_r, Stroke::new(1.6, Color32::from_rgb(96, 108, 132)));
    p.circle_stroke(
        cap_c,
        cap_r * 0.64,
        Stroke::new(1.1, Color32::from_rgb(64, 74, 96)),
    );
    p.circle_filled(cap_c, 2.0 * scale, Color32::from_rgb(84, 96, 120));
}

#[cfg(test)]
mod tests {
    use super::*;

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

            // L1 & R1 sit visibly above the top shoulder edge of the white shell
            assert!(
                lay.l1_rect.center().y < lay.shell_shoulder_top_y,
                "L1 bumper buried behind shell at {w}x{h}: l1_y={} vs shell_y={}",
                lay.l1_rect.center().y,
                lay.shell_shoulder_top_y
            );
            assert!(
                lay.r1_rect.center().y < lay.shell_shoulder_top_y,
                "R1 bumper buried behind shell at {w}x{h}"
            );

            // L2 & R2 sit cleanly above L1 & R1 with zero overlap and below the top header text
            assert!(lay.l2_rect.max.y <= lay.l1_rect.min.y + 0.5);
            assert!(lay.r2_rect.max.y <= lay.r1_rect.min.y + 0.5);
            assert!(
                lay.l2_rect.min.y >= stage.min.y + 24.0,
                "L2 collided with top caption at {w}x{h}"
            );

            // All Edge paddles stay inside stage bounds
            for (_btn, lbl, er) in lay.edge_rects {
                assert!(
                    stage.contains_rect(er),
                    "Edge pill {lbl} overflowed stage {stage:?} at {w}x{h}: {er:?}"
                );
            }
        }
    }
}