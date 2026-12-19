#!/usr/bin/env bash
# Runs the format-matrix integration test: FFmpeg-generated MXF (MPEG-2 and
# DNxHD), MKV (H.264, HEVC), WebM (VP9/Opus), AVI (MPEG-4) and MOV (H.264)
# fixtures through editroom_media::probe, a decoded thumbnail and an
# editroom_export export to mp4. Writes the `FORMAT_MATRIX ...` lines (the
# evidence table) and the exit code to the log:
#
#   scripts/analysis-format-matrix.sh              -> docs/evidence/p2/analysis/format-matrix.log
#   scripts/analysis-format-matrix.sh out.log      -> out.log
#
# Exit code is cargo test's own (captured before any output handling).
set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-2}"
log="${1:-docs/evidence/p2/analysis/format-matrix.log}"
mkdir -p "$(dirname "$log")"
tmp="$(mktemp -t editroom-format-matrix)"
cargo test -p editroom-analysis --test format_matrix -j "$jobs" -- --nocapture > "$tmp" 2>&1
status=$?
{
  echo "# Format-matrix evidence (editroom-analysis)"
  echo "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "head: $(git rev-parse HEAD)"
  echo "host: $(uname -srm) · $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m) · $(rustc --version)"
  echo "ffmpeg: $(command -v ffmpeg) · $(ffmpeg -version 2>/dev/null | head -1)"
  echo "command: cargo test -p editroom-analysis --test format_matrix -j $jobs -- --nocapture"
  echo "exit: $status"
  echo
  grep -E 'FORMAT_MATRIX|test result:' "$tmp" || true
  if [ "$status" -ne 0 ]; then
    echo
    echo "-- full output --"
    cat "$tmp"
  fi
} > "$log"
cat "$log"
rm -f "$tmp"
exit "$status"
