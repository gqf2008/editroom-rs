#!/usr/bin/env bash
# Integration smoke test (AGENTS.md §3): build editroom-app, open its window,
# render one frame offscreen and fail unless the frame has content.
#
# Works while the session is locked: it uses the app's own renderer, not
# `screencapture`. Needs macOS (Metal) for now, and the demo media in
# `.media/demo` (`scripts/gen-demo-media.sh`; `scripts/gates.sh` generates it
# when missing). The capture runs the aligned demo shell with `--demo`.
#
#   scripts/smoke.sh                    print the verdict, keep nothing
#   SPIKE_KEEP_PNG=docs/evidence scripts/smoke.sh   also copy the frame there

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-8}"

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
"$target_dir/debug/editroom-app" --demo --capture "$png"
status=$?
case "$status" in
  0) echo "SMOKE OK: window rendered a non-blank frame" ;;
  3) echo "SMOKE FAIL: the window rendered a blank frame" ;;
  *) echo "SMOKE FAIL: exit $status" ;;
esac
if [ -n "${SPIKE_KEEP_PNG:-}" ]; then
  mkdir -p "$SPIKE_KEEP_PNG"
  cp "$png" "$SPIKE_KEEP_PNG/"
fi
exit "$status"
