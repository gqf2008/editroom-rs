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
#   scripts/mcp-smoke.sh                          log to a temp file (path printed)
#   MCP_SMOKE_LOG=docs/evidence/p2/mcp/mcp.log scripts/mcp-smoke.sh   evidence path
#   MCP_SMOKE_HEAD=<sha> scripts/mcp-smoke.sh     override the HEAD line (default: git)
#   MCP_SMOKE_KEEP=1 scripts/mcp-smoke.sh         keep the scratch folder

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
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

# ffmpeg is required for the export step and the test media; make a missing
# ffmpeg a visible failure here rather than a silent SKIPPED in tests/flow.rs.
ffmpeg_bin="${FFMPEG_BIN:-}"
if [ -z "$ffmpeg_bin" ]; then
  for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg /usr/bin/ffmpeg; do
    if [ -x "$candidate" ]; then
      ffmpeg_bin="$candidate"
      break
    fi
  done
fi
if [ -z "$ffmpeg_bin" ] && command -v ffmpeg > /dev/null 2>&1; then
  ffmpeg_bin="$(command -v ffmpeg)"
fi
if [ -z "$ffmpeg_bin" ]; then
  echo "mcp-smoke: ffmpeg is required (export step and test media); set FFMPEG_BIN or install ffmpeg"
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

head_sha="${MCP_SMOKE_HEAD:-$(git rev-parse --short HEAD 2>/dev/null || echo unknown)}"
args=(--bin "$bin" --media-dir "$media_dir" --head "$head_sha")
if [ -n "${MCP_SMOKE_LOG:-}" ]; then
  args+=(--log "$MCP_SMOKE_LOG")
fi
python3 scripts/mcp-smoke.py "${args[@]}"
exit $?
