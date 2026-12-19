#!/usr/bin/env bash
# Whisper model and flavour benchmark for editroom-analysis (Wave 4 route A).
#
#   scripts/analysis-model-bench.sh \
#       [--work-dir /Volumes/DataExt/tmp/analysis-bench] \
#       [--evidence-dir docs/evidence/p2/wave4-analysis] \
#       [--whisper-bin /Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli] \
#       [--model name=/path/ggml-*.bin]... \
#       [--ct2-bin /Volumes/DataExt/tmp/analysis-bench/fw-venv/bin/whisper-ctranslate2] \
#       [--ct2 name=/path/ct2-model-dir]... \
#       [--clips "speech_en:en speech_zh:zh ..."] \
#       [--runs 3] [--no-build] [--no-direct]
#
# Every model runs through the real provider path: real_models reads a
# generated settings file (analysis.whisperBin / whisperModel /
# whisperFlavor / whisperLanguage / cacheDir), transcribes the clip cold
# (the cache entry is removed first) and reports cold_ms, RTF, WER/CER
# against the `<stem>.ref.txt` sidecar. /usr/bin/time -l adds the process
# tree's wall time and peak RSS. whisper.cpp models also get one direct
# whisper-cli run per clip (`-ojf`, default 4 threads) for the CLI-only RSS
# and whisper's own load/encode/decode timings. CTranslate2 models
# (whisper-ctranslate2, the built-in `ctranslate2` flavour preset) run
# through the same provider path.
#
# Models and clips live outside the repository (see
# scripts/analysis-bench-fixtures.sh); only TSV/summary text is written to
# the evidence directory. Run when the machine is otherwise idle: the load
# average is recorded with every model batch.
set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"

WORK_DIR=/Volumes/DataExt/tmp/analysis-bench
EVIDENCE_DIR="$repo/docs/evidence/p2/wave4-analysis"
WHISPER_BIN=/Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli
CT2_BIN=/Volumes/DataExt/tmp/analysis-bench/fw-venv/bin/whisper-ctranslate2
RUNS=3
DO_BUILD=1
DO_DIRECT=1
MODELS=()
CT2_MODELS=()
CLIPS="speech_en:en speech_en_long:en speech_en_noisy:en speech_zh:zh speech_zh_noisy:zh speech_mixed:auto"
while [ $# -gt 0 ]; do
  case "$1" in
    --work-dir) WORK_DIR="$2"; shift 2 ;;
    --evidence-dir) EVIDENCE_DIR="$2"; shift 2 ;;
    --whisper-bin) WHISPER_BIN="$2"; shift 2 ;;
    --ct2-bin) CT2_BIN="$2"; shift 2 ;;
    --model) MODELS+=("$2"); shift 2 ;;
    --ct2) CT2_MODELS+=("$2"); shift 2 ;;
    --clips) CLIPS="$2"; shift 2 ;;
    --runs) RUNS="$2"; shift 2 ;;
    --no-build) DO_BUILD=0; shift ;;
    --no-direct) DO_DIRECT=0; shift ;;
    --help|-h) sed -n '2,32p' "$0"; exit 0 ;;
    *) printf 'analysis-model-bench: unknown argument %s\n' "$1" >&2; exit 2 ;;
  esac
done

MEDIA="$WORK_DIR/media"
OUT="$WORK_DIR/out/wave4-model"
SETTINGS="$WORK_DIR/settings/wave4-model"
mkdir -p "$OUT" "$SETTINGS" "$EVIDENCE_DIR/outputs" "$WORK_DIR/cache"
log() { printf 'analysis-model-bench: %s\n' "$*"; }
TSV="$OUT/model-bench.tsv"
LOADS="$OUT/model-bench-loads.txt"
printf 'flavor\tmodel\tclip\tlang\trun\tduration_s\tcold_ms\trtf\tmetric\tvalue\tcounts\twarm_ms\twall_s\tpeak_rss_bytes\tmodel_bytes\toutcome\treason\n' > "$TSV"
: > "$LOADS"
rc_all=0
record_load() { # record_load <label> — the load average at the start of a model batch
  local line
  line="$(uptime | sed 's/^.*load averages: //')"
  printf '%-32s load %s\n' "$1" "$line" | tee -a "$LOADS"
}

if [ "$DO_BUILD" -eq 1 ]; then
  cargo build -p editroom-analysis --example real_models -j 2 > "$OUT/build.log" 2>&1
  b=$?
  printf 'build exit=%s\n' "$b"
  [ "$b" -eq 0 ] || { tail -20 "$OUT/build.log"; exit "$b"; }
fi
BIN="$CARGO_TARGET_DIR/debug/examples/real_models"
[ -x "$BIN" ] || { echo "missing $BIN" >&2; exit 1; }

clip_lang() {
  local want="$1" item
  for item in $CLIPS; do
    [ "${item%%:*}" = "$want" ] && { printf '%s' "${item##*:}"; return; }
  done
  printf 'en'
}

# run_provider <flavor> <label> <model-path> <bin> <clip> <lang> <run>
run_provider() {
  local flavor="$1" label="$2" model="$3" bin="$4" clip="$5" lang="$6" run="$7"
  local media="$MEDIA/$clip.wav"
  [ -f "$media" ] || { log "missing clip $media"; return 1; }
  local settings="$SETTINGS/settings-$label-$clip.json"
  python3 - "$settings" "$bin" "$model" "$flavor" "$WORK_DIR" "$label" "$lang" <<'PY'
import json, os, sys
settings, binary, model, flavor, work, label, lang = sys.argv[1:8]
doc = {
    "analysis.whisperEnabled": True,
    "analysis.whisperBin": binary,
    "analysis.whisperModel": model,
    "analysis.whisperFlavor": flavor,
    "analysis.whisperTimeoutSecs": 600,
    "analysis.taggerEnabled": False,
    "analysis.cacheDir": os.path.join(work, "cache", "wave4-model", label),
}
if lang != "auto":
    doc["analysis.whisperLanguage"] = lang
with open(settings, "w", encoding="utf-8") as handle:
    json.dump(doc, handle, indent=2)
PY
  local tag="$label-$clip-r$run"
  local json="$OUT/$tag.json" log="$OUT/$tag.log" timef="$OUT/$tag.time.txt"
  local rc
  ( EDITROOM_SETTINGS_PATH="$settings" /usr/bin/time -l "$BIN" --label "$tag" --json "$json" \
    --no-tags "$media" > "$log" 2> "$timef" )
  rc=$?
  python3 - "$flavor" "$label" "$clip" "$lang" "$run" "$model" "$media" "$json" "$log" "$timef" "$rc" >> "$TSV" <<'PY'
import json, os, re, subprocess, sys
flavor, label, clip, lang, run, model, media, jpath, log, timef, rc = sys.argv[1:12]
duration = float(subprocess.run(
    ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", media],
    capture_output=True, text=True).stdout.strip() or 0)
time_text = open(timef, encoding="utf-8", errors="replace").read()
real = re.search(r"^\s*([0-9.]+) real\s+([0-9.]+) user\s+([0-9.]+) sys", time_text, re.M)
rss = re.search(r"^\s*(\d+) +maximum resident set size", time_text, re.M)
model_bytes = 0
if os.path.isdir(model):
    for root, _dirs, files in os.walk(model):
        model_bytes += sum(os.path.getsize(os.path.join(root, f)) for f in files)
elif os.path.isfile(model):
    model_bytes = os.path.getsize(model)
item = {}
try:
    item = json.load(open(jpath, encoding="utf-8"))["items"][0]["transcript"]
except Exception:
    pass
acc = item.get("accuracy") or {}
cold_ms = item.get("cold_ms")
rtf = item.get("rtf")
wall = real.group(1) if real else ""
fmt = lambda v: "" if v is None else (f"{v:.1f}" if isinstance(v, float) else str(v))
reason = (item.get("reason") or "").replace("\t", " ").replace("\n", " ")[:300]
print("\t".join([
    flavor, label, clip, lang, str(run), f"{duration:.3f}", fmt(cold_ms),
    "" if rtf is None else f"{rtf:.4f}", acc.get("metric", ""),
    "" if acc.get("value") is None else f"{acc['value']:.4f}", acc.get("counts", ""),
    fmt(item.get("warm_ms")), wall, rss.group(1) if rss else "",
    str(model_bytes), item.get("outcome", "failed" if rc else "?"), reason,
]))
PY
  printf 'MODEL_RUN %-28s exit=%s\n' "$tag" "$rc"
  return "$rc"
}

# run_direct <label> <model> <clip> <lang>
run_direct() {
  local label="$1" model="$2" clip="$3" lang="$4"
  local media="$MEDIA/$clip.wav"
  [ -f "$media" ] || return 0
  local base="$OUT/direct-$label-$clip"
  /usr/bin/time -l "$WHISPER_BIN" -m "$model" -f "$media" -l "$lang" -of "$base" -ojf \
    > "$base.stdout" 2> "$base.stderr"
  local rc=$?
  python3 - "$label" "$clip" "$lang" "$model" "$media" "$base" "$rc" >> "$TSV" <<'PY'
import re, subprocess, sys
label, clip, lang, model, media, base, rc = sys.argv[1:8]
stderr = open(base + ".stderr", encoding="utf-8", errors="replace").read()
duration = float(subprocess.run(
    ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", media],
    capture_output=True, text=True).stdout.strip() or 0)
real = re.search(r"^\s*([0-9.]+) real\s+([0-9.]+) user\s+([0-9.]+) sys", stderr, re.M)
rss = re.search(r"^\s*(\d+) +maximum resident set size", stderr, re.M)
timings = dict(re.findall(r"whisper_print_timings:\s+([a-z ]+?) time =\s+([0-9.]+) ms", stderr))
wall = float(real.group(1)) if real else float("nan")
with open(base + ".metrics.txt", "w", encoding="utf-8") as handle:
    handle.write(f"label {label} clip {clip} lang {lang} model {model}\n")
    handle.write(f"duration_s {duration:.3f} wall_s {wall:.3f} rtf_wall {wall / duration if duration else float('nan'):.4f}\n")
    timing_text = " ".join(
        f"{name.strip().replace(' ', '_')} {float(timings.get(name, 'nan')) / 1000.0:.3f}"
        for name in ("load", "encode", "decode", "batchd", "total"))
    handle.write("whisper_timings_s " + timing_text + "\n")
    handle.write(f"max_rss_bytes {rss.group(1) if rss else 'n/a'}\n")
print("\t".join([
    "direct", label, clip, lang, "1", f"{duration:.3f}", "", f"{wall / duration if duration else 0:.4f}",
    "", "", "", "", f"{wall:.3f}", rss.group(1) if rss else "",
    str(__import__("os").path.getsize(model)), "ready" if int(rc) == 0 else "failed",
    timing_text.replace("\t", " "),
]))
PY
  printf 'DIRECT_RUN %-28s exit=%s\n' "$label-$clip" "$rc"
  return "$rc"
}

if [ "${#MODELS[@]}" -eq 0 ]; then
  for pair in "base.en=/Volumes/DataExt/tmp/models/whisper/ggml-base.en.bin" \
              "small=/Volumes/DataExt/tmp/models/whisper/ggml-small.bin" \
              "large-v3-turbo-q5_0=/Volumes/DataExt/tmp/models/whisper/ggml-large-v3-turbo-q5_0.bin" \
              "large-v3-turbo=/Volumes/DataExt/tmp/models/whisper/ggml-large-v3-turbo.bin"; do
    path="${pair#*=}"
    [ -f "$path" ] && MODELS+=("$pair")
  done
fi

summary() {
  {
    echo "# Wave 4 whisper model / flavour benchmark"
    echo "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
    echo "head: $(git rev-parse HEAD)"
    echo "host: $(uname -srm) · $(sysctl -n machdep.cpu.brand_string 2>/dev/null) · ncpu $(sysctl -n hw.ncpu 2>/dev/null) · mem $(sysctl -n hw.memsize 2>/dev/null) bytes"
    echo "load at summary time: $(uptime | sed 's/^ *//')"
    echo "per-batch load average (start of each model batch):"
    cat "$LOADS" 2>/dev/null | sed 's/^/  /'
    echo "runs per provider case: $RUNS; whisper.cpp threads: default (4); CT2 threads: default"
    [ -x "$WHISPER_BIN" ] && echo "whisper-cli: $(shasum -a 256 "$WHISPER_BIN" | cut -d' ' -f1)  $WHISPER_BIN  ($("$WHISPER_BIN" --version 2>&1 | head -1))"
    [ -x "$CT2_BIN" ] && echo "ct2-bin: $CT2_BIN ($("$CT2_BIN" --version 2>&1 | head -1))"
    for pair in ${MODELS[@]+"${MODELS[@]}"}; do
      path="${pair#*=}"
      if [ -f "$path" ]; then
        echo "model ${pair%%=*}: $(shasum -a 256 "$path" | cut -d' ' -f1)  $path  ($(wc -c < "$path" | tr -d ' ') bytes)"
      fi
    done
    for pair in ${CT2_MODELS[@]+"${CT2_MODELS[@]}"}; do
      path="${pair#*=}"
      if [ -d "$path" ]; then
        echo "model ct2-${pair%%=*}: dir $path  ($(du -sk "$path" | cut -f1) KiB)  sha256($(ls "$path" | tr '\n' ' ')): $(cat "$path"/* 2>/dev/null | shasum -a 256 | cut -d' ' -f1)"
      fi
    done
    echo "clip fixtures:"
    cat "$WORK_DIR/fixtures-wave4/fixtures-wave4.txt" 2>/dev/null | grep -E "^speech_" || true
  } > "$EVIDENCE_DIR/model-bench.txt"
  python3 - "$TSV" "$EVIDENCE_DIR/model-bench.txt" "$EVIDENCE_DIR/model-bench.txt" <<'PY'
import statistics, sys
from collections import defaultdict

tsv, _in, out = sys.argv[1:4]
rows = []
with open(tsv, encoding="utf-8") as handle:
    header = handle.readline().rstrip("\n").split("\t")
    for line in handle:
        parts = line.rstrip("\n").split("\t")
        if len(parts) < len(header):
            parts += [""] * (len(header) - len(parts))
        rows.append(dict(zip(header, parts)))
groups = defaultdict(list)
for row in rows:
    if row["flavor"] == "direct":
        continue
    key = (row["flavor"], row["model"], row["clip"], row["lang"])
    groups[key].append(row)
lines = ["", "provider path (real_models, cold per run: cache entry removed first):",
         "| flavour | model | clip | lang | runs | cold ms (min/med/max) | RTF (min/med/max) | accuracy | counts | peak RSS MiB (min/max) | model bytes |",
         "| --- | --- | --- | --- | ---: | --- | --- | --- | --- | --- | ---: |"]
for (flavor, model, clip, lang), items in groups.items():
    colds = [float(r["cold_ms"]) for r in items if r["cold_ms"]]
    rtfs = [float(r["rtf"]) for r in items if r["rtf"]]
    rsss = [int(r["peak_rss_bytes"]) for r in items if r["peak_rss_bytes"]]
    acc = [(r["metric"], r["value"], r["counts"]) for r in items if r["metric"]]
    def trio(vals, digits):
        if not vals:
            return "n/a"
        return f"{min(vals):.{digits}f} / {statistics.median(vals):.{digits}f} / {max(vals):.{digits}f}"
    accs = sorted(set(f"{m} {v} ({c})" for m, v, c in acc))
    rss = f"{min(rsss)/1048576:.1f} / {max(rsss)/1048576:.1f}" if rsss else "n/a"
    outcome = sorted(set(r["outcome"] for r in items))
    line = (f"| {flavor} | {model} | {clip} | {lang} | {len(items)} | {trio(colds, 1)} | {trio(rtfs, 4)} | "
            f"{'; '.join(accs) or '-'} | | {rss} | {items[0]['model_bytes']} |")
    if any(o != "ready" for o in outcome):
        line += " outcomes: " + ",".join(outcome)
    lines.append(line)
lines += ["", "direct whisper-cli runs (CLI-only wall/RSS and whisper's internal timings):"]
lines.append("| model | clip | lang | duration s | wall s | RTF | max RSS MiB | load / encode / decode / total s |")
lines.append("| --- | --- | --- | ---: | ---: | ---: | ---: | --- |")
for row in rows:
    if row["flavor"] != "direct":
        continue
    lines.append(
        f"| {row['model']} | {row['clip']} | {row['lang']} | {row['duration_s']} | {row['wall_s']} | "
        f"{row['rtf']} | {int(row['peak_rss_bytes'])/1048576 if row['peak_rss_bytes'] else 0:.1f} | "
        f"{row.get('reason','') or ''} |")
with open(out, "a", encoding="utf-8") as handle:
    handle.write("\n".join(lines) + "\n")
PY
}

for entry in ${MODELS[@]+"${MODELS[@]}"}; do
  label="${entry%%=*}"; model="${entry#*=}"
  [ -f "$model" ] || { log "missing model $model"; rc_all=1; continue; }
  log "whisper.cpp model $label"
  record_load "whisper.cpp $label"
  for clip in $(for item in $CLIPS; do printf '%s ' "${item%%:*}"; done); do
    lang="$(clip_lang "$clip")"
    for run in $(seq 1 "$RUNS"); do
      run_provider whisper-cpp "$label" "$model" "$WHISPER_BIN" "$clip" "$lang" "$run" || rc_all=1
    done
    if [ "$DO_DIRECT" -eq 1 ] && [ -x "$WHISPER_BIN" ]; then
      run_direct "$label" "$model" "$clip" "$lang" || rc_all=1
    fi
  done
done

for entry in ${CT2_MODELS[@]+"${CT2_MODELS[@]}"}; do
  label="${entry%%=*}"; model="${entry#*=}"
  [ -d "$model" ] || { log "missing CT2 model dir $model"; rc_all=1; continue; }
  [ -x "$CT2_BIN" ] || { log "missing CT2 binary $CT2_BIN"; rc_all=1; continue; }
  log "ctranslate2 model $label"
  record_load "ctranslate2 $label"
  for clip in $(for item in $CLIPS; do printf '%s ' "${item%%:*}"; done); do
    lang="$(clip_lang "$clip")"
    for run in $(seq 1 "$RUNS"); do
      # The flavour is part of the label: settings, cache dir and per-run
      # logs of `--ct2 small` must not overwrite whisper.cpp `small`.
      run_provider ctranslate2 "ct2-$label" "$model" "$CT2_BIN" "$clip" "$lang" "$run" || rc_all=1
    done
  done
done

summary
cp "$TSV" "$EVIDENCE_DIR/model-bench.tsv"
for f in "$OUT"/direct-*.metrics.txt; do
  [ -f "$f" ] && cp "$f" "$EVIDENCE_DIR/outputs/" 2>/dev/null
done
for f in "$OUT"/*.log; do
  [ -f "$f" ] && cp "$f" "$EVIDENCE_DIR/outputs/wave4-$(basename "$f")" 2>/dev/null
done
for f in "$OUT"/*.time.txt; do
  [ -f "$f" ] && cp "$f" "$EVIDENCE_DIR/outputs/wave4-$(basename "$f")" 2>/dev/null
done
cp "$SETTINGS"/*.json "$EVIDENCE_DIR/outputs/" 2>/dev/null || true
echo "evidence written to $EVIDENCE_DIR"
printf 'analysis-model-bench exit=%s\n' "$rc_all"
exit "$rc_all"
