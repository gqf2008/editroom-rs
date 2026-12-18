#!/usr/bin/env bash
# UI-alignment evidence: build the app, capture it at the reference's logical
# size, and put the original screenshot and our render side by side, whole
# window and per region, into docs/evidence/ui-alignment/.
#
# The reference is the original app's screenshot (Editroom repo,
# docs/screenshot.webp, 2000x1191 px at ~1.167 px/pt → a 1714x1021 pt
# window). This machine's display clamps the capture to 1470x923 pt, so the
# reference is centre-cropped to the same aspect before pairing; the crops
# compare the same regions at the same output size.
#
#   scripts/ui-align.sh            build + capture + write the evidence dir
#
# Generated comparison images are checked in; the raw full-size captures are
# kept in the cargo target dir, not the repo.

set -euo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
jobs="${CARGO_JOBS:-4}"
ref="${UI_ALIGN_REF:-/Volumes/DataExt/GitHub/Editroom/docs/screenshot.webp}"
out="docs/evidence/ui-alignment"
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/ui-align"
mkdir -p "$work" "$out"

cargo build -p editroom-app --features evidence -j "$jobs"

png="$work/app.png"
"$target_dir/debug/editroom-app" --capture "$png" --size 1714x1021
status=$?
if [ "$status" -ne 0 ]; then
  echo "UI-ALIGN FAIL: capture exit $status"
  exit "$status"
fi

ffmpeg -y -loglevel error -i "$ref" "$work/ref.png"

python3 - "$work" "$out" <<'PY'
import sys
from PIL import Image

work, out = sys.argv[1], sys.argv[2]
app = Image.open(f"{work}/app.png")            # ours, 2x device pixels
ref = Image.open(f"{work}/ref.png")            # the original screenshot

# Logical windows: the reference is 1714x1021 pt (2000px at ~1.167 px/pt);
# our capture clamps to 1470x923 pt on this display. The whole-window pair
# scales both to the same width (the heights follow their own aspect: our
# window is shorter, so the timeline sits that much higher). Region pairs
# crop each image by its own layout and scale both to the same width.
app = app.resize((1470, 923), Image.LANCZOS)
ref_w = 1470
ref = ref.resize((ref_w, round(ref.size[1] * ref_w / ref.size[0])), Image.LANCZOS)

gap = 12
combo = Image.new("RGB", (1470, ref.size[1] + app.size[1] + gap), (60, 60, 60))
combo.paste(ref, (0, 0))
combo.paste(app, (0, ref.size[1] + gap))
combo.save(f"{out}/window.png")

# Regions in logical pt: (x0, y0, x1, y1) for the reference (1714x1021) and
# for our window (1470x923). Both crop the same UI structures.
regions = {
    "titlebar":  ((0, 0, 1714, 52), (0, 0, 1470, 52)),
    "media":     ((0, 52, 252, 680), (0, 52, 252, 562)),
    "viewer":    ((252, 52, 1394, 562), (252, 52, 1150, 562)),
    "transport": ((252, 562, 1394, 680), (252, 480, 1150, 562)),
    "inspector": ((1394, 52, 1714, 680), (1150, 52, 1470, 562)),
    "toolbar":   ((0, 680, 1714, 760), (0, 562, 1470, 626)),
    "tracks":    ((0, 760, 1714, 1021), (0, 626, 1470, 923)),
}
ref_sx = ref.size[0] / 1714.0
ref_sy = ref.size[1] / 1021.0
app_sx = 1470 / 1470.0
app_sy = 923 / 923.0

for name, (rbox, abox) in regions.items():
    rl = ref.crop((int(rbox[0] * ref_sx), int(rbox[1] * ref_sy), int(rbox[2] * ref_sx), int(rbox[3] * ref_sy)))
    al = app.crop((int(abox[0] * app_sx), int(abox[1] * app_sy), int(abox[2] * app_sx), int(abox[3] * app_sy)))
    w = 980
    rh = round(rl.size[1] * w / rl.size[0])
    ah = round(al.size[1] * w / al.size[0])
    rl = rl.resize((w, rh), Image.LANCZOS)
    al = al.resize((w, ah), Image.LANCZOS)
    pair = Image.new("RGB", (w, rh + ah + gap), (60, 60, 60))
    pair.paste(rl, (0, 0))
    pair.paste(al, (0, rh + gap))
    pair.save(f"{out}/{name}.png")
print(f"UI-ALIGN OK: comparisons in {out}/")
PY
