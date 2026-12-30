//! Generates the supersampled AURAForge 64x64 Windows `.ico` at compile time and embeds it
//! directly into `auraforge-app.exe` so File Explorer, Taskbar, Alt+Tab, and shortcuts display
//! the real AURAForge brand icon.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let ico_path = out_dir.join("auraforge.ico");
    let ico_bytes = generate_auraforge_ico(64);
    fs::write(&ico_path, &ico_bytes).expect("failed writing auraforge.ico");

    // Also mirror into repo assets/ so Inno Setup can use the exact same icon.
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let repo_assets = manifest_dir.join("../../../assets");
    if repo_assets.exists() {
        let _ = fs::write(repo_assets.join("auraforge_v3.ico"), &ico_bytes);
    }

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().expect("utf8 ico path"));
    res.set("ProductName", "AURAForge Gamepad Suite");
    res.set("FileDescription", "AURAForge v3.0 — DualSense Lab & Virtual Controller Engine");
    let _ = res.compile();
}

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
    // nx, ny in [-1.0 ..= 1.0]
    let badge_d = sdf_rounded_box(nx, ny, 0.90, 0.90, 0.28);
    if badge_d > 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Deep obsidian-slate vertical gradient background
    let grad = ((ny + 1.0) * 0.5).clamp(0.0, 1.0);
    let mut r = 16.0 + (26.0 - 16.0) * (1.0 - grad);
    let mut g = 20.0 + (32.0 - 20.0) * (1.0 - grad);
    let mut b = 30.0 + (48.0 - 30.0) * (1.0 - grad);

    // Subtle cobalt border ring
    if badge_d > -0.085 {
        r = 59.0;
        g = 130.0;
        b = 246.0;
    }

    // Sculpted DualSense silhouette (body + angled left/right grips)
    let body = sdf_rounded_box(nx, ny + 0.06, 0.44, 0.20, 0.14);
    let grip_l = sdf_segment(nx, ny, -0.34, 0.04, -0.52, 0.44) - 0.145;
    let grip_r = sdf_segment(nx, ny, 0.34, 0.04, 0.52, 0.44) - 0.145;
    let pad_d = body.min(grip_l).min(grip_r);

    if pad_d <= 0.0 {
        r = 236.0;
        g = 241.0;
        b = 248.0;

        // Dark lower bridge
        let bridge = sdf_rounded_box(nx, ny - 0.10, 0.24, 0.11, 0.05);
        if bridge <= 0.0 {
            r = 24.0;
            g = 29.0;
            b = 40.0;
        }

        // Center touchpad + glowing cobalt lightbar rim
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

        // Dual analog sticks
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

fn render_rgba_supersampled(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let fx = (x as f32 + (sx as f32 + 0.5) * 0.25) / (size as f32);
                    let fy = (y as f32 + (sy as f32 + 0.5) * 0.25) / (size as f32);
                    let s = sample_icon_rgba(fx * 2.0 - 1.0, fy * 2.0 - 1.0);
                    for i in 0..4 {
                        acc[i] += s[i];
                    }
                }
            }
            let idx = (y * size + x) * 4;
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

fn generate_auraforge_ico(size: usize) -> Vec<u8> {
    let rgba = render_rgba_supersampled(size);
    let xor_bytes = size * size * 4;
    let and_row_bytes = ((size + 31) / 32) * 4;
    let and_bytes = and_row_bytes * size;
    let image_size = (40 + xor_bytes + and_bytes) as u32;

    let mut ico = Vec::with_capacity(22 + image_size as usize);
    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY
    ico.push(if size >= 256 { 0 } else { size as u8 });
    ico.push(if size >= 256 { 0 } else { size as u8 });
    ico.push(0);
    ico.push(0);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&image_size.to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER
    ico.extend_from_slice(&40u32.to_le_bytes());
    ico.extend_from_slice(&(size as i32).to_le_bytes());
    ico.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&((xor_bytes + and_bytes) as u32).to_le_bytes());
    ico.extend_from_slice(&0i32.to_le_bytes());
    ico.extend_from_slice(&0i32.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());
    ico.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA XOR bitmap
    for y in (0..size).rev() {
        for x in 0..size {
            let i = (y * size + x) * 4;
            ico.push(rgba[i + 2]);
            ico.push(rgba[i + 1]);
            ico.push(rgba[i]);
            ico.push(rgba[i + 3]);
        }
    }
    // Bottom-up 1bpp AND transparency mask
    for y in (0..size).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..size {
            let alpha = rgba[(y * size + x) * 4 + 3];
            if alpha < 128 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        ico.extend_from_slice(&row);
    }
    ico
}