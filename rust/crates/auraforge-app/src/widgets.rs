//! Commercial Desktop UI Primitives (`auraforge-app::widgets`):
//! - Custom vector brand mark + crisp 16x16 sidebar icons
//! - Win11 / PlayStation pill toggle switch, unified segmented control bar,
//!   status pills, KPI metric tiles, and styled primary/danger action buttons.

use egui::{
    Align2, Button, Color32, CornerRadius, FontId, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    Overview,
    SticksGyro,
    Remapper,
    Triggers,
    Audio,
    Diagnostics,
    Settings,
}

/// Renders the AURAForge geometric brand emblem + wordmark at the top of the sidebar.
pub fn draw_sidebar_brand(ui: &mut Ui, pal: Palette) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(7), pal.well);
        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.5, pal.accent), StrokeKind::Inside);

        let c = rect.center();
        // Stylized geometric gamepad mark
        let body = Rect::from_center_size(Pos2::new(c.x, c.y - 1.5), Vec2::new(16.0, 8.5));
        p.rect_filled(body, CornerRadius::same(4), pal.text_primary);
        p.line_segment(
            [Pos2::new(c.x - 6.0, c.y + 1.0), Pos2::new(c.x - 8.5, c.y + 7.0)],
            Stroke::new(3.2, pal.text_primary),
        );
        p.line_segment(
            [Pos2::new(c.x + 6.0, c.y + 1.0), Pos2::new(c.x + 8.5, c.y + 7.0)],
            Stroke::new(3.2, pal.text_primary),
        );
        let bar = Rect::from_center_size(Pos2::new(c.x, c.y - 2.5), Vec2::new(7.5, 3.0));
        p.rect_filled(bar, CornerRadius::same(1), pal.accent);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                RichText::new("AURAFORGE")
                    .strong()
                    .size(14.5)
                    .color(pal.text_primary),
            );
            ui.label(
                RichText::new("Gamepad Suite v3.0")
                    .size(11.0)
                    .color(pal.text_secondary),
            );
        });
    });
}

/// Sidebar navigation button with custom vector icon and left accent bar when active.
pub fn nav_rail_button(
    ui: &mut Ui,
    pal: Palette,
    icon: NavIcon,
    label: &str,
    selected: bool,
) -> Response {
    let desired = Vec2::new(ui.available_width(), 36.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let p = ui.painter_at(rect);

    let bg = if selected {
        pal.accent_soft
    } else if resp.hovered() {
        pal.well
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, CornerRadius::same(7), bg);

    if selected {
        let bar = Rect::from_min_size(
            Pos2::new(rect.min.x + 1.0, rect.min.y + 8.0),
            Vec2::new(3.0, rect.height() - 16.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), pal.accent);
    }

    let fg = if selected {
        pal.text_primary
    } else if resp.hovered() {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let icon_col = if selected { pal.accent } else { fg };

    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 22.0, rect.center().y),
        Vec2::splat(16.0),
    );
    draw_nav_icon(&p, icon_rect, icon, icon_col);

    p.text(
        Pos2::new(rect.min.x + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        fg,
    );
    resp
}

fn draw_nav_icon(p: &egui::Painter, r: Rect, icon: NavIcon, col: Color32) {
    let c = r.center();
    let st = Stroke::new(1.5, col);
    match icon {
        NavIcon::Overview => {
            p.rect_stroke(
                Rect::from_center_size(Pos2::new(c.x, c.y - 1.0), Vec2::new(13.0, 8.0)),
                CornerRadius::same(3),
                st,
                StrokeKind::Inside,
            );
            p.circle_filled(Pos2::new(c.x - 3.0, c.y - 1.0), 1.3, col);
            p.circle_filled(Pos2::new(c.x + 3.0, c.y - 1.0), 1.3, col);
        }
        NavIcon::SticksGyro => {
            p.circle_stroke(c, 6.2, st);
            p.circle_filled(c, 2.2, col);
            p.line_segment([Pos2::new(c.x, r.min.y), Pos2::new(c.x, r.min.y + 2.5)], st);
            p.line_segment([Pos2::new(c.x, r.max.y - 2.5), Pos2::new(c.x, r.max.y)], st);
        }
        NavIcon::Remapper => {
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(r.min.x + 1.0, r.min.y + 1.0), Vec2::splat(6.0)),
                CornerRadius::same(1),
                st,
                StrokeKind::Inside,
            );
            p.rect_stroke(
                Rect::from_min_size(Pos2::new(c.x + 1.0, c.y + 1.0), Vec2::splat(6.0)),
                CornerRadius::same(1),
                st,
                StrokeKind::Inside,
            );
            p.line_segment([Pos2::new(c.x + 1.0, r.min.y + 4.0), Pos2::new(r.max.x - 2.0, r.min.y + 4.0)], st);
            p.line_segment([Pos2::new(r.min.x + 2.0, c.y + 4.0), Pos2::new(c.x - 1.0, c.y + 4.0)], st);
        }
        NavIcon::Triggers => {
            p.line_segment([Pos2::new(r.min.x + 3.0, r.min.y + 2.0), Pos2::new(r.max.x - 3.0, r.min.y + 2.0)], st);
            p.line_segment([Pos2::new(r.max.x - 3.0, r.min.y + 2.0), Pos2::new(r.max.x - 5.0, r.max.y - 2.0)], st);
            p.line_segment([Pos2::new(r.min.x + 3.0, r.min.y + 2.0), Pos2::new(r.min.x + 3.0, c.y + 2.0)], st);
            p.line_segment([Pos2::new(r.min.x + 3.0, c.y + 2.0), Pos2::new(r.max.x - 5.0, r.max.y - 2.0)], st);
        }
        NavIcon::Audio => {
            for (dx, h) in [(-5.0, 5.0), (-2.0, 11.0), (1.0, 7.5), (4.5, 13.0)] {
                p.line_segment(
                    [Pos2::new(c.x + dx, c.y - h * 0.5), Pos2::new(c.x + dx, c.y + h * 0.5)],
                    Stroke::new(1.8, col),
                );
            }
        }
        NavIcon::Diagnostics => {
            let pts = vec![
                Pos2::new(r.min.x + 1.0, c.y),
                Pos2::new(r.min.x + 4.5, c.y),
                Pos2::new(c.x - 1.0, r.min.y + 2.5),
                Pos2::new(c.x + 2.0, r.max.y - 2.5),
                Pos2::new(r.max.x - 4.0, c.y),
                Pos2::new(r.max.x - 1.0, c.y),
            ];
            p.add(egui::Shape::line(pts, st));
        }
        NavIcon::Settings => {
            p.circle_stroke(c, 5.2, st);
            p.circle_stroke(c, 2.0, st);
        }
    }
}

/// Modern Windows 11 / PlayStation pill toggle switch.
pub fn toggle_switch(ui: &mut Ui, pal: Palette, on: &mut bool) -> Response {
    let desired = Vec2::new(38.0, 20.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let p = ui.painter_at(rect);
    let bg = if *on { pal.accent } else { pal.well };
    let border = if *on { pal.accent } else { pal.hairline };
    p.rect_filled(rect, CornerRadius::same(10), bg);
    p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, border), StrokeKind::Inside);

    let cx = if *on {
        rect.max.x - 10.0
    } else {
        rect.min.x + 10.0
    };
    let thumb_col = if *on { Color32::WHITE } else { pal.text_secondary };
    p.circle_filled(Pos2::new(cx, rect.center().y), 6.5, thumb_col);
    resp
}

pub fn labeled_switch(ui: &mut Ui, pal: Palette, label: &str, on: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        if toggle_switch(ui, pal, on).changed() {
            changed = true;
        }
        ui.add(egui::Label::new(RichText::new(label).color(pal.text_primary)).wrap());
    });
    changed
}

/// FIX #59: Full-column labeled slider with caption stacked above the rail + numeric box so
/// long parameter names never overflow half-width cards at 100%-130% UI scale.
pub fn labeled_slider<Num: egui::emath::Numeric>(
    ui: &mut Ui,
    pal: Palette,
    label: &str,
    value: &mut Num,
    range: std::ops::RangeInclusive<Num>,
) -> bool {
    let max_w = ui.available_width().max(96.0);
    let btn_sz = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .map(|f| f.size)
        .unwrap_or(13.0);
    let scale = (btn_sz / 13.0).clamp(0.85, 1.45);
    let mut changed = false;

    ui.scope(|ui| {
        ui.set_max_width(max_w);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.add(
            egui::Label::new(RichText::new(label).size(12.0).color(pal.text_secondary)).wrap(),
        );
        let drag_reserve = 94.0 * scale;
        ui.spacing_mut().slider_width = (max_w - drag_reserve).max(36.0);
        if ui.add(egui::Slider::new(value, range)).changed() {
            changed = true;
        }
    });
    changed
}

/// Solid cobalt/accent primary CTA button.
pub fn primary_button(ui: &mut Ui, pal: Palette, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(pal.accent)
            .stroke(Stroke::new(1.0, pal.accent))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

/// Subtle outlined destructive / stop action button.
pub fn danger_button(ui: &mut Ui, pal: Palette, text: &str) -> Response {
    let fill = Color32::from_rgba_unmultiplied(pal.fail.r(), pal.fail.g(), pal.fail.b(), 32);
    ui.add(
        Button::new(RichText::new(text).strong().color(pal.fail))
            .fill(fill)
            .stroke(Stroke::new(1.0, pal.fail))
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

/// Sleek status pill with a live colored indicator dot.
pub fn status_pill(ui: &mut Ui, pal: Palette, label: &str, dot_color: Color32) {
    egui::Frame::new()
        .fill(pal.well)
        .stroke(Stroke::new(1.0, pal.hairline))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter_at(r).circle_filled(r.center(), 3.5, dot_color);
                ui.label(RichText::new(label).size(12.0).color(pal.text_primary));
            });
        });
}

/// Clean full-column KPI stat tile clamped to its 1/4 column width (`30px` margin + stroke inset).
pub fn metric_tile(
    ui: &mut Ui,
    pal: Palette,
    eyebrow: &str,
    value: &str,
    sub: &str,
    value_col: Color32,
) {
    let max_outer_w = ui.available_width().max(80.0);
    ui.scope(|ui| {
        ui.set_max_width(max_outer_w);
        egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.hairline))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(14, 11))
            .show(ui, |ui| {
                let inner_w = (max_outer_w - 30.0).max(50.0).min(ui.available_width());
                ui.set_max_width(inner_w);
                ui.set_min_width(inner_w);
                ui.add(
                    egui::Label::new(RichText::new(eyebrow).size(11.0).color(pal.text_secondary))
                        .wrap(),
                );
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(RichText::new(value).strong().size(16.0).color(value_col))
                        .wrap(),
                );
                if !sub.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(11.5).color(pal.text_secondary))
                            .wrap(),
                    );
                }
            });
    });
}

/// FIX #57: Section header always stacks title above a word-wrapped subtitle vertically,
/// even if called inside a horizontal container.
pub fn section_header(ui: &mut Ui, pal: Palette, title: &str, subtitle: &str) {
    ui.vertical(|ui| {
        ui.add(
            egui::Label::new(
                RichText::new(title)
                    .strong()
                    .size(15.0)
                    .color(pal.text_primary),
            )
            .wrap(),
        );
        if !subtitle.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(subtitle)
                        .size(12.0)
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
        }
        ui.add_space(6.0);
    });
}

/// FIX #57: Card header row with right-aligned action buttons. Measures the buttons on the
/// right first and allocates the exact remaining width on the left (or stacks buttons below
/// on narrow windows) so header text never slides under buttons at any width or UI scale.
pub fn section_header_with_actions(
    ui: &mut Ui,
    pal: Palette,
    title: &str,
    subtitle: &str,
    min_inline_width: f32,
    add_actions: impl FnOnce(&mut Ui),
) -> (Rect, Rect) {
    let btn_font_sz = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Button)
        .map(|f| f.size)
        .unwrap_or(13.0);
    let scale = (btn_font_sz / 13.0).clamp(0.85, 1.45);
    let total_w = ui.available_width();

    if total_w >= min_inline_width * scale {
        let mut text_rect = Rect::NOTHING;
        let mut actions_rect = Rect::NOTHING;
        ui.horizontal_top(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                let right_edge = ui.max_rect().max.x;
                add_actions(ui);
                let rem_rect = ui.available_rect_before_wrap();
                let actions_left = (rem_rect.max.x + ui.spacing().item_spacing.x).min(right_edge);
                actions_rect = Rect::from_min_max(
                    Pos2::new(actions_left, rem_rect.min.y),
                    Pos2::new(right_edge, rem_rect.min.y + 32.0 * scale),
                );

                let left_w = rem_rect.width().max(120.0);
                let left_resp = ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 32.0 * scale),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(left_w);
                        section_header(ui, pal, title, subtitle);
                    },
                );
                text_rect = left_resp.response.rect;
            });
        });
        (text_rect, actions_rect)
    } else {
        let text_resp = ui.vertical(|ui| {
            section_header(ui, pal, title, subtitle);
        });
        let act_resp = ui.horizontal_wrapped(|ui| {
            add_actions(ui);
        });
        ui.add_space(6.0);
        (text_resp.response.rect, act_resp.response.rect)
    }
}

/// Unified segmented pill selector replacing rows of loose buttons.
pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    pal: Palette,
    current: &mut T,
    options: &[(&str, T)],
) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(pal.sidebar)
        .stroke(Stroke::new(1.0, pal.hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &(lbl, val) in options {
                    let active = *current == val;
                    let btn = Button::new(
                        RichText::new(lbl)
                            .size(12.5)
                            .color(if active { Color32::WHITE } else { pal.text_secondary }),
                    )
                    .fill(if active { pal.accent } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6));
                    if ui.add(btn).clicked() && !active {
                        *current = val;
                        changed = true;
                    }
                }
            });
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{build_palette, card_frame, show_card, well_frame, UiThemeConfig};

    #[test]
    fn section_header_with_actions_never_overlaps_text_and_buttons() {
        let ctx = egui::Context::default();
        let pal = build_palette(&UiThemeConfig::default());

        for panel_w in [500.0_f32, 820.0_f32, 1240.0_f32] {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(panel_w, 500.0)));
            let mut text_rect = Rect::NOTHING;
            let mut fix_btn_rect = Rect::NOTHING;
            let mut scan_btn_rect = Rect::NOTHING;
            let mut below_rect = Rect::NOTHING;

            let mut full_output = ctx.run_ui(raw, |root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        card_frame(pal).show(ui, |ui| {
                            let (tr, _ar) = section_header_with_actions(
                                ui,
                                pal,
                                "USB Audio Topology Doctor",
                                "Detects 2-channel Stereo collapse & restores PC speakers when DualSense hijacks default audio.",
                                560.0,
                                |ui| {
                                    fix_btn_rect =
                                        primary_button(ui, pal, "1-Click Audio Doctor Fix").rect;
                                    scan_btn_rect = ui.button("Re-Scan Audio").rect;
                                },
                            );
                            text_rect = tr;
                            below_rect = well_frame(pal)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label("No DualSense USB Audio endpoint detected.");
                                })
                                .response
                                .rect;
                        });
                    });
                });
            });
            // Clear headless font-atlas delta so epaint 0.38.1 Drop check is satisfied.
            full_output.textures_delta.clear();

            assert!(
                !text_rect.intersects(fix_btn_rect),
                "Header text {text_rect:?} overlapped primary button {fix_btn_rect:?} at width {panel_w}"
            );
            assert!(
                !text_rect.intersects(scan_btn_rect),
                "Header text {text_rect:?} overlapped secondary button {scan_btn_rect:?} at width {panel_w}"
            );
            assert!(
                (text_rect.min.x - below_rect.min.x).abs() < 2.0,
                "Header text min.x ({}) drifted from card left ({}) at width {panel_w}",
                text_rect.min.x,
                below_rect.min.x
            );
            assert!(
                below_rect.min.y >= text_rect.max.y - 0.5
                    && below_rect.min.y >= fix_btn_rect.max.y - 0.5,
                "Status box below {below_rect:?} overlapped header {text_rect:?} or button {fix_btn_rect:?} at width {panel_w}"
            );
        }
    }

    #[test]
    fn show_card_fills_columns_and_panel_width_flush() {
        let ctx = egui::Context::default();
        let pal = build_palette(&UiThemeConfig::default());

        for win_w in [1060.0_f32, 1920.0_f32] {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(win_w, 800.0)));
            let mut col0_rect = Rect::NOTHING;
            let mut col1_rect = Rect::NOTHING;
            let mut full_rect = Rect::NOTHING;

            let mut out = ctx.run_ui(raw, |root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.columns(2, |cols| {
                        col0_rect = show_card(&mut cols[0], pal, |ui| {
                            ui.label("Short left card");
                        })
                        .response
                        .rect;
                        col1_rect = show_card(&mut cols[1], pal, |ui| {
                            ui.label("Short right card");
                        })
                        .response
                        .rect;
                    });
                    ui.add_space(12.0);
                    full_rect = show_card(ui, pal, |ui| {
                        ui.label("Short full-width card");
                    })
                    .response
                    .rect;
                });
            });
            out.textures_delta.clear();

            assert!(
                (col0_rect.width() - col1_rect.width()).abs() < 2.0,
                "Two-column cards had unequal widths ({} vs {}) at {win_w}",
                col0_rect.width(),
                col1_rect.width()
            );
            assert!(
                (col0_rect.min.x - full_rect.min.x).abs() < 2.0,
                "Left edges did not align ({} vs {}) at {win_w}",
                col0_rect.min.x,
                full_rect.min.x
            );
            assert!(
                (col1_rect.max.x - full_rect.max.x).abs() < 2.0,
                "Right edges did not align ({} vs {}) at {win_w}",
                col1_rect.max.x,
                full_rect.max.x
            );
            assert!(
                full_rect.width() > win_w * 0.90,
                "Full-width card shrank to {} inside {win_w} window",
                full_rect.width()
            );
        }
    }
}	