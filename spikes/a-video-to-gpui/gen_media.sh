#!/usr/bin/env bash
# Generates the test clips of spike A with the ffmpeg command line tool.
#
# Every clip stacks two sources, so it has both kinds of compression load:
#   top half    testsrc2    moving bars, text, checkerboard (edges, flat areas)
#   bottom half mandelbrot  fine fractal detail that is hard to compress
#
# Six clips of 10 s each, yuv420p BT.709, GOP = 2 s, 300 frames per 10 s of
# frame rate:
#   h264-1080p30  hevc-1080p30        1920x1080 at 30 fps
#   h264-4kp30    hevc-4kp30          3840x2160 at 30 fps
#   h264-4kp60    hevc-4kp60          3840x2160 at 60 fps (the 4K60 question)
#
# Overrides: SPIKE_MEDIA_SECONDS (length), SPIKE_MEDIA_DIR (output).
# The frame rates are fixed: the matrix in run_all.sh names these files.
# Output: $SPIKE_MEDIA_DIR (default: .media next to this script; not committed).

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
media_dir="${SPIKE_MEDIA_DIR:-$here/.media}"
seconds="${SPIKE_MEDIA_SECONDS:-10}"

command -v ffmpeg >/dev/null 2>&1 || { echo "ffmpeg not found: brew install ffmpeg" >&2; exit 1; }
mkdir -p "$media_dir"

gen() { # gen <name> <width> <height> <fps> <encoder args...>
  local name="$1" width="$2" height="$3" fps="$4"; shift 4
  local out="$media_dir/$name.mp4"
  if [ -f "$out" ]; then echo "exists  $out"; return; fi
  local half_h=$((height / 2)) gop=$((fps * 2)) started=$SECONDS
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

x264=(-c:v libx264 -preset medium -crf 18 -profile:v high -pix_fmt yuv420p)
x265=(-c:v libx265 -preset medium -crf 20 -profile:v main -tag:v hvc1 -pix_fmt yuv420p)

for fps in 30; do
  width=$((1080 * 16 / 9))
  gen "h264-1080p${fps}" "$width" 1080 "$fps" "${x264[@]}"
  gen "hevc-1080p${fps}" "$width" 1080 "$fps" "${x265[@]}" -x265-params "keyint=$((fps * 2)):min-keyint=$((fps * 2)):scenecut=0"
done
for fps in 30 60; do
  width=$((2160 * 16 / 9))
  gen "h264-4kp${fps}" "$width" 2160 "$fps" "${x264[@]}"
  gen "hevc-4kp${fps}" "$width" 2160 "$fps" "${x265[@]}" -x265-params "keyint=$((fps * 2)):min-keyint=$((fps * 2)):scenecut=0"
done

echo
for clip in "$media_dir"/*.mp4; do
  ffprobe -v error -select_streams v:0 \
    -show_entries stream=codec_name,profile,width,height,pix_fmt,r_frame_rate,nb_frames,bit_rate,color_space,color_range \
    -of default=noprint_wrappers=1 "$clip" | tr '\n' ' '
  echo " <- $(basename "$clip")"
done
