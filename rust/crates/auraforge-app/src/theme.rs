//! Unslop Monochrome Tool Theme Engine (`auraforge-app::theme`):
//! - Loads native Windows 11 Segoe UI + Cascadia Mono / Consolas fonts on top of `egui`'s
//!   `default_fonts` fallback so every glyph renders razor-sharp on 100%-200% DPI displays.
//! - Enforces `.unslop-anything/chart.md` invariants: flat hairline dividers, zero nested cards,
//!   tabular monospace telemetry, honest `Untested` neutral states, and `>= 4.5:1` contrast.
//! - Lets users pick 1 of 4 Surface Presets + 1 Functional Accent Color (persisted in `%APPDATA%\AURAForge\ui_theme.json`).

use std::fs;
use std::path::Path;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Stroke,
    TextStyle, Theme, Visuals,
};
use serde::{Deserialize, Serialize};

/// Installs native Windows 11 UI & Monospace fonts with `egui`'s embedded `default_fonts` as fallback.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // FIX #17: Prefer native Windows Segoe UI for crisp proportional labels & Cascadia/Consolas for numbers.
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
            Self::ObsidianDark => "Obsidian Dark",
            Self::OledPureBlack => "OLED Pure Black",
            Self::SlateStudio => "Slate Studio",
            Self::DaylightHighContrast => "Daylight High-Contrast",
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
            Self::CobaltBlue => [37, 99, 235],
            Self::SignalAmber => [217, 119, 6],
            Self::Emerald => [5, 150, 105],
            Self::Crimson => [220, 38, 38],
            Self::CustomHex => [37, 99, 235],
        }
    }
}

// FIX #11: Derive PartialEq (without Eq) for f32 text_scale, and use egui 0.38 all_styles_mut API.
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
            custom_accent_hex: "#2563EB".to_string(),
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
    let bg = Color32::from_rgb(18, 18, 20);
    let mut cur = c;
    for _ in 0..12 {
        if contrast_ratio(cur, bg) >= 4.5 {
            break;
        }
        cur = Color32::from_rgb(
            cur.r().saturating_add(20),
            cur.g().saturating_add(20),
            cur.b().saturating_add(20),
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
            cur.r().saturating_sub(22),
            cur.g().saturating_sub(22),
            cur.b().saturating_sub(22),
        );
    }
    cur
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub canvas: Color32,
    pub panel: Color32,
    pub hairline: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent: Color32,
    pub pass: Color32,
    pub warn: Color32,
    pub fail: Color32,
    pub untested: Color32,
}

pub fn build_palette(cfg: &UiThemeConfig) -> Palette {
    let accent = cfg.accent_color32();
    match cfg.surface {
        SurfacePreset::ObsidianDark => Palette {
            canvas: Color32::from_rgb(10, 10, 11),
            panel: Color32::from_rgb(18, 18, 20),
            hairline: Color32::from_rgb(36, 36, 41),
            text_primary: Color32::from_rgb(244, 244, 246),
            text_secondary: Color32::from_rgb(161, 161, 170),
            accent,
            pass: Color32::from_rgb(22, 163, 74),
            warn: Color32::from_rgb(217, 119, 6),
            fail: Color32::from_rgb(220, 38, 38),
            untested: Color32::from_rgb(144, 144, 154),
        },
        SurfacePreset::OledPureBlack => Palette {
            canvas: Color32::from_rgb(0, 0, 0),
            panel: Color32::from_rgb(11, 11, 13),
            hairline: Color32::from_rgb(34, 34, 38),
            text_primary: Color32::from_rgb(248, 248, 250),
            text_secondary: Color32::from_rgb(163, 163, 172),
            accent,
            pass: Color32::from_rgb(34, 197, 94),
            warn: Color32::from_rgb(245, 158, 11),
            fail: Color32::from_rgb(239, 68, 68),
            untested: Color32::from_rgb(144, 144, 154),
        },
        SurfacePreset::SlateStudio => Palette {
            canvas: Color32::from_rgb(15, 20, 26),
            panel: Color32::from_rgb(23, 30, 38),
            hairline: Color32::from_rgb(47, 58, 72),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_secondary: Color32::from_rgb(164, 180, 198),
            accent,
            pass: Color32::from_rgb(34, 197, 94),
            warn: Color32::from_rgb(245, 158, 11),
            fail: Color32::from_rgb(239, 68, 68),
            untested: Color32::from_rgb(148, 163, 184),
        },
        SurfacePreset::DaylightHighContrast => Palette {
            canvas: Color32::from_rgb(244, 244, 246),
            panel: Color32::from_rgb(255, 255, 255),
            hairline: Color32::from_rgb(203, 206, 214),
            text_primary: Color32::from_rgb(17, 17, 20),
            text_secondary: Color32::from_rgb(75, 75, 85),
            accent,
            pass: Color32::from_rgb(21, 128, 61),
            warn: Color32::from_rgb(180, 83, 9),
            fail: Color32::from_rgb(185, 28, 28),
            untested: Color32::from_rgb(82, 82, 91),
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
    visuals.extreme_bg_color = pal.canvas;
    visuals.faint_bg_color = pal.canvas;
    visuals.override_text_color = Some(pal.text_primary);
    visuals.hyperlink_color = pal.accent;
    visuals.selection.bg_fill = pal.accent.linear_multiply(0.32);
    visuals.selection.stroke = Stroke::new(2.0, pal.accent);

    let zero_r = CornerRadius::same(2);
    visuals.window_corner_radius = zero_r;
    visuals.menu_corner_radius = zero_r;
    visuals.widgets.noninteractive.corner_radius = zero_r;
    visuals.widgets.inactive.corner_radius = zero_r;
    visuals.widgets.hovered.corner_radius = zero_r;
    visuals.widgets.active.corner_radius = zero_r;
    visuals.widgets.open.corner_radius = zero_r;

    visuals.widgets.noninteractive.bg_fill = pal.panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.hairline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);

    visuals.widgets.inactive.bg_fill = pal.canvas;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.hairline);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);

    visuals.widgets.hovered.bg_fill = pal.panel;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.5, pal.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);

    visuals.widgets.active.bg_fill = pal.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    let scale = cfg.text_scale.clamp(0.85, 1.40);
    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(17.0 * scale));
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
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
    });

    pal
}

pub fn hairline_frame(pal: Palette) -> Frame {
    Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0, pal.hairline))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(12))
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
            assert!(
                contrast_ratio(pal.text_primary, pal.panel) >= 4.5,
                "{:?} primary text contrast failed",
                surface
            );
            assert!(
                contrast_ratio(pal.text_secondary, pal.panel) >= 4.5,
                "{:?} secondary text contrast failed",
                surface
            );
            assert!(
                contrast_ratio(pal.accent, pal.panel) >= 4.5,
                "{:?} clamped accent contrast failed",
                surface
            );
        }
    }
}