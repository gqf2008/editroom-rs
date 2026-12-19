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

# x11_window_list — the X window tree, one line per window (empty on error).
x11_window_list() {
  xwininfo -root -tree 2> /dev/null
}

# x11_window_ids <title> — the ids (`0x…`) of the windows whose name is
# exactly <title>, one per line. xwininfo prints them as
# `     0x200001 "editroom-rs": ()  1480x940+62+30  +62+30`; matching the
# quoted name exactly avoids a window that merely contains the title.
x11_window_ids() {
  local title="$1"
  x11_window_list | awk -v name="\"$title\":" '$2 == name { print $1 }'
}

# x11_wait_window_id <title> <attempts> <pause-seconds> [ignored-id...] —
# prints the id of a window named <title> (skipping the ignored ids: windows
# that existed before the app under test started) and returns 0; returns 1
# after <attempts> polls.
x11_wait_window_id() {
  local title="$1" attempts="$2" pause="$3"
  shift 3
  local ignored=" $* " i id
  for ((i = 0; i < attempts; i++)); do
    for id in $(x11_window_ids "$title"); do
      case "$ignored" in
        *" $id "*) continue ;;
      esac
      printf '%s\n' "$id"
      return 0
    done
    sleep "$pause"
  done
  return 1
}

# x11_wait_window <title> <attempts> <pause-seconds> [ignored-id...] — the
# silent predicate form of x11_wait_window_id.
x11_wait_window() {
  x11_wait_window_id "$@" > /dev/null
}

# x11_grab_window <id> <png> — one window's pixels (no desktop wallpaper or
# other windows around it). `import`'s exit code is returned.
x11_grab_window() {
  import -window "$1" "$2" 2> /dev/null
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
# images on the 0..255 scale the script driver's `compare-shot` uses
# (`mean_abs_diff` in crates/editroom-app/src/script.rs): the driver sums
# |ΔR|+|ΔG|+|ΔB| over every pixel (alpha ignored) and divides by 3·pixels,
# and returns 255.0 when the sizes differ. ImageMagick's `compare -metric
# MAE` averages the channel errors; our grabs are 24-bit RGB (no alpha), so
# the numbers agree — an RGBA input would count alpha in the average too.
# Prints the number (empty when it cannot be measured); returns 0.
x11_mean_abs_diff() {
  local metric dims_a dims_b
  dims_a="$(identify -format '%wx%h' "$1" 2> /dev/null || true)"
  dims_b="$(identify -format '%wx%h' "$2" 2> /dev/null || true)"
  if [ -n "$dims_a" ] && [ -n "$dims_b" ] && [ "$dims_a" != "$dims_b" ]; then
    printf '255.000\n'
    return 0
  fi
  # `compare` exits 1 whenever the images differ, so ignore its status here.
  metric="$(compare -metric MAE "$1" "$2" null: 2>&1 >/dev/null || true)"
  # ImageMagick prints `<abs> (<normalised>)`, e.g. `1234.5 (0.0484)`.
  printf '%s\n' "$metric" | awk -v w=255 '
    {
      for (i = 1; i <= NF; i++) if ($i ~ /^\(/) { gsub(/[()]/, "", $i); printf "%.3f\n", $i * w; exit }
    }'
}

# ---- E2E script adaptation (scripts/e2e-p2.sh, scripts/e2e-wave3.sh) --------
#
# The script driver's `shot <name>` and `compare-shot <name> <min>` steps call
# Window::render_to_image, which fails on Linux and stops the script at the
# first shot. The E2E scripts therefore run a translated copy of the script
# on Linux:
#   - `shot <name>` becomes `wait <hold ms>` (the frame stays on screen while
#     the watcher below grabs it from the X server into <capture-dir>/<name>.png);
#   - `compare-shot <name> <min>` becomes the same `wait`, the watcher grabs
#     into <work>/compare-<step>-<name>.png, and x11_e2e_compare_shots does
#     the mean-abs-diff comparison in the shell once the app has exited;
#   - `key cmd-...` is sent as `key ctrl-...`: the app's shortcut table
#     writes `cmd-...` and command_for_keystroke (content.rs) maps the
#     platform modifier to control on non-macOS, so a real X11 key press
#     carries control — but the driver parses the script's stroke literally
#     (`cmd` is the platform modifier on every OS), so `key cmd-k` matched
#     nothing on Linux (e2e-p2 stopped at `assert clip_count=4: actual 3`);
#   - every other line is kept as is, so the step indices (and the driver's
#     `script [NN] ok:` lines) stay aligned with the original script.
# The watcher triggers when the step *before* a capture reports `ok` (the
# driver draws that step's frame right after printing the line) and grabs
# X11_E2E_HOLD_MS / 2 ms later, inside the `wait` hold.

X11_E2E_HOLD_MS=2500

# x11_e2e_prepare_script <src_script> <run_script> <plan_tsv>
# Translates a script for the Linux run and lists the captures to take, in
# step order: `<step index>\t<shot|compare>\t<name>\t<min>`.
x11_e2e_prepare_script() {
  local src="$1" dst="$2" plan="$3"
  : > "$plan"
  awk -v plan="$plan" -v hold="$X11_E2E_HOLD_MS" '
    BEGIN { step = 0 }
    {
      line = $0
      sub(/^[ \t]+/, "", line)
      sub(/[ \t]+$/, "", line)
      if (line == "" || substr(line, 1, 1) == "#") { print $0; next }
      n = split(line, tok, /[ \t]+/)
      if (tok[1] == "shot" && n == 2) {
        printf "%d\tshot\t%s\t0\n", step, tok[2] >> plan
        printf "wait %s\n", hold
      } else if (tok[1] == "compare-shot" && n == 3) {
        printf "%d\tcompare\t%s\t%s\n", step, tok[2], tok[3] >> plan
        printf "wait %s\n", hold
      } else if (tok[1] == "key" && n == 2) {
        m = split(tok[2], parts, "-")
        stroke = ""
        for (j = 1; j <= m; j++) {
          part = parts[j]
          if (j < m && tolower(part) == "cmd") part = "ctrl"
          stroke = (j == 1) ? part : stroke "-" part
        }
        print "key " stroke
      } else {
        print $0
      }
      step++
    }
  ' "$src" > "$dst"
}

# x11_e2e_watch_shots <stderr_file> <plan_tsv> <shots_dir> <work_dir> <app_pid>
# Runs in the background for the lifetime of the app: grabs the root window
# for each planned capture into its file and logs
# `<step>\t<kind>\t<name>\t<YMAX>\t<nonblank|BLANK>` to <work_dir>/shots-watch.log.
x11_e2e_watch_shots() {
  local stderr_file="$1" plan="$2" shots_dir="$3" work_dir="$4" app_pid="$5"
  local plan_idx=() plan_kind=() plan_arg=() plan_min=()
  local i k a m next n ok_count grab ymax verdict
  while IFS=$'\t' read -r i k a m; do
    [ -n "${i:-}" ] || continue
    plan_idx+=("$i")
    plan_kind+=("$k")
    plan_arg+=("$a")
    plan_min+=("${m:-0}")
  done < "$plan"
  next=0
  n=${#plan_idx[@]}
  while [ "$next" -lt "$n" ]; do
    ok_count=0
    while :; do
      ok_count="$(grep -c 'editroom-app: script \[[0-9][0-9]*\] ok:' "$stderr_file" 2> /dev/null || true)"
      [ "${ok_count:-0}" -ge "${plan_idx[$next]}" ] && break
      if ! kill -0 "$app_pid" 2> /dev/null; then
        break
      fi
      sleep 0.1
    done
    if [ "${ok_count:-0}" -lt "${plan_idx[$next]}" ]; then
      # The app exited before reaching this step (the script failed or
      # stopped): do not grab a black root window for it.
      printf '%s\t%s\t%s\tskipped\tapp exited before this step\n' "${plan_idx[$next]}" \
        "${plan_kind[$next]}" "${plan_arg[$next]}" >> "$work_dir/shots-watch.log"
      break
    fi
    if [ "${ok_count:-0}" -gt "${plan_idx[$next]}" ]; then
      # The watcher fell behind the driver: the step this capture belongs to
      # has already finished, so the window shows a later state. Record it
      # as missed (x11_e2e_check_shots fails the script) instead of writing
      # a stale frame under this step's name.
      printf '%s\t%s\t%s\tmissed\tlate by %s step(s)\n' "${plan_idx[$next]}" \
        "${plan_kind[$next]}" "${plan_arg[$next]}" "$((ok_count - plan_idx[next]))" \
        >> "$work_dir/shots-watch.log"
      next=$((next + 1))
      continue
    fi
    # The driver draws the frame right after the previous step's ok line;
    # half the hold leaves room for the draw and the grab.
    sleep "$(awk -v ms="$X11_E2E_HOLD_MS" 'BEGIN { printf "%.1f", ms / 2000 }')"
    if [ "${plan_kind[$next]}" = "shot" ]; then
      grab="$shots_dir/${plan_arg[$next]}.png"
    else
      grab="$work_dir/compare-${plan_idx[$next]}-${plan_arg[$next]}.png"
    fi
    x11_grab_root "$grab"
    ymax="$(x11_ymax "$grab")"
    if x11_nonblank "${ymax:-}"; then verdict=nonblank; else verdict=BLANK; fi
    printf '%s\t%s\t%s\t%s\t%s\n' "${plan_idx[$next]}" "${plan_kind[$next]}" \
      "${plan_arg[$next]}" "${ymax:-?}" "$verdict" >> "$work_dir/shots-watch.log"
    next=$((next + 1))
  done
}

# x11_e2e_compare_shots <plan_tsv> <shots_dir> <work_dir> <log_file>
# Compares every `compare-shot` capture with the earlier `shot` of the same
# name (mean absolute difference over RGB, 0..255 scale, like the driver's
# `mean_abs_diff`) and appends the outcome to <log_file>. Returns 0 when every
# comparison reaches its minimum (and every capture exists), 1 otherwise.
x11_e2e_compare_shots() {
  local plan="$1" shots_dir="$2" work_dir="$3" log="$4"
  local i k a m current previous diff fails=0
  {
    echo
    echo "## compare-shot (Linux: shell comparison of the X root grabs)"
  } >> "$log"
  while IFS=$'\t' read -r i k a m; do
    [ "${k:-}" = "compare" ] || continue
    current="$work_dir/compare-$i-$a.png"
    previous="$shots_dir/$a.png"
    if [ ! -s "$current" ] || [ ! -s "$previous" ]; then
      echo "compare-shot $a: missing capture ($current or $previous)" >> "$log"
      fails=1
      continue
    fi
    diff="$(x11_mean_abs_diff "$previous" "$current")"
    echo "compare-shot $a: mean abs diff ${diff:-<not measured>} (min $m)" >> "$log"
    if [ -z "$diff" ] || ! awk -v d="$diff" -v min="$m" 'BEGIN { exit !(d >= min) }'; then
      fails=1
    fi
  done < "$plan"
  return "$fails"
}

# x11_e2e_check_shots <plan_tsv> <watch_log> — the Linux counterpart of the
# driver's per-shot "not blank" assertion (`distinct_colors >= 12` in
# script.rs): every planned capture (shots and compare frames) must have a
# `nonblank` record in the watcher's log, and no record may be BLANK,
# skipped or missed. Prints the offending rows to stderr; returns 1 when the
# captures do not all hold.
x11_e2e_check_shots() {
  local plan="$1" watch="$2" plan_count completed nonblank bad failed=0
  plan_count="$(grep -c . "$plan" || true)"
  if [ ! -s "$watch" ]; then
    echo "e2e capture check: no capture records in $watch" >&2
    return 1
  fi
  bad="$(awk -F'\t' '$5 != "nonblank" { print }' "$watch")"
  if [ -n "$bad" ]; then
    echo "e2e capture check: these captures are not nonblank (BLANK/skipped/missed):" >&2
    printf '%s\n' "$bad" >&2
    failed=1
  fi
  completed="$(grep -c . "$watch" || true)"
  nonblank="$(awk -F'\t' '$5 == "nonblank"' "$watch" | grep -c . || true)"
  if [ "${nonblank:-0}" -ne "${plan_count:-0}" ]; then
    echo "e2e capture check: $nonblank of $plan_count planned captures are nonblank ($completed record(s))" >&2
    failed=1
  fi
  return "$failed"
}
