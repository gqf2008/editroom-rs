#!/usr/bin/env bash
# Captures the real GPUI X11 window of `editroom-app --demo` under Xvfb inside
# the colima Linux container — the Linux counterpart of the window evidence that
# `scripts/smoke.sh` produces on macOS.
#
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-xvfb-capture.sh
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-xvfb-capture.sh docs/evidence/p2/wave3-platform
#
# Why a separate script: `scripts/smoke.sh` runs `editroom-app --demo --capture
# <png>`, and gpui 0.3.0's Linux platform does not implement
# `Window::render_to_image` (`render_to_image not implemented for this
# platform`), so that path cannot read a frame back on Linux. This script runs
# the same `--demo` window under Xvfb and captures the X root window with
# ImageMagick `import` (after checking `xwininfo -root -tree` for the window),
# then requires the image to be non-blank (ffmpeg signalstats: YMAX >= 32).
#
# Needs the VM/container from `scripts/linux-colima.sh` (colima running or
# stoppable, builder container `editroom-linux`, target binary already built).
# Installs `imagemagick` and `x11-utils` into the container on demand (container
# only; never the host). Writes into OUT_DIR (default
# docs/evidence/p2/wave3-platform):
#   linux-xvfb-capture.log   header (host + container + HEAD SHA + command),
#                            xwininfo tree, app log, signalstats, md5, verdict
#   linux-xvfb-demo.jpg      1600px JPEG of the captured PNG
# Exit code: 0 only when the window appeared and the capture is non-blank.

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
cd "$repo" || exit 1
out_dir="${1:-${OUT_DIR:-$repo/docs/evidence/p2/wave3-platform}}"
LINUX_DIR="${LINUX_DIR:-/Volumes/DataExt/tmp/editroom-linux}"
COLIMA_HOME="${COLIMA_HOME:-/Volumes/DataExt/tmp/colima}"
container="editroom-linux"

require_external_dir() { # <name> <path>
  local label="$1" raw="$2" real
  case "$raw" in
    *..*) echo "linux-xvfb-capture: $label must not contain '..' (got $raw)" >&2; return 2 ;;
  esac
  case "$raw" in
    /Volumes/DataExt/*) ;;
    *) echo "linux-xvfb-capture: $label must be under /Volumes/DataExt/ (got $raw)" >&2; return 2 ;;
  esac
  [ -d "$raw" ] || { echo "linux-xvfb-capture: $label does not exist: $raw" >&2; return 2; }
  real="$(cd "$raw" && pwd -P)" || return 2
  case "$real" in
    /Volumes/DataExt/?*) ;;
    *) echo "linux-xvfb-capture: $label resolves to $real, not strictly under /Volumes/DataExt/" >&2; return 2 ;;
  esac
  printf '%s' "$real"
}

LINUX_DIR="$(require_external_dir LINUX_DIR "$LINUX_DIR")" || exit 2
COLIMA_HOME="$(require_external_dir COLIMA_HOME "$COLIMA_HOME")" || exit 2
export COLIMA_HOME
export DOCKER_HOST="unix://$COLIMA_HOME/default/docker.sock"

mkdir -p "$out_dir" "$LINUX_DIR/logs"
out_dir="$(cd "$out_dir" && pwd -P)"

if ! colima status > /dev/null 2>&1; then
  echo "linux-xvfb-capture: colima is not running; run scripts/linux-colima.sh first" >&2
  exit 2
fi
if ! docker inspect "$container" > /dev/null 2>&1; then
  echo "linux-xvfb-capture: container $container is missing; run scripts/linux-colima.sh first" >&2
  exit 2
fi

# Capture tooling inside the container only (idempotent).
if ! docker exec "$container" sh -c 'command -v import > /dev/null && command -v xwininfo > /dev/null' 2> /dev/null; then
  echo "linux-xvfb-capture: installing imagemagick + x11-utils in $container"
  docker exec -u root "$container" bash -c \
    'DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends imagemagick x11-utils > /tmp/apt-xvfb-tools.log 2>&1'
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-xvfb-capture: apt-get install of imagemagick/x11-utils failed (exit $status)" >&2
    exit "$status"
  fi
fi

head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
dirty="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
host_desc="macOS host: $(sw_vers -productName 2>/dev/null || echo macOS) $(sw_vers -productVersion 2>/dev/null || echo '') $(uname -m) ($(sysctl -n hw.model 2>/dev/null || echo unknown)); container on colima VM: $(docker exec "$container" sh -c '. /etc/os-release 2>/dev/null; printf "%s %s" "${PRETTY_NAME:-unknown}" "$(uname -srm)"' 2>/dev/null)"

raw_log="$LINUX_DIR/logs/xvfb-capture-raw.log"
png="$LINUX_DIR/logs/xvfb-root.png"
rm -f "$png" "$raw_log"

docker exec -i \
  -e CARGO_TARGET_DIR="$LINUX_DIR/vm/target" \
  -e BIN="$LINUX_DIR/vm/target/debug/editroom-app" \
  -e OUT_PNG="$png" \
  -e APP_LOG="$LINUX_DIR/logs/xvfb-app.log" \
  -e LINUX_DIR="$LINUX_DIR" \
  -e HOME=/home/builder \
  -e PATH="/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
  "$container" bash -s > "$raw_log" 2>&1 <<'REMOTE'
set -uo pipefail
src="$LINUX_DIR/vm/src"
[ -x "$BIN" ] || { echo "missing $BIN (run scripts/linux-colima.sh first)"; exit 2; }
cd "$src" || exit 1
: > "$APP_LOG"
xvfb-run -a -s "-screen 0 1600x1000x24" bash -c '
  export DISPLAY
  "$BIN" --demo > "$APP_LOG" 2>&1 &
  APP=$!
  found=0
  for _ in $(seq 1 30); do
    if xwininfo -root -tree 2>/dev/null | grep -q "editroom-rs"; then found=1; break; fi
    sleep 0.5
  done
  echo "window_found=$found"
  echo "--- xwininfo -root -tree (head) ---"
  xwininfo -root -tree 2>&1 | head -30
  sleep 6
  import -window root "$OUT_PNG" 2>&1
  echo "import_rc=$?"
  kill "$APP" 2>/dev/null
  wait "$APP" 2>/dev/null
  echo "--- app log ---"
  head -30 "$APP_LOG"
'
rc=$?
echo "xvfb_run_rc=$rc"
if [ -f "$OUT_PNG" ]; then
  echo "--- image ---"
  ls -l "$OUT_PNG"
  md5sum "$OUT_PNG"
  echo "--- signalstats ---"
  /usr/local/bin/ffmpeg -hide_banner -loglevel info -i "$OUT_PNG" \
    -vf "signalstats,metadata=print:file=-" -an -f null - 2>/dev/null \
    | grep -E 'lavfi\.signalstats\.(YMIN|YAVG|YMAX|SATAVG|UAVG|VAVG)'
fi
exit "$rc"
REMOTE
remote_status=$?

ymax="$(awk -F= '/lavfi\.signalstats\.YMAX=/ {print $2; exit}' "$raw_log")"
yavg="$(awk -F= '/lavfi\.signalstats\.YAVG=/ {print $2; exit}' "$raw_log")"
window_found="$(awk -F= '/^window_found=/ {print $2; exit}' "$raw_log")"
verdict="FAIL"
if [ "$window_found" = "1" ] && [ -f "$png" ] && [ -n "$ymax" ] \
    && awk -v y="$ymax" 'BEGIN { exit !(y >= 32) }'; then
  verdict="NON-BLANK"
fi

jpg="$out_dir/linux-xvfb-demo.jpg"
dims="unknown"
if [ -f "$png" ]; then
  dims="$(sips -g pixelWidth -g pixelHeight "$png" 2>/dev/null | awk '/pixelWidth/ {w=$2} /pixelHeight/ {h=$2} END {print w "x" h}')"
  sips -s format jpeg -Z 1600 "$png" --out "$jpg" > /dev/null 2>&1
fi

log="$out_dir/linux-xvfb-capture.log"
{
  echo "=== Linux X11/Xvfb window capture — $(date '+%Y-%m-%dT%H:%M:%S%z') ==="
  echo "host: $host_desc"
  echo "HEAD: $head_sha (uncommitted files: $dirty)"
  echo "command: COLIMA_HOME=$COLIMA_HOME scripts/linux-xvfb-capture.sh $out_dir"
  echo "note: scripts/smoke.sh fails on Linux because gpui 0.3.0's Linux platform does not implement"
  echo "      Window::render_to_image ('render_to_image not implemented for this platform', exit 4)."
  echo "      This capture proves the real GPUI X11 window opens and paints under Xvfb instead."
  echo
  cat "$raw_log"
  echo
  echo "--- summary ---"
  echo "window: window_found=${window_found:-?} (must be 1 for a non-blank verdict)"
  echo "image: xvfb-root.png ${dims}, $(stat -f %z "$png" 2>/dev/null || echo 0) bytes"
  echo "signalstats: YMAX=${ymax:-?} YAVG=${yavg:-?} (non-blank requires window_found=1 and YMAX >= 32)"
  echo "1600px JPEG for the record: $(basename "$jpg") ($(stat -f %z "$jpg" 2>/dev/null || echo 0) bytes)"
  echo "verdict: $verdict"
} > "$log"

echo "linux-xvfb-capture: window_found=${window_found:-?} YMAX=${ymax:-?} YAVG=${yavg:-?} -> $verdict ($log)"
if [ "$remote_status" -ne 0 ] || [ "$verdict" != "NON-BLANK" ]; then
  echo "linux-xvfb-capture: FAILED" >&2
  exit 1
fi
exit 0
