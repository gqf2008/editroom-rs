#!/usr/bin/env bash
# External MCP client smoke test for editroom-mcp (AGENTS.md §11 / FULL-PARITY §7):
# builds the binary, makes the test media on demand, then runs
# scripts/mcp-smoke.py, which starts `editroom-mcp --http new --port 0`
# (bound on 127.0.0.1), drives it with Python's standard-library HTTP client
# through initialize → tools/list → tools/call edits → export, checks the
# Host/Origin guards and error paths, and runs a second pass over the
# `--stdio` bridge's pipes. The log lands in docs/evidence/p2/mcp/mcp.log
# (deterministic: no machine paths or ports).
#
#   scripts/mcp-smoke.sh
#   MCP_SMOKE_KEEP=1 scripts/mcp-smoke.sh      keep the scratch folder

set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
jobs="${CARGO_JOBS:-2}"

cargo build -p editroom-mcp -j "$jobs" > /dev/null
status=$?
if [ "$status" -ne 0 ]; then
  echo "mcp-smoke: cargo build -p editroom-mcp failed (exit $status)"
  exit "$status"
fi

target_dir="${CARGO_TARGET_DIR:-$repo/target}"
bin="$target_dir/debug/editroom-mcp"
if [ ! -x "$bin" ]; then
  echo "mcp-smoke: binary not found at $bin"
  exit 1
fi

media_dir="${MEDIA_DIR:-$repo/.media}"
if [ ! -f "$media_dir/clip-a.mp4" ] || [ ! -f "$media_dir/music.m4a" ]; then
  MEDIA_DIR="$media_dir" scripts/gen-test-media.sh > /dev/null
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "mcp-smoke: scripts/gen-test-media.sh failed (exit $status)"
    exit "$status"
  fi
fi

log="${MCP_SMOKE_LOG:-docs/evidence/p2/mcp/mcp.log}"
head_sha="$(git rev-parse --short HEAD 2>/dev/null)" || head_sha="unknown"
python3 scripts/mcp-smoke.py --bin "$bin" --media-dir "$media_dir" --log "$log" --head "$head_sha"
exit $?
