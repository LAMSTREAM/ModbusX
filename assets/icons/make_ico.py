"""Regenerate icon.ico (Windows exe and installer icon) from icon.png.

icon.png is the 1024 px render of icon.svg (the same artwork as the Electron
app's build/icons). Each size is a Lanczos downscale of it, stored as PNG
inside the ico, which Windows Vista and later and NSIS 3 accept.

Run from anywhere with Pillow installed:  python assets/icons/make_ico.py
"""

from pathlib import Path

from PIL import Image

SIZES = [16, 24, 32, 48, 64, 128, 256]

here = Path(__file__).resolve().parent
src = Image.open(here / "icon.png").convert("RGBA")
src.save(here / "icon.ico", format="ICO", sizes=[(s, s) for s in SIZES])
