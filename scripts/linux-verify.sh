#!/usr/bin/env bash
# Verifies editroom-rs on a remote Linux host over SSH.
#
#   scripts/linux-verify.sh
#   LINUX_HOST=tap-gpu-01 REMOTE_DIR='$HOME/editroom-linux' scripts/linux-verify.sh
#   LOG_FILE=docs/evidence/p2/platform/linux.log scripts/linux-verify.sh
#
# Parameters (environment):
#   LINUX_HOST   ssh host/alias                       (default: tap-gpu-01)
#   REMOTE_DIR   remote base dir, evaluated on the host (default: $HOME/editroom-linux)
#   CARGO_JOBS   cargo parallelism (default 8; the host has 80 cores and runs
#                other jobs, so never use all of them)
#   LOG_FILE     local file to receive the sanitized summary (default:
#                docs/evidence/p2/platform/linux.log; set to "" to skip)
#   SKIP_SYNC=1  reuse the source already synced to $REMOTE_DIR/src
#
# What it does on the host (never uses sudo, never touches other services or
# ports, works only under $REMOTE_DIR and user-level ~/.rustup/~/.cargo):
#   1. rsync this worktree to $REMOTE_DIR/src (excludes .git/target/.media)
#   2. record host + toolchain + FFmpeg/pkg-config facts
#   3. install Rust 1.100.0 with rustup if it is not there yet (user-level)
#   4. run: cargo fetch, build, test, clippy, fmt, gen media, smoke under
#      xvfb-run — each gate's exit code is captured from the command itself
#      (no pipes) and appended to rc.txt
#   5. always also build/test/clippy the pure-Rust `editroom-project` crate,
#      so a missing system FFmpeg dev package still leaves a useful signal
#   6. print a summary (exit codes, failure excerpts, test counts) and copy it
#      to $LOG_FILE (paths sanitized: /home/<user>/ -> $HOME/)
#
# Exit code: 0 only when every gate that ran returned 0; otherwise 1. The
# remote script never hides a failing gate.

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
host="${LINUX_HOST:-tap-gpu-01}"
remote_dir="${REMOTE_DIR:-\$HOME/editroom-linux}"   # expanded on the remote side
jobs="${CARGO_JOBS:-8}"
log_file="${LOG_FILE-$repo/docs/evidence/p2/platform/linux.log}"

echo "linux-verify: host=$host remote_dir=$remote_dir jobs=$jobs"

if [ "${SKIP_SYNC:-0}" != "1" ]; then
  ssh "$host" 'mkdir -p "'"$remote_dir"'/src" "'"$remote_dir"'/target" "'"$remote_dir"'/logs"'
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-verify: cannot create remote dirs (ssh exit $status)"
    exit "$status"
  fi
  rsync -az --delete \
    --exclude '.git' --exclude 'target' --exclude '.media' --exclude '.worktrees' \
    -e ssh ./ "$host:$remote_dir/src/"
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "linux-verify: rsync failed (exit $status)"
    exit "$status"
  fi
fi

tmp="$(mktemp -t editroom-linux-summary)"
ssh "$host" bash -s -- "$remote_dir" "$jobs" > "$tmp" 2> "$tmp.stderr" <<'REMOTE'
set -uo pipefail
remote_arg="$1"
jobs="$2"
eval "remote_dir=\"$remote_arg\""
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="$remote_dir/target"
export CARGO_BUILD_JOBS="$jobs"
src="$remote_dir/src"
logs="$remote_dir/logs"
mkdir -p "$logs"
cd "$src" || { echo "no source at $src"; exit 1; }

rc_file="$logs/rc.txt"
: > "$rc_file"
run_gate() { # run_gate <name> <command...>
  local name="$1"; shift
  local started=$SECONDS
  "$@" > "$logs/$name.log" 2>&1
  local rc=$?
  printf '%s\t%s\t%s\t%s\n' "$name" "$rc" "$((SECONDS - started))" "$*" >> "$rc_file"
  return 0
}

# 1. Toolchain pinned by rust-toolchain.toml (1.100.0). User-level install only.
if ! rustup toolchain list 2>/dev/null | grep -q '^1\.100\.0'; then
  rustup toolchain install 1.100.0 --profile minimal --component rustfmt --component clippy \
    > "$logs/rustup-install.log" 2>&1
  echo "rustup_install=$?" >> "$rc_file"
fi

# 2. Gates. Each command writes its own log; exit code comes from the command.
run_gate cargo-fetch   cargo fetch
run_gate fmt           cargo fmt --all -- --check
run_gate build         cargo build --workspace -j "$jobs"
run_gate test          cargo test --workspace -j "$jobs"
run_gate clippy        cargo clippy --workspace --all-targets -j "$jobs" -- -D warnings
run_gate gen-media     scripts/gen-test-media.sh --demo
if command -v xvfb-run > /dev/null 2>&1; then
  run_gate smoke xvfb-run -a scripts/smoke.sh
else
  echo "smoke$'\t'127$'\t'0$'\t'xvfb-run not found" >> "$rc_file"
fi

# 3. Pure-Rust crate (no FFmpeg linkage): always run, so a host that lacks the
#    FFmpeg dev packages still shows what does build and pass.
run_gate project-build  cargo build -p editroom-project -j "$jobs"
run_gate project-test   cargo test -p editroom-project -j "$jobs"
run_gate project-clippy cargo clippy -p editroom-project --all-targets -j "$jobs" -- -D warnings
run_gate metadata       cargo metadata --format-version 1 --no-deps

# 4. Summary to stdout (captured by the local script).
echo "=== editroom-rs Linux verification ==="
echo "time:     $(date -Is)"
echo "host:     $(hostname)"
echo "kernel:   $(uname -srm)"
if command -v lsb_release > /dev/null 2>&1; then echo "distro:   $(lsb_release -ds 2>/dev/null)"; fi
echo "cpus:     $(nproc)"
echo "disk:     $(df -h "$remote_dir" | awk 'NR==2 {print $4 " free on " $6}')"
echo "rustc:    $(rustc --version 2>&1)"
echo "cargo:    $(cargo --version 2>&1)"
echo "target:   $CARGO_TARGET_DIR"
echo "jobs:     $jobs"
echo
echo "--- system ---"
echo "ffmpeg:   $(ffmpeg -version 2>&1 | head -1)"
for lib in libavcodec libavformat libavutil libswscale libswresample; do
  out="$(pkg-config --modversion "$lib" 2>&1)"
  rc=$?
  if [ "$rc" -eq 0 ]; then echo "pkg-config $lib: $out"; else echo "pkg-config $lib: MISSING ($out)"; fi
done
echo "sudo not used; system packages were not modified."
echo
echo "--- gates ---"
while IFS=$'\t' read -r name rc secs cmd; do
  printf '%-16s exit=%-3s %4ss  %s\n' "$name" "$rc" "$secs" "$cmd"
done < "$rc_file"
echo
echo "--- failure excerpts ---"
while IFS=$'\t' read -r name rc secs cmd; do
  [ "$rc" = "0" ] && continue
  echo "### $name (exit $rc)"
  grep -n -i -E 'error(\[|:)|could not|not found|No package|failed to' "$logs/$name.log" 2>/dev/null | head -15
  echo "--- tail ---"
  tail -10 "$logs/$name.log" 2>/dev/null
  echo
done < "$rc_file"
echo "--- test result lines ---"
for name in test project-test; do
  if [ -f "$logs/$name.log" ]; then
    echo "### $name"
    grep -E '^test result:' "$logs/$name.log" | head -20
  fi
done
echo
echo "=== end ==="
REMOTE
status=$?

echo "----- remote output -----"
cat "$tmp"
echo "-------------------------"
# The ssh exit code is 0 unless ssh itself failed; the gate verdict is in the
# rc lines printed above. Re-derive it from the captured output (not only from
# the log file, which may be disabled with LOG_FILE="").
failed_names="$(grep -E '^[a-z0-9-]+ +exit=[1-9]' "$tmp" 2>/dev/null | awk '{print $1}')"

if [ -s "$tmp.stderr" ]; then
  echo "linux-verify: ssh stderr:" >&2
  cat "$tmp.stderr" >&2
fi

if [ -n "$log_file" ]; then
  mkdir -p "$(dirname "$log_file")"
  # Drop the local user name from any remote path in the collected log.
  sed -E 's#/home/[A-Za-z0-9._-]+/#$HOME/#g' "$tmp" > "$log_file"
  echo "linux-verify: summary written to $log_file"
fi
rm -f "$tmp" "$tmp.stderr"

if [ "$status" -ne 0 ]; then
  echo "linux-verify: ssh exited $status"
  exit "$status"
fi
if [ -n "$failed_names" ]; then
  echo "linux-verify: FAILED gates: $(echo $failed_names)"
  exit 1
fi
echo "linux-verify: all gates exit 0"
exit 0
