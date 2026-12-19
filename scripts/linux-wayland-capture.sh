#!/usr/bin/env bash
# Wayland check inside the colima Linux container: opens the editroom-rs
# window on a HEADLESS Wayland compositor and records what happens.
#
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-wayland-capture.sh
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-wayland-capture.sh docs/evidence/p2/wave4-platform
#
# Compositors (installed in the container on demand; never the host):
#   1. cage (wlroots, headless backend: WLR_BACKENDS=headless) + grim
#      (wlr-screencopy): a real screenshot, judged non-blank with ffmpeg
#      signalstats (YMAX >= 32 — scripts/lib/x11-capture.sh);
#   2. weston --backend=headless-backend as the fallback: weston has no
#      screencopy protocol, so the evidence is the app's WAYLAND_DEBUG trace
#      (xdg_toplevel map + wl_buffer commit = the window is up and painting).
#
# Writes into OUT_DIR (default docs/evidence/p2/wave4-platform):
#   linux-wayland-capture.log   header, compositor/app logs, signalstats,
#                               md5, verdict
#   linux-wayland-demo.png     the cage screenshot when one was taken
# Exit code: 0 when the window painted on Wayland (screenshot non-blank, or
# at least the weston protocol trace shows a mapped buffer), 1 otherwise,
# 2 for setup problems (guard/VM/container).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
cd "$repo" || exit 1
out_dir="${1:-${OUT_DIR:-$repo/docs/evidence/p2/wave4-platform}}"
LINUX_DIR="${LINUX_DIR:-/Volumes/DataExt/tmp/editroom-linux}"
COLIMA_HOME="${COLIMA_HOME:-/Volumes/DataExt/tmp/colima}"
container="editroom-linux"

# Same external-dir guard as scripts/linux-xvfb-capture.sh: no `..`, real
# path strictly under /Volumes/DataExt/.
guard_rel() { # <label> <path>
  local label="$1" raw="$2" real
  case "$raw" in *..*) echo "linux-wayland: $label must not contain '..' (got $raw)" >&2; return 2 ;; esac
  case "$raw" in /Volumes/DataExt/*) ;; *) echo "linux-wayland: $label must be under /Volumes/DataExt/ (got $raw)" >&2; return 2 ;; esac
  [ -d "$raw" ] || { echo "linux-wayland: $label does not exist: $raw" >&2; return 2; }
  real="$(cd "$raw" && pwd -P)" || return 2
  case "$real" in /Volumes/DataExt/?*) ;; *) echo "linux-wayland: $label resolves to $real, not strictly under /Volumes/DataExt/" >&2; return 2 ;; esac
  printf '%s' "$real"
}

LINUX_DIR="$(guard_rel LINUX_DIR "$LINUX_DIR")" || exit 2
COLIMA_HOME="$(guard_rel COLIMA_HOME "$COLIMA_HOME")" || exit 2
export COLIMA_HOME
export DOCKER_HOST="unix://$COLIMA_HOME/default/docker.sock"
mkdir -p "$out_dir" "$LINUX_DIR/logs"
out_dir="$(cd "$out_dir" && pwd -P)"

if ! colima status > /dev/null 2>&1; then
  echo "linux-wayland: colima is not running; run scripts/linux-colima.sh first" >&2
  exit 2
fi
if ! docker inspect "$container" > /dev/null 2>&1; then
  echo "linux-wayland: container $container is missing; run scripts/linux-colima.sh first" >&2
  exit 2
fi

# Compositor + screencopy tooling in the container only (idempotent).
if ! docker exec "$container" sh -c 'command -v cage > /dev/null && command -v grim > /dev/null && command -v weston > /dev/null' 2> /dev/null; then
  echo "linux-wayland: installing cage, grim, weston in $container"
  docker exec -u root "$container" sh -c \
    'apt-get update > /tmp/apt-wayland.log 2>&1 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends cage grim weston >> /tmp/apt-wayland.log 2>&1'
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-wayland: apt-get install of cage/grim/weston failed (exit $status; see /tmp/apt-wayland.log in $container)" >&2
    exit "$status"
  fi
fi

head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
raw_log="$LINUX_DIR/logs/wayland-capture-raw.log"
shot="$LINUX_DIR/logs/wayland-shot.png"
rm -f "$shot" "$raw_log"

docker exec -i \
  -e BIN="$LINUX_DIR/vm/target/debug/editroom-app" \
  -e LINUX_DIR="$LINUX_DIR" \
  -e OUT_PNG="$shot" \
  -e HOME=/home/builder \
  -e PATH="/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
  "$container" bash -s > "$raw_log" 2>&1 <<'REMOTE'
set -uo pipefail
src="$LINUX_DIR/vm/src"
[ -x "$BIN" ] || { echo "missing $BIN (run scripts/linux-colima.sh first)"; exit 2; }
cd "$src" || exit 1
export XDG_RUNTIME_DIR=/tmp/xdg-wayland
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
unset DISPLAY

echo "=== cage (wlroots headless) + grim ==="
command -v cage > /dev/null && command -v grim > /dev/null || { echo "cage/grim missing"; exit 3; }
rm -f "$OUT_PNG"
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
  timeout 90 cage -d -- sh -c '
    export WAYLAND_DISPLAY
    "$BIN" --demo > /dev/null 2> "$LINUX_DIR/logs/wayland-app-cage.log" &
    app=$!
    sleep 4
    i=0
    while [ "$i" -lt 6 ]; do
      grim "$OUT_PNG" 2>> "$LINUX_DIR/logs/wayland-app-cage.log"
      sleep 2
      i=$((i + 1))
    done
    if kill -0 "$app" 2> /dev/null; then echo "app_alive_after_16s=1"; else echo "app_alive_after_16s=0"; fi
    kill "$app" 2> /dev/null
    wait "$app" 2> /dev/null
  ' > "$LINUX_DIR/logs/wayland-cage.log" 2>&1
echo "cage_rc=$?"
echo "--- cage log ---"
head -20 "$LINUX_DIR/logs/wayland-cage.log"
echo "--- app log under cage (tail) ---"
tail -5 "$LINUX_DIR/logs/wayland-app-cage.log" 2>/dev/null
if [ -f "$OUT_PNG" ]; then
  echo "--- screenshot ---"
  ls -l "$OUT_PNG"
  md5sum "$OUT_PNG"
  echo "--- signalstats ---"
  ffmpeg -hide_banner -loglevel info -i "$OUT_PNG" \
    -vf "signalstats,metadata=print:file=-" -an -f null - 2>/dev/null \
    | grep -E 'lavfi\.signalstats\.(YMIN|YAVG|YMAX|SATAVG)'
fi

echo "=== weston --backend=headless-backend ==="
command -v weston > /dev/null || { echo "weston missing"; exit 0; }
weston --backend=headless-backend --socket=wayland-weston --width=1600 --height=1000 \
  --idle-time=0 > "$LINUX_DIR/logs/weston.log" 2>&1 &
wpid=$!
sleep 3
WAYLAND_DISPLAY=wayland-weston WAYLAND_DEBUG=1 \
  timeout 20 "$BIN" --demo > /dev/null 2> "$LINUX_DIR/logs/wayland-app-weston.log" &
app=$!
sleep 12
if kill -0 "$app" 2> /dev/null; then echo "weston_app_alive_after_12s=1"; else echo "weston_app_alive_after_12s=0"; fi
kill "$app" 2> /dev/null
wait "$app" 2> /dev/null
kill "$wpid" 2> /dev/null
wait "$wpid" 2> /dev/null
echo "--- weston log (tail) ---"
tail -5 "$LINUX_DIR/logs/weston.log"
echo "--- wayland protocol trace (app) ---"
for probe in 'xdg_toplevel' 'wl_surface@[0-9]*\.commit' 'wl_buffer@[0-9]*' 'xdg_wm_base'; do
  printf '%-34s %s\n' "$probe" "$(grep -c -E "$probe" "$LINUX_DIR/logs/wayland-app-weston.log" 2>/dev/null || echo 0)"
done
echo "--- app log tail under weston (non-protocol lines) ---"
grep -v '^\[ *[0-9]*\.[0-9]*\]' "$LINUX_DIR/logs/wayland-app-weston.log" 2>/dev/null | tail -5
exit 0
REMOTE
remote_status=$?

ymax="$(awk -F= '/lavfi\.signalstats\.YMAX=/ { print $2; exit }' "$raw_log")"
yavg="$(awk -F= '/lavfi\.signalstats\.YAVG=/ { print $2; exit }' "$raw_log")"
cage_rc="$(awk -F= '/^cage_rc=/ { print $2; exit }' "$raw_log")"
toplevels="$(awk '/^xdg_toplevel/ { print $2; exit }' "$raw_log")"
commits="$(awk '/^wl_surface@.*\.commit/ { print $2; exit }' "$raw_log")"
buffers="$(awk '/^wl_buffer@/ { print $2; exit }' "$raw_log")"
verdict="FAIL"
if [ -f "$shot" ] && [ -n "$ymax" ] && awk -v y="$ymax" 'BEGIN { exit !(y >= 32) }'; then
  verdict="SCREENSHOT-NON-BLANK"
elif [ "${toplevels:-0}" -gt 0 ] && [ "${buffers:-0}" -gt 0 ]; then
  verdict="MAPPED-NO-SCREENSHOT"
fi

log="$out_dir/linux-wayland-capture.log"
{
  echo "=== Linux Wayland window capture — $(date '+%Y-%m-%dT%H:%M:%S%z') ==="
  echo "HEAD: $head_sha"
  echo "command: COLIMA_HOME=$COLIMA_HOME scripts/linux-wayland-capture.sh $out_dir"
  echo "note: headless compositors in the container; gpui 0.3.0 picks Wayland when WAYLAND_DISPLAY is set (DISPLAY unset)."
  echo
  cat "$raw_log"
  echo
  echo "--- summary ---"
  echo "cage_rc=${cage_rc:-?} screenshot=$( [ -f "$shot" ] && echo "yes ($yavg / YMAX=$ymax)" || echo none)"
  echo "weston trace: xdg_toplevel=${toplevels:-0} wl_surface.commit=${commits:-0} wl_buffer=${buffers:-0}"
  echo "verdict: $verdict"
} > "$log"
if [ -f "$shot" ]; then
  cp "$shot" "$out_dir/linux-wayland-demo.png"
fi
echo "linux-wayland-capture: cage_rc=${cage_rc:-?} YMAX=${ymax:-?} xdg_toplevel=${toplevels:-0} buffers=${buffers:-0} -> $verdict ($log)"
if [ "$remote_status" -ne 0 ] || [ "$verdict" = "FAIL" ]; then
  echo "linux-wayland-capture: FAILED" >&2
  exit 1
fi
exit 0
