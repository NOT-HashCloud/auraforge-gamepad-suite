//! Win32 `SendInput` Bridge (`auraforge-drivers::send_input`):
//! - Sub-pixel floating-point relative mouse accumulator using `MOUSEEVENTF_MOVE`
//!   so games reading Windows Raw Input register Gyro Aim & Touchpad Mouse motion (Fix F11).
//! - Hardware scan-code lookup via `MapVirtualKeyW(..., MAPVK_VK_TO_VSC)` for standard keys
//!   plus `KEYEVENTF_EXTENDEDKEY` handling for arrow & media keys (Fix F17).
//! - Tracks held virtual keys & mouse buttons and releases everything automatically on `Drop`.

use std::collections::BTreeSet;
use std::mem::{size_of, zeroed};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Canonical keyboard & media actions supported by AURAForge button remapping and swipe gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KeyTarget {
    Space,
    Esc,
    Enter,
    Tab,
    Shift,
    Ctrl,
    Alt,
    W,
    A,
    S,
    D,
    E,
    R,
    Q,
    F,
    C,
    V,
    Z,
    X,
    Num1,
    Num2,
    Num3,
    Num4,
    F1,
    F2,
    F3,
    F4,
    F5,
    F9,
    F10,
    F11,
    F12,
    Up,
    Down,
    Left,
    Right,
    VolMute,
    VolDown,
    VolUp,
    MediaNext,
    MediaPrev,
    MediaPlayPause,
}

impl KeyTarget {
    /// Parses UI remap labels (`"Key: Space"`, `"Space"`, `"Media: Play/Pause"`, `"VolUp"`).
    pub fn from_remap_label(label: &str) -> Option<Self> {
        let trimmed = label.trim();
        let token = trimmed
            .strip_prefix("Key: ")
            .or_else(|| trimmed.strip_prefix("Media: "))
            .unwrap_or(trimmed)
            .trim();

        match token {
            "Space" => Some(Self::Space),
            "Esc" | "Escape" => Some(Self::Esc),
            "Enter" | "Return" => Some(Self::Enter),
            "Tab" => Some(Self::Tab),
            "Shift" => Some(Self::Shift),
            "Ctrl" | "Control" => Some(Self::Ctrl),
            "Alt" => Some(Self::Alt),
            "W" => Some(Self::W),
            "A" => Some(Self::A),
            "S" => Some(Self::S),
            "D" => Some(Self::D),
            "E" => Some(Self::E),
            "R" => Some(Self::R),
            "Q" => Some(Self::Q),
            "F" => Some(Self::F),
            "C" => Some(Self::C),
            "V" => Some(Self::V),
            "Z" => Some(Self::Z),
            "X" => Some(Self::X),
            "1" => Some(Self::Num1),
            "2" => Some(Self::Num2),
            "3" => Some(Self::Num3),
            "4" => Some(Self::Num4),
            "F1" => Some(Self::F1),
            "F2" => Some(Self::F2),
            "F3" => Some(Self::F3),
            "F4" => Some(Self::F4),
            "F5" => Some(Self::F5),
            "F9" => Some(Self::F9),
            "F10" => Some(Self::F10),
            "F11" => Some(Self::F11),
            "F12" => Some(Self::F12),
            "Up" => Some(Self::Up),
            "Down" => Some(Self::Down),
            "Left" => Some(Self::Left),
            "Right" => Some(Self::Right),
            "Mute" | "VolMute" => Some(Self::VolMute),
            "Vol-" | "VolDown" => Some(Self::VolDown),
            "Vol+" | "VolUp" => Some(Self::VolUp),
            "Next" | "MediaNext" => Some(Self::MediaNext),
            "Prev" | "MediaPrev" => Some(Self::MediaPrev),
            "Play/Pause" | "MediaPlay" => Some(Self::MediaPlayPause),
            _ => None,
        }
    }

    /// Win32 Virtual-Key code (`u16`) and whether the key requires `KEYEVENTF_EXTENDEDKEY` without scan translation.
    pub fn vk_and_extended(self) -> (u16, bool) {
        match self {
            Self::Space => (0x20, false),
            Self::Esc => (0x1B, false),
            Self::Enter => (0x0D, false),
            Self::Tab => (0x09, false),
            Self::Shift => (0x10, false),
            Self::Ctrl => (0x11, false),
            Self::Alt => (0x12, false),
            Self::W => (0x57, false),
            Self::A => (0x41, false),
            Self::S => (0x53, false),
            Self::D => (0x44, false),
            Self::E => (0x45, false),
            Self::R => (0x52, false),
            Self::Q => (0x51, false),
            Self::F => (0x46, false),
            Self::C => (0x43, false),
            Self::V => (0x56, false),
            Self::Z => (0x5A, false),
            Self::X => (0x58, false),
            Self::Num1 => (0x31, false),
            Self::Num2 => (0x32, false),
            Self::Num3 => (0x33, false),
            Self::Num4 => (0x34, false),
            Self::F1 => (0x70, false),
            Self::F2 => (0x71, false),
            Self::F3 => (0x72, false),
            Self::F4 => (0x73, false),
            Self::F5 => (0x74, false),
            Self::F9 => (0x78, false),
            Self::F10 => (0x79, false),
            Self::F11 => (0x7A, false),
            Self::F12 => (0x7B, false),
            Self::Up => (0x26, true),
            Self::Down => (0x28, true),
            Self::Left => (0x25, true),
            Self::Right => (0x27, true),
            Self::VolMute => (0xAD, true),
            Self::VolDown => (0xAE, true),
            Self::VolUp => (0xAF, true),
            Self::MediaNext => (0xB0, true),
            Self::MediaPrev => (0xB1, true),
            Self::MediaPlayPause => (0xB3, true),
        }
    }
}

/// Stateful Win32 `SendInput` injector with sub-pixel cursor smoothing and stuck-input protection.
#[derive(Debug, Default)]
pub struct Win32SendInput {
    rem_x: f64,
    rem_y: f64,
    held_keys: BTreeSet<KeyTarget>,
    held_mouse: BTreeSet<MouseButton>,
}

impl Win32SendInput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn held_key_count(&self) -> usize {
        self.held_keys.len()
    }

    /// Resets sub-pixel remainder (called when Gyro Aim / Touchpad finger lifts).
    pub fn reset_subpixel_remainder(&mut self) {
        self.rem_x = 0.0;
        self.rem_y = 0.0;
    }

    /// Accumulates floating-point `dx, dy` and injects integer Raw-Input-compatible relative motion.
    pub fn move_relative_float(&mut self, dx: f64, dy: f64) -> (i32, i32) {
        if !dx.is_finite() || !dy.is_finite() {
            return (0, 0);
        }
        self.rem_x += dx;
        self.rem_y += dy;
        let ix = self.rem_x.trunc() as i32;
        let iy = self.rem_y.trunc() as i32;
        if ix == 0 && iy == 0 {
            return (0, 0);
        }
        self.rem_x -= ix as f64;
        self.rem_y -= iy as f64;

        let mut inp: INPUT = unsafe { zeroed() };
        inp.r#type = INPUT_MOUSE;
        inp.Anonymous.mi.dx = ix;
        inp.Anonymous.mi.dy = iy;
        inp.Anonymous.mi.dwFlags = MOUSEEVENTF_MOVE;
        send_inputs(std::slice::from_ref(&inp));
        (ix, iy)
    }

    /// Holds or releases a mouse button cleanly without duplicate down/up spam.
    pub fn set_mouse_button(&mut self, btn: MouseButton, down: bool) {
        let already_down = self.held_mouse.contains(&btn);
        if down == already_down {
            return;
        }
        if down {
            self.held_mouse.insert(btn);
        } else {
            self.held_mouse.remove(&btn);
        }

        let flag = match (btn, down) {
            (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
            (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
            (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
            (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
            (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
            (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
        };
        let mut inp: INPUT = unsafe { zeroed() };
        inp.r#type = INPUT_MOUSE;
        inp.Anonymous.mi.dwFlags = flag;
        send_inputs(std::slice::from_ref(&inp));
    }

    /// Injects vertical scroll-wheel motion (`+120` = one notch up, `-120` = one notch down).
    pub fn scroll_vertical(&self, wheel_delta: i32) {
        if wheel_delta == 0 {
            return;
        }
        let mut inp: INPUT = unsafe { zeroed() };
        inp.r#type = INPUT_MOUSE;
        inp.Anonymous.mi.dwFlags = MOUSEEVENTF_WHEEL;
        inp.Anonymous.mi.mouseData = wheel_delta as u32;
        send_inputs(std::slice::from_ref(&inp));
    }

    /// Synchronizes the exact set of desired held keys in one batched `SendInput` call.
    pub fn sync_active_keys(&mut self, desired: &BTreeSet<KeyTarget>) {
        let mut batch: Vec<INPUT> = Vec::new();

        // 1. Release keys that are no longer desired
        let to_release: Vec<KeyTarget> = self.held_keys.difference(desired).copied().collect();
        for k in to_release {
            self.held_keys.remove(&k);
            batch.push(build_key_input(k, false));
        }

        // 2. Press newly activated keys
        let to_press: Vec<KeyTarget> = desired.difference(&self.held_keys).copied().collect();
        for k in to_press {
            self.held_keys.insert(k);
            batch.push(build_key_input(k, true));
        }

        if !batch.is_empty() {
            send_inputs(&batch);
        }
    }

    /// Sets a single key down or up with automatic state tracking.
    pub fn set_key(&mut self, key: KeyTarget, down: bool) {
        let already = self.held_keys.contains(&key);
        if down == already {
            return;
        }
        if down {
            self.held_keys.insert(key);
        } else {
            self.held_keys.remove(&key);
        }
        let inp = build_key_input(key, down);
        send_inputs(std::slice::from_ref(&inp));
    }

    /// Taps (press + immediate release) a key or media shortcut in a single atomic 2-event batch.
    pub fn tap_key(&self, key: KeyTarget) {
        let events = [build_key_input(key, true), build_key_input(key, false)];
        send_inputs(&events);
    }

    /// Releases every currently injected key and mouse button immediately.
    pub fn release_all(&mut self) {
        let mut batch: Vec<INPUT> = Vec::new();
        for k in std::mem::take(&mut self.held_keys) {
            batch.push(build_key_input(k, false));
        }
        for btn in std::mem::take(&mut self.held_mouse) {
            let flag = match btn {
                MouseButton::Left => MOUSEEVENTF_LEFTUP,
                MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
            };
            let mut inp: INPUT = unsafe { zeroed() };
            inp.r#type = INPUT_MOUSE;
            inp.Anonymous.mi.dwFlags = flag;
            batch.push(inp);
        }
        self.reset_subpixel_remainder();
        if !batch.is_empty() {
            send_inputs(&batch);
        }
    }
}

impl Drop for Win32SendInput {
    fn drop(&mut self) {
        self.release_all();
    }
}

fn build_key_input(key: KeyTarget, down: bool) -> INPUT {
    let (vk, is_extended) = key.vk_and_extended();
    let scan = if is_extended {
        0u16
    } else {
        // FIX #2 (F17): Populate hardware scan code so DirectInput / scan-code games register remaps.
        let raw = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) };
        (raw & 0xFF) as u16
    };

    let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
    if is_extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }

    let mut inp: INPUT = unsafe { zeroed() };
    inp.r#type = INPUT_KEYBOARD;
    inp.Anonymous.ki.wVk = vk;
    inp.Anonymous.ki.wScan = scan;
    inp.Anonymous.ki.dwFlags = flags;
    inp
}

fn send_inputs(inputs: &[INPUT]) -> u32 {
    if inputs.is_empty() {
        return 0;
    }
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_target_label_parsing_and_extended_flags() {
        assert_eq!(KeyTarget::from_remap_label("Key: Space"), Some(KeyTarget::Space));
        assert_eq!(
            KeyTarget::from_remap_label("Media: Play/Pause"),
            Some(KeyTarget::MediaPlayPause)
        );
        assert_eq!(KeyTarget::from_remap_label("Media: Vol+"), Some(KeyTarget::VolUp));
        assert_eq!(KeyTarget::from_remap_label("Default (1:1)"), None);

        let (vk_space, ext_space) = KeyTarget::Space.vk_and_extended();
        assert_eq!(vk_space, 0x20);
        assert!(!ext_space);

        let (vk_up, ext_up) = KeyTarget::Up.vk_and_extended();
        assert_eq!(vk_up, 0x26);
        assert!(ext_up);

        // Verify hardware scan code lookup on Windows produces a non-zero PS/2 scan code for 'W'
        let w_inp = build_key_input(KeyTarget::W, true);
        let w_scan = unsafe { w_inp.Anonymous.ki.wScan };
        assert_ne!(w_scan, 0);

        // Verify media keys keep wScan == 0 with KEYEVENTF_EXTENDEDKEY
        let m_inp = build_key_input(KeyTarget::VolUp, true);
        let m_ki = unsafe { m_inp.Anonymous.ki };
        assert_eq!(m_ki.wScan, 0);
        assert_ne!(m_ki.dwFlags & KEYEVENTF_EXTENDEDKEY, 0);
    }
}