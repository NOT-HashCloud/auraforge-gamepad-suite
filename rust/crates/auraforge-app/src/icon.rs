//! Supersampled Runtime Brand Icon Generator (`auraforge-app::icon`):
//! Produces the matching AURAForge DualSense emblem for the Win32 Taskbar, Titlebar,
//! Alt+Tab switcher (`winit::window::Icon`), and Windows System Tray (`tray_icon::Icon`).

fn sdf_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn sdf_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}

fn sample_icon_rgba(nx: f32, ny: f32) -> [f32; 4] {
    let badge_d = sdf_rounded_box(nx, ny, 0.90, 0.90, 0.28);
    if badge_d > 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let grad = ((ny + 1.0) * 0.5).clamp(0.0, 1.0);
    let mut r = 16.0 + (26.0 - 16.0) * (1.0 - grad);
    let mut g = 20.0 + (32.0 - 20.0) * (1.0 - grad);
    let mut b = 30.0 + (48.0 - 30.0) * (1.0 - grad);

    if badge_d > -0.085 {
        r = 59.0;
        g = 130.0;
        b = 246.0;
    }

    let body = sdf_rounded_box(nx, ny + 0.06, 0.44, 0.20, 0.14);
    let grip_l = sdf_segment(nx, ny, -0.34, 0.04, -0.52, 0.44) - 0.145;
    let grip_r = sdf_segment(nx, ny, 0.34, 0.04, 0.52, 0.44) - 0.145;
    let pad_d = body.min(grip_l).min(grip_r);

    if pad_d <= 0.0 {
        r = 236.0;
        g = 241.0;
        b = 248.0;

        let bridge = sdf_rounded_box(nx, ny - 0.10, 0.24, 0.11, 0.05);
        if bridge <= 0.0 {
            r = 24.0;
            g = 29.0;
            b = 40.0;
        }

        let touch = sdf_rounded_box(nx, ny + 0.11, 0.19, 0.085, 0.03);
        if touch <= 0.0 {
            r = 20.0;
            g = 24.0;
            b = 34.0;
        } else if touch <= 0.045 {
            r = 59.0;
            g = 130.0;
            b = 246.0;
        }

        let ls = (nx + 0.15).hypot(ny - 0.09) - 0.075;
        let rs = (nx - 0.15).hypot(ny - 0.09) - 0.075;
        if ls <= 0.0 || rs <= 0.0 {
            r = 59.0;
            g = 130.0;
            b = 246.0;
            if ls <= -0.025 || rs <= -0.025 {
                r = 16.0;
                g = 20.0;
                b = 30.0;
            }
        }
    }

    [r, g, b, 255.0]
}

pub fn render_brand_rgba(size: u32) -> Vec<u8> {
    let sz = size as usize;
    let mut out = vec![0u8; sz * sz * 4];
    for y in 0..sz {
        for x in 0..sz {
            let mut acc = [0.0f32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let fx = (x as f32 + (sx as f32 + 0.5) * 0.25) / (sz as f32);
                    let fy = (y as f32 + (sy as f32 + 0.5) * 0.25) / (sz as f32);
                    let s = sample_icon_rgba(fx * 2.0 - 1.0, fy * 2.0 - 1.0);
                    for i in 0..4 {
                        acc[i] += s[i];
                    }
                }
            }
            let idx = (y * sz + x) * 4;
            let a = (acc[3] / 16.0).clamp(0.0, 255.0);
            if a > 1.0 {
                let weight = (acc[3] / 255.0).max(1e-3);
                out[idx] = (acc[0] / weight).clamp(0.0, 255.0) as u8;
                out[idx + 1] = (acc[1] / weight).clamp(0.0, 255.0) as u8;
                out[idx + 2] = (acc[2] / weight).clamp(0.0, 255.0) as u8;
                out[idx + 3] = a as u8;
            }
        }
    }
    out
}

pub fn build_winit_window_icon() -> Option<winit::window::Icon> {
    let rgba = render_brand_rgba(64);
    winit::window::Icon::from_rgba(rgba, 64, 64).ok()
}

pub fn build_tray_icon() -> tray_icon::Icon {
    let rgba = render_brand_rgba(32);
    tray_icon::Icon::from_rgba(rgba, 32, 32).expect("tray icon rgba")
}