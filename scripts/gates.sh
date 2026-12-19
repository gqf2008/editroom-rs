#!/usr/bin/env bash
# Runs the four quality gates of AGENTS.md §3 one after another and prints a
# table of exit codes. The script's exit code is 0 only if every gate is 0.
#
# Each gate runs unpiped so its exit code is the gate's own (a pipe would
# return the last command's status). Output goes to a log file per gate.
#
#   scripts/gates.sh            build, test, clippy, fmt
#   LOG_DIR=docs/evidence/gates scripts/gates.sh    also keep the logs there

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-8}"
log_dir="${LOG_DIR:-}"
stamp="$(date '+%Y-%m-%d %H:%M:%S %z')"
summary_file=""
if [ -n "$log_dir" ]; then
  mkdir -p "$log_dir"
  summary_file="$log_dir/summary.txt"
fi

# Prints to stdout and mirrors the line into $log_dir/summary.txt.
emit() {
  if [ -n "$summary_file" ]; then
    printf '%s\n' "$*" | tee -a "$summary_file"
  else
    printf '%s\n' "$*"
  fi
}

gate() { # gate <name> <command...>
  local name="$1"; shift
  local log
  log="$(mktemp -t "editroom-gate-${name}")"
  local started=$SECONDS
  "$@" > "$log" 2>&1
  local status=$?
  emit "$(printf '%-16s exit=%s  %3ss  %s' "$name" "$status" "$((SECONDS - started))" "$*")"
  if [ "$status" -ne 0 ]; then
    echo "----- last 40 lines of $name -----"
    tail -40 "$log"
    echo "---------------------------------"
  fi
  if [ -n "$log_dir" ]; then
    cp "$log" "$log_dir/$name.log"
  fi
  rm -f "$log"
  GATES+=("$name=$status")
  [ "$status" -eq 0 ] || FAILED=1
}

FAILED=0
GATES=()
# Which tree was gated: the commit, and how many files on top of it are uncommitted
# (the untracked `.media` test-media symlink is excluded: it is never committed).
head_sha="$(git rev-parse --short HEAD 2>/dev/null)" || head_sha="no commit yet"
uncommitted="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
# Truncate the summary only after the tree's uncommitted count was measured,
# so this run's own output file does not count as an uncommitted change.
if [ -n "$summary_file" ]; then
  : > "$summary_file"
fi
emit "gates @ $stamp · HEAD $head_sha · uncommitted files: $uncommitted · $(rustc --version) · $(cargo --version | cut -d' ' -f1-2)"
emit "CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-<unset>}"
gate build           cargo build --workspace -j "$jobs"
gate test            cargo test --workspace -j "$jobs"
gate clippy          cargo clippy --workspace --all-targets -j "$jobs" -- -D warnings
gate fmt             cargo fmt --all -- --check
# The evidence capture lives behind a cargo feature, so the four gates above
# never compile it. Keep it building and warning-free as well.
gate build-evidence  cargo build -p editroom-app --features evidence -j "$jobs"
gate clippy-evidence cargo clippy -p editroom-app --features evidence --all-targets -j "$jobs" -- -D warnings
# Index gates (AGENTS.md §8): the public API snapshot must match the sources,
# and no near-duplicate file may appear without a ledger row.
gate api-snapshot    scripts/api-snapshot.sh --check
gate dup-ledger      python3 scripts/dup-ledger.py --check
gate dup-selftest    python3 scripts/dup-ledger.py --selftest
# The smoke demo shell needs .media/demo; generate it on demand (idempotent)
# when the shared test media has not been created yet.
if [ ! -f "$repo/.media/demo/dillama-arrival.mp4" ] || [ ! -f "$repo/.media/music.m4a" ] || [ ! -f "$repo/.media/voice.wav" ]; then
  gate demo-media    scripts/gen-demo-media.sh
fi
gate smoke           scripts/smoke.sh

emit "summary: ${GATES[*]}"
if [ "$FAILED" -ne 0 ]; then
  emit "GATES FAILED"
  exit 1
fi
emit "GATES GREEN"
