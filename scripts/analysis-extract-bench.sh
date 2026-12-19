#!/usr/bin/env bash
# Long-source audio-extraction benchmark (Wave 4 route A): peak RSS and wall
# time of the whisper.cpp WAV extraction for 30- and 60-minute sources.
#
#   scripts/analysis-extract-bench.sh \
#       [--work-dir /Volumes/DataExt/tmp/analysis-bench] \
#       [--evidence-dir docs/evidence/p2/wave4-analysis] \
#       [--fake-bin /path/to/fake-whisper-cli] \
#       [--old-bin /path/to/wave3-real_models] \
#       [--no-build]
#
# The extraction is measured through the real provider path: real_models reads
# a generated settings file (analysis.whisperBin points at a fake whisper CLI
# that immediately writes a tiny transcript and records the WAV it was given),
# so cold_ms is the extraction wall time and /usr/bin/time -l's maximum
# resident set size is the peak of real_models plus its children. The Wave 3
# binary (built before the streaming change) is run the same way for the
# "before" numbers when --old-bin is given.
#
# Fixtures (long_30m.mp4 / long_60m.mp4, 160x90 @ 2 fps + looped speech as
# 32 kbps mono AAC) come from scripts/analysis-bench-fixtures.sh.
set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"

WORK_DIR=/Volumes/DataExt/tmp/analysis-bench
EVIDENCE_DIR="$repo/docs/evidence/p2/wave4-analysis"
FAKE_BIN=""
OLD_BIN=/Volumes/DataExt/tmp/cargo-targets/analysis3d-8f4c5950/debug/examples/real_models
DO_BUILD=1
while [ $# -gt 0 ]; do
  case "$1" in
    --work-dir) WORK_DIR="$2"; shift 2 ;;
    --evidence-dir) EVIDENCE_DIR="$2"; shift 2 ;;
    --fake-bin) FAKE_BIN="$2"; shift 2 ;;
    --old-bin) OLD_BIN="$2"; shift 2 ;;
    --no-build) DO_BUILD=0; shift ;;
    --help|-h) sed -n '2,26p' "$0"; exit 0 ;;
    *) printf 'analysis-extract-bench: unknown argument %s\n' "$1" >&2; exit 2 ;;
  esac
done

case "$WORK_DIR" in
  "$repo"|"$repo"/*) printf 'analysis-extract-bench: --work-dir must be outside the repo (%s)\n' "$WORK_DIR" >&2; exit 2 ;;
esac

MEDIA="$WORK_DIR/media"
OUT="$WORK_DIR/out/wave4-extract"
SETTINGS="$WORK_DIR/settings/wave4-extract"
mkdir -p "$OUT" "$SETTINGS" "$EVIDENCE_DIR/outputs" "$WORK_DIR/cache"
log() { printf 'analysis-extract-bench: %s\n' "$*"; }
rc_all=0

if [ "$DO_BUILD" -eq 1 ]; then
  cargo build -p editroom-analysis --example real_models -j 2 > "$OUT/build.log" 2>&1
  b=$?
  printf 'build exit=%s\n' "$b"
  [ "$b" -eq 0 ] || { tail -20 "$OUT/build.log"; exit "$b"; }
fi
BIN="$CARGO_TARGET_DIR/debug/examples/real_models"
[ -x "$BIN" ] || { echo "missing $BIN" >&2; exit 1; }

if [ -z "$FAKE_BIN" ]; then
  FAKE_BIN="$WORK_DIR/fixtures-wave4/fake-whisper-cli"
  mkdir -p "$(dirname "$FAKE_BIN")"
  cat > "$FAKE_BIN" <<'FAKE'
#!/bin/sh
# Fake whisper.cpp CLI for the extraction benchmark: records the WAV it was
# handed (path, bytes, RIFF/data sizes, 16 kHz mono assumption) and writes a
# minimal transcript next to -of.
out=""; input=""; prev=""
for a in "$@"; do
  [ "$prev" = "-of" ] && out="$a"
  [ "$prev" = "-f" ] && input="$a"
  prev="$a"
done
if [ -f "$FAKE_WHISPER_LOG" ]; then
  bytes=$(wc -c < "$input" | tr -d ' ')
  printf 'input=%s bytes=%s\n' "$input" "$bytes" >> "$FAKE_WHISPER_LOG"
fi
if [ -n "$out" ]; then
  printf '%s' '{"transcription":[{"text":"fake","offsets":{"from":0,"to":500}}]}' > "$out.json"
fi
exit 0
FAKE
  chmod +x "$FAKE_BIN"
fi
model="$WORK_DIR/fixtures-wave4/extract-model.bin"
[ -f "$model" ] || printf 'not a real model\n' > "$model"

run_case() { # run_case <label> <binary> <media> <timeout-secs>
  local label="$1" binary="$2" media="$3" timeout="$4"
  local settings="$SETTINGS/settings-$label.json"
  python3 - "$settings" "$FAKE_BIN" "$model" "$WORK_DIR" "$timeout" <<'PY'
import json, os, sys
settings, fake, model, work, timeout = sys.argv[1:6]
doc = {
    "analysis.whisperEnabled": True,
    "analysis.whisperBin": fake,
    "analysis.whisperModel": model,
    "analysis.whisperFlavor": "whisper-cpp",
    "analysis.whisperLanguage": "en",
    "analysis.whisperTimeoutSecs": float(timeout),
    "analysis.taggerEnabled": False,
    "analysis.cacheDir": os.path.join(work, "cache", "wave4-extract", os.path.basename(settings)),
}
with open(settings, "w", encoding="utf-8") as handle:
    json.dump(doc, handle, indent=2)
PY
  local tlog="$OUT/$label.time.txt" log="$OUT/$label.log" flog="$OUT/$label.fake.log"
  : > "$flog"
  local rc
  ( cd "$OUT" && FAKE_WHISPER_LOG="$flog" EDITROOM_SETTINGS_PATH="$settings" \
    /usr/bin/time -l "$binary" --label "$label" --json "$OUT/$label.json" --no-tags "$media" \
    > "$log" 2> "$OUT/$label.err" )
  rc=$?
  mv "$OUT/$label.err" "$tlog" 2>/dev/null || true
  python3 - "$label" "$media" "$log" "$tlog" "$flog" "$OUT/$label.json" "$rc" "$binary" <<'PY'
import json, os, re, subprocess, sys
label, media, log, tlog, flog, jpath, rc, binary = sys.argv[1:9]
text = open(log, encoding="utf-8", errors="replace").read()
time_text = open(tlog, encoding="utf-8", errors="replace").read()
duration = float(subprocess.run(
    ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", media],
    capture_output=True, text=True).stdout.strip() or 0)
real = re.search(r"^\s*([0-9.]+) real\s+([0-9.]+) user\s+([0-9.]+) sys", time_text, re.M)
rss = re.search(r"^\s*(\d+) +maximum resident set size", time_text, re.M)
cold = re.search(r"cold_ms=([0-9.]+)", text)
fake = open(flog, encoding="utf-8").read().strip().replace("\n", "; ")
outcome = reason = "?"
try:
    doc = json.load(open(jpath, encoding="utf-8"))
    item = doc["items"][0]["transcript"]
    outcome = item.get("outcome", "?")
    reason = item.get("reason", "")
except Exception:
    pass
failed = [line for line in time_text.splitlines() if "transcript failed" in line]
wall = float(real.group(1)) if real else float("nan")
print(
    f"EXTRACT label={label} exit={rc} binary={binary} source={os.path.basename(media)} "
    f"source_duration_s={duration:.1f} wall_s={wall:.2f} user_s={real.group(2) if real else 'n/a'} "
    f"provider_cold_ms={cold.group(1) if cold else 'n/a'} "
    f"peak_rss_bytes={rss.group(1) if rss else 'n/a'} outcome={outcome} "
    f"reason={reason or (failed[0][:240] if failed else '')} wav={fake or 'n/a'}"
)
PY
  printf 'EXTRACT_RC %s exit=%s\n' "$label" "$rc"
  return "$rc"
}

cases_rc=0
run_case new-30m "$BIN" "$MEDIA/long_30m.mp4" 300 || cases_rc=1
run_case new-60m "$BIN" "$MEDIA/long_60m.mp4" 300 || cases_rc=1
# A tiny timeout on the 60-minute source: the extraction itself must be
# stopped by the wall-clock budget (not only the CLI).
run_case new-60m-timeout "$BIN" "$MEDIA/long_60m.mp4" 0.6 || cases_rc=1
if [ -x "$OLD_BIN" ]; then
  run_case old-30m "$OLD_BIN" "$MEDIA/long_30m.mp4" 300 || cases_rc=1
  run_case old-60m "$OLD_BIN" "$MEDIA/long_60m.mp4" 300 || cases_rc=1
else
  log "old binary not present ($OLD_BIN); before numbers skipped"
fi

# Reference decode speed of the ffmpeg CLI on the same file (16 kHz mono WAV
# into /dev/null): a lower bound for what the in-process decoder can do.
if command -v ffmpeg >/dev/null 2>&1 && [ -f "$MEDIA/long_60m.mp4" ]; then
  /usr/bin/time -p ffmpeg -v error -y -i "$MEDIA/long_60m.mp4" -vn -ac 1 -ar 16000 -c:a pcm_s16le -f wav /dev/null \
    > /dev/null 2> "$OUT/ffmpeg-60m.time.txt"
  printf 'FFMPEG_CLI 60m exit=%s %s\n' "$?" "$(tr '\n' ' ' < "$OUT/ffmpeg-60m.time.txt")"
fi

cat "$OUT"/new-*.log "$OUT"/old-*.log 2>/dev/null | grep -E "^REAL_ANALYSIS (transcript|accuracy)" > "$EVIDENCE_DIR/extract-bench.log"
{
  echo "# Wave 4 audio-extraction benchmark"
  echo "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "head: $(git rev-parse HEAD)"
  echo "host: $(uname -srm) · $(sysctl -n machdep.cpu.brand_string 2>/dev/null) · ncpu $(sysctl -n hw.ncpu 2>/dev/null) · mem $(sysctl -n hw.memsize 2>/dev/null) bytes"
  echo "load: $(uptime | sed 's/^ *//')"
  echo "new binary: $BIN ($(shasum -a 256 "$BIN" | cut -d' ' -f1))"
  [ -x "$OLD_BIN" ] && echo "old binary: $OLD_BIN ($(shasum -a 256 "$OLD_BIN" | cut -d' ' -f1))"
  for f in "$MEDIA/long_30m.mp4" "$MEDIA/long_60m.mp4"; do
    [ -f "$f" ] && echo "fixture $(basename "$f"): $(wc -c < "$f" | tr -d ' ') bytes sha256=$(shasum -a 256 "$f" | cut -d' ' -f1)"
  done
  echo "status lines:"
  grep -h "^REAL_ANALYSIS" "$OUT"/*.log 2>/dev/null | grep -E "status|whisper available|transcript|tagger available" | sort -u | cut -c 1-300
  echo "time -l (real / max RSS) per run:"
  for f in "$OUT"/*.time.txt; do
    [ -f "$f" ] || continue
    printf '%s: %s | %s\n' "$(basename "$f" .time.txt)" \
      "$(grep -E ' real ' "$f" | head -1 | sed 's/^ *//')" \
      "$(grep -E 'maximum resident set size' "$f" | head -1 | sed 's/^ *//')"
  done
} > "$EVIDENCE_DIR/extract-bench.txt"
cp "$OUT"/new-*.log "$OUT"/old-*.log "$EVIDENCE_DIR/outputs/" 2>/dev/null || true
cp "$OUT"/*.time.txt "$EVIDENCE_DIR/outputs/" 2>/dev/null || true
cp "$SETTINGS"/*.json "$EVIDENCE_DIR/outputs/" 2>/dev/null || true
echo "evidence written to $EVIDENCE_DIR"
printf 'analysis-extract-bench exit=%s\n' "$cases_rc"
exit "$cases_rc"
