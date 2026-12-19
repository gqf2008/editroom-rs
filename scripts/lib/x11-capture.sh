# shellcheck shell=bash
# Sourced by scripts/smoke.sh and the E2E scripts on Linux: X11 evidence
# helpers for the platform where gpui 0.3.0 cannot read a frame back.
#
# gpui 0.3.0's Linux platform does not implement `Window::render_to_image`
# (`render_to_image not implemented for this platform`, gpui-0.3.0/src/
# platform.rs:1552), so `editroom-app --capture <png>` and the script driver's
# `shot` step cannot produce a PNG there. The window itself opens and paints
# under X11 (Xvfb included), so the evidence comes from the X server instead:
# wait for the window with `xwininfo`, grab the root window with ImageMagick
# `import`, and judge the grab non-blank with ffmpeg `signalstats` — the same
# measure and threshold scripts/linux-xvfb-capture.sh established
# (YMAX >= 32 on the 16..235 limited-range scale).
#
# Tools (Linux packages): x11-utils (xwininfo), imagemagick (import), any
# ffmpeg CLI. scripts/linux-colima.sh installs them in the container; nothing
# here touches the macOS host, which keeps the Metal read-back path.
#
# Every function prints diagnostics to stderr only; stdout stays the
# caller's.

# Brightest pixel a grab needs (ffmpeg signalstats YMAX; 16 is black, 235 is
# white on the limited-range scale). An empty root window reads 16.
X11_YMAX_MIN=32

# x11_capture_tools — prints the missing tools, one per line.
x11_capture_tools() {
  local tool
  for tool in import xwininfo ffmpeg; do
    command -v "$tool" > /dev/null 2>&1 || printf '%s\n' "$tool"
  done
}

# x11_require_display — fails (return 1) when no X server is reachable.
x11_require_display() {
  if [ -z "${DISPLAY:-}" ]; then
    echo "x11-capture: DISPLAY is not set (run under Xvfb: xvfb-run -a <script>)" >&2
    return 1
  fi
  if ! xwininfo -root > /dev/null 2>&1; then
    echo "x11-capture: cannot reach the X server on DISPLAY=$DISPLAY" >&2
    return 1
  fi
}

# x11_wait_window <title-substring> <attempts> <pause-seconds> — returns 0
# once `xwininfo -root -tree` lists a window whose name contains the
# substring, 1 after <attempts> polls.
x11_wait_window() {
  local title="$1" attempts="$2" pause="$3" i
  for ((i = 0; i < attempts; i++)); do
    if x11_window_list | grep -F -- "$title" > /dev/null; then
      return 0
    fi
    sleep "$pause"
  done
  return 1
}

# x11_window_list — the X window tree, one line per window (empty on error).
x11_window_list() {
  xwininfo -root -tree 2> /dev/null
}

# x11_grab_root <png> — the whole screen: the app window and what surrounds
# it. Returns `import`'s exit code.
x11_grab_root() {
  import -window root "$1" 2> /dev/null
}

# x11_ymax <png> — prints signalstats YMAX (empty when it cannot be measured).
x11_ymax() {
  ffmpeg -hide_banner -loglevel info -i "$1" \
    -vf "signalstats,metadata=print:file=-" -an -f null - 2> /dev/null \
    | awk -F= '/lavfi\.signalstats\.YMAX=/ { print $2; exit }'
}

# x11_yavg <png> — prints signalstats YAVG (empty when it cannot be measured).
x11_yavg() {
  ffmpeg -hide_banner -loglevel info -i "$1" \
    -vf "signalstats,metadata=print:file=-" -an -f null - 2> /dev/null \
    | awk -F= '/lavfi\.signalstats\.YAVG=/ { print $2; exit }'
}

# x11_nonblank <ymax> — returns 0 when the value is a number at or above
# X11_YMAX_MIN.
x11_nonblank() {
  awk -v y="$1" -v min="$X11_YMAX_MIN" 'BEGIN { exit !(y != "" && (y + 0) >= min) }' < /dev/null
}

# x11_file_md5 <file> — prints the md5 hex digest (Linux coreutils; macOS
# `md5` as a fallback so the helper also sources on a macOS host).
x11_file_md5() {
  if command -v md5sum > /dev/null 2>&1; then
    md5sum "$1" | awk '{ print $1 }'
  else
    md5 -q "$1"
  fi
}

# x11_mean_abs_diff <a.png> <b.png> — mean absolute difference of the two
# images over their RGB channels, on the 0..255 scale the script driver's
# `compare-shot` uses (`mean_abs_diff` in crates/editroom-app/src/script.rs).
# Prints the number; returns 1 when the images differ in size (the driver
# uses 255.0 there) or the comparison cannot run.
x11_mean_abs_diff() {
  local metric
  metric="$(compare -metric MAE "$1" "$2" null: 2>&1 >/dev/null)"
  # ImageMagick prints `<abs> (<normalised>)`, e.g. `1234.5 (0.0484)`.
  printf '%s\n' "$metric" | awk -v w=255 '
    {
      for (i = 1; i <= NF; i++) if ($i ~ /^\(/) { gsub(/[()]/, "", $i); printf "%.3f\n", $i * w; exit }
    }'
}
