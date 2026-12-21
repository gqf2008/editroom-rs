#!/usr/bin/env python3
"""Non-blank check for the on-screen i18n panel captures: per PNG prints
size, pixel dimensions, 8-bit grayscale mean (YAVG) and distinct colours."""
import sys
from pathlib import Path
from PIL import Image

out = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).resolve().parent)
total = 0
for png in sorted(out.glob("*.png")):
    img = Image.open(png).convert("RGB")
    gray = img.convert("L")
    hist = gray.histogram()
    n = sum(hist)
    yavg = sum(i * c for i, c in enumerate(hist)) / n
    colors = len(img.getcolors(maxcolors=1 << 24) or [])
    total += png.stat().st_size
    print(f"{png.name}\t{img.width}x{img.height}\t{png.stat().st_size} B\tYAVG={yavg:.1f}\tcolors={colors}")
print(f"total={total} bytes")
