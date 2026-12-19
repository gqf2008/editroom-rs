#!/usr/bin/env bash
# Long-project stress measurement (400-clip project): builds the
# editroom-analysis `stress` example in release, runs it under
# `/usr/bin/time -l` once with 0 clips (baseline) and once with 400 clips,
# and writes the timings and memory numbers to:
#
#   scripts/analysis-stress.sh            -> docs/evidence/p2/analysis/stress.log
#   scripts/analysis-stress.sh out.log    -> out.log
#
# The example prints `STRESS ...` lines on stdout; `/usr/bin/time -l` adds
# wall time and peak memory on stderr. Exit code is 0 only if the build and
# both runs succeed.
set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-2}"
log="${1:-docs/evidence/p2/analysis/stress.log}"
mkdir -p "$(dirname "$log")"
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
cargo build --release -p editroom-analysis --example stress -j "$jobs"
build_status=$?
if [ "$build_status" -ne 0 ]; then
  echo "STRESS FAIL: build exit $build_status"
  exit "$build_status"
fi
bin="$target_dir/release/examples/stress"
[ -x "$bin" ] || { echo "STRESS FAIL: $bin missing"; exit 1; }

{
  echo "# Long-project stress evidence (editroom-analysis example stress)"
  echo "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "head: $(git rev-parse HEAD)"
  echo "host: $(uname -srm) · $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m) · $(rustc --version)"
  echo "profile: release (cargo build --release -p editroom-analysis --example stress -j $jobs)"
  echo "binary: $bin"
  echo "concurrency: measurement ran on a shared machine where other cargo sessions may have been compiling/running; see REPORT section 5 for the load caveat"
  echo "memory metric: /usr/bin/time -l 'maximum resident set size' (bytes) and 'peak memory footprint' (bytes) of the whole process"
} > "$log"

status=0
out_file="$(mktemp -t editroom-stress-out)"
time_file="$(mktemp -t editroom-stress-time)"
/usr/bin/time -l "$bin" --clips 0 --rounds 5 --hits 2000 > "$out_file" 2> "$time_file"
baseline_rc=$?
{
  echo
  echo "== baseline: /usr/bin/time -l $bin --clips 0 --rounds 5 --hits 2000 (exit $baseline_rc) =="
  cat "$out_file"
  echo "-- /usr/bin/time -l --"
  grep -E 'real|user|sys|maximum resident set size|peak memory footprint|page reclaims|context switches' "$time_file" || true
} >> "$log"
rm -f "$out_file" "$time_file"
[ "$baseline_rc" -eq 0 ] || status=$baseline_rc

out_file="$(mktemp -t editroom-stress-out)"
time_file="$(mktemp -t editroom-stress-time)"
/usr/bin/time -l "$bin" --clips 400 --rounds 30 --hits 20000 > "$out_file" 2> "$time_file"
full_rc=$?
{
  echo
  echo "== full: /usr/bin/time -l $bin --clips 400 --rounds 30 --hits 20000 (exit $full_rc) =="
  cat "$out_file"
  echo "-- /usr/bin/time -l --"
  grep -E 'real|user|sys|maximum resident set size|peak memory footprint|page reclaims|context switches' "$time_file" || true
} >> "$log"
rm -f "$out_file" "$time_file"
[ "$full_rc" -eq 0 ] || status=$full_rc

echo "wrote $log (exit $status)"
exit "$status"
