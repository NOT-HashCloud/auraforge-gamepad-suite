//! Competitive Real-Time Controller Mapping Pipeline (`auraforge-engine::mapper`):
//! - Unified input adapter for DualSense (`0x0CE6`), DualSense Edge (`0x0DF2`), and DualShock 4
//! - Capacitive Touchpad-Touch Gyro Ratcheting (`TouchOn` & `TouchPause`)
//! - Natural Real-World Gyro Sensitivity (`counts_per_360 * natural_scale`) integrated over
//!   hardware sensor clock `dt_sec` so Bluetooth packet bunching never spikes cursor speed
//! - Right-Stick **Flick Stick** (smooth initial snap flick + 1:1 rim rotation)
//! - Full 23-button DualSense Edge (`Fn-L`, `Fn-R`, `Paddle-L`, `Paddle-R`) remapper with
//!   `Hold`, `Toggle`, `Turbo { hz }`, and `Cycle { sequence }` modifiers
//! - Touchpad 1-finger cursor, 2-finger scroll, 4-way media swipes (completing on finger lift),
//!   `Share + D-Pad` media shift chords, `PS + D-Pad` in-game profile chords, and `B16` Mic actions.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use auraforge_drivers::send_input::{KeyTarget, MouseButton};
use auraforge_drivers::vigem_ioctl::{ds4_buttons, xusb_buttons, Ds4ExReport, XusbReport};
use auraforge_protocol::ds4::Ds4InputFrame;
use auraforge_protocol::dualsense::{DualSenseInputFrame, TouchFinger};
use auraforge_protocol::math::{
    shape_perceptual_haptic_pair, shape_radial_stick, shape_trigger_norm,
};
use serde::{Deserialize, Serialize};

use crate::profiles::{
    BindingModifier, ControllerProfile, GyroAxisMix, GyroMode, MacroEventAction, MacroPlayMode,
    MicButtonAction, PhysicalButton, RemapTarget, TouchpadMode,
};

/// Normalized hardware-agnostic input frame fed into `ProfileMapper::process_frame`.
#[derive(Debug, Clone, Copy)]
pub struct UnifiedPadInput {
    pub host_time_sec: f64,
    /// Hardware sensor delta in seconds (from DualSense `0.333us` clock or DS4 `5.333us` clock).
    pub sensor_dt_sec: Option<f64>,
    pub lx: f64,
    pub ly: f64,
    pub rx: f64,
    pub ry: f64,
    pub l2: f64,
    pub r2: f64,
    pub raw_gyro: [i16; 3],
    pub raw_accel: [i16; 3],
    pub gyro_rad_s: [f64; 3],
    pub accel_m_s2: [f64; 3],
    pub roll_deg: f64,
    pub pitch_deg: f64,
    pub touch: [TouchFinger; 2],
    pub pressed_mask: u32,
}

impl UnifiedPadInput {
    #[inline]
    pub fn bit_for(btn: PhysicalButton) -> u32 {
        1u32 << (btn as u32)
    }

    #[inline]
    pub fn is_pressed(&self, btn: PhysicalButton) -> bool {
        (self.pressed_mask & Self::bit_for(btn)) != 0
    }

    #[inline]
    pub fn set_pressed(&mut self, btn: PhysicalButton, down: bool) {
        if down {
            self.pressed_mask |= Self::bit_for(btn);
        } else {
            self.pressed_mask &= !Self::bit_for(btn);
        }
    }

    pub fn any_touch_active(&self) -> bool {
        self.touch[0].active || self.touch[1].active
    }

    pub fn from_dualsense(
        frame: &DualSenseInputFrame,
        host_time_sec: f64,
        sensor_dt_sec: Option<f64>,
    ) -> Self {
        let [ax, ay, az] = frame.accel_m_s2;
        let roll_deg = ax.atan2(ay.hypot(az) + 1e-6).to_degrees();
        let pitch_deg = (-az).atan2(ax.hypot(ay) + 1e-6).to_degrees();

        let mut u = Self {
            host_time_sec,
            sensor_dt_sec,
            lx: frame.lx,
            ly: frame.ly,
            rx: frame.rx,
            ry: frame.ry,
            l2: frame.l2,
            r2: frame.r2,
            raw_gyro: frame.raw_gyro,
            raw_accel: frame.raw_accel,
            gyro_rad_s: frame.gyro_rad_s,
            accel_m_s2: frame.accel_m_s2,
            roll_deg,
            pitch_deg,
            touch: frame.touch,
            pressed_mask: 0,
        };

        let b = &frame.buttons;
        u.set_pressed(PhysicalButton::Cross, b.cross);
        u.set_pressed(PhysicalButton::Circle, b.circle);
        u.set_pressed(PhysicalButton::Square, b.square);
        u.set_pressed(PhysicalButton::Triangle, b.triangle);
        u.set_pressed(PhysicalButton::L1, b.l1);
        u.set_pressed(PhysicalButton::R1, b.r1);
        u.set_pressed(PhysicalButton::L3, b.l3);
        u.set_pressed(PhysicalButton::R3, b.r3);
        u.set_pressed(PhysicalButton::DUp, b.dpad_up);
        u.set_pressed(PhysicalButton::DDown, b.dpad_down);
        u.set_pressed(PhysicalButton::DLeft, b.dpad_left);
        u.set_pressed(PhysicalButton::DRight, b.dpad_right);
        u.set_pressed(PhysicalButton::Share, b.create);
        u.set_pressed(PhysicalButton::Options, b.options);
        u.set_pressed(PhysicalButton::Ps, b.ps);
        u.set_pressed(PhysicalButton::TouchClick, b.touch_click);
        u.set_pressed(PhysicalButton::MicMute, b.mic_mute);
        u.set_pressed(PhysicalButton::L2, frame.l2_u8 > 30 || b.l2_digital);
        u.set_pressed(PhysicalButton::R2, frame.r2_u8 > 30 || b.r2_digital);
        u.set_pressed(PhysicalButton::EdgeFnLeft, b.edge_fn_left);
        u.set_pressed(PhysicalButton::EdgeFnRight, b.edge_fn_right);
        u.set_pressed(PhysicalButton::EdgePaddleLeft, b.edge_paddle_left);
        u.set_pressed(PhysicalButton::EdgePaddleRight, b.edge_paddle_right);
        u
    }

    pub fn from_ds4(
        frame: &Ds4InputFrame,
        host_time_sec: f64,
        sensor_dt_sec: Option<f64>,
    ) -> Self {
        let [ax, ay, az] = frame.accel_m_s2;
        let roll_deg = ax.atan2(ay.hypot(az) + 1e-6).to_degrees();
        let pitch_deg = (-az).atan2(ax.hypot(ay) + 1e-6).to_degrees();

        let mut u = Self {
            host_time_sec,
            sensor_dt_sec,
            lx: frame.lx,
            ly: frame.ly,
            rx: frame.rx,
            ry: frame.ry,
            l2: frame.l2,
            r2: frame.r2,
            raw_gyro: frame.raw_gyro,
            raw_accel: frame.raw_accel,
            gyro_rad_s: frame.gyro_rad_s,
            accel_m_s2: frame.accel_m_s2,
            roll_deg,
            pitch_deg,
            touch: frame.touch,
            pressed_mask: 0,
        };

        let b = &frame.buttons;
        u.set_pressed(PhysicalButton::Cross, b.cross);
        u.set_pressed(PhysicalButton::Circle, b.circle);
        u.set_pressed(PhysicalButton::Square, b.square);
        u.set_pressed(PhysicalButton::Triangle, b.triangle);
        u.set_pressed(PhysicalButton::L1, b.l1);
        u.set_pressed(PhysicalButton::R1, b.r1);
        u.set_pressed(PhysicalButton::L3, b.l3);
        u.set_pressed(PhysicalButton::R3, b.r3);
        u.set_pressed(PhysicalButton::DUp, b.dpad_up);
        u.set_pressed(PhysicalButton::DDown, b.dpad_down);
        u.set_pressed(PhysicalButton::DLeft, b.dpad_left);
        u.set_pressed(PhysicalButton::DRight, b.dpad_right);
        u.set_pressed(PhysicalButton::Share, b.share);
        u.set_pressed(PhysicalButton::Options, b.options);
        u.set_pressed(PhysicalButton::L2, frame.l2_u8 > 30 || b.l2_digital);
        u.set_pressed(PhysicalButton::R2, frame.r2_u8 > 30 || b.r2_digital);
        u.set_pressed(PhysicalButton::Ps, b.ps);
        u.set_pressed(PhysicalButton::TouchClick, b.touch_click);
        u
    }
}

/// High-level supervisor events emitted by in-game `PS + D-Pad` chords or `B16 MicMute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineChordEvent {
    NextProfile,
    PreviousProfile,
    ToggleAdaptiveTriggers,
    ToggleGyroAim,
    ToggleWindowsDefaultMicMute,
}

/// Complete frame output ready to dispatch to `VigemVirtualTarget`, `Win32SendInput`, and HID output.
#[derive(Debug, Clone)]
pub struct MappedFrameOutput {
    pub x360_report: XusbReport,
    pub ds4_ex_report: Ds4ExReport,
    pub shaped_ls: (f64, f64),
    pub shaped_rs: (f64, f64),
    pub shaped_l2: f64,
    pub shaped_r2: f64,
    pub active_virtual_buttons: BTreeSet<PhysicalButton>,
    pub desired_held_keys: BTreeSet<KeyTarget>,
    pub tapped_keys: Vec<KeyTarget>,
    pub mouse_dx: f64,
    pub mouse_dy: f64,
    pub mouse_scroll_delta: i32,
    pub mouse_left_down: bool,
    pub mouse_right_down: bool,
    pub mouse_middle_down: bool,
    pub gyro_ratchet_engaged: bool,
    pub trigger_haptic_motors: (u8, u8),
    pub chord_events: Vec<EngineChordEvent>,
    pub any_user_activity: bool,
}

/// Stateful per-controller mapping processor.
#[derive(Debug, Clone, Copy)]
struct MacroPlaybackState {
    started_at_sec: f64,
}

#[derive(Debug, Default)]
pub struct ProfileMapper {
    last_host_time_sec: Option<f64>,
    prev_pressed_mask: u32,
    toggle_latches: BTreeSet<PhysicalButton>,
    cycle_indices: BTreeMap<PhysicalButton, usize>,
    macro_states: BTreeMap<PhysicalButton, MacroPlaybackState>,
    chord_suppressed_latch: BTreeSet<PhysicalButton>,
    // Flick Stick state
    flick_engaged: bool,
    flick_last_angle_rad: f64,
    flick_remaining_rad: f64,
    // Touchpad tracking (cursor, 2-finger scroll, and lift-safe swipe shortcuts)
    prev_touch_xy: [Option<(f32, f32)>; 2],
    swipe_origin_xy: Option<(f32, f32)>,
    swipe_last_xy: Option<(f32, f32)>,
    ds4_frame_counter: u8,
    ds4_touch_pkt_counter: u8,
}

impl ProfileMapper {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset_state(&mut self) {
        *self = Self::default();
    }

    pub fn process_frame(
        &mut self,
        input: &UnifiedPadInput,
        profile: &ControllerProfile,
    ) -> MappedFrameOutput {
        let host_dt = match self.last_host_time_sec {
            Some(prev) => (input.host_time_sec - prev).clamp(0.0, 0.05),
            None => 0.0,
        };
        self.last_host_time_sec = Some(input.host_time_sec);
        let dt_sec = input
            .sensor_dt_sec
            .filter(|&d| d > 0.0001 && d <= 0.05)
            .unwrap_or(host_dt);

        // 1. Shape L2 / R2 Triggers & Check Trigger Remap Suppression (Fix F9)
        let mut shaped_l2 =
            shape_trigger_norm(input.l2, profile.l2_deadzone, profile.trigger_sensitivity);
        let mut shaped_r2 =
            shape_trigger_norm(input.r2, profile.r2_deadzone, profile.trigger_sensitivity);

        let mut eff_input = *input;
        let l2_remapped = profile.has_custom_mapping(PhysicalButton::L2);
        let r2_remapped = profile.has_custom_mapping(PhysicalButton::R2);
        if l2_remapped {
            eff_input.set_pressed(PhysicalButton::L2, shaped_l2 > 0.35);
        }
        if r2_remapped {
            eff_input.set_pressed(PhysicalButton::R2, shaped_r2 > 0.35);
        }

        // 2. Shape Left & Right Analog Sticks
        let mut shaped_ls = shape_radial_stick(input.lx, input.ly, &profile.left_stick);
        let mut shaped_rs = shape_radial_stick(input.rx, input.ry, &profile.right_stick);

        let mut tapped_keys = Vec::new();
        let mut chord_events = Vec::new();
        let mut desired_held_keys = BTreeSet::new();

        // 3. Detect In-Game Chords (`PS + D-Pad` and `Share + D-Pad`) & `B16 MicMute`
        let rising_mask = eff_input.pressed_mask & !self.prev_pressed_mask;
        let is_rising = |btn: PhysicalButton| (rising_mask & UnifiedPadInput::bit_for(btn)) != 0;

        if is_rising(PhysicalButton::MicMute) {
            if profile.b16_mic_action == MicButtonAction::ToggleWindowsDefaultMicMute {
                chord_events.push(EngineChordEvent::ToggleWindowsDefaultMicMute);
            }
        }
        if let MicButtonAction::PushToTalkKey(ptt_key) = profile.b16_mic_action {
            if eff_input.is_pressed(PhysicalButton::MicMute) {
                desired_held_keys.insert(ptt_key);
            }
        }

        // FIX #52: Keep chord-involved buttons suppressed until physically released so releasing PS/Share
        // slightly before D-Pad never leaks a stray D-Pad press into the active game.
        self.chord_suppressed_latch
            .retain(|&btn| eff_input.is_pressed(btn));
        let mut suppressed_buttons = self.chord_suppressed_latch.clone();

        if profile.ps_chord_shortcuts && eff_input.is_pressed(PhysicalButton::Ps) {
            let mut chord_used = false;
            if is_rising(PhysicalButton::DRight) {
                chord_events.push(EngineChordEvent::NextProfile);
                chord_used = true;
            }
            if is_rising(PhysicalButton::DLeft) {
                chord_events.push(EngineChordEvent::PreviousProfile);
                chord_used = true;
            }
            if is_rising(PhysicalButton::DUp) {
                chord_events.push(EngineChordEvent::ToggleAdaptiveTriggers);
                chord_used = true;
            }
            if is_rising(PhysicalButton::DDown) {
                chord_events.push(EngineChordEvent::ToggleGyroAim);
                chord_used = true;
            }
            if chord_used
                || eff_input.is_pressed(PhysicalButton::DUp)
                || eff_input.is_pressed(PhysicalButton::DDown)
                || eff_input.is_pressed(PhysicalButton::DLeft)
                || eff_input.is_pressed(PhysicalButton::DRight)
            {
                suppressed_buttons.extend([
                    PhysicalButton::Ps,
                    PhysicalButton::DUp,
                    PhysicalButton::DDown,
                    PhysicalButton::DLeft,
                    PhysicalButton::DRight,
                ]);
            }
        }

        if profile.shift_share_media
            && eff_input.is_pressed(PhysicalButton::Share)
            && !suppressed_buttons.contains(&PhysicalButton::Share)
        {
            for (d_btn, media_key) in [
                (PhysicalButton::DUp, KeyTarget::VolUp),
                (PhysicalButton::DDown, KeyTarget::VolDown),
                (PhysicalButton::DRight, KeyTarget::MediaNext),
                (PhysicalButton::DLeft, KeyTarget::MediaPrev),
            ] {
                if eff_input.is_pressed(d_btn) {
                    desired_held_keys.insert(media_key);
                    suppressed_buttons.insert(d_btn);
                    suppressed_buttons.insert(PhysicalButton::Share);
                }
            }
        }

        for &s_btn in &suppressed_buttons {
            if eff_input.is_pressed(s_btn) {
                self.chord_suppressed_latch.insert(s_btn);
            }
        }

        // 4. Resolve All 23 Physical Buttons + Modifiers (`Hold`, `Toggle`, `Turbo`, `Cycle`) & Multi-Track Macros (#70)
        let mut active_virtual_buttons = BTreeSet::new();
        let mut mouse_left_down = false;
        let mut mouse_right_down = false;
        let mut mouse_middle_down = false;
        let mut explicit_ratchet_button_held = false;
        let mut macro_rumble_motor_u8: u8 = 0;

        for btn in PhysicalButton::ALL {
            let suppressed = suppressed_buttons.contains(&btn);
            let phys_down = !suppressed && eff_input.is_pressed(btn);
            let rising = !suppressed && is_rising(btn);

            if let Some(macro_tl) = profile.get_macro(btn) {
                if !macro_tl.events.is_empty() {
                    let period_ms = macro_tl.cycle_period_ms() as u64;
                    let active_ms: Option<u32> = match macro_tl.play_mode {
                        MacroPlayMode::OnceOnPress => {
                            if rising {
                                self.macro_states.insert(
                                    btn,
                                    MacroPlaybackState {
                                        started_at_sec: input.host_time_sec,
                                    },
                                );
                            }
                            if let Some(st) = self.macro_states.get(&btn).copied() {
                                let elapsed = ((input.host_time_sec - st.started_at_sec).max(0.0)
                                    * 1000.0) as u64;
                                let span = macro_tl.total_duration_ms().max(10) as u64;
                                if elapsed < span {
                                    Some(elapsed as u32)
                                } else {
                                    self.macro_states.remove(&btn);
                                    None
                                }
                            } else {
                                None
                            }
                        }
                        MacroPlayMode::LoopWhileHeld => {
                            if phys_down {
                                if rising || !self.macro_states.contains_key(&btn) {
                                    self.macro_states.insert(
                                        btn,
                                        MacroPlaybackState {
                                            started_at_sec: input.host_time_sec,
                                        },
                                    );
                                }
                                let st = self.macro_states[&btn];
                                let elapsed = ((input.host_time_sec - st.started_at_sec).max(0.0)
                                    * 1000.0) as u64;
                                Some((elapsed % period_ms) as u32)
                            } else {
                                self.macro_states.remove(&btn);
                                None
                            }
                        }
                        MacroPlayMode::ToggleLoop => {
                            if rising && self.macro_states.remove(&btn).is_none() {
                                self.macro_states.insert(
                                    btn,
                                    MacroPlaybackState {
                                        started_at_sec: input.host_time_sec,
                                    },
                                );
                            }
                            self.macro_states.get(&btn).map(|st| {
                                let elapsed = ((input.host_time_sec - st.started_at_sec).max(0.0)
                                    * 1000.0) as u64;
                                (elapsed % period_ms) as u32
                            })
                        }
                    };

                    if let Some(cur_ms) = active_ms {
                        for ev in &macro_tl.events {
                            if cur_ms >= ev.start_ms && cur_ms < ev.end_ms() {
                                match ev.action {
                                    MacroEventAction::GamepadButton(tb) => {
                                        active_virtual_buttons.insert(tb);
                                    }
                                    MacroEventAction::Keyboard(k) => {
                                        desired_held_keys.insert(k);
                                    }
                                    MacroEventAction::MouseClick(MouseButton::Left) => {
                                        mouse_left_down = true;
                                    }
                                    MacroEventAction::MouseClick(MouseButton::Right) => {
                                        mouse_right_down = true;
                                    }
                                    MacroEventAction::MouseClick(MouseButton::Middle) => {
                                        mouse_middle_down = true;
                                    }
                                    MacroEventAction::RumbleCue { strength_pct } => {
                                        let m = ((strength_pct.clamp(10, 100) as u16 * 255) / 100)
                                            as u8;
                                        macro_rumble_motor_u8 = macro_rumble_motor_u8.max(m);
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }
            } else {
                self.macro_states.remove(&btn);
            }

            if suppressed {
                continue;
            }

            let Some(binding) = profile.get_binding(btn) else {
                // Default 1:1 Passthrough (analog triggers L2/R2 stay purely analog unless remapped)
                if phys_down && !matches!(btn, PhysicalButton::L2 | PhysicalButton::R2) {
                    active_virtual_buttons.insert(btn);
                }
                continue;
            };

            let (fire_now, resolved_target) = match &binding.modifier {
                BindingModifier::Hold => (phys_down, binding.target.clone()),
                BindingModifier::Toggle => {
                    if rising {
                        if !self.toggle_latches.remove(&btn) {
                            self.toggle_latches.insert(btn);
                        }
                    }
                    (self.toggle_latches.contains(&btn), binding.target.clone())
                }
                BindingModifier::Turbo { hz } => {
                    let rate = (*hz).clamp(2, 60) as f64;
                    let pulse = ((input.host_time_sec * rate * 2.0).floor() as u64) % 2 == 0;
                    (phys_down && pulse, binding.target.clone())
                }
                BindingModifier::Cycle { sequence } => {
                    if sequence.is_empty() {
                        (false, RemapTarget::Disabled)
                    } else {
                        let len = sequence.len();
                        if rising {
                            let idx = self.cycle_indices.entry(btn).or_insert(0);
                            *idx = (*idx + 1) % len;
                        }
                        // FIX #35: Modular `(next_idx + len - 1) % len` avoids `usize::MAX % 3 == 0` skipping item 3.
                        let next_idx = self.cycle_indices.get(&btn).copied().unwrap_or(0) % len;
                        let cur_idx = (next_idx + len - 1) % len;
                        (phys_down, sequence[cur_idx].clone())
                    }
                }
            };

            if !fire_now {
                continue;
            }

            match resolved_target {
                RemapTarget::Passthrough => {
                    active_virtual_buttons.insert(btn);
                }
                RemapTarget::GamepadButton(target_btn) => {
                    active_virtual_buttons.insert(target_btn);
                }
                RemapTarget::Keyboard(k) => {
                    desired_held_keys.insert(k);
                }
                RemapTarget::MouseClick(MouseButton::Left) => {
                    mouse_left_down = true;
                }
                RemapTarget::MouseClick(MouseButton::Right) => {
                    mouse_right_down = true;
                }
                RemapTarget::MouseClick(MouseButton::Middle) => {
                    mouse_middle_down = true;
                }
                RemapTarget::GyroRatchetHold => {
                    explicit_ratchet_button_held = true;
                }
                RemapTarget::Disabled => {}
            }
        }

        if l2_remapped {
            shaped_l2 = if active_virtual_buttons.contains(&PhysicalButton::L2) {
                1.0
            } else {
                0.0
            };
        } else if active_virtual_buttons.contains(&PhysicalButton::L2) {
            shaped_l2 = 1.0;
        }
        if r2_remapped {
            shaped_r2 = if active_virtual_buttons.contains(&PhysicalButton::R2) {
                1.0
            } else {
                0.0
            };
        } else if active_virtual_buttons.contains(&PhysicalButton::R2) {
            shaped_r2 = 1.0;
        }

        self.prev_pressed_mask = eff_input.pressed_mask;

        // 5. Capacitive Touchpad Processing (Mouse, 2-Finger Scroll, Lift-Safe Swipes)
        let mut mouse_dx = 0.0;
        let mut mouse_dy = 0.0;
        let mut mouse_scroll_delta = 0i32;

        self.process_touchpad(
            &input.touch,
            profile,
            &mut mouse_dx,
            &mut mouse_dy,
            &mut mouse_scroll_delta,
            &mut tapped_keys,
        );

        // 6. Pro 6-Axis Gyroscope (Capacitive Ratcheting + Natural Scale) & Flick Stick
        let touch_active = input.any_touch_active();
        let gyro_ratchet_engaged = explicit_ratchet_button_held
            || match profile.gyro.mode {
                GyroMode::Off => false,
                GyroMode::AlwaysOnMouse => true,
                GyroMode::AimOnL2 => shaped_l2 > 0.22,
                GyroMode::TouchpadRatchetTouchOn => touch_active,
                GyroMode::TouchpadRatchetTouchPause => !touch_active,
                GyroMode::SteeringWheelLx => true,
            };

        if profile.gyro.mode == GyroMode::SteeringWheelLx {
            let steer = ((input.roll_deg / 45.0) * (profile.gyro.natural_scale * 0.6))
                .clamp(-1.0, 1.0);
            if steer.abs() > shaped_ls.0.abs() {
                shaped_ls.0 = steer;
            }
        } else if gyro_ratchet_engaged && profile.gyro.mode != GyroMode::Off && dt_sec > 0.0 {
            let [gx, gy, gz] = input.gyro_rad_s;
            let dz = profile.gyro.deadzone_rad_s;
            let pitch_vel = if gx.abs() < dz { 0.0 } else { gx };
            let horiz_vel = match profile.gyro.axis_mix {
                GyroAxisMix::YawOnly => {
                    if gy.abs() < dz {
                        0.0
                    } else {
                        -gy
                    }
                }
                GyroAxisMix::RollOnly => {
                    if gz.abs() < dz {
                        0.0
                    } else {
                        -gz
                    }
                }
                GyroAxisMix::CombinedYawRoll => {
                    let yv = if gy.abs() < dz { 0.0 } else { -gy };
                    let rv = if gz.abs() < dz { 0.0 } else { -gz };
                    yv + rv * 0.55
                }
            };

            let px_per_rad = (profile.gyro.counts_per_360 / TAU) * profile.gyro.natural_scale;
            let y_sign = if profile.gyro.invert_y { 1.0 } else { -1.0 };
            mouse_dx += horiz_vel * px_per_rad * dt_sec;
            mouse_dy += (pitch_vel * y_sign) * px_per_rad * dt_sec;
        }

        if profile.gyro.flick_stick_enabled {
            let flick_dx = self.process_flick_stick(
                input.rx,
                input.ry,
                dt_sec,
                profile.gyro.counts_per_360,
                profile.gyro.flick_stick_time_ms,
            );
            mouse_dx += flick_dx;
            // Suppress virtual right-stick camera deflection while Flick Stick owns RS
            shaped_rs = (0.0, 0.0);
        } else {
            self.flick_engaged = false;
            self.flick_remaining_rad = 0.0;
        }

        // 7. Perceptual Trigger-to-Haptics Motor Pair (+ #70 Macro Track 3 Haptic Rumble Cues)
        let base_haptic_motors = if profile.trigger_haptics_enabled {
            shape_perceptual_haptic_pair(shaped_l2, shaped_r2, profile.trigger_haptics_balance)
        } else {
            (0, 0)
        };
        let trigger_haptic_motors = (
            base_haptic_motors.0.max(macro_rumble_motor_u8),
            base_haptic_motors.1.max(macro_rumble_motor_u8),
        );

        // 8. Build Ready-to-Submit Virtual Xbox 360 & DS4_REPORT_EX Packets
        let x360_report = build_x360_from_virtual(
            shaped_ls,
            shaped_rs,
            shaped_l2,
            shaped_r2,
            &active_virtual_buttons,
        );

        self.ds4_frame_counter = self.ds4_frame_counter.wrapping_add(1) & 0x3F;
        if touch_active {
            self.ds4_touch_pkt_counter = self.ds4_touch_pkt_counter.wrapping_add(1);
        }
        let ds4_ex_report = build_ds4_ex_from_virtual(
            shaped_ls,
            shaped_rs,
            shaped_l2,
            shaped_r2,
            &active_virtual_buttons,
            input,
            profile.touchpad_mode == TouchpadMode::Ds4Passthrough,
            self.ds4_frame_counter,
            self.ds4_touch_pkt_counter,
        );

        let any_user_activity = !active_virtual_buttons.is_empty()
            || !desired_held_keys.is_empty()
            || shaped_ls.0.abs() > 0.05
            || shaped_ls.1.abs() > 0.05
            || shaped_rs.0.abs() > 0.05
            || shaped_rs.1.abs() > 0.05
            || shaped_l2 > 0.05
            || shaped_r2 > 0.05
            || touch_active;

        MappedFrameOutput {
            x360_report,
            ds4_ex_report,
            shaped_ls,
            shaped_rs,
            shaped_l2,
            shaped_r2,
            active_virtual_buttons,
            desired_held_keys,
            tapped_keys,
            mouse_dx,
            mouse_dy,
            mouse_scroll_delta,
            mouse_left_down,
            mouse_right_down,
            mouse_middle_down,
            gyro_ratchet_engaged,
            trigger_haptic_motors,
            chord_events,
            any_user_activity,
        }
    }

    fn process_touchpad(
        &mut self,
        touch: &[TouchFinger; 2],
        profile: &ControllerProfile,
        mouse_dx: &mut f64,
        mouse_dy: &mut f64,
        scroll_delta: &mut i32,
        tapped_keys: &mut Vec<KeyTarget>,
    ) {
        let f0 = touch[0];
        let f1 = touch[1];

        match profile.touchpad_mode {
            TouchpadMode::Disabled
            | TouchpadMode::Ds4Passthrough
            | TouchpadMode::GyroRatchetSurfaceOnly => {
                self.prev_touch_xy = [None, None];
                self.swipe_origin_xy = None;
                self.swipe_last_xy = None;
            }

            TouchpadMode::SwipeShortcuts => {
                if f0.active {
                    let cur = (f0.norm_x, f0.norm_y);
                    if self.swipe_origin_xy.is_none() {
                        self.swipe_origin_xy = Some(cur);
                    }
                    self.swipe_last_xy = Some(cur);
                } else if let (Some(start), Some(end)) =
                    (self.swipe_origin_xy.take(), self.swipe_last_xy.take())
                {
                    // FIX F10 preserved: evaluate swipe vector using last real position before finger lift
                    let dx = end.0 - start.0;
                    let dy = end.1 - start.1;
                    if dx.abs() > 0.30 && dx.abs() > dy.abs() {
                        tapped_keys.push(if dx > 0.0 {
                            KeyTarget::MediaNext
                        } else {
                            KeyTarget::MediaPrev
                        });
                    } else if dy.abs() > 0.30 && dy.abs() > dx.abs() {
                        tapped_keys.push(if dy < 0.0 {
                            KeyTarget::VolUp
                        } else {
                            KeyTarget::VolDown
                        });
                    }
                }
            }

            TouchpadMode::MouseAndScroll => {
                let two_fingers = f0.active && f1.active;
                if f0.active {
                    let cur = (f0.norm_x, f0.norm_y);
                    if let Some(prev) = self.prev_touch_xy[0] {
                        let dx = (cur.0 - prev.0) as f64;
                        let dy = (cur.1 - prev.1) as f64;
                        if two_fingers {
                            if dy.abs() > 0.005 {
                                *scroll_delta += (-dy * 920.0).round() as i32;
                            }
                        } else {
                            let scale = 1150.0 * profile.touchpad_sensitivity;
                            *mouse_dx += dx * scale;
                            *mouse_dy += dy * scale * 0.68;
                        }
                    }
                    self.prev_touch_xy[0] = Some(cur);
                } else {
                    self.prev_touch_xy[0] = None;
                }

                self.prev_touch_xy[1] = if f1.active {
                    Some((f1.norm_x, f1.norm_y))
                } else {
                    None
                };
            }
        }
    }

    fn process_flick_stick(
        &mut self,
        rx: f64,
        ry: f64,
        dt_sec: f64,
        counts_per_360: f64,
        flick_time_ms: f64,
    ) -> f64 {
        let r = rx.hypot(ry);
        // Forward stick push (`ry < 0`, `rx == 0`) = 0 rad; right = +PI/2; back = +-PI; left = -PI/2.
        let angle = rx.atan2(-ry);
        let mut out_dx = 0.0;

        if r >= 0.82 {
            if !self.flick_engaged {
                self.flick_engaged = true;
                self.flick_last_angle_rad = angle;
                self.flick_remaining_rad = angle;
            } else {
                let mut delta = angle - self.flick_last_angle_rad;
                while delta > PI {
                    delta -= TAU;
                }
                while delta < -PI {
                    delta += TAU;
                }
                self.flick_last_angle_rad = angle;
                out_dx += (delta / TAU) * counts_per_360;
            }
        } else {
            self.flick_engaged = false;
        }

        // Drain initial snap flick smoothly over `flick_time_ms`
        if self.flick_remaining_rad.abs() > 1e-4 && dt_sec > 0.0 {
            let duration_sec = (flick_time_ms / 1000.0).max(0.025);
            let max_step = (PI / duration_sec) * dt_sec;
            let step = self.flick_remaining_rad.clamp(-max_step, max_step);
            self.flick_remaining_rad -= step;
            out_dx += (step / TAU) * counts_per_360;
        } else if !self.flick_engaged {
            let _ = FRAC_PI_2;
            self.flick_remaining_rad = 0.0;
        }

        out_dx
    }
}

fn build_x360_from_virtual(
    ls: (f64, f64),
    rs: (f64, f64),
    l2: f64,
    r2: f64,
    btns: &BTreeSet<PhysicalButton>,
) -> XusbReport {
    let mut mask = 0u16;
    for &b in btns {
        mask |= match b {
            PhysicalButton::Cross => xusb_buttons::A,
            PhysicalButton::Circle => xusb_buttons::B,
            PhysicalButton::Square => xusb_buttons::X,
            PhysicalButton::Triangle => xusb_buttons::Y,
            PhysicalButton::L1 => xusb_buttons::LEFT_SHOULDER,
            PhysicalButton::R1 => xusb_buttons::RIGHT_SHOULDER,
            PhysicalButton::Share => xusb_buttons::BACK,
            PhysicalButton::Options => xusb_buttons::START,
            PhysicalButton::L3 => xusb_buttons::LEFT_THUMB,
            PhysicalButton::R3 => xusb_buttons::RIGHT_THUMB,
            PhysicalButton::Ps => xusb_buttons::GUIDE,
            PhysicalButton::DUp => xusb_buttons::DPAD_UP,
            PhysicalButton::DDown => xusb_buttons::DPAD_DOWN,
            PhysicalButton::DLeft => xusb_buttons::DPAD_LEFT,
            PhysicalButton::DRight => xusb_buttons::DPAD_RIGHT,
            _ => 0,
        };
    }
    XusbReport::from_normalized(mask, l2, r2, ls.0, ls.1, rs.0, rs.1)
}

#[allow(clippy::too_many_arguments)]
fn build_ds4_ex_from_virtual(
    ls: (f64, f64),
    rs: (f64, f64),
    l2: f64,
    r2: f64,
    btns: &BTreeSet<PhysicalButton>,
    input: &UnifiedPadInput,
    passthrough_touch: bool,
    frame_counter: u8,
    touch_pkt_counter: u8,
) -> Ds4ExReport {
    let mut mask = 0u16;
    let mut special = 0u8;

    for &b in btns {
        match b {
            PhysicalButton::Cross => mask |= ds4_buttons::CROSS,
            PhysicalButton::Circle => mask |= ds4_buttons::CIRCLE,
            PhysicalButton::Square => mask |= ds4_buttons::SQUARE,
            PhysicalButton::Triangle => mask |= ds4_buttons::TRIANGLE,
            PhysicalButton::L1 => mask |= ds4_buttons::SHOULDER_LEFT,
            PhysicalButton::R1 => mask |= ds4_buttons::SHOULDER_RIGHT,
            PhysicalButton::Share => mask |= ds4_buttons::SHARE,
            PhysicalButton::Options => mask |= ds4_buttons::OPTIONS,
            PhysicalButton::L3 => mask |= ds4_buttons::THUMB_LEFT,
            PhysicalButton::R3 => mask |= ds4_buttons::THUMB_RIGHT,
            PhysicalButton::Ps => special |= ds4_buttons::SPECIAL_PS,
            PhysicalButton::TouchClick => special |= ds4_buttons::SPECIAL_TOUCHPAD,
            _ => {}
        }
    }

    let up = btns.contains(&PhysicalButton::DUp);
    let dn = btns.contains(&PhysicalButton::DDown);
    let lf = btns.contains(&PhysicalButton::DLeft);
    let rt = btns.contains(&PhysicalButton::DRight);
    let dpad = match (up, dn, lf, rt) {
        (true, false, false, true) => ds4_buttons::DPAD_NORTHEAST,
        (true, false, true, false) => ds4_buttons::DPAD_NORTHWEST,
        (false, true, false, true) => ds4_buttons::DPAD_SOUTHEAST,
        (false, true, true, false) => ds4_buttons::DPAD_SOUTHWEST,
        (true, false, false, false) => ds4_buttons::DPAD_NORTH,
        (false, true, false, false) => ds4_buttons::DPAD_SOUTH,
        (false, false, true, false) => ds4_buttons::DPAD_WEST,
        (false, false, false, true) => ds4_buttons::DPAD_EAST,
        _ => ds4_buttons::DPAD_NONE,
    };

    let map_finger = |tf: &TouchFinger| -> Option<(u8, u16, u16)> {
        if passthrough_touch && tf.active {
            let x = (tf.norm_x * 1919.0).round().clamp(0.0, 1919.0) as u16;
            let y = (tf.norm_y * 941.0).round().clamp(0.0, 941.0) as u16;
            Some((tf.tracking_id, x, y))
        } else {
            None
        }
    };

    let ts_5_33us = ((input.host_time_sec * 187_500.0) as u64 & 0xFFFF) as u16;
    Ds4ExReport::build(
        ls.0,
        ls.1,
        rs.0,
        rs.1,
        l2,
        r2,
        mask,
        dpad,
        special,
        frame_counter,
        ts_5_33us,
        input.raw_gyro,
        input.raw_accel,
        map_finger(&input.touch[0]),
        map_finger(&input.touch[1]),
        touch_pkt_counter,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::ButtonBinding;

    fn blank_input(t: f64) -> UnifiedPadInput {
        UnifiedPadInput {
            host_time_sec: t,
            sensor_dt_sec: Some(0.004),
            lx: 0.0,
            ly: 0.0,
            rx: 0.0,
            ry: 0.0,
            l2: 0.0,
            r2: 0.0,
            raw_gyro: [0; 3],
            raw_accel: [0, 8192, 0],
            gyro_rad_s: [0.0; 3],
            accel_m_s2: [0.0, 9.81, 0.0],
            roll_deg: 0.0,
            pitch_deg: 0.0,
            touch: [TouchFinger::default(); 2],
            pressed_mask: 0,
        }
    }

    #[test]
    fn capacitive_touchpad_gyro_ratchet_and_flick_stick() {
        let mut prof = ControllerProfile::default();
        prof.gyro.mode = GyroMode::TouchpadRatchetTouchPause;
        prof.gyro.natural_scale = 4.0;
        prof.gyro.counts_per_360 = 4_000.0;
        prof.touchpad_mode = TouchpadMode::GyroRatchetSurfaceOnly;

        let mut mapper = ProfileMapper::new();
        let mut inp = blank_input(1.000);
        inp.gyro_rad_s = [0.0, -1.0, 0.0]; // 1 rad/s right yaw

        // Finger OFF touchpad -> TouchPause engages gyro aim
        let out_active = mapper.process_frame(&inp, &prof);
        assert!(out_active.gyro_ratchet_engaged);
        assert!(out_active.mouse_dx > 5.0);

        // Finger ON touchpad -> TouchPause pauses gyro aim for wrist recentering (0 cursor motion)
        inp.host_time_sec = 1.004;
        inp.touch[0].active = true;
        inp.touch[0].norm_x = 0.5;
        inp.touch[0].norm_y = 0.5;
        let out_paused = mapper.process_frame(&inp, &prof);
        assert!(!out_paused.gyro_ratchet_engaged);
        assert_eq!(out_paused.mouse_dx, 0.0);

        // Flick Stick: snapping Right Stick 90 deg right (+X=1, Y=0) produces positive horizontal flick
        prof.gyro.mode = GyroMode::Off;
        prof.gyro.flick_stick_enabled = true;
        let mut flick_inp = blank_input(1.008);
        flick_inp.rx = 1.0;
        flick_inp.ry = 0.0;
        let out_flick = mapper.process_frame(&flick_inp, &prof);
        assert!(out_flick.mouse_dx > 10.0);
        assert_eq!(out_flick.shaped_rs, (0.0, 0.0));
    }

    #[test]
    fn edge_paddles_toggle_modifier_swipe_lift_and_ps_chords() {
        let mut prof = ControllerProfile::default();
        prof.touchpad_mode = TouchpadMode::SwipeShortcuts;
        prof.set_binding(
            PhysicalButton::EdgePaddleRight,
            Some(ButtonBinding {
                target: RemapTarget::Keyboard(KeyTarget::Space),
                modifier: BindingModifier::Toggle,
            }),
        );

        let mut mapper = ProfileMapper::new();

        // 1. Press Edge Paddle-R -> latches Space ON
        let mut f1 = blank_input(0.010);
        f1.set_pressed(PhysicalButton::EdgePaddleRight, true);
        let o1 = mapper.process_frame(&f1, &prof);
        assert!(o1.desired_held_keys.contains(&KeyTarget::Space));

        // Release Edge Paddle-R -> Toggle keeps Space latched ON
        let f2 = blank_input(0.020);
        let o2 = mapper.process_frame(&f2, &prof);
        assert!(o2.desired_held_keys.contains(&KeyTarget::Space));

        // Press Edge Paddle-R a second time -> unlatches Space OFF
        let mut f3 = blank_input(0.030);
        f3.set_pressed(PhysicalButton::EdgePaddleRight, true);
        let o3 = mapper.process_frame(&f3, &prof);
        assert!(!o3.desired_held_keys.contains(&KeyTarget::Space));

        // 2. Swipe right across touchpad and lift finger -> emits MediaNext tap
        let mut s1 = blank_input(0.040);
        s1.touch[0] = TouchFinger {
            active: true,
            tracking_id: 1,
            raw_x: 200,
            raw_y: 500,
            norm_x: 0.15,
            norm_y: 0.50,
        };
        mapper.process_frame(&s1, &prof);

        let mut s2 = blank_input(0.060);
        s2.touch[0] = TouchFinger {
            active: true,
            tracking_id: 1,
            raw_x: 1600,
            raw_y: 500,
            norm_x: 0.85,
            norm_y: 0.50,
        };
        mapper.process_frame(&s2, &prof);

        let s3 = blank_input(0.080); // finger lifted
        let o_swipe = mapper.process_frame(&s3, &prof);
        assert_eq!(o_swipe.tapped_keys, vec![KeyTarget::MediaNext]);

        // 3. PS + D-Right chord emits NextProfile without leaking PS or D-Right to the game
        let mut c1 = blank_input(0.100);
        c1.set_pressed(PhysicalButton::Ps, true);
        c1.set_pressed(PhysicalButton::DRight, true);
        let o_chord = mapper.process_frame(&c1, &prof);
        assert_eq!(o_chord.chord_events, vec![EngineChordEvent::NextProfile]);
        assert!(!o_chord.active_virtual_buttons.contains(&PhysicalButton::Ps));
        assert!(!o_chord.active_virtual_buttons.contains(&PhysicalButton::DRight));

        // FIX #52: Releasing PS while still holding DRight must NOT leak DRight to the game
        let mut c2 = blank_input(0.116);
        c2.set_pressed(PhysicalButton::DRight, true);
        let o_held = mapper.process_frame(&c2, &prof);
        assert!(!o_held.active_virtual_buttons.contains(&PhysicalButton::DRight));

        // Once DRight is released and pressed normally again, DRight passes through
        let _ = mapper.process_frame(&blank_input(0.132), &prof);
        let mut c4 = blank_input(0.148);
        c4.set_pressed(PhysicalButton::DRight, true);
        let o_normal = mapper.process_frame(&c4, &prof);
        assert!(o_normal.active_virtual_buttons.contains(&PhysicalButton::DRight));
    }

    #[test]
    fn three_action_cycle_hits_every_step_and_l2_r2_set_press_bits() {
        let mut prof = ControllerProfile::default();
        prof.set_binding(
            PhysicalButton::EdgeFnRight,
            Some(ButtonBinding {
                target: RemapTarget::Passthrough,
                modifier: BindingModifier::Cycle {
                    sequence: vec![
                        RemapTarget::Keyboard(KeyTarget::E),
                        RemapTarget::Keyboard(KeyTarget::R),
                        RemapTarget::Keyboard(KeyTarget::F),
                    ],
                },
            }),
        );

        let mut mapper = ProfileMapper::new();
        let expected = [KeyTarget::E, KeyTarget::R, KeyTarget::F, KeyTarget::E];
        for (i, &exp_key) in expected.iter().enumerate() {
            let t = (i as f64) * 0.040 + 0.010;
            let mut down = blank_input(t);
            down.set_pressed(PhysicalButton::EdgeFnRight, true);
            let out = mapper.process_frame(&down, &prof);
            assert!(
                out.desired_held_keys.contains(&exp_key),
                "Cycle press {} expected {:?}, got {:?}",
                i + 1,
                exp_key,
                out.desired_held_keys
            );
            let _ = mapper.process_frame(&blank_input(t + 0.020), &prof);
        }

        // Verify L2/R2 analog pull sets digital press bits for diagnostics & QC
        let cal = auraforge_protocol::dualsense::ImuCalibration::default();
        let mut pkt = [0u8; 64];
        pkt[0] = 0x01;
        pkt[1..5].copy_from_slice(&[128, 128, 128, 128]);
        pkt[5] = 200; // L2
        pkt[6] = 220; // R2
        let ds_frame =
            auraforge_protocol::dualsense::parse_dualsense_input(&pkt, false, false, &cal).unwrap();
        let u = UnifiedPadInput::from_dualsense(&ds_frame, 1.0, Some(0.004));
        assert!(u.is_pressed(PhysicalButton::L2));
        assert!(u.is_pressed(PhysicalButton::R2));
    }

    #[test]
    fn multi_track_macro_timeline_executes_parallel_tracks_and_loop_modes() {
        use crate::profiles::{MacroTimeline, MacroTrackEvent};

        let mut prof = ControllerProfile::default();
        let mut tl = MacroTimeline::preset_quick_scope();
        tl.events.push(MacroTrackEvent {
            action: MacroEventAction::Keyboard(KeyTarget::Shift),
            start_ms: 0,
            duration_ms: 320,
        });
        prof.set_macro(PhysicalButton::EdgePaddleRight, Some(tl));

        let mut mapper = ProfileMapper::new();

        // 1. Tap EdgePaddleRight at t = 1.000s -> Track 1 L2 + Track 2 Shift start immediately
        let mut f_press = blank_input(1.000);
        f_press.set_pressed(PhysicalButton::EdgePaddleRight, true);
        let o0 = mapper.process_frame(&f_press, &prof);
        assert_eq!(o0.shaped_l2, 1.0);
        assert_eq!(o0.shaped_r2, 0.0);
        assert!(o0.desired_held_keys.contains(&KeyTarget::Shift));
        assert_eq!(o0.trigger_haptic_motors.0, 0);

        // 2. Release physical paddle at t = 1.180s (180 ms into OnceOnPress) -> L2 + R2 + Shift + 75% Rumble Cue overlap!
        let o_mid = mapper.process_frame(&blank_input(1.180), &prof);
        assert_eq!(o_mid.shaped_l2, 1.0);
        assert_eq!(o_mid.shaped_r2, 1.0);
        assert!(o_mid.desired_held_keys.contains(&KeyTarget::Shift));
        assert!(o_mid.trigger_haptic_motors.0 >= 185);

        // 3. After timeline finishes (t = 1.360s, 360 ms > 320 ms) -> all virtual outputs release cleanly
        let o_end = mapper.process_frame(&blank_input(1.360), &prof);
        assert_eq!(o_end.shaped_l2, 0.0);
        assert_eq!(o_end.shaped_r2, 0.0);
        assert!(o_end.desired_held_keys.is_empty());
        assert_eq!(o_end.trigger_haptic_motors, (0, 0));

        // 4. ToggleLoop mode: 1st press latches loop ON; 2nd press unlatches OFF
        let mut toggle_tl = MacroTimeline {
            name: "Toggle Loop Test".to_string(),
            play_mode: MacroPlayMode::ToggleLoop,
            loop_gap_ms: 50,
            events: vec![MacroTrackEvent {
                action: MacroEventAction::Keyboard(KeyTarget::E),
                start_ms: 0,
                duration_ms: 100,
            }],
        };
        toggle_tl.loop_gap_ms = 50; // cycle_period_ms == 150 ms
        prof.set_macro(PhysicalButton::EdgePaddleLeft, Some(toggle_tl));

        let mut t1 = blank_input(2.000);
        t1.set_pressed(PhysicalButton::EdgePaddleLeft, true);
        assert!(mapper.process_frame(&t1, &prof).desired_held_keys.contains(&KeyTarget::E));
        // Released at 2.160s (160 ms % 150 ms == 10 ms -> second loop iteration active!)
        assert!(
            mapper
                .process_frame(&blank_input(2.160), &prof)
                .desired_held_keys
                .contains(&KeyTarget::E)
        );
        // Second press at 2.180s -> stops ToggleLoop immediately
        let mut t2 = blank_input(2.180);
        t2.set_pressed(PhysicalButton::EdgePaddleLeft, true);
        assert!(mapper.process_frame(&t2, &prof).desired_held_keys.is_empty());
    }
}