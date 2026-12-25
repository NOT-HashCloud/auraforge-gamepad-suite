"""
Low-Level Hardware Bridges:
  - SDL2Bridge (Win32 in-memory module discovery, 64-bit safe ctypes)
  - Win32InputBridge (sub-pixel mouse accumulator, keyboard & media injection)
  - AudioToneTester (SDL2 device-routed stereo sweep for DualSense USB speaker)
  - WinMMMicMeter (48kHz stereo -> 16kHz mono auto-negotiating mic level meter)
  - HidHideManager & ProcessConflictScanner
  - Controller identification & authenticity database
"""

from __future__ import annotations

import array
import ctypes
import json
import math
import subprocess
import sys
import threading
import time
from pathlib import Path

from core import configure_sdl_environment

configure_sdl_environment()
import pygame

try:
    import pygame._sdl2.audio as sdl2_audio
    HAS_SDL2_AUDIO = True
except Exception:
    sdl2_audio = None
    HAS_SDL2_AUDIO = False

SDL_SENSOR_ACCEL = 1
SDL_SENSOR_GYRO = 2


class SDL2Bridge:
    """Binds to the exact SDL2 shared library already loaded in memory by pygame."""

    def __init__(self) -> None:
        self.lib = None
        self.loaded_path: str = "Not loaded"
        self._load_in_memory_sdl2()
        if self.lib is not None:
            self._bind_signatures()

    def _load_in_memory_sdl2(self) -> None:
        if sys.platform != "win32":
            return
        try:
            k32 = ctypes.windll.kernel32
            k32.GetCurrentProcess.restype = ctypes.c_void_p
            k32.GetModuleHandleW.argtypes = [ctypes.c_wchar_p]
            k32.GetModuleHandleW.restype = ctypes.c_void_p
            k32.GetModuleFileNameW.argtypes = [ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_uint32]
            k32.GetModuleFileNameW.restype = ctypes.c_uint32

            hmod = k32.GetModuleHandleW("SDL2.dll")
            if hmod:
                buf = ctypes.create_unicode_buffer(1024)
                k32.GetModuleFileNameW(hmod, buf, 1024)
                self.loaded_path = buf.value or "SDL2.dll"
                self.lib = ctypes.CDLL(self.loaded_path, handle=hmod)
                return

            enum_fn = getattr(k32, "K32EnumProcessModules", None)
            if enum_fn is None:
                enum_fn = ctypes.windll.psapi.EnumProcessModules
            enum_fn.argtypes = [
                ctypes.c_void_p,
                ctypes.POINTER(ctypes.c_void_p),
                ctypes.c_uint32,
                ctypes.POINTER(ctypes.c_uint32),
            ]
            enum_fn.restype = ctypes.c_int

            hproc = k32.GetCurrentProcess()
            mods = (ctypes.c_void_p * 512)()
            needed = ctypes.c_uint32(0)
            if enum_fn(hproc, mods, ctypes.sizeof(mods), ctypes.byref(needed)):
                count = min(512, needed.value // ctypes.sizeof(ctypes.c_void_p))
                buf = ctypes.create_unicode_buffer(1024)
                for i in range(count):
                    m = mods[i]
                    if m and k32.GetModuleFileNameW(m, buf, 1024):
                        full_p = buf.value
                        name_low = Path(full_p).name.lower()
                        if "sdl2" in name_low and not any(
                            sub in name_low for sub in ("mixer", "image", "ttf", "net", ".pyd")
                        ):
                            self.loaded_path = full_p
                            self.lib = ctypes.CDLL(full_p, handle=m)
                            return
        except Exception:
            pass

    def _bind(self, name: str, argtypes: list, restype) -> None:
        fn = getattr(self.lib, name, None)
        if fn is not None:
            fn.argtypes = argtypes
            fn.restype = restype

    def _bind_signatures(self) -> None:
        vp = ctypes.c_void_p
        self._bind("SDL_GetError", [], ctypes.c_char_p)
        self._bind("SDL_IsGameController", [ctypes.c_int], ctypes.c_int)
        self._bind("SDL_GameControllerOpen", [ctypes.c_int], vp)
        self._bind("SDL_GameControllerClose", [vp], None)
        self._bind("SDL_GameControllerFromInstanceID", [ctypes.c_int32], vp)
        self._bind("SDL_GameControllerHasSensor", [vp, ctypes.c_int], ctypes.c_int)
        self._bind("SDL_GameControllerSetSensorEnabled", [vp, ctypes.c_int, ctypes.c_int], ctypes.c_int)
        self._bind(
            "SDL_GameControllerGetSensorData",
            [vp, ctypes.c_int, ctypes.POINTER(ctypes.c_float), ctypes.c_int],
            ctypes.c_int,
        )
        self._bind("SDL_GameControllerHasLED", [vp], ctypes.c_int)
        self._bind("SDL_GameControllerSetLED", [vp, ctypes.c_uint8, ctypes.c_uint8, ctypes.c_uint8], ctypes.c_int)
        self._bind("SDL_GameControllerSendEffect", [vp, vp, ctypes.c_int], ctypes.c_int)
        self._bind("SDL_GameControllerGetVendor", [vp], ctypes.c_uint16)
        self._bind("SDL_GameControllerGetProduct", [vp], ctypes.c_uint16)
        self._bind("SDL_GameControllerGetFirmwareVersion", [vp], ctypes.c_uint16)
        self._bind("SDL_GameControllerGetSerial", [vp], ctypes.c_char_p)

    def get_error(self) -> str:
        if not self.lib or not hasattr(self.lib, "SDL_GetError"):
            return ""
        raw = self.lib.SDL_GetError()
        return raw.decode("utf-8", errors="ignore") if raw else ""

    def open_or_get_controller(self, device_index: int, instance_id: int) -> int | None:
        if not self.lib:
            return None
        ptr = None
        try:
            if hasattr(self.lib, "SDL_GameControllerFromInstanceID"):
                ptr = self.lib.SDL_GameControllerFromInstanceID(int(instance_id))
            if not ptr and hasattr(self.lib, "SDL_GameControllerOpen"):
                ptr = self.lib.SDL_GameControllerOpen(int(device_index))
        except Exception:
            ptr = None
        return ptr if ptr else None

    def enable_sensor(self, ptr: int | None, sensor_id: int) -> bool:
        if not ptr or not self.lib or not hasattr(self.lib, "SDL_GameControllerHasSensor"):
            return False
        try:
            if self.lib.SDL_GameControllerHasSensor(ptr, sensor_id):
                return self.lib.SDL_GameControllerSetSensorEnabled(ptr, sensor_id, 1) == 0
        except Exception:
            pass
        return False

    def read_sensor(self, ptr: int | None, sensor_id: int) -> tuple[float, float, float] | None:
        if not ptr or not self.lib or not hasattr(self.lib, "SDL_GameControllerGetSensorData"):
            return None
        try:
            buf = (ctypes.c_float * 3)()
            if self.lib.SDL_GameControllerGetSensorData(ptr, sensor_id, buf, 3) == 0:
                return (float(buf[0]), float(buf[1]), float(buf[2]))
        except Exception:
            pass
        return None

    def has_led(self, ptr: int | None) -> bool:
        if not ptr or not self.lib or not hasattr(self.lib, "SDL_GameControllerHasLED"):
            return False
        try:
            return bool(self.lib.SDL_GameControllerHasLED(ptr))
        except Exception:
            return False

    def set_led(self, ptr: int | None, r: int, g: int, b: int) -> bool:
        if not ptr or not self.lib or not hasattr(self.lib, "SDL_GameControllerSetLED"):
            return False
        try:
            return self.lib.SDL_GameControllerSetLED(ptr, r & 0xFF, g & 0xFF, b & 0xFF) == 0
        except Exception:
            return False

    def send_effect(self, ptr: int | None, payload: bytes) -> bool:
        if not ptr or not self.lib or not hasattr(self.lib, "SDL_GameControllerSendEffect"):
            return False
        try:
            buf = ctypes.create_string_buffer(payload, len(payload))
            return self.lib.SDL_GameControllerSendEffect(ptr, buf, len(payload)) == 0
        except Exception:
            return False

    def get_hardware_ids(self, ptr: int | None) -> dict[str, str | int]:
        out: dict[str, str | int] = {"vid": 0, "pid": 0, "fw": 0, "serial": "Unavailable"}
        if not ptr or not self.lib:
            return out
        try:
            if hasattr(self.lib, "SDL_GameControllerGetVendor"):
                out["vid"] = int(self.lib.SDL_GameControllerGetVendor(ptr))
            if hasattr(self.lib, "SDL_GameControllerGetProduct"):
                out["pid"] = int(self.lib.SDL_GameControllerGetProduct(ptr))
            if hasattr(self.lib, "SDL_GameControllerGetFirmwareVersion"):
                out["fw"] = int(self.lib.SDL_GameControllerGetFirmwareVersion(ptr))
            if hasattr(self.lib, "SDL_GameControllerGetSerial"):
                raw = self.lib.SDL_GameControllerGetSerial(ptr)
                if raw:
                    out["serial"] = raw.decode("utf-8", errors="ignore").strip() or "Unavailable"
        except Exception:
            pass
        return out


class Win32InputBridge:
    MOUSEEVENTF_MOVE = 0x0001
    MOUSEEVENTF_LEFTDOWN = 0x0002
    MOUSEEVENTF_LEFTUP = 0x0004
    MOUSEEVENTF_RIGHTDOWN = 0x0008
    MOUSEEVENTF_RIGHTUP = 0x0010
    MOUSEEVENTF_WHEEL = 0x0800
    KEYEVENTF_KEYUP = 0x0002

    VK_MAP: dict[str, int] = {
        "Space": 0x20, "Esc": 0x1B, "Enter": 0x0D, "Tab": 0x09, "F12": 0x7B,
        "Shift": 0x10, "Ctrl": 0x11, "Alt": 0x12,
        "W": 0x57, "A": 0x41, "S": 0x53, "D": 0x44, "E": 0x45, "R": 0x52,
        "Up": 0x26, "Down": 0x28, "Left": 0x25, "Right": 0x27,
        "VolMute": 0xAD, "VolDown": 0xAE, "VolUp": 0xAF,
        "MediaNext": 0xB0, "MediaPrev": 0xB1, "MediaPlay": 0xB3,
    }

    class _POINT(ctypes.Structure):
        _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]

    def __init__(self) -> None:
        self.available = False
        self._held_vks: set[int] = set()
        self._rem_x: float = 0.0
        self._rem_y: float = 0.0
        if sys.platform == "win32":
            try:
                self.u32 = ctypes.windll.user32
                self.u32.GetCursorPos.argtypes = [ctypes.POINTER(self._POINT)]
                self.u32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
                self.u32.mouse_event.argtypes = [
                    ctypes.c_uint, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_size_t
                ]
                self.u32.keybd_event.argtypes = [ctypes.c_uint8, ctypes.c_uint8, ctypes.c_uint, ctypes.c_size_t]
                self.u32.MapVirtualKeyW.argtypes = [ctypes.c_uint, ctypes.c_uint]
                self.u32.MapVirtualKeyW.restype = ctypes.c_uint
                self.available = True
            except Exception:
                self.available = False

    def move_relative_float(self, dx: float, dy: float) -> None:
        if not self.available:
            return
        self._rem_x += dx
        self._rem_y += dy
        ix, iy = int(self._rem_x), int(self._rem_y)
        if ix == 0 and iy == 0:
            return
        self._rem_x -= ix
        self._rem_y -= iy
        # Relative injected motion is seen by games that read Raw Input.
        # SetCursorPos only moved the desktop cursor, so Gyro Aim did nothing in-game.
        self.u32.mouse_event(self.MOUSEEVENTF_MOVE, ix, iy, 0, 0)

    def move_relative(self, dx: int, dy: int) -> None:
        self.move_relative_float(float(dx), float(dy))

    def set_left(self, down: bool) -> None:
        if self.available:
            self.u32.mouse_event(self.MOUSEEVENTF_LEFTDOWN if down else self.MOUSEEVENTF_LEFTUP, 0, 0, 0, 0)

    def set_right(self, down: bool) -> None:
        if self.available:
            self.u32.mouse_event(self.MOUSEEVENTF_RIGHTDOWN if down else self.MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0)

    def scroll(self, delta: int) -> None:
        if self.available and delta != 0:
            self.u32.mouse_event(self.MOUSEEVENTF_WHEEL, 0, 0, int(delta), 0)

    def set_key(self, key_name: str, down: bool) -> None:
        if not self.available or key_name not in self.VK_MAP:
            return
        vk = self.VK_MAP[key_name]
        if down and vk not in self._held_vks:
            self._held_vks.add(vk)
            self.u32.keybd_event(vk, self._scan(vk), 0, 0)
        elif not down and vk in self._held_vks:
            self._held_vks.discard(vk)
            self.u32.keybd_event(vk, self._scan(vk), self.KEYEVENTF_KEYUP, 0)

    _NO_SCAN_VKS = frozenset({0x25, 0x26, 0x27, 0x28, 0xAD, 0xAE, 0xAF, 0xB0, 0xB1, 0xB3})

    def _scan(self, vk: int) -> int:
        """Hardware scan code so scan-code / DirectInput games see remapped keys (was always 0).
        Arrow and media keys are 'extended' keys: keep 0 so they are not misread as letters."""
        if vk in self._NO_SCAN_VKS:
            return 0
        try:
            return int(self.u32.MapVirtualKeyW(vk, 0)) & 0xFF
        except Exception:
            return 0

    def tap_key(self, key_name: str) -> None:
        if self.available and key_name in self.VK_MAP:
            vk = self.VK_MAP[key_name]
            sc = self._scan(vk)
            self.u32.keybd_event(vk, sc, 0, 0)
            self.u32.keybd_event(vk, sc, self.KEYEVENTF_KEYUP, 0)

    def release_all(self) -> None:
        for vk in list(self._held_vks):
            try:
                self.u32.keybd_event(vk, self._scan(vk), self.KEYEVENTF_KEYUP, 0)
            except Exception:
                pass
        self._held_vks.clear()


class AudioToneTester:
    """Routes stereo test tones directly to the DualSense USB speaker/jack or chosen endpoint."""

    def __init__(self) -> None:
        self.status = "Audio Ready"
        self.selected_device: str = "Auto (Controller USB)"

    @staticmethod
    def list_output_devices() -> list[str]:
        if not HAS_SDL2_AUDIO:
            return []
        try:
            if not pygame.get_init():
                pygame.init()
            return list(sdl2_audio.get_audio_device_names(False))
        except Exception:
            return []

    def _resolve_target_device(self) -> str | None:
        devices = self.list_output_devices()
        if self.selected_device and self.selected_device not in ("Auto (Controller USB)", "System Default"):
            if self.selected_device in devices:
                return self.selected_device
        if self.selected_device == "System Default":
            return None
        for d in devices:
            low = d.lower()
            if any(k in low for k in ("wireless controller", "dualsense", "ps5", "ps4", "dualshock")):
                return d
        return None

    def play_stereo_test(self, family: str = "", bus: str = "") -> str:
        target = self._resolve_target_device()
        if target is None and family in ("PS4", "PS5") and bus == "BT" and self.selected_device == "Auto (Controller USB)":
            self.status = "USB Required: Windows disables DualSense/DS4 audio over Bluetooth"
            return self.status

        try:
            if pygame.mixer.get_init():
                pygame.mixer.quit()
            if target:
                pygame.mixer.init(frequency=48000, size=-16, channels=2, buffer=1024, devicename=target)
            else:
                pygame.mixer.init(frequency=48000, size=-16, channels=2, buffer=1024)

            sr = 48000
            seg_len = int(sr * 0.35)
            samples = array.array("h")
            for freq, l_gain, r_gain in [(440.0, 1.0, 0.0), (587.3, 0.0, 1.0), (523.3, 0.85, 0.85)]:
                for i in range(seg_len):
                    env = min(1.0, i / 750.0, (seg_len - i) / 750.0)
                    val = math.sin(2.0 * math.pi * freq * i / sr) * 15000.0 * env
                    samples.append(int(val * l_gain))
                    samples.append(int(val * r_gain))
            pygame.mixer.Sound(buffer=samples.tobytes()).play()
            dest_lbl = target if target else "PC Default Speakers (Controller USB audio not detected)"
            self.status = f"Playing L -> R -> Both on: {dest_lbl}"
        except Exception as exc:
            self.status = f"Audio error: {exc}"
        return self.status


class _WAVEFORMATEX(ctypes.Structure):
    _fields_ = [
        ("wFormatTag", ctypes.c_uint16), ("nChannels", ctypes.c_uint16),
        ("nSamplesPerSec", ctypes.c_uint32), ("nAvgBytesPerSec", ctypes.c_uint32),
        ("nBlockAlign", ctypes.c_uint16), ("wBitsPerSample", ctypes.c_uint16),
        ("cbSize", ctypes.c_uint16),
    ]


class _WAVEHDR(ctypes.Structure):
    _fields_ = [
        ("lpData", ctypes.c_void_p), ("dwBufferLength", ctypes.c_uint32),
        ("dwBytesRecorded", ctypes.c_uint32), ("dwUser", ctypes.c_size_t),
        ("dwFlags", ctypes.c_uint32), ("dwLoops", ctypes.c_uint32),
        ("lpNext", ctypes.c_void_p), ("reserved", ctypes.c_size_t),
    ]


class _WAVEINCAPSW(ctypes.Structure):
    _fields_ = [
        ("wMid", ctypes.c_uint16), ("wPid", ctypes.c_uint16),
        ("vDriverVersion", ctypes.c_uint32), ("szPname", ctypes.c_wchar * 32),
        ("dwFormats", ctypes.c_uint32), ("wChannels", ctypes.c_uint16),
        ("wReserved1", ctypes.c_uint16),
    ]


class WinMMMicMeter:
    """Live Windows WinMM microphone level meter with automatic 48kHz stereo negotiation."""

    CANDIDATE_FORMATS = [
        (48000, 2),
        (48000, 1),
        (44100, 2),
        (44100, 1),
        (16000, 1),
    ]

    def __init__(self) -> None:
        self.running = False
        self.level = 0.0
        self.peak = 0.0
        self.device_name = "Stopped"
        self.active_format = ""
        self.preferred_device: str = "Auto (Controller USB)"
        self._stop_evt = threading.Event()
        self._thread: threading.Thread | None = None

    @staticmethod
    def list_input_devices() -> list[tuple[int, str]]:
        if sys.platform != "win32":
            return []
        out: list[tuple[int, str]] = []
        try:
            winmm = ctypes.windll.winmm
            winmm.waveInGetNumDevs.restype = ctypes.c_uint
            winmm.waveInGetDevCapsW.argtypes = [ctypes.c_size_t, ctypes.POINTER(_WAVEINCAPSW), ctypes.c_uint]
            for i in range(winmm.waveInGetNumDevs()):
                caps = _WAVEINCAPSW()
                if winmm.waveInGetDevCapsW(i, ctypes.byref(caps), ctypes.sizeof(caps)) == 0:
                    out.append((i, caps.szPname.strip()))
        except Exception:
            pass
        return out

    def toggle(self, family: str = "", bus: str = "") -> None:
        self.stop() if self.running else self.start(family=family, bus=bus)

    def start(self, family: str = "", bus: str = "") -> None:
        if self.running or sys.platform != "win32":
            return
        self._stop_evt.clear()
        self.running = True
        self.peak = 0.0
        self._thread = threading.Thread(target=self._capture_loop, args=(family, bus), daemon=True)
        self._thread.start()

    def stop(self) -> None:
        self._stop_evt.set()
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=0.6)
        self.running = False
        self.level = 0.0
        self.device_name = "Stopped"

    def _capture_loop(self, family: str, bus: str) -> None:
        hwi = ctypes.c_void_p()
        winmm = None
        try:
            winmm = ctypes.windll.winmm
            winmm.waveInOpen.argtypes = [
                ctypes.POINTER(ctypes.c_void_p), ctypes.c_uint, ctypes.POINTER(_WAVEFORMATEX),
                ctypes.c_size_t, ctypes.c_size_t, ctypes.c_uint,
            ]
            winmm.waveInPrepareHeader.argtypes = [ctypes.c_void_p, ctypes.POINTER(_WAVEHDR), ctypes.c_uint]
            winmm.waveInAddBuffer.argtypes = [ctypes.c_void_p, ctypes.POINTER(_WAVEHDR), ctypes.c_uint]
            winmm.waveInStart.argtypes = [ctypes.c_void_p]
            winmm.waveInReset.argtypes = [ctypes.c_void_p]
            winmm.waveInUnprepareHeader.argtypes = [ctypes.c_void_p, ctypes.POINTER(_WAVEHDR), ctypes.c_uint]
            winmm.waveInClose.argtypes = [ctypes.c_void_p]

            devs = self.list_input_devices()
            dev_id = 0xFFFFFFFF
            chosen_name = "Windows Default Mic"
            found_ctrl_mic = False

            if self.preferred_device and self.preferred_device not in ("Auto (Controller USB)", "System Default"):
                for idx, nm in devs:
                    if nm == self.preferred_device:
                        dev_id, chosen_name, found_ctrl_mic = idx, nm, True
                        break
            elif self.preferred_device == "Auto (Controller USB)":
                for idx, nm in devs:
                    if any(k in nm.lower() for k in ("wireless controller", "dualsense", "ps5", "ps4", "dualshock")):
                        dev_id, chosen_name, found_ctrl_mic = idx, nm, True
                        break

            if not found_ctrl_mic and family in ("PS4", "PS5") and bus == "BT" and self.preferred_device == "Auto (Controller USB)":
                self.device_name = "USB Required for Controller Mic (BT active)"
                self.running = False
                return

            self.device_name = chosen_name

            opened_sr, opened_ch, last_err = 0, 0, 0
            for sr, ch in self.CANDIDATE_FORMATS:
                block_align = ch * 2
                fmt = _WAVEFORMATEX(1, ch, sr, sr * block_align, block_align, 16, 0)
                res = winmm.waveInOpen(ctypes.byref(hwi), dev_id, ctypes.byref(fmt), 0, 0, 0)
                if res == 0:
                    opened_sr, opened_ch = sr, ch
                    self.active_format = f"{sr}Hz {ch}ch"
                    break
                last_err = res

            if opened_sr == 0:
                self.device_name = f"Mic open failed (WinMM error {last_err})"
                self.running = False
                return

            n_int16 = int(opened_sr * 0.04) * opened_ch
            raw_buf = (ctypes.c_int16 * n_int16)()
            hdr = _WAVEHDR(lpData=ctypes.addressof(raw_buf), dwBufferLength=n_int16 * 2)
            winmm.waveInPrepareHeader(hwi, ctypes.byref(hdr), ctypes.sizeof(hdr))
            winmm.waveInStart(hwi)

            while not self._stop_evt.is_set():
                hdr.dwFlags &= ~0x00000001
                hdr.dwBytesRecorded = 0
                if winmm.waveInAddBuffer(hwi, ctypes.byref(hdr), ctypes.sizeof(hdr)) != 0:
                    break
                t0 = time.perf_counter()
                while not (hdr.dwFlags & 0x00000001) and not self._stop_evt.is_set():
                    if time.perf_counter() - t0 > 0.15:
                        break
                    time.sleep(0.008)
                if self._stop_evt.is_set():
                    break
                if hdr.dwBytesRecorded >= 4:
                    count = min(n_int16, hdr.dwBytesRecorded // 2)
                    step = max(1, opened_ch)
                    sq = sum((raw_buf[i] / 32768.0) ** 2 for i in range(0, count, step))
                    rms = math.sqrt(sq / max(1, count // step))
                    self.level = self.level * 0.30 + min(1.0, rms * 5.0) * 0.70
                    self.peak = max(self.peak, self.level)

            winmm.waveInReset(hwi)
            winmm.waveInUnprepareHeader(hwi, ctypes.byref(hdr), ctypes.sizeof(hdr))
            winmm.waveInClose(hwi)
        except Exception as exc:
            if hwi and winmm:
                try:
                    winmm.waveInReset(hwi)
                    winmm.waveInClose(hwi)
                except Exception:
                    pass
            self.device_name = f"Mic error: {exc}"
        finally:
            self.running = False
            self.level = 0.0


class HidHideManager:
    """Integrates with Nefarius HidHideCLI.exe to prevent double-input in games."""

    DEFAULT_PATHS = [
        Path(r"C:\Program Files\Nefarius Software Solutions\HidHide\x64\HidHideCLI.exe"),
        Path(r"C:\Program Files\Nefarius Software Solutions\HidHide\HidHideCLI.exe"),
    ]

    def __init__(self) -> None:
        self.cli_path: Path | None = next((p for p in self.DEFAULT_PATHS if p.exists()), None)
        self.cloaked_instances: set[str] = set()
        self.last_status: str = "HidHide Installed" if self.cli_path else "HidHide Not Installed (Optional)"
        self._restore_after_crash()

    @staticmethod
    def _state_file() -> Path | None:
        try:
            from core.settings import get_appdata_dir
            return get_appdata_dir() / "hidhide_state.json"
        except Exception:
            return None

    def _persist_state(self) -> None:
        sf = self._state_file()
        if sf is None:
            return
        try:
            if self.cloaked_instances:
                sf.write_text(json.dumps(sorted(self.cloaked_instances)), encoding="utf-8")
            elif sf.exists():
                sf.unlink()
        except Exception:
            pass

    def _restore_after_crash(self) -> None:
        """A crash while cloaked left the physical pad hidden from EVERY game (even after reboot). Undo it."""
        sf = self._state_file()
        if sf is None or not sf.exists() or not self.available:
            return
        try:
            leftovers = json.loads(sf.read_text(encoding="utf-8"))
        except Exception:
            leftovers = []
        if isinstance(leftovers, list) and leftovers:
            self.cloaked_instances = {str(x) for x in leftovers}
            self.uncloak_all()
            self.last_status = "Restored controller visibility left hidden by a previous session"
        else:
            try:
                sf.unlink()
            except Exception:
                pass

    @property
    def available(self) -> bool:
        return self.cli_path is not None

    def _run(self, *args: str) -> tuple[bool, str]:
        if not self.cli_path:
            return False, "HidHideCLI.exe not found"
        try:
            creation_flags = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)
            proc = subprocess.run(
                [str(self.cli_path), *args],
                capture_output=True,
                text=True,
                timeout=3.0,
                creationflags=creation_flags,
            )
            return proc.returncode == 0, (proc.stdout or proc.stderr).strip()
        except Exception as exc:
            return False, str(exc)

    @staticmethod
    def hid_path_to_instance_id(hid_path: str) -> str:
        p = hid_path.strip()
        if p.startswith("\\\\?\\"):
            p = p[4:]
        # Strip ONLY the trailing interface-class GUID. Bluetooth paths contain an earlier
        # '#{00001124-...}' service GUID, so splitting on the FIRST '#{' produced just "HID".
        if "#{" in p:
            p = p.rsplit("#{", 1)[0]
        return p.replace("#", "\\").upper()

    def cloak_device(self, hid_path: str) -> bool:
        if not self.available or not hid_path:
            return False
        exe_path = str(Path(sys.executable).resolve())
        self._run("--app-reg", exe_path)
        inst = self.hid_path_to_instance_id(hid_path)
        ok, msg = self._run("--dev-hide", inst)
        if ok:
            self.cloaked_instances.add(inst)
            self._persist_state()
            self._run("--cloak-on")
            self.last_status = f"Cloaked physical pad ({inst[:26]}..)"
            return True
        self.last_status = f"HidHide cloak failed: {msg[:40]}"
        return False

    def uncloak_all(self) -> None:
        if not self.available or not self.cloaked_instances:
            return
        for inst in list(self.cloaked_instances):
            self._run("--dev-unhide", inst)
        self._run("--cloak-off")
        self.cloaked_instances.clear()
        self._persist_state()
        self.last_status = "Uncloaked all devices"


def scan_conflicting_processes() -> list[str]:
    """Detects running apps that hijack controller HID reports."""
    if sys.platform != "win32":
        return []
    targets = {
        "steam.exe": "Steam (Steam Input)",
        "ds4windows.exe": "DS4Windows",
        "dsx.exe": "DSX",
        "dualsensex.exe": "DualSenseX",
        "inputmapper.exe": "InputMapper",
        "rewasd.exe": "reWASD",
    }
    found: set[str] = set()

    class _PROCESSENTRY32W(ctypes.Structure):
        _fields_ = [
            ("dwSize", ctypes.c_uint32), ("cntUsage", ctypes.c_uint32),
            ("th32ProcessID", ctypes.c_uint32), ("th32DefaultHeapID", ctypes.c_size_t),
            ("th32ModuleID", ctypes.c_uint32), ("cntThreads", ctypes.c_uint32),
            ("th32ParentProcessID", ctypes.c_uint32), ("pcPriClassBase", ctypes.c_long),
            ("dwFlags", ctypes.c_uint32), ("szExeFile", ctypes.c_wchar * 260),
        ]

    try:
        k32 = ctypes.windll.kernel32
        k32.CreateToolhelp32Snapshot.argtypes = [ctypes.c_uint32, ctypes.c_uint32]
        k32.CreateToolhelp32Snapshot.restype = ctypes.c_void_p
        snap = k32.CreateToolhelp32Snapshot(0x00000002, 0)
        if snap and snap != ctypes.c_void_p(-1).value:
            pe = _PROCESSENTRY32W()
            pe.dwSize = ctypes.sizeof(_PROCESSENTRY32W)
            if k32.Process32FirstW(ctypes.c_void_p(snap), ctypes.byref(pe)):
                while True:
                    nm = pe.szExeFile.lower()
                    if nm in targets:
                        found.add(targets[nm])
                    if not k32.Process32NextW(ctypes.c_void_p(snap), ctypes.byref(pe)):
                        break
            k32.CloseHandle(ctypes.c_void_p(snap))
    except Exception:
        pass
    return sorted(found)


OFFICIAL_DEVICES: dict[tuple[int, int], str] = {
    (0x054C, 0x0CE6): "Official Sony DualSense (PS5)",
    (0x054C, 0x0DF2): "Official Sony DualSense Edge (PS5)",
    (0x054C, 0x05C4): "Official Sony DualShock 4 v1 (PS4)",
    (0x054C, 0x09CC): "Official Sony DualShock 4 v2 (PS4)",
    (0x054C, 0x0BA0): "Official Sony DS4 USB Wireless Adapter",
    (0x045E, 0x028E): "Official Microsoft Xbox 360 Controller",
    (0x045E, 0x02EA): "Official Microsoft Xbox One S Controller",
    (0x045E, 0x0B12): "Official Microsoft Xbox Series X|S (USB)",
    (0x045E, 0x0B13): "Official Microsoft Xbox Series X|S (BT)",
    (0x045E, 0x0B00): "Official Microsoft Xbox Elite Series 2",
    (0x057E, 0x2009): "Official Nintendo Switch Pro Controller",
}


def parse_vid_pid_from_guid(guid: str) -> tuple[int, int]:
    try:
        if len(guid) >= 20:
            vid = int(guid[10:12] + guid[8:10], 16)
            pid = int(guid[18:20] + guid[16:18], 16)
            return vid, pid
    except Exception:
        pass
    return 0, 0


def inspect_authenticity(
    vid: int,
    pid: int,
    serial: str,
    family: str,
    board_rev: str = "",
    fw_ver: int = 0,
) -> tuple[str, str]:
    if (vid, pid) in OFFICIAL_DEVICES:
        label = OFFICIAL_DEVICES[(vid, pid)]
        extras = []
        if board_rev and board_rev != "Unknown":
            extras.append(board_rev)
        if fw_ver:
            extras.append(f"FW 0x{fw_ver:04X}")
        suffix = f" [{' | '.join(extras)}]" if extras else ""
        if family in ("PS4", "PS5") and serial == "Unavailable" and not fw_ver:
            return "WARN", f"{label} (VID/PID OK; Serial/FW hidden by OS)"
        return "PASS", f"{label}{suffix} ({vid:04X}:{pid:04X})"
    if vid == 0x054C:
        return "WARN", f"Sony VID 054C with uncommon PID {pid:04X} (Licensed / Clone)"
    if family in ("PS4", "PS5") and vid != 0:
        return "WARN", f"Non-Sony VID {vid:04X}:{pid:04X} (Third-Party / Clone {family})"
    if vid != 0:
        return "PASS", f"Third-Party / Generic HID ({vid:04X}:{pid:04X})"
    return "WARN", "VID/PID unavailable via current driver"


def detect_controller_family(name: str, guid: str) -> str:
    low, g = name.lower(), guid.lower()
    if "dualsense" in low or "ps5" in low or ("4c05" in g and ("e60c" in g or "f20d" in g)):
        return "PS5"
    if any(k in low for k in ("ps4", "dualshock", "wireless controller")) or (
        "4c05" in g and any(p in g for p in ("c405", "cc09", "a00b"))
    ):
        return "PS4"
    if any(k in low for k in ("xbox", "xinput", "360")):
        return "XBOX"
    if "switch" in low or "nintendo" in low or "7e05" in g:
        return "SWITCH"
    return "GENERIC"


def detect_connection_bus(guid: str, is_bt_hid: bool = False) -> str:
    if is_bt_hid:
        return "BT"
    prefix = guid[:4].lower()
    return "USB" if prefix == "0300" else ("BT" if prefix == "0500" else "HID")


def guess_button_label(family: str, idx: int, num_hats: int) -> str:
    if family == "PS5":
        return {
            0: "Cross", 1: "Circle", 2: "Square", 3: "Triangle",
            4: "Create", 5: "PS", 6: "Options", 7: "L3",
            8: "R3", 9: "L1", 10: "R1", 11: "D-Up",
            12: "D-Down", 13: "D-Left", 14: "D-Right",
            15: "TouchClk", 16: "MicMute",
            17: "Fn-L", 18: "Fn-R", 19: "Paddle-L", 20: "Paddle-R",
        }.get(idx, "")
    if family == "PS4":
        if num_hats == 0:
            return {
                0: "Cross", 1: "Circle", 2: "Square", 3: "Triangle",
                4: "Share", 5: "PS", 6: "Options", 7: "L3",
                8: "R3", 9: "L1", 10: "R1", 11: "D-Up",
                12: "D-Down", 13: "D-Left", 14: "D-Right", 15: "TouchClk",
            }.get(idx, "")
        return {
            0: "Square", 1: "Cross", 2: "Circle", 3: "Triangle",
            4: "L1", 5: "R1", 6: "L2", 7: "R2",
            8: "Share", 9: "Options", 10: "L3", 11: "R3", 12: "PS", 13: "TouchClk",
        }.get(idx, "")
    if family == "XBOX":
        return {
            0: "A", 1: "B", 2: "X", 3: "Y",
            4: "LB", 5: "RB", 6: "Back", 7: "Start",
            8: "LS", 9: "RS", 10: "Guide", 11: "Share",
        }.get(idx, "")
    return ""


def guess_axis_label(family: str, idx: int, is_trigger: bool) -> str:
    if family in ("PS4", "PS5"):
        return {0: "LX", 1: "LY", 2: "RX", 3: "RY", 4: "L2", 5: "R2"}.get(idx, f"AX{idx}")
    if family == "XBOX":
        return {0: "LX", 1: "LY", 2: "RX", 3: "RY", 4: "LT", 5: "RT"}.get(idx, f"AX{idx}")
    return f"TRG{idx}" if is_trigger else f"AX{idx}"