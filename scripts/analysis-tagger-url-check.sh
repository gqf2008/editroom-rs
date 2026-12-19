#!/usr/bin/env bash
# Real loopback-HTTP contract check for `analysis.taggerUrl` (Wave 4 route A).
#
#   scripts/analysis-tagger-url-check.sh \
#       [--work-dir /Volumes/DataExt/tmp/analysis-bench] \
#       [--evidence-dir docs/evidence/p2/wave4-analysis] \
#       [--clip-python /Volumes/DataExt/tmp/analysis-bench/clip-venv/bin/python] \
#       [--clip-model-dir /Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32] \
#       [--no-build]
#
# Starts scripts/analysis-clip-tagger-server.py on an ephemeral loopback port
# (--port 0; the port is read from its stderr ready line), points a generated
# settings file at it with `analysis.taggerUrl`, and runs real_models through
# the analysis crate's Http tagger backend (POST JSON -> tags, tag cache ->
# SearchIndex). Then repeats with the server stopped to record the degraded
# (connect refused) outcome. No behaviour switches are involved: the settings
# file is the only configuration.
set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"

WORK_DIR=/Volumes/DataExt/tmp/analysis-bench
EVIDENCE_DIR="$repo/docs/evidence/p2/wave4-analysis"
CLIP_PYTHON="$WORK_DIR/clip-venv/bin/python"
CLIP_MODEL_DIR=/Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32
SERVER="$repo/scripts/analysis-clip-tagger-server.py"
DO_BUILD=1
while [ $# -gt 0 ]; do
  case "$1" in
    --work-dir) WORK_DIR="$2"; shift 2 ;;
    --evidence-dir) EVIDENCE_DIR="$2"; shift 2 ;;
    --clip-python) CLIP_PYTHON="$2"; shift 2 ;;
    --clip-model-dir) CLIP_MODEL_DIR="$2"; shift 2 ;;
    --no-build) DO_BUILD=0; shift ;;
    --help|-h) sed -n '2,20p' "$0"; exit 0 ;;
    *) printf 'analysis-tagger-url-check: unknown argument %s\n' "$1" >&2; exit 2 ;;
  esac
done

MEDIA="$WORK_DIR/media"
OUT="$WORK_DIR/out/wave4-tagger-url"
SETTINGS="$WORK_DIR/settings/wave4-tagger-url"
mkdir -p "$OUT" "$SETTINGS" "$EVIDENCE_DIR/outputs" "$WORK_DIR/cache/wave4-tagger-url"
log() { printf 'analysis-tagger-url-check: %s\n' "$*"; }

if [ "$DO_BUILD" -eq 1 ]; then
  cargo build -p editroom-analysis --example real_models -j 2 > "$OUT/build.log" 2>&1
  b=$?
  printf 'build exit=%s\n' "$b"
  [ "$b" -eq 0 ] || { tail -20 "$OUT/build.log"; exit "$b"; }
fi
BIN="$CARGO_TARGET_DIR/debug/examples/real_models"
[ -x "$BIN" ] || { echo "missing $BIN" >&2; exit 1; }
[ -x "$CLIP_PYTHON" ] || { echo "missing clip python $CLIP_PYTHON" >&2; exit 1; }
[ -f "$CLIP_MODEL_DIR/onnx/model_quantized.onnx" ] || { echo "missing CLIP model in $CLIP_MODEL_DIR" >&2; exit 1; }

SERVER_LOG="$OUT/server.err"
SERVER_OUT="$OUT/server.out"
: > "$SERVER_LOG"
"$CLIP_PYTHON" "$SERVER" --model-dir "$CLIP_MODEL_DIR" --port 0 > "$SERVER_OUT" 2> "$SERVER_LOG" &
server_pid=$!
cleanup() { kill "$server_pid" 2>/dev/null; wait "$server_pid" 2>/dev/null; }
trap cleanup EXIT
port=""
for _ in $(seq 1 120); do
  port="$(sed -n 's/^clip-tagger-server: listening on http:\/\/127\.0\.0\.1:\([0-9]*\)\/tag.*/\1/p' "$SERVER_LOG" | head -1)"
  [ -n "$port" ] && break
  kill -0 "$server_pid" 2>/dev/null || break
  sleep 0.5
done
if [ -z "$port" ]; then
  echo "server did not start:" >&2
  cat "$SERVER_LOG" >&2
  exit 1
fi
url="http://127.0.0.1:$port/tag"
printf 'TAGGER_URL server ready url=%s pid=%s\n' "$url" "$server_pid"

write_settings() { # write_settings <path> <tagger-url>
  python3 - "$1" "$2" "$WORK_DIR" <<'PY'
import json, os, sys
path, url, work = sys.argv[1:4]
doc = {
    "analysis.whisperEnabled": False,
    "analysis.taggerEnabled": True,
    "analysis.taggerUrl": url,
    "analysis.cacheDir": os.path.join(work, "cache", "wave4-tagger-url", os.path.basename(path)),
}
with open(path, "w", encoding="utf-8") as handle:
    json.dump(doc, handle, indent=2)
    handle.write("\n")
PY
}

MEDIA_FILES=("$MEDIA/coast.jpg" "$MEDIA/mountain.jpg" "$MEDIA/night.jpg" "$MEDIA/sunset.jpg" "$MEDIA/slideshow.mp4" "$MEDIA/speech_video.mp4" "$MEDIA/speech_en.wav")
rc_all=0

# 1. Live loopback server.
settings="$SETTINGS/settings-live.json"
write_settings "$settings" "$url"
( EDITROOM_SETTINGS_PATH="$settings" "$BIN" --label live --no-transcripts \
    --query ocean --query mountain --query blue --query dark \
    --json "$OUT/live.json" "${MEDIA_FILES[@]}" > "$OUT/live.log" 2> "$OUT/live.err" )
rc=$?
printf 'TAGGER_URL live exit=%s\n' "$rc"
[ "$rc" -eq 0 ] || rc_all=1

# 2. Server stopped: the same settings file must degrade with a readable
#    reason (connection refused) and real_models still exits 0.
cleanup
trap - EXIT
sleep 0.3
( EDITROOM_SETTINGS_PATH="$settings" "$BIN" --label down --no-transcripts \
    --query ocean --json "$OUT/down.json" "$MEDIA/coast.jpg" > "$OUT/down.log" 2> "$OUT/down.err" )
rc=$?
printf 'TAGGER_URL down exit=%s\n' "$rc"
[ "$rc" -eq 0 ] || rc_all=1

python3 - "$OUT/live.json" "$OUT/down.json" "$OUT/live.log" <<'PY' || rc_all=1
import json, sys
live, down, live_log = sys.argv[1:4]
doc = json.load(open(live, encoding="utf-8"))
tagger = doc["tagger"]
items = {item["name"]: item for item in doc["items"]}
problems = []
if "backend" not in tagger or "Http" not in tagger["backend"]:
    problems.append(f"backend is not Http: {tagger.get('backend')}")
if not tagger["status"].get("available"):
    problems.append(f"tagger not available: {tagger['status']}")
tag_counts = {}
for name, item in items.items():
    tags = item.get("tags") or {}
    tag_counts[name] = (tags.get("outcome"), len(tags.get("top") or []))
    if name.endswith(".wav"):
        if tags.get("outcome") != "ready" or tag_counts[name][1] != 0:
            problems.append(f"audio-only {name}: {tag_counts[name]}")
    elif tags.get("outcome") != "ready" or tag_counts[name][1] == 0:
        problems.append(f"{name}: {tag_counts[name]}")
for query in ("ocean", "mountain", "blue"):
    hits = [q for q in doc["search"]["queries"] if q["query"] == query]
    if not hits or hits[0]["degraded"]:
        problems.append(f"search {query}: {hits}")
        continue
    tag_hits = [hit for hit in hits[0]["results"] if "tags" in (hit.get("sources") or [])]
    if not tag_hits:
        problems.append(f"search {query} has no tag match: {hits[0]['results']}")
log = open(live_log, encoding="utf-8", errors="replace").read()
for line in log.splitlines():
    if line.startswith("REAL_ANALYSIS tagger") or line.startswith("REAL_ANALYSIS tags") or line.startswith("REAL_ANALYSIS search"):
        print("LIVE", line[:240])
down_doc = json.load(open(down, encoding="utf-8"))
down_tags = down_doc["items"][0].get("tags") or {}
if down_tags.get("outcome") != "failed":
    problems.append(f"down outcome should be failed: {down_tags}")
reason = down_tags.get("reason") or ""
if "connect" not in reason and "refused" not in reason:
    problems.append(f"down reason does not mention the connection: {reason}")
print("DOWN", json.dumps({"outcome": down_tags.get("outcome"), "reason": reason})[:300])
if problems:
    print("PROBLEMS:")
    for problem in problems:
        print(" -", problem)
    sys.exit(1)
print(f"OK items={len(items)} tag_counts={tag_counts}")
PY
check_rc=$?
[ "$check_rc" -eq 0 ] || rc_all=1

{
  echo "# analysis.taggerUrl loopback contract check (real CLIP server)"
  echo "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "head: $(git rev-parse HEAD)"
  echo "server: $CLIP_PYTHON $SERVER --model-dir $CLIP_MODEL_DIR --port 0"
  echo "url: $url"
  echo "settings: $settings"
  echo "server stderr:"
  cat "$SERVER_LOG"
  echo "server stdout bytes: $(wc -c < "$SERVER_OUT" | tr -d ' ')"
  echo "live (real_models stdout):"
  grep -E "^REAL_ANALYSIS" "$OUT/live.log" | cut -c 1-400
  echo "live stderr:"
  cut -c 1-300 "$OUT/live.err"
  echo "down (server stopped) stdout:"
  grep -E "^REAL_ANALYSIS" "$OUT/down.log" | cut -c 1-400
  echo "down stderr:"
  cut -c 1-300 "$OUT/down.err"
  echo "check exit=$check_rc"
} > "$EVIDENCE_DIR/tagger-url.txt"
cp "$OUT/live.json" "$OUT/down.json" "$OUT/live.log" "$OUT/down.log" "$OUT/server.err" "$EVIDENCE_DIR/outputs/" 2>/dev/null || true
cp "$SETTINGS"/*.json "$EVIDENCE_DIR/outputs/" 2>/dev/null || true
echo "evidence written to $EVIDENCE_DIR"
printf 'analysis-tagger-url-check exit=%s\n' "$rc_all"
exit "$rc_all"
