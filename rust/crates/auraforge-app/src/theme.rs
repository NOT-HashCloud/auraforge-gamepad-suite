//! Commercial Hardware Companion Design System (`auraforge-app::theme`):
//! - Layered dark surfaces (`canvas` -> `sidebar` -> `card` -> `control_well`) with modern
//!   `10px` card rounding, `6px` control rounding, crisp `1px` borders, and native Windows 11
//!   `Segoe UI` + `Cascadia Mono` typography.
//! - Enforces `>= 4.5:1` contrast floor across all 4 surface presets & single-accent choices.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Stroke,
    TextStyle, Theme, Visuals,
};
use serde::{Deserialize, Serialize};

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    for ui_path in [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ] {
        if let Ok(bytes) = fs::read(ui_path) {
            fonts
                .font_data
                .insert("win_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "win_ui".to_owned());
            break;
        }
    }

    for mono_path in [
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
    ] {
        if let Ok(bytes) = fs::read(mono_path) {
            fonts
                .font_data
                .insert("win_mono".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "win_mono".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SurfacePreset {
    #[default]
    ObsidianDark,
    OledPureBlack,
    SlateStudio,
    DaylightHighContrast,
}

impl SurfacePreset {
    pub const ALL: [SurfacePreset; 4] = [
        Self::ObsidianDark,
        Self::OledPureBlack,
        Self::SlateStudio,
        Self::DaylightHighContrast,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ObsidianDark => "Obsidian Carbon",
            Self::OledPureBlack => "OLED Pure Black",
            Self::SlateStudio => "PlayStation Slate",
            Self::DaylightHighContrast => "Daylight Clean",
        }
    }

    pub fn is_light(self) -> bool {
        matches!(self, Self::DaylightHighContrast)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AccentChoice {
    #[default]
    CobaltBlue,
    SignalAmber,
    Emerald,
    Crimson,
    CustomHex,
}

impl AccentChoice {
    pub const ALL: [AccentChoice; 5] = [
        Self::CobaltBlue,
        Self::SignalAmber,
        Self::Emerald,
        Self::Crimson,
        Self::CustomHex,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CobaltBlue => "Cobalt Blue",
            Self::SignalAmber => "Signal Amber",
            Self::Emerald => "Emerald",
            Self::Crimson => "Crimson",
            Self::CustomHex => "Custom Hex",
        }
    }

    pub fn default_rgb(self) -> [u8; 3] {
        match self {
            Self::CobaltBlue => [59, 130, 246],
            Self::SignalAmber => [245, 158, 11],
            Self::Emerald => [16, 185, 129],
            Self::Crimson => [239, 68, 68],
            Self::CustomHex => [59, 130, 246],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiThemeConfig {
    pub surface: SurfacePreset,
    pub accent_choice: AccentChoice,
    pub custom_accent_hex: String,
    pub text_scale: f32,
}

impl Default for UiThemeConfig {
    fn default() -> Self {
        Self {
            surface: SurfacePreset::ObsidianDark,
            accent_choice: AccentChoice::CobaltBlue,
            custom_accent_hex: "#3B82F6".to_string(),
            text_scale: 1.0,
        }
    }
}

impl UiThemeConfig {
    pub fn load(appdata_dir: &Path) -> Self {
        let p = appdata_dir.join("ui_theme.json");
        fs::read_to_string(p)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, appdata_dir: &Path) {
        let _ = fs::create_dir_all(appdata_dir);
        if let Ok(txt) = serde_json::to_string_pretty(self) {
            let _ = fs::write(appdata_dir.join("ui_theme.json"), txt);
        }
    }

    pub fn accent_color32(&self) -> Color32 {
        let rgb = if self.accent_choice == AccentChoice::CustomHex {
            parse_hex_rgb(&self.custom_accent_hex)
                .unwrap_or_else(|| AccentChoice::CobaltBlue.default_rgb())
        } else {
            self.accent_choice.default_rgb()
        };
        let base = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        if self.surface.is_light() {
            darken_for_contrast(base)
        } else {
            lighten_for_contrast(base)
        }
    }
}

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

fn rel_luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let s = (v as f32) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let l1 = rel_luminance(a).max(rel_luminance(b));
    let l2 = rel_luminance(a).min(rel_luminance(b));
    (l1 + 0.05) / (l2 + 0.05)
}

fn lighten_for_contrast(c: Color32) -> Color32 {
    let bg = Color32::from_rgb(22, 25, 34);
    let mut cur = c;
    for _ in 0..12 {
        if contrast_ratio(cur, bg) >= 4.5 {
            break;
        }
        cur = Color32::from_rgb(
            cur.r().saturating_add(18),
            cur.g().saturating_add(18),
            cur.b().saturating_add(18),
        );
    }
    cur
}

fn darken_for_contrast(c: Color32) -> Color32 {
    let bg = Color32::from_rgb(255, 255, 255);
    let mut cur = c;
    for _ in 0..12 {
        if contrast_ratio(cur, bg) >= 4.5 {
            break;
        }
        cur = Color32::from_rgb(
            cur.r().saturating_sub(20),
            cur.g().saturating_sub(20),
            cur.b().saturating_sub(20),
        );
    }
    cur
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_light: bool,
    pub canvas: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub well: Color32,
    pub hover: Color32,
    pub hairline: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub pass: Color32,
    pub warn: Color32,
    pub fail: Color32,
    pub untested: Color32,
}

pub fn build_palette(cfg: &UiThemeConfig) -> Palette {
    let accent = cfg.accent_color32();
    let accent_soft = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 34);
    match cfg.surface {
        SurfacePreset::ObsidianDark => Palette {
            is_light: false,
            canvas: Color32::from_rgb(13, 15, 20),
            sidebar: Color32::from_rgb(17, 20, 27),
            panel: Color32::from_rgb(22, 25, 34),
            well: Color32::from_rgb(29, 34, 46),
            hover: Color32::from_rgb(38, 44, 58),
            hairline: Color32::from_rgb(40, 46, 61),
            text_primary: Color32::from_rgb(242, 245, 250),
            text_secondary: Color32::from_rgb(154, 164, 184),
            accent,
            accent_soft,
            pass: Color32::from_rgb(34, 197, 94),
            warn: Color32::from_rgb(245, 158, 11),
            fail: Color32::from_rgb(239, 68, 68),
            untested: Color32::from_rgb(148, 158, 178),
        },
        SurfacePreset::OledPureBlack => Palette {
            is_light: false,
            canvas: Color32::from_rgb(5, 6, 8),
            sidebar: Color32::from_rgb(10, 11, 15),
            panel: Color32::from_rgb(15, 17, 22),
            well: Color32::from_rgb(24, 27, 35),
            hover: Color32::from_rgb(34, 38, 49),
            hairline: Color32::from_rgb(34, 38, 48),
            text_primary: Color32::from_rgb(246, 248, 252),
            text_secondary: Color32::from_rgb(156, 164, 180),
            accent,
            accent_soft,
            pass: Color32::from_rgb(34, 197, 94),
            warn: Color32::from_rgb(245, 158, 11),
            fail: Color32::from_rgb(239, 68, 68),
            untested: Color32::from_rgb(148, 156, 172),
        },
        SurfacePreset::SlateStudio => Palette {
            is_light: false,
            canvas: Color32::from_rgb(15, 21, 31),
            sidebar: Color32::from_rgb(19, 27, 39),
            panel: Color32::from_rgb(25, 34, 49),
            well: Color32::from_rgb(34, 46, 65),
            hover: Color32::from_rgb(44, 58, 80),
            hairline: Color32::from_rgb(49, 63, 86),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_secondary: Color32::from_rgb(162, 179, 204),
            accent,
            accent_soft,
            pass: Color32::from_rgb(34, 197, 94),
            warn: Color32::from_rgb(245, 158, 11),
            fail: Color32::from_rgb(239, 68, 68),
            untested: Color32::from_rgb(150, 168, 194),
        },
        SurfacePreset::DaylightHighContrast => Palette {
            is_light: true,
            canvas: Color32::from_rgb(241, 244, 249),
            sidebar: Color32::from_rgb(248, 250, 252),
            panel: Color32::from_rgb(255, 255, 255),
            well: Color32::from_rgb(236, 240, 246),
            hover: Color32::from_rgb(225, 231, 240),
            hairline: Color32::from_rgb(209, 217, 228),
            text_primary: Color32::from_rgb(15, 23, 42),
            text_secondary: Color32::from_rgb(71, 85, 105),
            accent,
            accent_soft,
            pass: Color32::from_rgb(21, 128, 61),
            warn: Color32::from_rgb(180, 83, 9),
            fail: Color32::from_rgb(185, 28, 28),
            untested: Color32::from_rgb(82, 92, 110),
        },
    }
}

pub fn apply_unslop_style(ctx: &egui::Context, cfg: &UiThemeConfig) -> Palette {
    let pal = build_palette(cfg);
    ctx.set_theme(if cfg.surface.is_light() {
        Theme::Light
    } else {
        Theme::Dark
    });

    let mut visuals = if cfg.surface.is_light() {
        Visuals::light()
    } else {
        Visuals::dark()
    };

    visuals.panel_fill = pal.panel;
    visuals.window_fill = pal.panel;
    visuals.extreme_bg_color = pal.well;
    visuals.faint_bg_color = pal.sidebar;
    visuals.override_text_color = Some(pal.text_primary);
    visuals.hyperlink_color = pal.accent;
    visuals.selection.bg_fill = pal.accent_soft;
    visuals.selection.stroke = Stroke::new(1.5, pal.accent);

    let r_win = CornerRadius::same(10);
    let r_ctrl = CornerRadius::same(6);
    visuals.window_corner_radius = r_win;
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.corner_radius = r_ctrl;
    visuals.widgets.inactive.corner_radius = r_ctrl;
    visuals.widgets.hovered.corner_radius = r_ctrl;
    visuals.widgets.active.corner_radius = r_ctrl;
    visuals.widgets.open.corner_radius = r_ctrl;

    visuals.widgets.noninteractive.bg_fill = pal.panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.hairline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);

    visuals.widgets.inactive.bg_fill = pal.well;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.hairline);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);

    visuals.widgets.hovered.bg_fill = pal.hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);

    visuals.widgets.active.bg_fill = pal.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    visuals.widgets.open.bg_fill = pal.hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, pal.text_primary);

    let scale = cfg.text_scale.clamp(0.85, 1.35);
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(19.0 * scale));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.5 * scale));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(13.0 * scale));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(11.5 * scale));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.5 * scale));
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.5);
        style.spacing.slider_width = 165.0;
    });

    pal
}

pub fn card_frame(pal: Palette) -> Frame {
    Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0, pal.hairline))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
}

/// FIX #59: Renders a card clamped strictly to `ui.available_width()` (`34px` margin + stroke inset)
/// so cards fill their column/panel flush AND shrink immediately when un-maximized or narrowed.
pub fn show_card<R>(
    ui: &mut egui::Ui,
    pal: Palette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let max_outer_w = ui.available_width().max(114.0);
    ui.scope(|ui| {
        ui.set_max_width(max_outer_w);
        card_frame(pal).show(ui, |ui| {
            let inner_w = (max_outer_w - 34.0).max(80.0).min(ui.available_width());
            ui.set_max_width(inner_w);
            ui.set_min_width(inner_w);
            add_contents(ui)
        })
    })
    .inner
}

pub fn well_frame(pal: Palette) -> Frame {
    Frame::new()
        .fill(pal.well)
        .stroke(Stroke::new(1.0, pal.hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
}

/// FIX #59: Width-clamped recessed well (`26px` margin + stroke inset) so nested wells never push parent cards wider.
pub fn show_well<R>(
    ui: &mut egui::Ui,
    pal: Palette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let max_outer_w = ui.available_width().max(96.0);
    ui.scope(|ui| {
        ui.set_max_width(max_outer_w);
        well_frame(pal).show(ui, |ui| {
            let inner_w = (max_outer_w - 26.0).max(70.0).min(ui.available_width());
            ui.set_max_width(inner_w);
            ui.set_min_width(inner_w);
            add_contents(ui)
        })
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_surface_presets_enforce_unslop_4_5_contrast_floor() {
        for surface in SurfacePreset::ALL {
            let cfg = UiThemeConfig {
                surface,
                accent_choice: AccentChoice::CustomHex,
                custom_accent_hex: if surface.is_light() {
                    "#EEEEEE".to_string()
                } else {
                    "#111115".to_string()
                },
                text_scale: 1.0,
            };
            let pal = build_palette(&cfg);
            assert!(contrast_ratio(pal.text_primary, pal.panel) >= 4.5);
            assert!(contrast_ratio(pal.text_secondary, pal.panel) >= 4.5);
            assert!(contrast_ratio(pal.accent, pal.panel) >= 4.5);
        }
    }
}