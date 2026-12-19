#!/usr/bin/env bash
# Flake hunt: runs one already-built test executable N times and reports how
# often it failed and which tests failed (AGENTS.md §8 缺陷处理: reproduce
# first). A test that only fails next to the other parallel tests of its
# binary is invisible to `cargo test <name>`; looping the whole binary is
# how such a race shows up.
#
#   scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app
#   scripts/test-flake-hunt.sh --runs 300 --exe "$CARGO_TARGET_DIR/debug/deps/editroom_app-xxxx" --log hunt.log
#   scripts/test-flake-hunt.sh --list --workspace        # every test executable, one per line
#   scripts/test-flake-hunt.sh --runs 20 --exe BIN -- --test-threads 1   # extra args go to the binary
#   scripts/test-flake-hunt.sh --runs 50 --exe BIN --timeout 120         # per-round watchdog, seconds
#
# The executable is run unpiped; its exit code is read before anything else
# looks at the output (exit codes are the only authority). Every round has a
# watchdog (`--timeout`, default 600 s): a round still running after that is
# killed, reported as `FAILED exit=timeout`, and counts as a failed run (its
# partial output is kept like any other failure). `--runs` must be at least
# 1: a zero-round hunt would report `stable` without running anything.
# Exit code of this script: 0 when every run passed, 1 when any run failed,
# 2 on usage errors. Output: stdout, plus `--log FILE` (summary) and
# `--log-dir DIR` (full output of every failing run).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"

usage() {
  # The header comment block, without the shebang.
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0" >&2
  exit 2
}

runs=100
timeout=600
log=""
log_dir=""
exe=""
package=""
target=""
list_only=0
jobs="${CARGO_JOBS:-2}"

# An option that needs a value: no value at the end of the line is a usage
# error (exit 2), not an unbound variable under `set -u`.
need_value() {
  if [ "$2" -lt 2 ]; then
    printf 'test-flake-hunt.sh: %s needs a value\n' "$1" >&2
    usage
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --runs) need_value "$1" $#; runs="$2"; shift 2 ;;
    --timeout) need_value "$1" $#; timeout="$2"; shift 2 ;;
    --log) need_value "$1" $#; log="$2"; shift 2 ;;
    --log-dir) need_value "$1" $#; log_dir="$2"; shift 2 ;;
    --exe) need_value "$1" $#; exe="$2"; shift 2 ;;
    -p|--package) need_value "$1" $#; package="$2"; shift 2 ;;
    --bin|--lib|--test)
      target="${1#--}"; if [ "$target" != "lib" ]; then need_value "$1" $#; target="$target $2"; shift; fi; shift ;;
    --workspace) package="__workspace__"; shift ;;
    --list) list_only=1; shift ;;
    --jobs) need_value "$1" $#; jobs="$2"; shift 2 ;;
    --) shift; break ;;
    -h|--help) usage ;;
    *) printf 'test-flake-hunt.sh: unknown argument %s\n' "$1" >&2; usage ;;
  esac
done

case "$runs" in
  ''|*[!0-9]*) printf 'test-flake-hunt.sh: --runs needs a number, got %q\n' "$runs" >&2; exit 2 ;;
esac
runs=$((10#$runs))
if [ "$runs" -lt 1 ]; then
  printf 'test-flake-hunt.sh: --runs must be at least 1, got %s (zero rounds prove nothing)\n' "$runs" >&2
  exit 2
fi
case "$timeout" in
  ''|*[!0-9]*) printf 'test-flake-hunt.sh: --timeout needs a number of seconds, got %q\n' "$timeout" >&2; exit 2 ;;
esac
# Cap before the arithmetic: a value that long would overflow `$((timeout * 5))`
# and could trip the watchdog at once. 604800 s = 7 days.
if [ "${#timeout}" -gt 6 ] || [ "$((10#$timeout))" -gt 604800 ]; then
  printf 'test-flake-hunt.sh: --timeout is at most 604800 seconds (7 days), got %s\n' "$timeout" >&2
  exit 2
fi
timeout=$((10#$timeout))
if [ "$timeout" -lt 1 ]; then
  printf 'test-flake-hunt.sh: --timeout must be at least 1 second\n' >&2
  exit 2
fi

# Resolves the test executables of a package (or the workspace) by building
# them once and reading the `executable` of each test artifact.
list_executables() {
  local selector=()
  if [ "$package" = "__workspace__" ]; then selector=(--workspace); else selector=(-p "$package"); fi
  case "${target:-}" in
    '') ;;
    lib) selector+=(--lib) ;;
    bin*) selector+=(--bin "${target#bin }") ;;
    test*) selector+=(--test "${target#test }") ;;
  esac
  # shellcheck disable=SC2086
  cargo test "${selector[@]}" --no-run -j "$jobs" --message-format=json \
    | python3 -c '
import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    msg = json.loads(line)
    if msg.get("reason") == "compiler-artifact" and msg.get("profile", {}).get("test") and msg.get("executable"):
        print(msg["executable"])
'
}

if [ -z "$exe" ]; then
  [ -n "$package" ] || usage
  exes="$(list_executables)"
  if [ "$list_only" -eq 1 ]; then
    printf '%s\n' "$exes"
    exit 0
  fi
  count="$(printf '%s\n' "$exes" | grep -c .)"
  if [ "$count" != "1" ]; then
    printf 'test-flake-hunt.sh: expected exactly one test executable for %s %s, got %s; use --exe or narrow with --bin/--lib/--test\n' \
      "$package" "${target:-}" "$count" >&2
    printf '%s\n' "$exes" >&2
    exit 2
  fi
  exe="$exes"
fi

[ -x "$exe" ] || { printf 'test-flake-hunt.sh: %s is not an executable\n' "$exe" >&2; exit 2; }
if [ "$list_only" -eq 1 ]; then printf '%s\n' "$exe"; exit 0; fi

out() { printf '%s\n' "$*"; [ -n "$log" ] && printf '%s\n' "$*" >>"$log"; }

# Prints the names of the tests that failed in a libtest output, one per line.
failed_names() {
  awk '/^failures:$/ {block++; next} /^test result:/ {block=0} block >= 2 && /^    [^ \t]/ {sub(/^    /, ""); print}' "$1" | sort -u
  awk '/^failures:$/ {block++; next} /^test result:/ {block=0} block >= 2 && /^    [^ \t]/' "$1" | grep -q . \
    || grep -E '^test .* \.\.\. FAILED$' "$1" | sed -E 's/^test (.*) \.\.\. FAILED$/\1/'
}

work="$(mktemp -d "${TMPDIR:-/tmp}/flake-hunt.XXXXXX")"
trap 'rm -rf "$work"' EXIT
[ -n "$log_dir" ] && mkdir -p "$log_dir"

# Waits for the background process `$1` at most `$timeout` seconds, polling
# every 0.2 s. On timeout it sets `timed_out` to 1, terminates the process
# (its direct children first — a test binary's are usually just threads —
# then itself, with a 5 s grace before KILL) and returns 124; otherwise it
# returns the process's own exit status. The wait starts right away on kill
# so bash reaps the killed job quietly.
timed_out=0
wait_with_watchdog() {
  local pid=$1
  local ticks=0
  local limit=$((timeout * 5))
  while kill -0 "$pid" 2>/dev/null; do
    if [ "$ticks" -ge "$limit" ]; then
      timed_out=1
      pkill -TERM -P "$pid" 2>/dev/null
      kill -TERM "$pid" 2>/dev/null
      ( sleep 5; pkill -KILL -P "$pid" 2>/dev/null; kill -KILL "$pid" 2>/dev/null ) &
      local killer=$!
      wait "$pid" 2>/dev/null
      kill "$killer" 2>/dev/null
      wait "$killer" 2>/dev/null
      return 124
    fi
    sleep 0.2
    ticks=$((ticks + 1))
  done
  wait "$pid"
  return $?
}

# `--list` names the tests without running them (an extra run would be an
# uncounted one); it runs under the same watchdog, so a binary that hangs on
# `--list` too cannot stall the hunt before round one.
"$exe" --list >"$work/list.log" 2>/dev/null &
list_pid=$!
wait_with_watchdog "$list_pid" || true
if [ "$timed_out" -eq 1 ]; then
  printf 'test-flake-hunt.sh: %s did not answer --list within %ss; not running any rounds\n' "$exe" "$timeout" >&2
  exit 1
fi
total_tests="$(grep -c ': test$' "$work/list.log")"

started="$(date '+%Y-%m-%d %H:%M:%S %z')"
out "flake-hunt: exe=$exe"
out "flake-hunt: runs=$runs tests=$total_tests started=$started host=$(uname -srm) timeout=${timeout}s extra-args=[$*]"
if [ -n "$log_dir" ]; then out "flake-hunt: failing runs' output kept in $log_dir"; fi

# One round with the watchdog; output lands in `$work/run.log`.
run_once() {
  "$exe" "$@" >"$work/run.log" 2>&1 &
  local pid=$!
  timed_out=0
  wait_with_watchdog "$pid"
}

failed_runs=0
run=0
: >"$work/failed-names.txt"
while [ "$run" -lt "$runs" ]; do
  run=$((run + 1))
  run_once "$@"
  rc=$?
  if [ "$rc" -eq 0 ] && [ "$timed_out" -eq 0 ]; then
    printf 'run %4d: ok\n' "$run"
    continue
  fi
  failed_runs=$((failed_runs + 1))
  if [ "$timed_out" -eq 1 ]; then
    # Watchdog: the round hung and was killed; its output ends wherever it
    # hung, so there is no libtest summary to read names from.
    printf '%s\n' 'watchdog-timeout' >>"$work/failed-names.txt"
    out "run $run: FAILED exit=timeout (watchdog ${timeout}s) failed=[watchdog-timeout]"
  else
    # Names of the failed tests: libtest's `failures:` block lists them
    # (indented, no tab); the one-line `test … FAILED` form is the fallback.
    # Uncaptured stderr from threads a test spawned can split that line.
    failed_names "$work/run.log" >>"$work/failed-names.txt"
    names="$(failed_names "$work/run.log" | paste -sd, -)"
    result="$(grep -E '^test result:' "$work/run.log" | paste -sd' ' -)"
    out "run $run: FAILED exit=$rc $result failed=[$names]"
  fi
  if [ -n "$log_dir" ]; then cp "$work/run.log" "$log_dir/run-$(printf '%05d' "$run").log"; fi
done

out "flake-hunt: finished=$(date '+%Y-%m-%d %H:%M:%S %z')"
out "summary: runs=$runs failed_runs=$failed_runs"
if [ "$failed_runs" -gt 0 ]; then
  out "failing tests (count = runs in which the test failed):"
  sort "$work/failed-names.txt" | uniq -c | sort -rn | while read -r count name; do
    out "  $count  $name"
  done
  out "verdict: FLAKY (exit 1)"
  exit 1
fi
out "verdict: stable (exit 0)"
exit 0
