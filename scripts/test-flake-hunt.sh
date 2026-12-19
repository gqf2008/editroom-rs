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
#
# The executable is run unpiped; its exit code is read before anything else
# looks at the output (exit codes are the only authority). Exit code of this
# script: 0 when every run passed, 1 when any run failed, 2 on usage errors.
# Output: stdout, plus `--log FILE` (summary) and `--log-dir DIR` (full output
# of every failing run).

set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"

usage() {
  sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//' >&2
  exit 2
}

runs=100
log=""
log_dir=""
exe=""
package=""
target=""
list_only=0
jobs="${CARGO_JOBS:-2}"

while [ $# -gt 0 ]; do
  case "$1" in
    --runs) runs="$2"; shift 2 ;;
    --log) log="$2"; shift 2 ;;
    --log-dir) log_dir="$2"; shift 2 ;;
    --exe) exe="$2"; shift 2 ;;
    -p|--package) package="$2"; shift 2 ;;
    --bin|--lib|--test)
      target="${1#--}"; if [ "$target" != "lib" ]; then target="$target $2"; shift; fi; shift ;;
    --workspace) package="__workspace__"; shift ;;
    --list) list_only=1; shift ;;
    --jobs) jobs="$2"; shift 2 ;;
    --) shift; break ;;
    -h|--help) usage ;;
    *) printf 'test-flake-hunt.sh: unknown argument %s\n' "$1" >&2; usage ;;
  esac
done

case "$runs" in
  ''|*[!0-9]*) printf 'test-flake-hunt.sh: --runs needs a number, got %q\n' "$runs" >&2; exit 2 ;;
esac

cd "$repo" || exit 1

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

# `--list` names the tests without running them (an extra run would be an
# uncounted one).
total_tests="$("$exe" --list 2>/dev/null | grep -c ': test$')"

started="$(date '+%Y-%m-%d %H:%M:%S %z')"
out "flake-hunt: exe=$exe"
out "flake-hunt: runs=$runs tests=$total_tests started=$started host=$(uname -srm) extra-args=[$*]"
if [ -n "$log_dir" ]; then out "flake-hunt: failing runs' output kept in $log_dir"; fi

failed_runs=0
run=0
: >"$work/failed-names.txt"
while [ "$run" -lt "$runs" ]; do
  run=$((run + 1))
  "$exe" "$@" >"$work/run.log" 2>&1
  rc=$?
  if [ "$rc" -eq 0 ]; then
    printf 'run %4d: ok\n' "$run"
    continue
  fi
  failed_runs=$((failed_runs + 1))
  # Names of the failed tests: libtest's `failures:` block lists them
  # (indented, no tab); the one-line `test … FAILED` form is the fallback.
  # Uncaptured stderr from threads a test spawned can split that line.
  failed_names "$work/run.log" >>"$work/failed-names.txt"
  names="$(failed_names "$work/run.log" | paste -sd, -)"
  result="$(grep -E '^test result:' "$work/run.log" | paste -sd' ' -)"
  out "run $run: FAILED exit=$rc $result failed=[$names]"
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
