#!/usr/bin/env bash
# Fixtures for the Wave 4 analysis benchmarks (route A), all OUTSIDE the repo.
#
#   scripts/analysis-bench-fixtures.sh [--work-dir /Volumes/DataExt/tmp/analysis-bench]
#
# Creates under <work-dir>/media (never committed; `fixtures-wave4.txt` in the
# work dir lists duration, bytes and sha256 of every file):
#   speech_en.wav / speech_zh.wav       clean `say` speech (16 kHz mono) with
#                                       reference text sidecars (Wave 3 texts)
#   speech_en_long.wav                  ~75 s of English (a WER on more words)
#   speech_mixed.wav                    English/Chinese code-switched: one
#                                       sentence per voice, alternating
#   speech_en_noisy.wav / speech_zh_noisy.wav   the clean clips mixed with pink
#                                       noise 10 dB below the speech RMS level
#   long_30m.mp4 / long_60m.mp4         160x90 @ 2 fps still video + looped
#                                       speech as 32 kbps mono AAC: long, small
#                                       sources for the audio-extraction memory
#                                       measurement (~8 MB / ~16 MB)
# plus the four Desktop Pictures photos and two small videos from Wave 3 when
# they are missing (the CLIP evaluation needs them).
#
# macOS only (`say`); the photos come from the Desktop Pictures thumbnails,
# with an ffmpeg solid-colour fallback.
set -uo pipefail

WORK_DIR=/Volumes/DataExt/tmp/analysis-bench
while [ $# -gt 0 ]; do
  case "$1" in
    --work-dir) WORK_DIR="$2"; shift 2 ;;
    --help|-h) sed -n '2,25p' "$0"; exit 0 ;;
    *) printf 'analysis-bench-fixtures: unknown argument %s\n' "$1" >&2; exit 2 ;;
  esac
done
repo="$(cd "$(dirname "$0")/.." && pwd)"
case "$WORK_DIR" in
  "$repo"|"$repo"/*) printf 'analysis-bench-fixtures: --work-dir must be outside the repo\n' >&2; exit 2 ;;
esac

MEDIA="$WORK_DIR/media"
FIX="$WORK_DIR/fixtures-wave4"
mkdir -p "$MEDIA" "$FIX"
note() { printf 'analysis-bench-fixtures: %s\n' "$*"; }

EN_TEXT="The quick brown fox jumps over the lazy dog. Editing video should be simple, fast, and predictable. Local transcription keeps every recording on this machine, and the transcript is cached so a second search costs almost nothing. We measure speed and accuracy on real audio."
ZH_TEXT="今天天气很好，我们一起去公园散步吧。本地语音转写可以保护隐私，转写结果会被缓存起来，第二次搜索几乎不需要等待。这是第四段测试录音。"
EN_LONG_TEXT="Video editing used to mean expensive hardware and weeks of training. Today a laptop and a free editor are enough to cut a film, add titles and mix the sound. The hard part is no longer the software; it is deciding what the story is. A rough cut is worth more than a perfect plan, so editors start by placing clips on a timeline and watching what happens. Every cut is a question: does this shot belong here, and does the rhythm hold? Colour correction comes later, after the structure is stable. Sound is half of the picture, yet it is often the last thing people think about. A quiet room, a good microphone and a few minutes of cleanup make a recording sound professional. Speech recognition can help too: a transcript lets you search for a sentence, jump to the moment it was said, and write subtitles in a fraction of the time. Local models keep the audio on your machine, which matters for interviews and personal notes. Speed is not everything; accuracy and consistency decide whether the transcript is useful. Measuring both on real recordings is the only way to know which model to pick."
MIXED_EN_1="This meeting is about the quarterly report."
MIXED_ZH_1="我们先看一下销售额的数据。"
MIXED_EN_2="The numbers look better than last quarter."
MIXED_ZH_2="但是成本也增加了不少，我们需要小心。"
MIXED_EN_3="Let's move on to the next slide."

# `say` voices: the first English and the first zh_CN voice the system lists.
# Voice names carry a parenthesised locale ("Samantha (英语（美国）)"), but `say -v`
# takes the short name before the parenthesis; prefer the Wave 3 voices.
EN_VOICE="$(say -v '?' 2>/dev/null | grep -E '^Samantha .* en_US ' | head -1 | sed -E 's/ *\(.*$//')"
[ -n "$EN_VOICE" ] || EN_VOICE="$(say -v '?' 2>/dev/null | grep -E '^[A-Za-z-]+ .* en_US ' | head -1 | sed -E 's/ *\(.*$//')"
ZH_VOICE="$(say -v '?' 2>/dev/null | grep -E '^Tingting .* zh_CN ' | head -1 | sed -E 's/ *\(.*$//')"
[ -n "$ZH_VOICE" ] || ZH_VOICE="$(say -v '?' 2>/dev/null | grep -E '^[A-Za-z-]+ .* zh_CN ' | head -1 | sed -E 's/ *\(.*$//')"
[ -n "$EN_VOICE" ] || { echo "no en_US say voice" >&2; exit 1; }

say_wav() { # say_wav <voice> <text> <out.wav> [rate]
  local voice="$1" text="$2" out="$3" rate="${4:-default}" aiff="${3%.wav}.aiff"
  say -v "$voice" -r "$rate" -o "$aiff" "$text" || { echo "say ($voice) failed" >&2; exit 1; }
  ffmpeg -y -loglevel error -i "$aiff" -ar 16000 -ac 1 -c:a pcm_s16le "$out" || exit 1
  rm -f "$aiff"
}

# ---- clean clips ---------------------------------------------------------
if [ ! -f "$MEDIA/speech_en.wav" ]; then
  say_wav "$EN_VOICE" "$EN_TEXT" "$MEDIA/speech_en.wav" 170
fi
printf '%s\n' "$EN_TEXT" > "$MEDIA/speech_en.ref.txt"

if [ -n "$ZH_VOICE" ]; then
  if [ ! -f "$MEDIA/speech_zh.wav" ]; then
    say_wav "$ZH_VOICE" "$ZH_TEXT" "$MEDIA/speech_zh.wav"
  fi
  printf '%s\n' "$ZH_TEXT" > "$MEDIA/speech_zh.ref.txt"
else
  note "no zh_CN say voice: Chinese, mixed and zh-noisy fixtures are skipped"
fi

if [ ! -f "$MEDIA/speech_en_long.wav" ]; then
  say_wav "$EN_VOICE" "$EN_LONG_TEXT" "$MEDIA/speech_en_long.wav" 170
fi
printf '%s\n' "$EN_LONG_TEXT" > "$MEDIA/speech_en_long.ref.txt"

# ---- code-switched: one sentence per voice, 400 ms of silence between -----
if [ -n "$ZH_VOICE" ] && [ ! -f "$MEDIA/speech_mixed.wav" ]; then
  parts=()
  concat="$FIX/mixed-concat.txt"
  : > "$concat"
  add_part() { # add_part <voice> <text> <name>
    say -v "$1" -o "$FIX/$3.aiff" "$2" || exit 1
    ffmpeg -y -loglevel error -i "$FIX/$3.aiff" -ar 16000 -ac 1 -c:a pcm_s16le \
      -af "apad=pad_dur=0.4" "$FIX/$3.wav" || exit 1
    printf "file '%s'\n" "$FIX/$3.wav" >> "$concat"
  }
  add_part "$EN_VOICE" "$MIXED_EN_1" mixed-1
  add_part "$ZH_VOICE" "$MIXED_ZH_1" mixed-2
  add_part "$EN_VOICE" "$MIXED_EN_2" mixed-3
  add_part "$ZH_VOICE" "$MIXED_ZH_2" mixed-4
  add_part "$EN_VOICE" "$MIXED_EN_3" mixed-5
  ffmpeg -y -loglevel error -f concat -safe 0 -i "$concat" -c:a pcm_s16le "$MEDIA/speech_mixed.wav" || exit 1
fi
if [ -n "$ZH_VOICE" ]; then
  printf '%s %s %s %s %s\n' "$MIXED_EN_1" "$MIXED_ZH_1" "$MIXED_EN_2" "$MIXED_ZH_2" "$MIXED_EN_3" \
    > "$MEDIA/speech_mixed.ref.txt"
fi

# ---- noisy clips: pink noise 10 dB under the clip's RMS level -------------
rms_db() { # rms_db <wav>
  ffmpeg -nostats -i "$1" -af astats=metadata=0:measure_perchannel=none:measure_overall=RMS_level -f null - 2>&1 \
    | awk '/RMS level dB/{print $NF; exit}'
}
noisy() { # noisy <clean.wav> <out.wav> <snr-db>
  local clean="$1" out="$2" snr="$3" level noise_db amp
  level="$(rms_db "$clean")"
  [ -n "$level" ] || { echo "astats gave no RMS for $clean" >&2; exit 1; }
  noise_db="$(awk -v l="$level" -v s="$snr" 'BEGIN{printf "%.2f", l - s}')"
  amp="$(awk -v d="$noise_db" 'BEGIN{printf "%.6f", 10^(d/20)}')"
  ffmpeg -y -loglevel error -i "$clean" -f lavfi -i "anoisesrc=r=16000:c=pink:a=$amp" \
    -filter_complex "[0:a][1:a]amix=inputs=2:duration=first:dropout_transition=0:normalize=0" \
    -c:a pcm_s16le "$out" || exit 1
  printf 'noise amp=%s (noise rms target %s dBFS, speech rms %s dBFS, snr %s dB) -> mix rms %s dBFS\n' \
    "$amp" "$noise_db" "$level" "$snr" "$(rms_db "$out")"
}
[ -f "$MEDIA/speech_en_noisy.wav" ] || noisy "$MEDIA/speech_en.wav" "$MEDIA/speech_en_noisy.wav" 10
cp "$MEDIA/speech_en.ref.txt" "$MEDIA/speech_en_noisy.ref.txt"
if [ -n "$ZH_VOICE" ]; then
  [ -f "$MEDIA/speech_zh_noisy.wav" ] || noisy "$MEDIA/speech_zh.wav" "$MEDIA/speech_zh_noisy.wav" 10
  cp "$MEDIA/speech_zh.ref.txt" "$MEDIA/speech_zh_noisy.ref.txt"
fi

# ---- photos and the two small videos (as in Wave 3) ----------------------
if command -v sips >/dev/null 2>&1 && [ -f "/System/Library/Desktop Pictures/.thumbnails/Big Sur Coastline.heic" ]; then
  for pair in "Big Sur Coastline:coast" "Big Sur Mountains:mountain" \
    "Big Sur Night Grasses:night" "Catalina Sunset:sunset"; do
    src="${pair%%:*}"; dst="${pair##*:}"
    [ -f "$MEDIA/$dst.jpg" ] || sips -s format jpeg -Z 1024 "/System/Library/Desktop Pictures/.thumbnails/$src.heic" \
      --out "$MEDIA/$dst.jpg" >/dev/null 2>&1 || true
  done
fi
if [ ! -f "$MEDIA/coast.jpg" ]; then
  ffmpeg -y -loglevel error -f lavfi -i "color=c=0x2a6fb0:s=640x360" -frames:v 1 "$MEDIA/coast.jpg"
fi
if [ ! -f "$MEDIA/speech_video.mp4" ]; then
  ffmpeg -y -loglevel error -loop 1 -i "$MEDIA/coast.jpg" -i "$MEDIA/speech_en.wav" -shortest \
    -vf "scale=640:360,format=yuv420p" -c:v libx264 -tune stillimage -c:a aac -b:a 96k "$MEDIA/speech_video.mp4"
fi

# ---- long, small sources: still video + looped speech --------------------
long_video() { # long_video <seconds> <out.mp4>
  ffmpeg -y -loglevel error -loop 1 -framerate 2 -i "$MEDIA/coast.jpg" -stream_loop -1 -i "$MEDIA/speech_en.wav" \
    -t "$1" -map 0:v -map 1:a -vf "scale=160:90,format=yuv420p" -c:v libx264 -preset ultrafast -crf 40 \
    -c:a aac -b:a 32k -ac 1 -ar 16000 "$2" || exit 1
}
[ -f "$MEDIA/long_30m.mp4" ] || long_video 1800 "$MEDIA/long_30m.mp4"
[ -f "$MEDIA/long_60m.mp4" ] || long_video 3600 "$MEDIA/long_60m.mp4"

# ---- inventory -----------------------------------------------------------
{
  echo "# generated fixtures (external, never committed)"
  for file in "$MEDIA"/*.wav "$MEDIA"/*.mp4 "$MEDIA"/*.jpg; do
    [ -f "$file" ] || continue
    duration="$(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$file" 2>/dev/null || echo '-')"
    bytes="$(wc -c < "$file" | tr -d ' ')"
    echo "$(basename "$file") duration_s=$duration bytes=$bytes sha256=$(shasum -a 256 "$file" | cut -d' ' -f1)"
    ref="${file%.*}.ref.txt"
    [ -f "$ref" ] && echo "  reference: $(basename "$ref") sha256=$(shasum -a 256 "$ref" | cut -d' ' -f1)"
  done
} > "$FIX/fixtures-wave4.txt"
note "fixtures ready; inventory: $FIX/fixtures-wave4.txt"
