"""
Stage 1 Hardware Verification Script
Tests: SDL2Bridge in-memory binding, Direct DualSense HID (IMU, MAC, FW, BDM),
Atomic DualSenseCompositor (RGB + Adaptive Triggers + Rumble simultaneously),
USB Speaker routing, and 48kHz Stereo WinMM Mic Meter.
"""

from __future__ import annotations
import time
import pygame

from core.dualsense_hid import DualSenseCompositor, HAS_HIDAPI
from core.hardware import (
    AudioToneTester,
    HidHideManager,
    SDL2Bridge,
    WinMMMicMeter,
    scan_conflicting_processes,
)


def main() -> None:
    pygame.init()
    pygame.joystick.init()

    print("=" * 72)
    print("STAGE 1 HARDWARE VERIFICATION")
    print("=" * 72)

    # 1. Check packages, SDL2Bridge, HidHide, and conflicting apps
    sdl = SDL2Bridge()
    hh = HidHideManager()
    conflicts = scan_conflicting_processes()
    print(f"hidapi installed : {HAS_HIDAPI}")
    print(f"SDL2 DLL bound   : {sdl.loaded_path}")
    print(f"HidHide status   : {hh.last_status}")
    print(f"Conflicts found  : {conflicts or 'None'}")

    # 2. Check pygame joysticks + SDL2 controller pointer
    j_count = pygame.joystick.get_count()
    print(f"Pygame joysticks : {j_count}")
    sdl_ptr = None
    if j_count > 0:
        joy = pygame.joystick.Joystick(0)
        iid = joy.get_instance_id()
        sdl_ptr = sdl.open_or_get_controller(0, iid)
        print(f"  [0] {joy.get_name()} | GUID={joy.get_guid()} | SDL_Ptr={'OK' if sdl_ptr else 'NULL'}")

    # 3. Direct DualSense HID + Atomic Compositor Test
    print("-" * 72)
    ds = DualSenseCompositor(sdl_fallback=sdl)
    ds.attach_sdl_fallback(sdl, sdl_ptr)

    if ds.open():
        t = ds.telemetry
        print(f"Direct HID       : {ds.last_status}")
        print(f"Model / Board    : {t.model_name} | {t.board_revision}")
        print(f"MAC / Serial     : {t.mac_address}")
        print(f"HW / FW Version  : HW=0x{t.hw_version:08X} | FW=0x{t.fw_version:08X} ({t.build_date})")

        # Read 6-axis IMU for 1.5s
        print("\n[TEST 1] Reading 6-Axis IMU & Battery (tilt controller slightly)...")
        packets = 0
        t_end = time.perf_counter() + 1.5
        while time.perf_counter() < t_end:
            if ds.poll_input(time.perf_counter()):
                packets += 1
            time.sleep(0.005)
        print(f"  Packets read : {packets}")
        print(f"  Battery      : {t.battery_pct}% ({t.battery_state})")
        print(f"  Gyro (rad/s) : X={t.gyro_rad_s[0]:+.3f}, Y={t.gyro_rad_s[1]:+.3f}, Z={t.gyro_rad_s[2]:+.3f}")
        print(f"  Accel (m/s^2): X={t.accel_m_s2[0]:+.2f}, Y={t.accel_m_s2[1]:+.2f}, Z={t.accel_m_s2[2]:+.2f}")

        # Atomic Compositor test: Triggers + RGB + Rumble at the SAME time
        print("\n[TEST 2] Atomic Compositor: Setting L2=Weapon, R2=Resistance, LED=Red->Green->Blue + Rumble...")
        print("  -> Pull L2 & R2 now for 3 seconds (rumble should NOT wipe out trigger resistance)!")
        ds.set_adaptive_triggers(l2_mode="Weapon", r2_mode="Resistance")
        ds.set_leds(rgb=(255, 0, 0), player_leds=3, mic_led=1)
        ds.set_game_rumble(0.5, 0.5, 500)
        time.sleep(1.0)
        ds.set_leds(rgb=(0, 255, 0), player_leds=5, mic_led=2)
        ds.set_game_rumble(0.0, 0.7, 500)
        time.sleep(1.0)
        ds.set_leds(rgb=(0, 80, 255), player_leds=1, mic_led=0)
        time.sleep(1.0)
        ds.set_adaptive_triggers(l2_mode="Off", r2_mode="Off")
        ds.stop_rumble()
        print("  -> Reset triggers to Off and LED to Blue.")
    else:
        print(f"Direct HID failed: {ds.last_status}")

    # 4. Audio Speaker Routing Test
    print("-" * 72)
    audio = AudioToneTester()
    print(f"Audio Outputs    : {audio.list_output_devices()}")
    bus_str = "BT" if ds.telemetry.is_bluetooth else "USB"
    print(f"[TEST 3] Speaker : {audio.play_stereo_test(family='PS5', bus=bus_str)}")
    time.sleep(1.3)

    # 5. 48kHz Stereo WinMM Mic Meter Test
    print("-" * 72)
    mic = WinMMMicMeter()
    print(f"Audio Inputs     : {[name for _, name in mic.list_input_devices()]}")
    print("[TEST 4] Mic     : Listening for 2.5 seconds (speak or tap controller)...")
    mic.start(family="PS5", bus=bus_str)
    time.sleep(2.5)
    print(f"  Mic Device     : {mic.device_name}")
    print(f"  Negotiated Fmt : {mic.active_format}")
    print(f"  Peak Level     : {mic.peak * 100:.1f}%")
    mic.stop()

    ds.close()
    pygame.quit()
    print("=" * 72)
    print("STAGE 1 TEST FINISHED")


if __name__ == "__main__":
    main()