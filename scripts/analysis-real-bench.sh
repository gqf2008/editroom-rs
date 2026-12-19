#!/usr/bin/env bash
# Real-model benchmark for editroom-analysis (Wave 3 route D).
#
# Runs the analysis stack against real local models that live OUTSIDE the
# repository (never committed):
#   - whisper.cpp CLI + ggml models  -> real transcripts, WER/CER, RTF,
#     cache cold/warm timings, SRT/VTT/JSON outputs and peak RSS
#   - CLIP ViT-B/32 ONNX (scripts/analysis-clip-tagger.py) -> real scene tags
#     and content search
#   - degradation paths (no binary, no model, missing model file, corrupt
#     model, timeout, broken tagger, switches off) on the same binary
#
# Configuration is by command-line options and by generated settings files
# (`analysis.*` keys, docs/SETTINGS.md), never by behaviour environment
# variables: each run points EDITROOM_SETTINGS_PATH (documented as the
# settings-file *location*, not a switch) at a generated settings file under
# the work directory, so the settings-file path of AnalysisConfig::from_settings
# is what is actually exercised.
#
#   scripts/analysis-real-bench.sh \
#       [--work-dir /Volumes/DataExt/tmp/analysis-bench] \
#       [--evidence-dir docs/evidence/p2/wave3-analysis] \
#       [--whisper-bin /Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli] \
#       [--model-dir /Volumes/DataExt/tmp/models/whisper] \
#       [--model name=/path/to/ggml-*.bin]... \
#       [--clip-python /Volumes/DataExt/tmp/analysis-bench/clip-venv/bin/python] \
#       [--clip-model-dir /Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32] \
#       [--no-clip] [--no-build] [--no-direct]
#
# Fixtures (speech WAVs from `say` with reference text sidecars, photos from
# the macOS Desktop Pictures thumbnails, two small videos) are created under
# --work-dir/media when missing; nothing large is written inside the repo.
# Run it when the machine is otherwise idle (no concurrent cargo builds).
set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"

WORK_DIR=/Volumes/DataExt/tmp/analysis-bench
EVIDENCE_DIR="$repo/docs/evidence/p2/wave3-analysis"
WHISPER_BIN=/Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli
MODEL_DIR=/Volumes/DataExt/tmp/models/whisper
CLIP_PYTHON="$WORK_DIR/clip-venv/bin/python"
CLIP_MODEL_DIR=/Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32
CLIP_SCRIPT="$repo/scripts/analysis-clip-tagger.py"
JOBS=2
USE_CLIP=1
DO_BUILD=1
DO_DIRECT=1
MODELS=()
usage() { sed -n '2,32p' "$0"; }

while [ $# -gt 0 ]; do
  case "$1" in
    --work-dir) WORK_DIR="$2"; shift 2 ;;
    --evidence-dir) EVIDENCE_DIR="$2"; shift 2 ;;
    --whisper-bin) WHISPER_BIN="$2"; shift 2 ;;
    --model-dir) MODEL_DIR="$2"; shift 2 ;;
    --model) MODELS+=("$2"); shift 2 ;;
    --clip-python) CLIP_PYTHON="$2"; shift 2 ;;
    --clip-model-dir) CLIP_MODEL_DIR="$2"; shift 2 ;;
    --no-clip) USE_CLIP=0; shift ;;
    --no-build) DO_BUILD=0; shift ;;
    --no-direct) DO_DIRECT=0; shift ;;
    --help|-h) usage; exit 0 ;;
    *) printf 'analysis-real-bench: unknown argument %s\n' "$1" >&2; exit 2 ;;
  esac
done

case "$WORK_DIR" in
  "$repo"|"$repo"/*) printf 'analysis-real-bench: --work-dir must be outside the repo (%s)\n' "$WORK_DIR" >&2; exit 2 ;;
esac
if [ "${#MODELS[@]}" -eq 0 ]; then
  [ -f "$MODEL_DIR/ggml-base.en.bin" ] && MODELS+=("base.en=$MODEL_DIR/ggml-base.en.bin")
  [ -f "$MODEL_DIR/ggml-small.bin" ] && MODELS+=("small=$MODEL_DIR/ggml-small.bin")
fi

MEDIA="$WORK_DIR/media"
OUT="$WORK_DIR/out"
SETTINGS="$WORK_DIR/settings"
FIXTURES="$WORK_DIR/fixtures"
mkdir -p "$MEDIA" "$OUT" "$SETTINGS" "$FIXTURES" "$EVIDENCE_DIR/outputs" "$WORK_DIR/cache"

EN_TEXT="The quick brown fox jumps over the lazy dog. Editing video should be simple, fast, and predictable. Local transcription keeps every recording on this machine, and the transcript is cached so a second search costs almost nothing. We measure speed and accuracy on real audio."
ZH_TEXT="今天天气很好，我们一起去公园散步吧。本地语音转写可以保护隐私，转写结果会被缓存起来，第二次搜索几乎不需要等待。这是第四段测试录音。"

note() { printf 'analysis-real-bench: %s\n' "$*"; }

# ---- build the example first (benchmarks must not overlap a build) --------
BIN="$CARGO_TARGET_DIR/debug/examples/real_models"
if [ "$DO_BUILD" -eq 1 ]; then
  cargo build -p editroom-analysis --example real_models -j "$JOBS" > "$OUT/build.log" 2>&1
  build_rc=$?
  printf 'build exit=%s\n' "$build_rc"
  if [ "$build_rc" -ne 0 ]; then tail -30 "$OUT/build.log"; exit "$build_rc"; fi
fi
if [ ! -x "$BIN" ]; then
  printf 'analysis-real-bench: example binary not found: %s (run without --no-build)\n' "$BIN" >&2
  exit 1
fi

# ---- fixtures ------------------------------------------------------------
if [ ! -f "$MEDIA/speech_en.wav" ]; then
  say -v Samantha -o "$WORK_DIR/en.aiff" "$EN_TEXT" || { echo "say (Samantha) failed" >&2; exit 1; }
  ffmpeg -y -loglevel error -i "$WORK_DIR/en.aiff" -ar 16000 -ac 1 -c:a pcm_s16le "$MEDIA/speech_en.wav"
fi
printf '%s\n' "$EN_TEXT" > "$MEDIA/speech_en.ref.txt"

zh_voice="$(say -v '?' 2>/dev/null | grep 'zh_CN' | head -1 | sed -E 's/[[:space:]]+zh_CN.*$//')"
if [ -n "$zh_voice" ]; then
  if [ ! -f "$MEDIA/speech_zh.wav" ]; then
    say -v "$zh_voice" -o "$WORK_DIR/zh.aiff" "$ZH_TEXT" || { echo "say ($zh_voice) failed" >&2; exit 1; }
    ffmpeg -y -loglevel error -i "$WORK_DIR/zh.aiff" -ar 16000 -ac 1 -c:a pcm_s16le "$MEDIA/speech_zh.wav"
  fi
  printf '%s\n' "$ZH_TEXT" > "$MEDIA/speech_zh.ref.txt"
else
  note "no zh_CN say voice; Chinese transcription/CER run will be skipped"
fi

image_source="existing files in $MEDIA"
if command -v sips >/dev/null 2>&1 && [ -f "/System/Library/Desktop Pictures/.thumbnails/Big Sur Coastline.heic" ]; then
  for pair in "Big Sur Coastline:coast" "Big Sur Mountains:mountain" \
    "Big Sur Night Grasses:night" "Catalina Sunset:sunset"; do
    src="${pair%%:*}"; dst="${pair##*:}"
    sips -s format jpeg -Z 1024 "/System/Library/Desktop Pictures/.thumbnails/$src.heic" \
      --out "$MEDIA/$dst.jpg" >/dev/null 2>&1 || true
  done
  if [ -f "$MEDIA/coast.jpg" ] && [ -f "$MEDIA/mountain.jpg" ] &&
    [ -f "$MEDIA/night.jpg" ] && [ -f "$MEDIA/sunset.jpg" ]; then
    image_source="macOS Desktop Pictures thumbnails (coast/mountain/night/sunset)"
  fi
fi
if [ ! -f "$MEDIA/coast.jpg" ] || [ ! -f "$MEDIA/mountain.jpg" ] ||
  [ ! -f "$MEDIA/night.jpg" ] || [ ! -f "$MEDIA/sunset.jpg" ]; then
  ffmpeg -y -loglevel error -f lavfi -i "color=c=0x2a6fb0:s=640x360" -frames:v 1 "$MEDIA/coast.jpg"
  ffmpeg -y -loglevel error -f lavfi -i "color=c=0x5a7d4a:s=640x360" -frames:v 1 "$MEDIA/mountain.jpg"
  ffmpeg -y -loglevel error -f lavfi -i "color=c=0x101820:s=640x360" -frames:v 1 "$MEDIA/night.jpg"
  ffmpeg -y -loglevel error -f lavfi -i "color=c=0xc86a3a:s=640x360" -frames:v 1 "$MEDIA/sunset.jpg"
  image_source="ffmpeg solid-colour fallback"
fi
if [ ! -f "$MEDIA/slideshow.mp4" ]; then
  ffmpeg -y -loglevel error -loop 1 -t 2 -i "$MEDIA/coast.jpg" -loop 1 -t 2 -i "$MEDIA/mountain.jpg" \
    -loop 1 -t 2 -i "$MEDIA/sunset.jpg" \
    -filter_complex "[0:v]scale=640:360,setsar=1[a];[1:v]scale=640:360,setsar=1[b];[2:v]scale=640:360,setsar=1[c];[a][b][c]concat=n=3:v=1:a=0,format=yuv420p[v]" \
    -map "[v]" -c:v libx264 -pix_fmt yuv420p "$MEDIA/slideshow.mp4"
fi
if [ ! -f "$MEDIA/speech_video.mp4" ]; then
  ffmpeg -y -loglevel error -loop 1 -i "$MEDIA/coast.jpg" -i "$MEDIA/speech_en.wav" -shortest \
    -vf "scale=640:360,format=yuv420p" -c:v libx264 -tune stillimage -c:a aac -b:a 96k "$MEDIA/speech_video.mp4"
fi
printf 'this is not a ggml model file\n' > "$FIXTURES/corrupt-model.bin"

# ---- generated settings files (analysis.* keys) ---------------------------
python3 - "$SETTINGS" "$WHISPER_BIN" "$CLIP_PYTHON" "$CLIP_SCRIPT" "$CLIP_MODEL_DIR" "$WORK_DIR" "$FIXTURES" "${MODELS[@]}" <<'SETTINGS_PY'
import json
import os
import sys

settings_dir, whisper_bin, clip_python, clip_script, clip_model_dir, work, fixtures = sys.argv[1:8]
model_args = sys.argv[8:]
models = [item.split("=", 1) for item in model_args if "=" in item]
first_model = models[0][1] if models else ""
clip_args = (
    f"{clip_script} --model-dir {clip_model_dir} --input {{input}} "
    "--duration {duration} --times {times} --frames {frames}"
)


def clip_tagger():
    return {
        "analysis.taggerEnabled": True,
        "analysis.taggerCmd": clip_python,
        "analysis.taggerArgs": clip_args,
    }


def write(name, data):
    path = os.path.join(settings_dir, name + ".json")
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(data, handle, indent=2, ensure_ascii=False)
        handle.write("\n")


for name, path in models:
    base = {
        "analysis.whisperEnabled": True,
        "analysis.whisperBin": whisper_bin,
        "analysis.whisperModel": path,
        "analysis.whisperLanguage": "en",
        "analysis.whisperTimeoutSecs": 300,
        "analysis.cacheDir": os.path.join(work, "cache", name),
        **clip_tagger(),
    }
    write(f"settings-{name}", base)
    if not path.endswith(".en.bin"):
        zh = dict(base)
        zh["analysis.whisperLanguage"] = "zh"
        zh["analysis.cacheDir"] = os.path.join(work, "cache", name + "-zh")
        write(f"settings-{name}-zh", zh)
    if name == models[0][0]:
        args = dict(base)
        args["analysis.whisperArgs"] = "-t 8 -osrt"
        args["analysis.cacheDir"] = os.path.join(work, "cache", name + "-args")
        write(f"settings-{name}-args", args)

write("settings-degraded-empty", {"analysis.cacheDir": os.path.join(work, "cache", "degraded-empty")})
write(
    "settings-degraded-switches-off",
    {
        "analysis.whisperEnabled": False,
        "analysis.taggerEnabled": False,
        "analysis.whisperBin": whisper_bin,
        "analysis.whisperModel": first_model,
        "analysis.whisperLanguage": "en",
        "analysis.taggerCmd": clip_python,
        "analysis.taggerArgs": clip_args,
        "analysis.cacheDir": os.path.join(work, "cache", "degraded-switches-off"),
    },
)
write(
    "settings-degraded-missing",
    {
        "analysis.whisperEnabled": True,
        "analysis.whisperBin": whisper_bin,
        "analysis.whisperModel": os.path.join(fixtures, "missing-model.bin"),
        "analysis.whisperFlavor": "whisper-cpp",
        "analysis.whisperLanguage": "en",
        "analysis.taggerEnabled": True,
        "analysis.taggerCmd": os.path.join(fixtures, "missing-tagger"),
        "analysis.cacheDir": os.path.join(work, "cache", "degraded-missing"),
    },
)
write(
    "settings-degraded-corrupt-model",
    {
        "analysis.whisperEnabled": True,
        "analysis.whisperBin": whisper_bin,
        "analysis.whisperModel": os.path.join(fixtures, "corrupt-model.bin"),
        "analysis.whisperFlavor": "whisper-cpp",
        "analysis.whisperLanguage": "en",
        "analysis.whisperTimeoutSecs": 60,
        "analysis.taggerEnabled": False,
        "analysis.cacheDir": os.path.join(work, "cache", "degraded-corrupt-model"),
    },
)
write(
    "settings-degraded-timeout",
    {
        "analysis.whisperEnabled": True,
        "analysis.whisperBin": whisper_bin,
        "analysis.whisperModel": first_model,
        "analysis.whisperFlavor": "whisper-cpp",
        "analysis.whisperLanguage": "en",
        "analysis.whisperTimeoutSecs": 0.01,
        "analysis.taggerEnabled": False,
        "analysis.cacheDir": os.path.join(work, "cache", "degraded-timeout"),
    },
)
write(
    "settings-degraded-clip-missing",
    {
        "analysis.whisperEnabled": False,
        "analysis.taggerEnabled": True,
        "analysis.taggerCmd": clip_python,
        "analysis.taggerArgs": (
            f"{clip_script} --model-dir {os.path.join(fixtures, 'missing-clip')} --input {{input}} "
            "--duration {duration} --times {times} --frames {frames}"
        ),
        "analysis.cacheDir": os.path.join(work, "cache", "degraded-clip-missing"),
    },
)
print("settings written to", settings_dir)
SETTINGS_PY
cp "$SETTINGS"/*.json "$EVIDENCE_DIR/" 2>/dev/null || true

# ---- run the analysis stack through its settings files ---------------------
FAILED=0
run_real() { # run_real <label> <settings-file> <real_models args...>
  local label="$1" settings="$2"
  shift 2
  local rc
  note "real_models $label ($settings)"
  EDITROOM_SETTINGS_PATH="$SETTINGS/$settings" "$BIN" --label "$label" --json "$OUT/$label.json" "$@" \
    > "$OUT/run-$label.log" 2> "$OUT/run-$label.err"
  rc=$?
  printf 'REAL_MODELS %-24s exit=%s\n' "$label" "$rc"
  return "$rc"
}

NAMES=()
for entry in "${MODELS[@]}"; do
  name="${entry%%=*}"
  NAMES+=("$name")
  run_real "$name-en" "settings-$name.json" \
    --query beach --query mountain --query sunset --query red \
    --query "quick brown" --query "local transcription" \
    "$MEDIA/speech_en.wav" "$MEDIA/speech_video.mp4" "$MEDIA/slideshow.mp4" "$MEDIA/coast.jpg" || FAILED=1
done

if [ "${#MODELS[@]}" -gt 0 ]; then
  first_name="${MODELS[0]%%=*}"
  run_real "$first_name-args" "settings-$first_name-args.json" \
    --query "quick brown" "$MEDIA/speech_en.wav" || FAILED=1
fi

multi_name=""
multi_model=""
for entry in "${MODELS[@]}"; do
  path="${entry#*=}"
  case "$path" in
    *.en.bin) ;;
    *) multi_name="${entry%%=*}"; multi_model="$path" ;;
  esac
done
if [ -n "$multi_model" ] && [ -f "$MEDIA/speech_zh.wav" ]; then
  run_real "$multi_name-zh" "settings-$multi_name-zh.json" \
    --query beach --query "公园" --query "语音转写" --query "测试录音" \
    "$MEDIA/speech_zh.wav" "$MEDIA/slideshow.mp4" || FAILED=1
fi

# Degradation paths: real_models is expected to finish with exit 0 while the
# log/JSON show the reasons and degraded flags.
run_real degraded-empty settings-degraded-empty.json --query coast --query speech \
  "$MEDIA/coast.jpg" "$MEDIA/speech_en.wav" || FAILED=1
run_real degraded-switches-off settings-degraded-switches-off.json --query coast \
  "$MEDIA/coast.jpg" || FAILED=1
run_real degraded-missing settings-degraded-missing.json --query coast --query speech \
  "$MEDIA/coast.jpg" "$MEDIA/speech_en.wav" || FAILED=1
run_real degraded-corrupt-model settings-degraded-corrupt-model.json --query quick \
  "$MEDIA/speech_en.wav" || FAILED=1
run_real degraded-timeout settings-degraded-timeout.json --query quick \
  "$MEDIA/speech_en.wav" || FAILED=1
run_real degraded-clip-missing settings-degraded-clip-missing.json --query coast \
  "$MEDIA/coast.jpg" || FAILED=1

# ---- direct whisper-cli runs: SRT/VTT/JSON outputs, wall time and RSS -----
if [ "$DO_DIRECT" -eq 1 ] && [ -x "$WHISPER_BIN" ]; then
  run_direct() { # run_direct <label> <model> <audio> <lang>
    local label="$1" model="$2" audio="$3" lang="$4"
    local base="$OUT/direct-$label"
    local rc
    /usr/bin/time -l "$WHISPER_BIN" -m "$model" -f "$audio" -l "$lang" -of "$base" \
      -ojf -osrt -ovtt -otxt > "$base.stdout" 2> "$base.stderr"
    rc=$?
    printf 'DIRECT %-16s exit=%s\n' "$label" "$rc"
    if [ "$rc" -ne 0 ]; then
      tail -10 "$base.stderr" >&2
      return "$rc"
    fi
    python3 - "$label" "$model" "$audio" "$base" > "$OUT/direct-$label.metrics.txt" <<'METRICS_PY'
import re
import subprocess
import sys

label, model, audio, base = sys.argv[1:5]
stderr = open(base + ".stderr", encoding="utf-8", errors="replace").read()
duration = float(
    subprocess.run(
        [
            "ffprobe",
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
            audio,
        ],
        capture_output=True,
        text=True,
    ).stdout.strip()
    or 0
)
real = re.search(r"^\s*([0-9.]+) real\s+([0-9.]+) user\s+([0-9.]+) sys", stderr, re.M)
rss = re.search(r"^\s*(\d+) +maximum resident set size", stderr, re.M)
peak = re.search(r"^\s*(\d+) +peak memory footprint", stderr, re.M)
timings = dict(re.findall(r"whisper_print_timings:\s+([a-z ]+?) time =\s+([0-9.]+) ms", stderr))
wall = float(real.group(1)) if real else float("nan")
print(f"label {label}")
print(f"model {model}")
print(f"audio {audio} duration_s {duration:.3f}")
print(
    "wall_s "
    + (f"{wall:.3f} user_s {real.group(2)} sys_s {real.group(3)}" if real else "n/a")
    + f" rtf_wall {wall / duration if duration else float('nan'):.4f}"
)
print(
    "max_rss_bytes "
    + (rss.group(1) if rss else "n/a")
    + " peak_footprint_bytes "
    + (peak.group(1) if peak else "n/a")
)
print(
    "whisper_timings_s "
    + " ".join(
        f"{name.strip().replace(' ', '_')} {float(timings.get(name, 'nan')) / 1000.0:.3f}"
        for name in ("load", "encode", "decode", "total")
    )
)
METRICS_PY
    cat "$OUT/direct-$label.metrics.txt"
  }

  for entry in "${MODELS[@]}"; do
    name="${entry%%=*}"
    path="${entry#*=}"
    run_direct "$name" "$path" "$MEDIA/speech_en.wav" en || FAILED=1
  done
  if [ -n "$multi_model" ] && [ -f "$MEDIA/speech_zh.wav" ]; then
    run_direct "$multi_name-zh" "$multi_model" "$MEDIA/speech_zh.wav" zh || FAILED=1
  fi
fi

# ---- CLIP wrapper on four still images (timing + raw tags, logged) --------
if [ "$USE_CLIP" -eq 1 ] && [ -x "$CLIP_PYTHON" ] && [ -f "$CLIP_MODEL_DIR/onnx/model_quantized.onnx" ]; then
  : > "$OUT/clip-4images.log"
  for image in coast mountain night sunset; do
    [ -f "$MEDIA/$image.jpg" ] || continue
    {
      printf '== %s.jpg\n' "$image"
      printf 'command: %s %s --model-dir %s --input %s --duration 0 --times "" --frames 1\n' \
        "$CLIP_PYTHON" "$CLIP_SCRIPT" "$CLIP_MODEL_DIR" "$MEDIA/$image.jpg"
      /usr/bin/time -p "$CLIP_PYTHON" "$CLIP_SCRIPT" --model-dir "$CLIP_MODEL_DIR" \
        --input "$MEDIA/$image.jpg" --duration 0 --times "" --frames 1
      rc=$?
      printf 'exit=%s\n' "$rc"
    } >> "$OUT/clip-4images.log" 2>&1
  done
  cat "$OUT/clip-4images.log"
fi

# ---- collect evidence -----------------------------------------------------
cp "$OUT"/run-*.log "$EVIDENCE_DIR/" 2>/dev/null || true
cp "$OUT"/run-*.err "$EVIDENCE_DIR/" 2>/dev/null || true
for name in "${NAMES[@]}"; do
  for label in "$name-en" "$name-zh" "$name-args"; do
    [ -f "$OUT/$label.json" ] && cp "$OUT/$label.json" "$EVIDENCE_DIR/"
  done
done
for label in degraded-empty degraded-switches-off degraded-missing degraded-corrupt-model \
  degraded-timeout degraded-clip-missing; do
  [ -f "$OUT/$label.json" ] && cp "$OUT/$label.json" "$EVIDENCE_DIR/"
done
cp "$SETTINGS"/*.json "$EVIDENCE_DIR/" 2>/dev/null || true
for file in "$OUT"/direct-*.srt "$OUT"/direct-*.vtt "$OUT"/direct-*.txt "$OUT"/direct-*.json \
  "$OUT"/direct-*.metrics.txt "$OUT"/clip-4images.log; do
  [ -f "$file" ] || continue
  cp "$file" "$EVIDENCE_DIR/outputs/" || FAILED=1
done
for file in "$OUT"/direct-*.stderr; do
  [ -f "$file" ] || continue
  if [ "$(wc -c < "$file" | tr -d ' ')" -le 65536 ]; then
    cp "$file" "$EVIDENCE_DIR/outputs/" || FAILED=1
  fi
done

{
  echo "# Wave 3 route D — real-model benchmark environment"
  echo "date: $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "head: $(git rev-parse HEAD)"
  echo "worktree changes: $(git status --porcelain | wc -l | tr -d ' ') file(s)"
  echo "host: $(uname -srm) · $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m) · ncpu $(sysctl -n hw.ncpu 2>/dev/null) · mem $(sysctl -n hw.memsize 2>/dev/null) bytes"
  echo "os: $(sw_vers -productName 2>/dev/null) $(sw_vers -productVersion 2>/dev/null) ($(sw_vers -buildVersion 2>/dev/null))"
  lock="$(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | grep -o 'CGSSessionScreenIsLocked[^,}]*' || true)"
  echo "session screen locked: ${lock:-not reported/unlocked}"
  echo "rustc: $(rustc --version 2>/dev/null)"
  echo "ffmpeg: $(ffmpeg -version 2>/dev/null | head -1)"
  echo "python: $("$CLIP_PYTHON" --version 2>&1 || echo 'n/a')"
  "$CLIP_PYTHON" -c 'import onnxruntime, tokenizers, numpy; print("onnxruntime", onnxruntime.__version__, "tokenizers", tokenizers.__version__, "numpy", numpy.__version__)' 2>/dev/null || true
  if [ -x "$WHISPER_BIN" ]; then
    echo "whisper-cli: $(shasum -a 256 "$WHISPER_BIN" | cut -d' ' -f1)  $WHISPER_BIN"
    "$WHISPER_BIN" --version 2>&1 | head -2 || true
  fi
  for entry in "${MODELS[@]}"; do
    path="${entry#*=}"
    if [ -f "$path" ]; then
      echo "model ${entry%%=*}: $(shasum -a 256 "$path" | cut -d' ' -f1)  $path  ($(wc -c < "$path" | tr -d ' ') bytes)"
    fi
  done
  if [ "$USE_CLIP" -eq 1 ] && [ -f "$CLIP_MODEL_DIR/onnx/model_quantized.onnx" ]; then
    echo "clip model: $(shasum -a 256 "$CLIP_MODEL_DIR/onnx/model_quantized.onnx" | cut -d' ' -f1)  $CLIP_MODEL_DIR/onnx/model_quantized.onnx"
    echo "clip tokenizer: $(shasum -a 256 "$CLIP_MODEL_DIR/tokenizer.json" | cut -d' ' -f1)  $CLIP_MODEL_DIR/tokenizer.json"
  fi
  echo "image fixtures: $image_source"
  echo "external disk usage (du -sh):"
  du -sh /Volumes/DataExt/tmp/tools /Volumes/DataExt/tmp/tools/whisper.cpp \
    /Volumes/DataExt/tmp/models "$MODEL_DIR" /Volumes/DataExt/tmp/models/clip "$WORK_DIR" 2>/dev/null || true
  du -sh "$WORK_DIR/clip-venv" 2>/dev/null || true
} > "$EVIDENCE_DIR/machine.txt"

{
  echo "# generated fixtures (external, never committed)"
  for file in "$MEDIA"/*.wav "$MEDIA"/*.mp4 "$MEDIA"/*.jpg; do
    [ -f "$file" ] || continue
    duration="$(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$file" 2>/dev/null || echo '-')"
    bytes="$(wc -c < "$file" | tr -d ' ')"
    echo "$(basename "$file") duration_s=$duration bytes=$bytes sha256=$(shasum -a 256 "$file" | cut -d' ' -f1)"
    ref="${file%.*}.ref.txt"
    if [ -f "$ref" ]; then
      echo "  reference: $(basename "$ref") sha256=$(shasum -a 256 "$ref" | cut -d' ' -f1)"
    fi
  done
} > "$EVIDENCE_DIR/fixtures.txt"

{
  for file in "$OUT"/run-*.log; do
    [ -f "$file" ] || continue
    echo "## $(basename "$file")"
    grep -E 'REAL_ANALYSIS' "$file" || true
  done
  for file in "$OUT"/run-*.err; do
    [ -f "$file" ] || continue
    echo "## $(basename "$file") (stderr)"
    cut -c 1-600 "$file" || true
  done
  for file in "$OUT"/direct-*.metrics.txt; do
    [ -f "$file" ] || continue
    echo "## $(basename "$file")"
    cat "$file"
  done
} > "$EVIDENCE_DIR/bench-summary.txt"

echo "evidence written to $EVIDENCE_DIR"
printf 'analysis-real-bench exit=%s\n' "$FAILED"
exit "$FAILED"
