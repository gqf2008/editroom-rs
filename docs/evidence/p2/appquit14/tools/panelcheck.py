#!/usr/bin/env python3
"""Checks that an unsaved-changes panel screenshot really shows the panel:
the centered overlay darkens the middle of the window and the changed area
sits in the central region (the card is ~480x126 pt at 2x Retina).
usage: panelcheck.py <before.png> <panel.png>"""
import sys
import numpy as np
from PIL import Image, ImageChops, ImageStat

before, panel = sys.argv[1], sys.argv[2]
a = Image.open(before).convert("RGB")
b = Image.open(panel).convert("RGB")
if a.size != b.size:
    print(f"FAIL size mismatch before={a.size} panel={b.size}")
    sys.exit(1)
w, h = a.size
ga = np.asarray(a.convert("L"), dtype=float)
gb = np.asarray(b.convert("L"), dtype=float)
cy0, cy1 = h // 2 - h // 8, h // 2 + h // 8
cx0, cx1 = w // 2 - w // 4, w // 2 + w // 4
center_a, center_b = ga[cy0:cy1, cx0:cx1].mean(), gb[cy0:cy1, cx0:cx1].mean()
full_a, full_b = ga.mean(), gb.mean()
diff = ImageChops.difference(a, b)
bbox = diff.getbbox()
diff_sum = np.asarray(diff).sum(axis=2)
changed = int((diff_sum > 10).sum())
# The card sits in the middle of the window; the titlebar may also change
# (e.g. a red-button press makes the window key), so the verdict is based on
# the darkened center and the number of changed pixels inside it.
center_changed = int((diff_sum[cy0:cy1, cx0:cx1] > 10).sum())
center_area = (cy1 - cy0) * (cx1 - cx0)
ok = (
    bbox is not None
    and center_a - center_b >= 5.0
    and center_changed >= center_area // 10
    and bbox[2] <= w - w // 8
    and bbox[3] <= h - 40
)
print(
    f"size={w}x{h} full_mean={full_a:.2f}->{full_b:.2f} "
    f"center_mean={center_a:.2f}->{center_b:.2f} drop={center_a-center_b:.2f} "
    f"changed_px={changed} center_changed={center_changed} diff_bbox={bbox} "
    f"verdict={'PASS' if ok else 'FAIL'}"
)
sys.exit(0 if ok else 1)
