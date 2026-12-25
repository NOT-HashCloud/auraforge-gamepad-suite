"""
AURAForge Gamepad Suite - Desktop Entry Point & JS-to-Python API Bridge.
"""

from __future__ import annotations

import os
import sys
import time
from dataclasses import asdict
from pathlib import Path


def _guard_windowed_stdio() -> None:
    if sys.stdout is None:
        sys.stdout = open(os.devnull, "w", encoding="utf-8")
    if sys.stderr is None:
        sys.stderr = open(os.devnull, "w", encoding="utf-8")


_guard_windowed_stdio()

from core import configure_sdl_environment

configure_sdl_environment()

import webview
from core.diagnostics import ControllerManager, log_runtime_error
from core.driver_setup import (
    check_hidhide_status,
    check_vigembus_status,
    check_webview2_status,
    install_or_download_driver,
)


PROFILE_EDIT_ACTIONS = {"ds4_update_profile", "ds4_set_remap", "ds4_remove_remap", "ds4_clear_remaps"}


def resolve_ui_index() -> Path:
    meipass = getattr(sys, "_MEIPASS", None)
    if meipass:
        cand = Path(meipass) / "ui" / "index.html"
        if cand.exists():
            return cand
    exe_cand = Path(sys.executable).parent / "ui" / "index.html"
    if getattr(sys, "frozen", False) and exe_cand.exists():
        return exe_cand
    internal_cand = Path(sys.executable).parent / "_internal" / "ui" / "index.html"
    if getattr(sys, "frozen", False) and internal_cand.exists():
        return internal_cand
    return Path(__file__).resolve().parent / "ui" / "index.html"


class DesktopApi:
    """JS-to-Python Bridge exposed as window.pywebview.api (all private attrs prefixed with _)."""

    def __init__(self, mgr: ControllerManager) -> None:
        self._mgr = mgr

    def get_state(self) -> dict:
        return self._mgr.get_ui_snapshot()

    def get_system_info(self) -> dict:
        vigem = check_vigembus_status()
        self._mgr._vigem_cache = vigem
        return {
            "audio_outputs": self._mgr.audio.list_output_devices(),
            "audio_inputs": [nm for _, nm in self._mgr.mic.list_input_devices()],
            "settings": asdict(self._mgr.settings),
            "drivers": {
                "vigembus": vigem,
                "hidhide": check_hidhide_status(),
                "webview2": check_webview2_status(),
            },
        }

    def install_driver(self, driver_key: str) -> dict:
        res = install_or_download_driver(driver_key)
        self._mgr._vigem_cache = check_vigembus_status()
        return res

    def complete_first_run(self) -> bool:
        self._mgr.settings.update_from_dict({"first_run_completed": True})
        return True

    def select_controller(self, idx: int) -> bool:
        with self._mgr._lock:
            if 0 <= int(idx) < len(self._mgr.joysticks):
                self._mgr.active_idx = int(idx)
        return True

    def refresh_controllers(self) -> bool:
        self._mgr.refresh_devices(force_reprobe=True)
        return True

    def update_settings(self, updates: dict) -> dict:
        if isinstance(updates, dict):
            self._mgr.settings.update_from_dict(updates)
            self._mgr.audio.selected_device = self._mgr.settings.preferred_speaker
            self._mgr.mic.preferred_device = self._mgr.settings.preferred_mic
        return asdict(self._mgr.settings)

    def open_reports_folder(self) -> bool:
        rep_dir = self._mgr.settings.resolve_reports_dir()
        if sys.platform == "win32":
            os.startfile(str(rep_dir))
        return True

    def export_debug_log(self) -> dict:
        path = self._mgr.export_system_debug_log()
        return {"ok": True, "path": path}

    def run_action(self, action: str, value=None) -> dict:
        """Exceptions used to vanish inside the WebView (debug=False); now they are logged and returned."""
        try:
            return self._run_action(action, value)
        except Exception as exc:
            log_runtime_error(f"run_action({action!r})")
            return {"ok": False, "message": f"{type(exc).__name__}: {exc}"}

    def _run_action(self, action: str, value=None) -> dict:
        # Audio work (mixer init, tone synthesis, mic thread join) takes 50-600 ms:
        # read what we need under the lock, then do the slow part WITHOUT stalling 1000 Hz polling.
        if action in ("audio_tone", "mic_toggle"):
            with self._mgr._lock:
                a_sess = self._mgr.active_session
                fam = a_sess.family if a_sess else ""
                bus = a_sess.bus if a_sess else ""
            if action == "audio_tone":
                msg = self._mgr.audio.play_stereo_test(family=fam, bus=bus)
                return {"ok": True, "message": msg}
            self._mgr.mic.toggle(family=fam, bus=bus)
            return {"ok": True}

        with self._mgr._lock:
            sess = self._mgr.active_session

            if not sess:
                return {"ok": False, "message": "No controller connected"}

            if action == "auto_self":
                sess.start_auto_test(guided_full=False)
            elif action == "guided_full":
                sess.start_auto_test(guided_full=True)
            elif action == "stop_auto":
                sess.stop_auto_test()
            elif action == "skip_auto":
                sess.skip_or_mark_stage(mark_failed=False)
            elif action == "fail_auto":
                sess.skip_or_mark_stage(mark_failed=True)
            elif action == "calib" and not sess.auto_active:
                sess.start_calibration()
            elif action == "rumble":
                sess.trigger_rumble()
            elif action == "wireless_haptic_test":
                msg = sess.trigger_wireless_haptic_test()
                return {"ok": True, "message": msg}
            elif action == "reprobe_transport":
                self._mgr.refresh_devices(force_reprobe=True)
            elif action == "rumble_yes":
                sess.confirm_rumble(True)
            elif action == "rumble_no":
                sess.confirm_rumble(False)
            elif action == "reset":
                sess.reset_stats()
            elif action == "export_report":
                sess.export_reports()
            elif action == "apply_rec_deadzone":
                sess.apply_recommended_deadzone_to_profile()
            elif action == "ps5_l2":
                sess.apply_ps5_triggers(l2=str(value))
            elif action == "ps5_r2":
                sess.apply_ps5_triggers(r2=str(value))
            elif action == "ps5_custom_trigger" and isinstance(value, dict):
                sess.apply_ps5_custom_trigger(
                    str(value.get("side", "L2")),
                    int(value.get("start", 40)),
                    int(value.get("force", 180)),
                )
            elif action == "led_mode":
                sess.set_led_mode(str(value))
            elif action == "custom_rgb" and isinstance(value, list) and len(value) == 3:
                sess.set_led_mode("Custom", custom_rgb=(int(value[0]), int(value[1]), int(value[2])))
            elif action == "player_leds":
                sess.apply_ps5_indicators(player_leds=int(value))
            elif action == "mic_led":
                sess.apply_ps5_indicators(mic_led=int(value))
            elif action == "toggle_mouse":
                sess.touch_mouse_enabled = not sess.touch_mouse_enabled
            elif action == "mouse_sens":
                sess.touch_mouse_sens = max(0.5, min(3.5, float(value)))
            elif action == "toggle_haptics":
                sess.trigger_haptics_enabled = not sess.trigger_haptics_enabled
                if not sess.trigger_haptics_enabled:
                    sess.stop_rumble_safe()
            elif action == "haptics_mode":
                self._mgr.settings.update_from_dict({"trigger_haptics_mode": str(value)})
            elif action == "ds4_toggle":
                sess.toggle_ds4_emulator()
            elif action == "ds4_select_profile":
                idx = int(value)
                if 0 <= idx < len(sess.ds4_profiles):
                    sess.ds4_prof_idx = idx
                    if sess.ds4_emu.active:
                        hid_p = sess.ds_comp.telemetry.device_path if sess.ds_comp.telemetry.connected else ""
                        sess.ds4_emu.start(sess.active_ds4_profile.output_mode, hid_p, self._mgr.settings.auto_cloak_hidhide)
                    sess._apply_ds4_lightbar(sess.active_ds4_profile)
            elif action == "ds4_new_profile":
                sess.create_ds4_profile(str(value or "Custom"))
            elif action == "ds4_dup_profile":
                sess.duplicate_ds4_profile()
            elif action == "ds4_del_profile":
                sess.delete_ds4_profile()
            elif action == "ds4_save_profiles":
                sess.save_ds4_profiles()
            elif action == "ds4_reset_profiles":
                sess.reset_ds4_profiles()
            elif action == "ds4_update_profile" and isinstance(value, dict):
                prof = sess.active_ds4_profile
                for k, v in value.items():
                    if hasattr(prof, k):
                        setattr(prof, k, v)
                if "output_mode" in value and sess.ds4_emu.active:
                    hid_p = sess.ds_comp.telemetry.device_path if sess.ds_comp.telemetry.connected else ""
                    sess.ds4_emu.start(prof.output_mode, hid_p, self._mgr.settings.auto_cloak_hidhide)
                if "lightbar_mode" in value:
                    sess._apply_ds4_lightbar(prof)
            elif action == "ds4_select_btn":
                sess.ds4_selected_btn = str(value)
            elif action == "ds4_toggle_listen_btn":
                sess.ds4_listen_physical_btn = not sess.ds4_listen_physical_btn
            elif action == "ds4_set_remap":
                target = str(value)
                prof = sess.active_ds4_profile
                if target == "Default (1:1)":
                    prof.remaps.pop(sess.ds4_selected_btn, None)
                else:
                    prof.remaps[sess.ds4_selected_btn] = target
            elif action == "ds4_remove_remap":
                sess.active_ds4_profile.remaps.pop(str(value), None)
            elif action == "ds4_clear_remaps":
                sess.active_ds4_profile.remaps.clear()

            if action in PROFILE_EDIT_ACTIONS:
                # Debounced autosave: the housekeeping thread writes ~0.8 s after the last edit.
                sess._profiles_dirty_since = time.perf_counter()

        return {"ok": True}


def main() -> None:
    _guard_windowed_stdio()
    mgr = ControllerManager()
    mgr.start_background_loop()
    api = DesktopApi(mgr)
    ui_path = resolve_ui_index()

    try:
        webview.create_window(
            title="AURAForge Gamepad Suite - Advanced Controller Architecture, Diagnostics & Virtual Mapping Engine",
            url=str(ui_path),
            js_api=api,
            width=1400,
            height=900,
            min_size=(1120, 740),
            background_color="#0b1120",
        )
        webview.start(debug=os.environ.get("AURAFORGE_DEBUG") == "1", http_server=True)
    finally:
        mgr.shutdown()


if __name__ == "__main__":
    main()