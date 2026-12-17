#!/usr/bin/env bash
# Generates the 10 s test clips of spike A with the ffmpeg command line tool.
#
# Every clip stacks two sources, so it has both kinds of compression load:
#   top half    testsrc2    moving bars, text, checkerboard (edges, flat areas)
#   bottom half mandelbrot  fine fractal detail that is hard to compress
#
# Resolutions, codecs and GOP are fixed; frame rate and length can be overridden:
#   SPIKE_MEDIA_FPS=60 SPIKE_MEDIA_SECONDS=10 ./gen_media.sh
#
# Output: $SPIKE_MEDIA_DIR (default: .media next to this script; not committed).

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
media_dir="${SPIKE_MEDIA_DIR:-$here/.media}"
fps="${SPIKE_MEDIA_FPS:-30}"
seconds="${SPIKE_MEDIA_SECONDS:-10}"
gop=$((fps * 2))

command -v ffmpeg >/dev/null 2>&1 || { echo "ffmpeg not found: brew install ffmpeg" >&2; exit 1; }
mkdir -p "$media_dir"

gen() { # gen <codec> <width> <height> <encoder args...>
  local codec="$1" width="$2" height="$3"; shift 3
  local out="$media_dir/${codec}-$(label "$height")p${fps}.mp4"
  if [ -f "$out" ]; then echo "exists  $out"; return; fi
  local half_h=$((height / 2)) started=$SECONDS
  # shellcheck disable=SC2086
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=${width}x${half_h}:rate=${fps}" \
    -f lavfi -i "mandelbrot=size=${width}x${half_h}:rate=${fps}:maxiter=256" \
    -filter_complex "[0:v][1:v]vstack=inputs=2,format=yuv420p[v]" \
    -map "[v]" -t "$seconds" -an \
    -g "$gop" -keyint_min "$gop" -sc_threshold 0 \
    -color_primaries bt709 -color_trc bt709 -colorspace bt709 \
    -movflags +faststart "$@" "$out"
  echo "built   $out ($((SECONDS - started)) s, $(du -h "$out" | cut -f1))"
}

label() { # 1080 -> "1080", 2160 -> "4k"
  if [ "$1" -ge 2000 ]; then echo "4k"; else echo "$1"; fi
}

for height in 1080 2160; do
  width=$((height * 16 / 9))
  gen h264 "$width" "$height" -c:v libx264 -preset medium -crf 18 -profile:v high -pix_fmt yuv420p
  gen hevc "$width" "$height" -c:v libx265 -preset medium -crf 20 -profile:v main -tag:v hvc1 \
    -pix_fmt yuv420p -x265-params "keyint=${gop}:min-keyint=${gop}:scenecut=0"
done

echo
for clip in "$media_dir"/*.mp4; do
  ffprobe -v error -select_streams v:0 \
    -show_entries stream=codec_name,profile,width,height,pix_fmt,r_frame_rate,nb_frames,bit_rate,color_space,color_range \
    -of default=noprint_wrappers=1 "$clip" | tr '\n' ' '
  echo " <- $(basename "$clip")"
done
