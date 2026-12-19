#!/usr/bin/env bash
# Integration smoke test (AGENTS.md §3): build editroom-app, open its window,
# render one frame and fail unless the frame has content.
#
# Works while the session is locked: it uses the app's own renderer, not
# `screencapture`. Needs the demo media in `.media/demo`
# (`scripts/gen-demo-media.sh`; `scripts/gates.sh` generates it when
# missing). The capture runs the aligned demo shell with `--demo`.
#
# macOS (Metal): `editroom-app --demo --capture <png>` renders offscreen and
# reads the frame back (`Window::render_to_image`), then the app counts the
# colours: exit 0 non-blank, 3 blank, 4 decodes timed out, 5 a decode failed,
# 2 bad arguments, 1 no window / no frame.
#
# Linux: gpui 0.3.0's Linux platform does not implement `render_to_image`
# (`render_to_image not implemented for this platform`), so `--capture`
# never gets a frame (it waits 90 s and exits 4). The same `--demo` window
# does open and paint under X11, so the Linux path takes the evidence from
# the X server (`scripts/lib/x11-capture.sh`): wait for a NEW `editroom-rs`
# window (`xwininfo -root -tree`, exact quoted title, ids that existed
# before the app started are ignored), grab THAT window with
# `import -window <id>` (only the app's pixels — no desktop wallpaper or
# other windows can make the check pass, and a desktop clock or animation
# cannot keep it from settling; a window fully covered by another one on a
# non-compositing desktop is the one case where its pixels are not its
# own) every 2 s until three grabs in a row are identical and non-blank
# (the filmstrips stop changing once the decodes are done; ffmpeg
# signalstats YMAX >= 32), and require no `decode failed` line in the app
# log. The exit codes keep the macOS meaning (0 / 3 blank / 4 still
# changing after 90 s / 5 decode failed / 1 no window or no grab / 2
# capture tools missing). Without a `DISPLAY` the script re-runs itself
# under `xvfb-run`, so it works on a headless machine, CI or a container as
# well as on a desktop session.
#
#   scripts/smoke.sh                    print the verdict, keep nothing
#   SPIKE_KEEP_PNG=docs/evidence scripts/smoke.sh   also copy the frame there

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
lib_dir="$repo/scripts/lib"
jobs="${CARGO_JOBS:-8}"

# Linux without an X display: the capture path below needs one.
if [ "$(uname -s)" = "Linux" ] && [ -z "${DISPLAY:-}" ]; then
  if ! command -v xvfb-run > /dev/null 2>&1; then
    echo "SMOKE FAIL: no DISPLAY and no xvfb-run (install xvfb, or run inside a desktop session)" >&2
    exit 2
  fi
  exec xvfb-run -a -s "-screen 0 1600x1000x24" "$repo/scripts/smoke.sh" "$@"
fi

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
png_dir="$target_dir/evidence"
mkdir -p "$png_dir"
png="$png_dir/editroom-app-window.png"
rm -f "$png"

cargo build -p editroom-app --features evidence -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "SMOKE FAIL: build exit $status"
  exit "$status"
fi

if [ "$(uname -s)" = "Linux" ]; then
  . "$lib_dir/x11-capture.sh"
  missing="$(x11_capture_tools)"
  if [ -n "$missing" ]; then
    # shellcheck disable=SC2086  # word-split the one-tool-per-line list on purpose
    echo "SMOKE FAIL: the Linux capture path needs $(printf '%s ' $missing)(packages: x11-utils imagemagick ffmpeg)"
    exit 2
  fi
  if ! x11_require_display; then
    echo "SMOKE FAIL: no usable X display for the window capture"
    exit 2
  fi

  # The window opens and paints; the frame is read from the X server.
  # Windows named editroom-rs that already exist (a previous run on the
  # same display) are not ours: only a new window id counts.
  existing_windows="$(x11_window_ids "editroom-rs" | tr '\n' ' ')"
  app_log="$png_dir/editroom-app-smoke.log"
  rm -f "$app_log"
  "$target_dir/debug/editroom-app" --demo > /dev/null 2> "$app_log" &
  app_pid=$!
  started=$SECONDS
  # shellcheck disable=SC2086  # existing window ids are separate arguments
  if ! window_id="$(x11_wait_window_id "editroom-rs" 60 0.5 $existing_windows)"; then
    if ! kill -0 "$app_pid" 2> /dev/null; then
      wait "$app_pid"
      code=$?
      echo "SMOKE FAIL: the app exited $code before its window appeared"
      exit 1
    fi
    kill "$app_pid" 2> /dev/null
    wait "$app_pid" 2> /dev/null
    echo "SMOKE FAIL: no \"editroom-rs\" window appeared within 30s"
    exit 1
  fi
  window_after=$((SECONDS - started))
  if [ -z "$window_id" ]; then
    echo "SMOKE FAIL: the editroom-rs window has no id in xwininfo -root -tree"
    kill "$app_pid" 2> /dev/null
    wait "$app_pid" 2> /dev/null
    exit 1
  fi

  # Poll the grab (2 s apart, 90 s budget like the macOS capture): the
  # filmstrips and waveforms stop changing once the decodes are done, so
  # three identical non-blank grabs in a row mean the frame is final (one
  # equal pair alone could be two mid-load frames before the first thumbnail
  # lands).
  previous=""
  same=0
  ymax=""
  settled=no
  attempts=0
  while [ "$attempts" -lt 45 ]; do
    attempts=$((attempts + 1))
    if ! kill -0 "$app_pid" 2> /dev/null; then
      break
    fi
    sleep 2
    x11_grab_window "$window_id" "$png" || continue
    current="$(x11_file_md5 "$png")"
    ymax="$(x11_ymax "$png")"
    if [ -n "$current" ] && [ "$current" = "$previous" ] && x11_nonblank "$ymax"; then
      same=$((same + 1))
      if [ "$same" -ge 2 ]; then
        settled=yes
        break
      fi
    else
      same=0
    fi
    previous="$current"
  done
  kill "$app_pid" 2> /dev/null
  for _ in 1 2 3 4 5; do
    kill -0 "$app_pid" 2> /dev/null || break
    sleep 1
  done
  kill -9 "$app_pid" 2> /dev/null
  wait "$app_pid" 2> /dev/null
  elapsed=$((SECONDS - started))

  if [ ! -s "$png" ]; then
    echo "SMOKE FAIL: no frame could be grabbed from the X server"
    exit 1
  fi
  failures="$(grep -c 'editroom-app: decode failed' "$app_log" || true)"
  if [ "${failures:-0}" -gt 0 ]; then
    echo "SMOKE FAIL: $failures decode failure(s) logged (see $app_log)"
    exit 5
  fi
  yavg="$(x11_yavg "$png")"
  if ! x11_nonblank "$ymax"; then
    echo "SMOKE FAIL: the grabbed frame is blank (YMAX=${ymax:-?})"
    exit 3
  fi
  if [ "$settled" != "yes" ]; then
    echo "SMOKE FAIL: the window kept changing for ${elapsed}s (decodes not done; YMAX=$ymax)"
    exit 4
  fi
  echo "SMOKE OK: window appeared after ${window_after}s, window grab settled after ${elapsed}s and is non-blank (YMAX=$ymax YAVG=${yavg:-?}) -> $png"
  status=0
else
  "$target_dir/debug/editroom-app" --demo --capture "$png"
  status=$?
  case "$status" in
    0) echo "SMOKE OK: window rendered a non-blank frame" ;;
    3) echo "SMOKE FAIL: the window rendered a blank frame" ;;
    *) echo "SMOKE FAIL: exit $status" ;;
  esac
fi
if [ -n "${SPIKE_KEEP_PNG:-}" ]; then
  mkdir -p "$SPIKE_KEEP_PNG"
  cp "$png" "$SPIKE_KEEP_PNG/"
fi
exit "$status"
