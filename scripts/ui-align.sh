#!/usr/bin/env bash
# UI-alignment evidence: build the app, capture it at the reference's logical
# size, and put the original screenshot and our render side by side, whole
# window and per region, into docs/evidence/ui-alignment/.
#
# The reference is the original app's screenshot (Editroom repo,
# docs/screenshot.webp, 2000x1191 px; the window it shows is 1714x1021 pt, so
# the screenshot is ~1.167 px/pt). This machine's display clamps the capture
# to its own logical size (1470x923 pt on the machine the evidence came from),
# so the region boxes below read the *actual* capture size instead of
# assuming the clamp, and the reference is scaled to the same width for the
# whole-window pair.
#
# Requirements: Rust/GPUI build prerequisites (AGENTS.md §11), ffmpeg (to
# convert the reference webp), and Python 3 with Pillow (`python3 -c 'import
# PIL'`). The capture needs the demo media: run
# `scripts/gen-demo-media.sh` once (git-ignored test data).
#
#   scripts/ui-align.sh            build + capture + write the evidence dir
#   UI_ALIGN_REF=/path/ref.png scripts/ui-align.sh   another reference image
#   CARGO_JOBS=4 scripts/ui-align.sh                limit the build jobs (default 8)
#
# Generated comparison images are checked in; the raw full-size captures are
# kept in the cargo target dir, not the repo.

set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-8}"
# Default: the sibling Editroom checkout next to the main repository (the
# parent of the git common dir, so it works from a linked worktree too);
# override with UI_ALIGN_REF.
common="$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)"
main_root="$(cd "$(dirname "$common")" && pwd)"
ref="${UI_ALIGN_REF:-$(cd "$main_root/.." && pwd)/Editroom/docs/screenshot.webp}"
if [ ! -f "$ref" ]; then
  echo "UI-ALIGN FAIL: reference screenshot not found: $ref (set UI_ALIGN_REF)" >&2
  exit 1
fi
out="docs/evidence/ui-alignment"
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/ui-align"
mkdir -p "$work" "$out"

cargo build -p editroom-app --features evidence -j "$jobs"

png="$work/app.png"
rm -f "$png"
status=0
"$target_dir/debug/editroom-app" --demo --capture "$png" --size 1714x1021 || status=$?
if [ "$status" -ne 0 ]; then
  echo "UI-ALIGN FAIL: capture exit $status" >&2
  exit "$status"
fi
if [ ! -f "$png" ]; then
  echo "UI-ALIGN FAIL: capture reported success but $png is missing" >&2
  exit 1
fi

ffmpeg -y -loglevel error -i "$ref" "$work/ref.png"

python3 - "$work" "$out" <<'PY'
import sys
from PIL import Image

work, out = sys.argv[1], sys.argv[2]
app_raw = Image.open(f"{work}/app.png").convert("RGB")
ref_img = Image.open(f"{work}/ref.png").convert("RGB")

# GPUI captures at the display's device scale (2x on this machine, so the
# 1470x923 pt window arrives as 2940x1846 px). Derive the logical size from
# the capture itself: anything wider than the requested 1714 pt is the 2x
# backbuffer.
logical_scale = 2 if app_raw.size[0] > 1714 else 1
app = app_raw.resize(
    (app_raw.size[0] // logical_scale, app_raw.size[1] // logical_scale),
    Image.LANCZOS,
)
app_w, app_h = app.size
print(f"UI-ALIGN: capture {app_raw.size[0]}x{app_raw.size[1]} px → {app_w}x{app_h} pt")

# Logical windows: the reference is 1714x1021 pt; our capture is clamped to
# whatever logical size the display gave us. The whole-window pair scales
# both to the same width (the heights follow their own aspect).
ref_w = app_w
ref_scaled = ref_img.resize(
    (ref_w, round(ref_img.size[1] * ref_w / ref_img.size[0])), Image.LANCZOS
)

gap = 12
combo = Image.new("RGB", (app_w, ref_scaled.size[1] + app_h + gap), (60, 60, 60))
combo.paste(ref_scaled, (0, 0))
combo.paste(app, (0, ref_scaled.size[1] + gap))
combo.save(f"{out}/window.png")

# Region boxes in logical pt. Reference (1714x1021, measured on the
# screenshot): title bar 52, upper row 52..659 (transport 76 at 583..659),
# splitter, toolbar 660..704 (44 + hairline), tracks 705..1021.
# Ours (app_w x app_h): title bar 52, timeline 360 (toolbar 44 + 1 hairline)
# + 1 splitter, transport 76 inside the viewer column.
upper_bottom = app_h - 360 - 1
transport_top = upper_bottom - 76
timeline_top = upper_bottom + 1
toolbar_end = timeline_top + 44
body_top = toolbar_end + 1

regions = {
    "titlebar":  ((0, 0, 1714, 52), (0, 0, app_w, 52)),
    "media":     ((0, 52, 252, 659), (0, 52, 252, upper_bottom)),
    "viewer":    ((252, 52, 1394, 583), (252, 52, app_w - 320, transport_top)),
    "transport": ((252, 583, 1394, 659), (252, transport_top, app_w - 320, upper_bottom)),
    "inspector": ((1394, 52, 1714, 659), (app_w - 320, 52, app_w, upper_bottom)),
    "toolbar":   ((0, 660, 1714, 704), (0, timeline_top, app_w, toolbar_end)),
    "tracks":    ((0, 705, 1714, 1021), (0, body_top, app_w, app_h)),
}
ref_sx = ref_img.size[0] / 1714.0
ref_sy = ref_img.size[1] / 1021.0

for name, (rbox, abox) in regions.items():
    rl = ref_img.crop(
        (
            int(rbox[0] * ref_sx),
            int(rbox[1] * ref_sy),
            int(rbox[2] * ref_sx),
            int(rbox[3] * ref_sy),
        )
    )
    al = app.crop(
        (int(abox[0]), int(abox[1]), int(abox[2]), int(abox[3]))
    )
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
