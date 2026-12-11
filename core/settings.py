"""
Persistent Application Settings Manager for AURAForge Gamepad Suite.
Stores thresholds, audio device preferences, driver options, theme, and UI layout.
"""

from __future__ import annotations

import json
import os
import shutil
import sys
from dataclasses import asdict, dataclass
from pathlib import Path


def get_appdata_dir() -> Path:
    if sys.platform == "win32":
        base = os.environ.get("APPDATA")
        if base:
            p = Path(base) / "AURAForge"
            p.mkdir(parents=True, exist_ok=True)
            legacy = Path(base) / "ControllerLab"
            if legacy.exists():
                for fname in ("settings.json", "ds4_profiles.json"):
                    src = legacy / fname
                    dst = p / fname
                    if src.exists() and not dst.exists():
                        try:
                            shutil.copy2(src, dst)
                        except Exception:
                            pass
            return p
    base_fallback = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    p = base_fallback / "controller_reports"
    p.mkdir(parents=True, exist_ok=True)
    return p


def get_default_reports_dir() -> Path:
    base = Path(sys.executable).parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    out = base / "controller_reports"
    out.mkdir(parents=True, exist_ok=True)
    return out


@dataclass
class AppSettings:
    chatter_gap_ms: float = 5.0
    chatter_max_hold_ms: float = 18.0
    stick_drift_warn_pct: float = 5.0
    stick_drift_fail_pct: float = 10.0
    gyro_drift_warn_dps: float = 1.5
    gyro_drift_fail_dps: float = 4.0
    preferred_speaker: str = "Auto (Controller USB)"
    preferred_mic: str = "Auto (Controller USB)"
    trigger_haptics_mode: str = "Balanced"
    auto_cloak_hidhide: bool = True
    reports_dir: str = ""
    auto_open_html_report: bool = True
    export_json: bool = True
    export_txt: bool = True
    ui_theme: str = "midnight"
    stick_chart_mode: str = "polar"
    compact_mode: bool = False
    ui_scale_pct: int = 100
    first_run_completed: bool = False

    def resolve_reports_dir(self) -> Path:
        if self.reports_dir:
            try:
                p = Path(self.reports_dir)
                p.mkdir(parents=True, exist_ok=True)
                return p
            except Exception:
                pass
        return get_default_reports_dir()

    @classmethod
    def load(cls) -> "AppSettings":
        cfg_file = get_appdata_dir() / "settings.json"
        if cfg_file.exists():
            try:
                raw = json.loads(cfg_file.read_text(encoding="utf-8"))
                if isinstance(raw, dict):
                    valid = set(cls.__dataclass_fields__.keys())
                    filtered = {k: v for k, v in raw.items() if k in valid}
                    inst = cls(**filtered)
                    if not inst.reports_dir:
                        inst.reports_dir = str(get_default_reports_dir())
                    return inst
            except Exception:
                pass
        inst = cls(reports_dir=str(get_default_reports_dir()))
        inst.save()
        return inst

    def save(self) -> None:
        try:
            cfg_file = get_appdata_dir() / "settings.json"
            cfg_file.write_text(json.dumps(asdict(self), indent=2), encoding="utf-8")
        except Exception:
            pass

    def update_from_dict(self, updates: dict) -> None:
        valid = set(self.__dataclass_fields__.keys())
        for k, v in updates.items():
            if k not in valid:
                continue
            cur = getattr(self, k)
            try:
                if isinstance(cur, bool):
                    setattr(self, k, bool(v))
                elif isinstance(cur, int):
                    setattr(self, k, int(v))
                elif isinstance(cur, float):
                    setattr(self, k, float(v))
                else:
                    setattr(self, k, str(v))
            except Exception:
                pass
        self.save()