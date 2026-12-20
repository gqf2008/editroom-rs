#!/usr/bin/env bash
# Verifies CJK font fallback of the four interface languages on Linux: runs
# the real `editroom-app` (evidence build) under Xvfb inside the colima
# container once per language (`en`, `zh-Hans`, `zh-Hant`, `ja`), each with
# its own isolated settings file (`app.language`), grabs the real X11 window
# (`import -window <id>`, helpers in scripts/lib/x11-capture.sh) and checks
# the image is non-blank. The screenshots prove the CJK labels of every
# language render with real glyphs (no tofu boxes) on Linux (fonts-noto-cjk).
#
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-i18n-capture.sh
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-i18n-capture.sh docs/evidence/p2/i18n/linux
#   SKIP_SYNC=1 SKIP_BUILD=1 scripts/linux-i18n-capture.sh   # reuse the synced source + binary
#
# Needs: the colima VM and the `editroom-linux` builder container of
# scripts/linux-colima.sh (colima running; the script starts a stopped
# container). By default it rsyncs this worktree into
# <LINUX_DIR>/vm/src (like linux-colima.sh step 4) and builds
# `cargo build -p editroom-app --features evidence -j $CARGO_JOBS` inside the
# container (target <LINUX_DIR>/vm/target). Capture tools (imagemagick,
# x11-utils) and fonts-noto-cjk are installed in the container only when
# missing — the macOS host is never touched.
#
# Output (host OUT_DIR, default docs/evidence/p2/i18n/linux):
#   shot-<lang>.png             the real window per language (en/zh-Hans/zh-Hant/ja)
#   linux-i18n-capture.log      header, container/font info, xwininfo tree, app
#                               logs, signalstats (YMAX/YAVG), md5, verdict
# Exit code: 0 only when all four windows appeared and every grab is non-blank.
# Note: this script does NOT stop colima (the VM/container stay up for
# reuse); the caller runs `COLIMA_HOME=... colima stop` when done.

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
cd "$repo" || exit 1
out_dir="${1:-${OUT_DIR:-$repo/docs/evidence/p2/i18n/linux}}"
LINUX_DIR="${LINUX_DIR:-/Volumes/DataExt/tmp/editroom-linux}"
COLIMA_HOME="${COLIMA_HOME:-/Volumes/DataExt/tmp/colima}"
container="editroom-linux"
jobs="${CARGO_JOBS:-2}"

require_external_dir() { # <name> <path>
  local label="$1" raw="$2" real
  case "$raw" in
    *..*) echo "linux-i18n-capture: $label must not contain '..' (got $raw)" >&2; return 2 ;;
  esac
  case "$raw" in
    /Volumes/DataExt/*) ;;
    *) echo "linux-i18n-capture: $label must be under /Volumes/DataExt/ (got $raw)" >&2; return 2 ;;
  esac
  [ -d "$raw" ] || { echo "linux-i18n-capture: $label does not exist: $raw" >&2; return 2; }
  real="$(cd "$raw" && pwd -P)" || return 2
  case "$real" in
    /Volumes/DataExt/?*) ;;
    *) echo "linux-i18n-capture: $label resolves to $real, not strictly under /Volumes/DataExt/" >&2; return 2 ;;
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
  echo "linux-i18n-capture: colima is not running; start it first (scripts/linux-colima.sh)" >&2
  exit 2
fi
if ! docker inspect "$container" > /dev/null 2>&1; then
  echo "linux-i18n-capture: container $container is missing; run scripts/linux-colima.sh first" >&2
  exit 2
fi
if [ "$(docker inspect -f '{{.State.Running}}' "$container" 2> /dev/null)" != "true" ]; then
  echo "linux-i18n-capture: starting stopped container $container"
  docker start "$container" > /dev/null || { echo "linux-i18n-capture: docker start $container failed" >&2; exit 2; }
fi

if [ "${SKIP_SYNC:-0}" != "1" ]; then
  mkdir -p "$LINUX_DIR/vm/src"
  rsync -a --delete \
    --exclude '.git' --exclude 'target' --exclude '.media' --exclude '.worktrees' \
    ./ "$LINUX_DIR/vm/src/"
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-i18n-capture: rsync failed (exit $status)" >&2
    exit "$status"
  fi
fi

docker_env=(
  -e "CARGO_TARGET_DIR=$LINUX_DIR/vm/target"
  -e "CARGO_BUILD_JOBS=$jobs"
  -e "PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig"
  -e "HOME=/home/builder"
  -e "PATH=/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
)

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  echo "linux-i18n-capture: building editroom-app --features evidence in $container (-j $jobs)"
  docker exec "${docker_env[@]}" -w "$LINUX_DIR/vm/src" "$container" \
    cargo build -p editroom-app --features evidence -j "$jobs" \
    > "$LINUX_DIR/logs/i18n-build.log" 2>&1
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-i18n-capture: cargo build failed (exit $status; see $LINUX_DIR/logs/i18n-build.log)" >&2
    tail -20 "$LINUX_DIR/logs/i18n-build.log" >&2
    exit "$status"
  fi
fi

# Capture tools inside the container only (idempotent). fonts-noto-cjk is the
# Linux CJK font the app's FontFallbacks name (Noto Sans CJK SC/TC/JP).
if ! docker exec "$container" sh -c 'command -v import > /dev/null && command -v xwininfo > /dev/null && command -v ffmpeg > /dev/null' 2> /dev/null; then
  echo "linux-i18n-capture: installing imagemagick + x11-utils in $container"
  docker exec -u root "$container" bash -c \
    'DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends imagemagick x11-utils > /tmp/apt-i18n-tools.log 2>&1'
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-i18n-capture: apt-get install of imagemagick/x11-utils failed (exit $status)" >&2
    exit "$status"
  fi
fi
if ! docker exec "$container" sh -c 'fc-list :lang=zh family 2>/dev/null | grep -q "Noto Sans CJK" && fc-list :lang=ja family 2>/dev/null | grep -q "Noto Sans CJK"' 2> /dev/null; then
  echo "linux-i18n-capture: installing fonts-noto-cjk in $container"
  docker exec -u root "$container" bash -c \
    'DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends fonts-noto-cjk fontconfig > /tmp/apt-i18n-fonts.log 2>&1 && fc-cache -f > /dev/null 2>&1'
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-i18n-capture: apt-get install of fonts-noto-cjk failed (exit $status)" >&2
    exit "$status"
  fi
fi

head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
dirty="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
host_desc="macOS host: $(sw_vers -productName 2>/dev/null || echo macOS) $(sw_vers -productVersion 2>/dev/null || echo '') $(uname -m) ($(sysctl -n hw.model 2>/dev/null || echo unknown)); container on colima VM: $(docker exec "$container" sh -c '. /etc/os-release 2>/dev/null; printf "%s %s" "${PRETTY_NAME:-unknown}" "$(uname -srm)"' 2>/dev/null)"

stage="$LINUX_DIR/i18n-capture"
rm -rf "$stage"
mkdir -p "$stage"
raw_log="$stage/raw.log"
: > "$raw_log"

docker exec -i \
  -e CARGO_TARGET_DIR="$LINUX_DIR/vm/target" \
  -e BIN="$LINUX_DIR/vm/target/debug/editroom-app" \
  -e STAGE="$stage" \
  -e LINUX_DIR="$LINUX_DIR" \
  -e HOME=/home/builder \
  -e PATH="/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
  "$container" bash -s > "$raw_log" 2>&1 <<'REMOTE'
set -uo pipefail
src="$LINUX_DIR/vm/src"
[ -x "$BIN" ] || { echo "missing $BIN (run without SKIP_BUILD=1 first)"; exit 2; }
# shellcheck source=scripts/lib/x11-capture.sh
. "$src/scripts/lib/x11-capture.sh"
cd "$src" || exit 1

echo "--- fonts ---"
echo "fc-list :lang=zh: $(fc-list :lang=zh 2>/dev/null | wc -l | tr -d ' ') faces"
echo "fc-list :lang=ja: $(fc-list :lang=ja 2>/dev/null | wc -l | tr -d ' ') faces"
echo "Noto CJK families:"
fc-list 2>/dev/null | grep -o 'Noto Sans CJK [A-Z]*' | sort -u | sed 's/^/  /'

# The four launches run inside one virtual X server (Xvfb), each language
# with its own isolated settings file, sequentially (the window title is the
# same, so one app at a time and the existing-window filter keeps helpers out).
cat > "$STAGE/run.sh" <<'INNER'
set -uo pipefail
STAGE="$1"
BIN="$2"
src="$3"
# shellcheck source=scripts/lib/x11-capture.sh
. "$src/scripts/lib/x11-capture.sh"
cd "$src" || exit 1
if ! x11_require_display 2>/dev/null; then
  echo "no X display (DISPLAY=${DISPLAY:-unset})"
  exit 2
fi
fail=0
for lang in en zh-Hans zh-Hant ja; do
  dir="$STAGE/$lang"
  mkdir -p "$dir"
  settings="$dir/settings.json"
  printf '{\n  "app.language": "%s"\n}\n' "$lang" > "$settings"
  png="$dir/shot-$lang.png"
  applog="$dir/app-$lang.log"
  : > "$applog"
  existing="$(x11_window_ids "editroom-rs" | tr '\n' ' ')"
  EDITROOM_SETTINGS_PATH="$settings" "$BIN" --new > "$applog" 2>&1 &
  app=$!
  window_id="$(x11_wait_window_id "editroom-rs" 60 0.5 $existing)"
  echo "LANG $lang: pid=$app window=${window_id:-none}"
  if [ -z "${window_id:-}" ]; then
    echo "LANG $lang: FAIL no window (see app-$lang.log)"
    tail -5 "$applog"
    kill "$app" 2>/dev/null; wait "$app" 2>/dev/null
    fail=1
    continue
  fi
  # Let the first frame, fonts and layout settle.
  sleep 4
  echo "--- xwininfo -root -tree (head) [$lang] ---"
  xwininfo -root -tree 2>&1 | head -20
  grab_rc=0
  x11_grab_window "$window_id" "$png" || grab_rc=$?
  echo "LANG $lang: import_rc=$grab_rc"
  kill "$app" 2>/dev/null; wait "$app" 2>/dev/null
  echo "--- app log [$lang] ---"
  head -20 "$applog"
  if [ -s "$png" ]; then
    ymax="$(x11_ymax "$png")"
    yavg="$(x11_yavg "$png")"
    dims="$(identify -format '%wx%h' "$png" 2>/dev/null || echo unknown)"
    bytes="$(stat -c %s "$png" 2>/dev/null || echo 0)"
    md5="$(x11_file_md5 "$png")"
    if x11_nonblank "${ymax:-}"; then verdict=nonblank; else verdict=BLANK; fail=1; fi
    echo "LANG $lang: image $png ${dims} ${bytes} bytes md5=$md5 YMAX=${ymax:-?} YAVG=${yavg:-?} -> $verdict"
  else
    echo "LANG $lang: FAIL no image"
    fail=1
  fi
done
exit "$fail"
INNER
xvfb-run -a -s "-screen 0 1600x1000x24" bash "$STAGE/run.sh" "$STAGE" "$BIN" "$src"
exit $?
REMOTE
remote_status=$?

{
  echo "=== Linux i18n CJK window capture (Xvfb, colima container) — $(date '+%Y-%m-%dT%H:%M:%S%z') ==="
  echo "host: $host_desc"
  echo "HEAD: $head_sha (uncommitted files: $dirty)"
  echo "command: COLIMA_HOME=$COLIMA_HOME scripts/linux-i18n-capture.sh $out_dir"
  echo "note: per-language isolated settings file (EDITROOM_SETTINGS_PATH, app.language) — never the"
  echo "      user's real settings file; window grabbed with import -window <id> (scripts/lib/x11-capture.sh);"
  echo "      non-blank requires ffmpeg signalstats YMAX >= 32."
  echo
  cat "$raw_log"
  echo
  echo "--- summary ---"
} > "$out_dir/linux-i18n-capture.log"

verdict_all=NON-BLANK
for lang in en zh-Hans zh-Hant ja; do
  src_png="$stage/$lang/shot-$lang.png"
  if [ -f "$src_png" ]; then
    cp "$src_png" "$out_dir/shot-$lang.png"
    cp "$stage/$lang/app-$lang.log" "$out_dir/app-$lang.log"
    dims="$(sips -g pixelWidth -g pixelHeight "$out_dir/shot-$lang.png" 2>/dev/null | awk '/pixelWidth/ {w=$2} /pixelHeight/ {h=$2} END {print w "x" h}')"
    bytes="$(stat -f %z "$out_dir/shot-$lang.png" 2>/dev/null || echo 0)"
    line="$(grep -E "^LANG $lang: image " "$raw_log" | tail -1)"
    echo "$line -> docs/evidence copy ${dims} ${bytes} bytes" >> "$out_dir/linux-i18n-capture.log"
  else
    echo "LANG $lang: MISSING (no shot captured)" >> "$out_dir/linux-i18n-capture.log"
    verdict_all=FAIL
  fi
done
if [ "$remote_status" -ne 0 ]; then
  verdict_all=FAIL
fi
echo "verdict: $verdict_all" >> "$out_dir/linux-i18n-capture.log"

tail -8 "$out_dir/linux-i18n-capture.log"
echo "linux-i18n-capture: verdict=$verdict_all ($out_dir/linux-i18n-capture.log)"
if [ "$remote_status" -ne 0 ] || [ "$verdict_all" != "NON-BLANK" ]; then
  echo "linux-i18n-capture: FAILED" >&2
  exit 1
fi
exit 0
