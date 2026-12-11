"""
Optional helper: Pre-downloads official Nefarius ViGEmBus & HidHide installers
into ./drivers/ so PyInstaller and Inno Setup can bundle them for 100% offline PCs.
"""

from __future__ import annotations
import urllib.request
from pathlib import Path
from core.driver_setup import VIGEMBUS_URL, HIDHIDE_URL

DRIVERS_DIR = Path(__file__).resolve().parent / "drivers"


def main() -> None:
    DRIVERS_DIR.mkdir(exist_ok=True)
    targets = [
        ("ViGEmBus_Setup.exe", VIGEMBUS_URL),
        ("HidHide_Setup.exe", HIDHIDE_URL),
    ]
    for fname, url in targets:
        dest = DRIVERS_DIR / fname
        if dest.exists() and dest.stat().st_size > 100_000:
            print(f"  [SKIP] Already downloaded: {dest.name} ({dest.stat().st_size:,} bytes)")
            continue
        print(f"  [DOWN] Downloading {fname} from {url} ...")
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "ControllerLab-Builder/1.0"})
            with urllib.request.urlopen(req, timeout=30) as resp:
                dest.write_bytes(resp.read())
            print(f"  [OK]   Saved {dest} ({dest.stat().st_size:,} bytes)")
        except Exception as exc:
            print(f"  [WARN] Could not download {fname}: {exc}")


if __name__ == "__main__":
    main()
