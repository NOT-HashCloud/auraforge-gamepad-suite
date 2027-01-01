//! Custom `egui::Painter` Monochrome Vector Instruments (`auraforge-app::gauges`):
//! - Dual 360° Polar Stick Circularity Radars with 36-sector polygons & 64-point trails
//! - 10× Center Drift Lens showing resting offset relative to active deadzone radius
//! - 5-second Drift Oscilloscope (`LX`/`RX`) & Polling / 0.33µs Sensor-Clock Jitter Scope
//! - 6-Axis IMU Attitude Horizon & Capacitive Touchpad Surface
//! - Live Stick Transfer Curve plot (`sample_stick_curve_points`) & 10-Zone Trigger Force Graph

use std::f32::consts::TAU;

use auraforge_engine::supervisor::SlotSnapshot;
use auraforge_protocol::math::{sample_stick_curve_points, StickShapingParams};
use auraforge_protocol::triggers::{TriggerEffect, TriggerIntensity};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

use crate::theme::Palette;

// FIX #15: Use egui 0.38.1 CornerRadius::same(2) everywhere instead of f32 rounding.
const CR2: CornerRadius = CornerRadius::same(2);

#[allow(clippy::too_many_arguments)]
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
    let size = 192.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter_at(rect);
    let center = rect.center();
    let radius = (size * 0.5) - 18.0;

    painter.rect_filled(rect, CR2, pal.canvas);
    painter.rect_stroke(rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);

    painter.line_segment(
        [Pos2::new(center.x - radius, center.y), Pos2::new(center.x + radius, center.y)],
        Stroke::new(1.0, pal.hairline),
    );
    painter.line_segment(
        [Pos2::new(center.x, center.y - radius), Pos2::new(center.x, center.y + radius)],
        Stroke::new(1.0, pal.hairline),
    );
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(1.0, pal.text_secondary.linear_multiply(0.55)),
    );
    painter.circle_stroke(
        center,
        radius * deadzone_norm.clamp(0.0, 0.5),
        Stroke::new(1.0, pal.warn.linear_multiply(0.75)),
    );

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
            painter.add(Shape::closed_line(
                pts,
                Stroke::new(1.25, pal.accent.linear_multiply(0.9)),
            ));
        }
    }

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
        painter.add(Shape::line(
            trail,
            Stroke::new(1.0, pal.text_secondary.linear_multiply(0.5)),
        ));
    }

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
        Align2::LEFT_TOP,
        format!("{label} ({id_salt})"),
        FontId::monospace(10.0),
        pal.text_secondary,
    );
}

pub fn draw_center_drift_lens(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot, deadzone_norm: f32) {
    let size = Vec2::new(192.0, 118.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let c = rect.center();
    let zoom = 260.0;

    painter.rect_filled(rect, CR2, pal.canvas);
    painter.rect_stroke(rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(rect.min.x, c.y), Pos2::new(rect.max.x, c.y)],
        Stroke::new(1.0, pal.hairline),
    );
    painter.line_segment(
        [Pos2::new(c.x, rect.min.y), Pos2::new(c.x, rect.max.y)],
        Stroke::new(1.0, pal.hairline),
    );
    painter.circle_stroke(
        c,
        (deadzone_norm * zoom).clamp(6.0, 46.0),
        Stroke::new(1.0, pal.warn.linear_multiply(0.75)),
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
        Align2::LEFT_TOP,
        "10x CENTER LENS (L=Blue R=Grn)",
        FontId::monospace(9.5),
        pal.text_secondary,
    );
}

pub fn draw_drift_oscilloscope(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot) {
    let size = Vec2::new(ui.available_width().max(180.0), 118.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CR2, pal.canvas);
    painter.rect_stroke(rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);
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
                    let y =
                        rect.center().y - sample[ch_idx].clamp(-1.0, 1.0) * (rect.height() * 0.40);
                    Pos2::new(x, y)
                })
                .collect();
            painter.add(Shape::line(pts, Stroke::new(1.25, color)));
        };
        draw_ch(0, pal.accent);
        draw_ch(2, pal.pass);
    }

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        Align2::LEFT_TOP,
        "5s STICK DRIFT OSCILLOSCOPE (LX/RX)",
        FontId::monospace(9.5),
        pal.text_secondary,
    );
}

pub fn draw_polling_jitter_scope(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot) {
    let size = Vec2::new(ui.available_width().max(180.0), 118.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CR2, pal.canvas);
    painter.rect_stroke(rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);

    if slot.host_intervals_ms.len() >= 2 {
        let n = slot.host_intervals_ms.len();
        let max_ms = slot
            .host_intervals_ms
            .iter()
            .copied()
            .fold(10.0f32, f32::max)
            .min(25.0);
        let pts: Vec<Pos2> = slot
            .host_intervals_ms
            .iter()
            .enumerate()
            .map(|(i, &ms)| {
                let t = (i as f32) / ((n - 1) as f32);
                let x = rect.min.x + 4.0 + t * (rect.width() - 8.0);
                let norm = (ms / max_ms).clamp(0.0, 1.0);
                let y = rect.max.y - 6.0 - norm * (rect.height() - 24.0);
                Pos2::new(x, y)
            })
            .collect();
        painter.add(Shape::line(pts, Stroke::new(1.25, pal.accent)));
    }

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        Align2::LEFT_TOP,
        format!(
            "POLL {:.1}Hz | Host {:.2}ms (+/-{:.2}ms) | 0.33us Clk {:.2}ms | Radio {:.2}ms",
            slot.polling.avg_hz,
            slot.polling.mean_host_ms,
            slot.polling.host_jitter_ms,
            slot.polling.sensor_clock_mean_ms,
            slot.polling.radio_transport_jitter_ms,
        ),
        FontId::monospace(9.5),
        pal.text_secondary,
    );
}

pub fn draw_imu_horizon_and_touchpad(ui: &mut Ui, pal: Palette, slot: &SlotSnapshot) {
    ui.horizontal_wrapped(|ui| {
        let (h_rect, _) = ui.allocate_exact_size(Vec2::new(172.0, 96.0), Sense::hover());
        let p = ui.painter_at(h_rect);
        p.rect_filled(h_rect, CR2, pal.canvas);
        p.rect_stroke(h_rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);

        let hc = h_rect.center();
        let roll = slot.roll_deg.to_radians();
        let pitch_px = (slot.pitch_deg / 45.0).clamp(-1.0, 1.0) * 26.0;
        let dx = roll.cos() * 58.0;
        let dy = roll.sin() * 58.0;
        p.line_segment(
            [
                Pos2::new(hc.x - dx, hc.y - dy + pitch_px),
                Pos2::new(hc.x + dx, hc.y + dy + pitch_px),
            ],
            Stroke::new(1.75, pal.accent),
        );
        p.text(
            Pos2::new(h_rect.min.x + 6.0, h_rect.min.y + 4.0),
            Align2::LEFT_TOP,
            format!("IMU R:{:+.0}° P:{:+.0}°", slot.roll_deg, slot.pitch_deg),
            FontId::monospace(9.5),
            pal.text_secondary,
        );

        let (t_alloc, _) = ui.allocate_exact_size(Vec2::new(204.0, 96.0), Sense::hover());
        let tp = ui.painter_at(t_alloc);
        tp.rect_filled(t_alloc, CR2, pal.canvas);
        tp.rect_stroke(t_alloc, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);
        for &(_id, nx, ny) in &slot.touch_points {
            let pt = Pos2::new(
                t_alloc.min.x + nx.clamp(0.0, 1.0) * t_alloc.width(),
                t_alloc.min.y + ny.clamp(0.0, 1.0) * t_alloc.height(),
            );
            tp.circle_filled(pt, 5.0, pal.pass);
        }
        tp.text(
            Pos2::new(t_alloc.min.x + 6.0, t_alloc.min.y + 4.0),
            Align2::LEFT_TOP,
            if slot.gyro_ratchet_engaged {
                "TOUCHPAD (GYRO RATCHET ON)"
            } else {
                "CAPACITIVE TOUCHPAD"
            },
            FontId::monospace(9.5),
            pal.text_secondary,
        );
    });
}

pub fn draw_stick_transfer_curve(
    ui: &mut Ui,
    pal: Palette,
    title: &str,
    params: &StickShapingParams,
) {
    let size = Vec2::new(160.0, 110.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CR2, pal.canvas);
    painter.rect_stroke(rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);

    let pad_l = 10.0;
    let pad_r = 8.0;
    let pad_t = 20.0;
    let pad_b = 8.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.min.x + pad_l, rect.min.y + pad_t),
        Pos2::new(rect.max.x - pad_r, rect.max.y - pad_b),
    );

    // Linear 1:1 diagonal reference
    painter.line_segment(
        [Pos2::new(plot.min.x, plot.max.y), Pos2::new(plot.max.x, plot.min.y)],
        Stroke::new(1.0, pal.hairline),
    );

    let pts: Vec<Pos2> = sample_stick_curve_points(params, 32)
        .into_iter()
        .map(|(ix, oy)| {
            Pos2::new(
                plot.min.x + ix * plot.width(),
                plot.max.y - oy * plot.height(),
            )
        })
        .collect();
    painter.add(Shape::line(pts, Stroke::new(1.75, pal.accent)));

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        Align2::LEFT_TOP,
        format!("{title}: {}", params.curve.as_str()),
        FontId::monospace(9.5),
        pal.text_secondary,
    );
}

pub fn draw_trigger_force_profile(
    ui: &mut Ui,
    pal: Palette,
    label: &str,
    effect: TriggerEffect,
    intensity: TriggerIntensity,
) {
    let size = Vec2::new(ui.available_width().max(180.0), 96.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CR2, pal.canvas);
    painter.rect_stroke(rect, CR2, Stroke::new(1.0, pal.hairline), StrokeKind::Inside);

    let raw = effect.encode(intensity);
    let bar_levels = decode_visual_10_zones(&raw);
    let bar_w = (rect.width() - 24.0) / 10.0;
    let max_h = rect.height() - 30.0;

    for (i, &lvl) in bar_levels.iter().enumerate() {
        let h = (lvl.clamp(0.0, 1.0)) * max_h;
        let x0 = rect.min.x + 12.0 + (i as f32) * bar_w + 1.5;
        let x1 = x0 + (bar_w - 3.0).max(2.0);
        let y1 = rect.max.y - 8.0;
        let y0 = y1 - h.max(2.0);
        let col = if lvl > 0.05 { pal.accent } else { pal.hairline };
        painter.rect_filled(Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)), CornerRadius::ZERO, col);
    }

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 4.0),
        Align2::LEFT_TOP,
        format!("{label} [0x{:02X}] {}", raw[0], effect.mode_name()),
        FontId::monospace(9.5),
        pal.text_secondary,
    );
}

fn decode_visual_10_zones(raw: &[u8; 11]) -> [f32; 10] {
    let mut out = [0.0f32; 10];
    match raw[0] {
        0x05 => {}
        0x01 => {
            let start_z = ((raw[1] as usize) * 10 / 256).min(9);
            let f = (raw[2] as f32) / 255.0;
            for slot in out.iter_mut().skip(start_z) {
                *slot = f;
            }
        }
        0x02 => {
            let s = ((raw[1] as usize) * 10 / 256).min(9);
            let e = ((raw[2] as usize) * 10 / 256).clamp(s, 9);
            let f = (raw[3] as f32) / 255.0;
            for slot in out.iter_mut().take(e + 1).skip(s) {
                *slot = f;
            }
        }
        0x22 | 0x25 => {
            let mask = u16::from_le_bytes([raw[1], raw[2]]);
            let f = (((raw[3] & 0x07) + 1) as f32) / 8.0;
            let mut active = false;
            for (i, slot) in out.iter_mut().enumerate() {
                if (mask & (1u16 << i)) != 0 {
                    active = !active;
                    *slot = f;
                } else if active {
                    *slot = f * 0.75;
                }
            }
        }
        0x21 | 0x26 => {
            let mask = u16::from_le_bytes([raw[1], raw[2]]);
            let packed = u32::from_le_bytes([raw[3], raw[4], raw[5], raw[6]]);
            for (i, slot) in out.iter_mut().enumerate() {
                if (mask & (1u16 << i)) != 0 {
                    let lvl = ((packed >> (3 * i)) & 0x07) + 1;
                    *slot = (lvl as f32) / 8.0;
                }
            }
        }
        _ => {
            for slot in &mut out {
                *slot = 0.5;
            }
        }
    }
    out
}