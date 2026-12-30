//! Custom `egui::Painter` Monochrome Vector Instruments (`auraforge-app::gauges`):
//! - 360° Polar Stick Circularity Radars with 36-sector polygons & motion trails
//! - 10× Center Drift Lens showing resting offset relative to deadzone radius
//! - 5-second Drift Oscilloscope (`LX/LY/RX/RY`) & Host/Sensor-Clock Jitter Sparkline
//! - 6-Axis IMU Attitude Horizon & Capacitive Touchpad Pad

use std::f32::consts::TAU;

use auraforge_engine::supervisor::SlotSnapshot;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::theme::Palette;

pub fn draw_stick_polar_radar(
    ui: &mut Ui,
    pal: Palette,
    id_salt: &str,
    label: &str,
    raw_x: f32,
    raw_y: f32,
    shaped_x: f32,
    shaped_y: f32,
    bins_36: &[f32],
    trace_points: &[[f32; 2]],
    deadzone_norm: f32,
) {
    let size = 196.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter_at(rect);
    let center = rect.center();
    let radius = (size * 0.5) - 16.0;

    painter.rect_filled(rect, 2.0, pal.canvas);
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, pal.hairline), egui::StrokeKind::Inside);

    // Crosshairs & unit ring
    painter.line_segment(
        [Pos2::new(center.x - radius, center.y), Pos2::new(center.x + radius, center.y)],
        Stroke::new(1.0, pal.hairline),
    );
    painter.line_segment(
        [Pos2::new(center.x, center.y - radius), Pos2::new(center.x, center.y + radius)],
        Stroke::new(1.0, pal.hairline),
    );
    painter.circle_stroke(center, radius, Stroke::new(1.0, pal.text_secondary.linear_multiply(0.55)));
    painter.circle_stroke(
        center,
        radius * deadzone_norm.clamp(0.0, 0.5),
        Stroke::new(1.0, pal.warn.linear_multiply(0.75)),
    );

    // 36-sector circularity polygon
    if bins_36.len() == 36 {
        let mut pts = Vec::with_capacity(36);
        for (i, &mag) in bins_36.iter().enumerate() {
            if mag > 0.01 {
                let angle = ((i as f32) * 10.0 + 5.0) * (TAU / 360.0);
                let r = radius * mag.min(1.22);
                pts.push(Pos2::new(center.x + angle.cos() * r, center.y + angle.sin() * r));
            }
        }
        if pts.len() >= 3 {
            painter.add(egui::Shape::closed_line(
                pts,
                Stroke::new(1.25, pal.accent.linear_multiply(0.85)),
            ));
        }
    }

    // Motion trail
    if trace_points.len() >= 2 {
        let trail: Vec<Pos2> = trace_points
            .iter()
            .map(|p| {
                Pos2::new(
                    center.x + p[0].clamp(-1.15, 1.15) * radius,
                    center.y + p[1].clamp(-1.15, 1.15) * radius,
                )
            })
            .collect();
        painter.add(egui::Shape::line(
            trail,
            Stroke::new(1.0, pal.text_secondary.linear_multiply(0.5)),
        ));
    }

    // Shaped & raw stick dots
    let shaped_pos = Pos2::new(
        center.x + shaped_x.clamp(-1.15, 1.15) * radius,
        center.y + shaped_y.clamp(-1.15, 1.15) * radius,
    );
    let raw_pos = Pos2::new(
        center.x + raw_x.clamp(-1.15, 1.15) * radius,
        center.y + raw_y.clamp(-1.15, 1.15) * radius,
    );
    painter.circle_stroke(shaped_pos, 5.5, Stroke::new(1.5, pal.pass));
    painter.circle_filled(raw_pos, 3.5, pal.accent);

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        egui::Align2::LEFT_TOP,
        format!("{label} ({id_salt})"),
        egui::FontId::monospace(10.5),
        pal.text_secondary,
    );
}

pub fn draw_center_drift_lens(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot, deadzone_norm: f32) {
    let size = Vec2::new(196.0, 120.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let c = rect.center();
    let zoom = 260.0;

    painter.rect_filled(rect, 2.0, pal.canvas);
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, pal.hairline), egui::StrokeKind::Inside);
    painter.circle_stroke(
        c,
        (deadzone_norm * zoom).clamp(6.0, 48.0),
        Stroke::new(1.0, pal.warn.linear_multiply(0.7)),
    );

    let lx = slot.axes.first().map(|a| a.current).unwrap_or(0.0);
    let ly = slot.axes.get(1).map(|a| a.current).unwrap_or(0.0);
    let rx = slot.axes.get(2).map(|a| a.current).unwrap_or(0.0);
    let ry = slot.axes.get(3).map(|a| a.current).unwrap_or(0.0);

    let p_l = Pos2::new(
        (c.x + lx * zoom).clamp(rect.min.x + 4.0, rect.max.x - 4.0),
        (c.y + ly * zoom).clamp(rect.min.y + 4.0, rect.max.y - 4.0),
    );
    let p_r = Pos2::new(
        (c.x + rx * zoom).clamp(rect.min.x + 4.0, rect.max.x - 4.0),
        (c.y + ry * zoom).clamp(rect.min.y + 4.0, rect.max.y - 4.0),
    );
    painter.circle_filled(p_l, 3.5, pal.accent);
    painter.circle_filled(p_r, 3.5, pal.pass);
    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        egui::Align2::LEFT_TOP,
        "10x CENTER LENS (L/R)",
        egui::FontId::monospace(10.0),
        pal.text_secondary,
    );
}

pub fn draw_drift_oscilloscope(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot) {
    let size = Vec2::new(ui.available_width().max(260.0), 120.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 2.0, pal.canvas);
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, pal.hairline), egui::StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(rect.min.x, rect.center().y), Pos2::new(rect.max.x, rect.center().y)],
        Stroke::new(1.0, pal.hairline),
    );

    if slot.drift_oscilloscope_5s.len() >= 2 {
        let n = slot.drift_oscilloscope_5s.len();
        let draw_ch = |ch_idx: usize, color: Color32| {
            let pts: Vec<Pos2> = slot
                .drift_oscilloscope_5s
                .iter()
                .enumerate()
                .map(|(i, sample)| {
                    let t = (i as f32) / ((n - 1) as f32);
                    let x = rect.min.x + 4.0 + t * (rect.width() - 8.0);
                    let y = rect.center().y - sample[ch_idx].clamp(-1.0, 1.0) * (rect.height() * 0.42);
                    Pos2::new(x, y)
                })
                .collect();
            painter.add(egui::Shape::line(pts, Stroke::new(1.25, color)));
        };
        draw_ch(0, pal.accent);
        draw_ch(2, pal.pass);
    }

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        egui::Align2::LEFT_TOP,
        format!(
            "5s DRIFT & JITTER | {:.1} Hz | host {:.2}ms | clock {:.2}ms",
            slot.polling.avg_hz, slot.polling.host_jitter_ms, slot.polling.sensor_clock_mean_ms
        ),
        egui::FontId::monospace(10.0),
        pal.text_secondary,
    );
}

pub fn draw_imu_horizon_and_touchpad(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot) {
    ui.horizontal(|ui| {
        let h_rect_size = Vec2::new(150.0, 96.0);
        let (h_rect, _) = ui.allocate_exact_size(h_rect_size, Sense::hover());
        let p = ui.painter_at(h_rect);
        p.rect_filled(h_rect, 2.0, pal.canvas);
        p.rect_stroke(h_rect, 2.0, Stroke::new(1.0, pal.hairline), egui::StrokeKind::Inside);

        let hc = h_rect.center();
        let roll = slot.roll_deg.to_radians();
        let pitch_px = (slot.pitch_deg / 45.0).clamp(-1.0, 1.0) * 28.0;
        let dx = roll.cos() * 54.0;
        let dy = roll.sin() * 54.0;
        p.line_segment(
            [Pos2::new(hc.x - dx, hc.y - dy + pitch_px), Pos2::new(hc.x + dx, hc.y + dy + pitch_px)],
            Stroke::new(1.75, pal.accent),
        );
        p.text(
            Pos2::new(h_rect.min.x + 5.0, h_rect.min.y + 3.0),
            egui::Align2::LEFT_TOP,
            format!("IMU R:{:+.0}° P:{:+.0}°", slot.roll_deg, slot.pitch_deg),
            egui::FontId::monospace(9.5),
            pal.text_secondary,
        );

        let t_rect = Rect::from_min_size(
            Pos2::new(ui.cursor().min.x, ui.cursor().min.y),
            Vec2::new(190.0, 96.0),
        );
        let (t_alloc, _) = ui.allocate_exact_size(t_rect.size(), Sense::hover());
        let tp = ui.painter_at(t_alloc);
        tp.rect_filled(t_alloc, 2.0, pal.canvas);
        tp.rect_stroke(t_alloc, 2.0, Stroke::new(1.0, pal.hairline), egui::StrokeKind::Inside);
        for &(_id, nx, ny) in &slot.touch_points {
            let pt = Pos2::new(
                t_alloc.min.x + nx.clamp(0.0, 1.0) * t_alloc.width(),
                t_alloc.min.y + ny.clamp(0.0, 1.0) * t_alloc.height(),
            );
            tp.circle_filled(pt, 5.0, pal.pass);
        }
        tp.text(
            Pos2::new(t_alloc.min.x + 5.0, t_alloc.min.y + 3.0),
            egui::Align2::LEFT_TOP,
            if slot.gyro_ratchet_engaged {
                "TOUCHPAD (RATCHET ON)"
            } else {
                "TOUCHPAD"
            },
            egui::FontId::monospace(9.5),
            pal.text_secondary,
        );
    });
}