"""
Core hardware, DualSense HID compositor, diagnostics, and emulation package.
"""

from __future__ import annotations
import os


def configure_sdl_environment() -> None:
    """
    Must be called BEFORE importing pygame anywhere in the application.
    Unlocks Sony PS4/PS5 Enhanced HID Reports, background polling, and rumble.
    """
    defaults = {
        "PYGAME_HIDE_SUPPORT_PROMPT": "1",
        "SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS": "1",
        "SDL_JOYSTICK_HIDAPI": "1",
        "SDL_JOYSTICK_HIDAPI_PS4": "1",
        "SDL_JOYSTICK_HIDAPI_PS5": "1",
        "SDL_JOYSTICK_HIDAPI_PS4_RUMBLE": "1",
        "SDL_JOYSTICK_HIDAPI_PS5_RUMBLE": "1",
        "SDL_JOYSTICK_ENHANCED_REPORTS": "1",
    }
    for key, val in defaults.items():
        os.environ.setdefault(key, val)


configure_sdl_environment()