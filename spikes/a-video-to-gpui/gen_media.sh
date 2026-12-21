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
#
# `--long` additionally generates the non-looping playback clips the P1
# acceptance runs need: the same four 1080p30 / 4K30 H.264 / HEVC clips at
# >= 60 s (default 70 s: a 60 s measured window plus 2 s warm-up and start-up
# slack must fit without reaching the end of the clip). Names carry the
# length, e.g. `h264-1080p30-70s.mp4`; `SPIKE_LONG_SECONDS` overrides it.
# The 4K60 clips stay 10 s: only their decode throughput is measured, and a
# 70 s 4K60 encode is a long x265 run for no extra answer.
# `--open-gop` adds a 10 s HEVC open-GOP clip (`hevc-1080p30-opengop.mp4`)
# for the seek fixture of the hardware-decode spike.

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
media_dir="${SPIKE_MEDIA_DIR:-$here/.media}"
seconds="${SPIKE_MEDIA_SECONDS:-10}"
long_seconds=0
open_gop=0
for arg in "$@"; do
  case "$arg" in
    --long) long_seconds="${SPIKE_LONG_SECONDS:-70}" ;;
    --long=*) long_seconds="${arg#--long=}" ;;
    --open-gop) open_gop=1 ;;
    *) echo "unknown argument $arg (usage: gen_media.sh [--long[=SECONDS]] [--open-gop])" >&2; exit 2 ;;
  esac
done
if [ "$long_seconds" != 0 ] && [ "$long_seconds" -lt 60 ]; then
  echo "gen_media: --long needs at least 60 s (got $long_seconds)" >&2; exit 2
fi

command -v ffmpeg >/dev/null 2>&1 || { echo "ffmpeg not found: brew install ffmpeg" >&2; exit 1; }
mkdir -p "$media_dir"

gen() { # gen <name> <width> <height> <fps> <length_s> <encoder args...>
  local name="$1" width="$2" height="$3" fps="$4" length="$5"; shift 5
  local out="$media_dir/$name.mp4"
  if [ -f "$out" ]; then echo "exists  $out"; return; fi
  local half_h=$((height / 2)) gop=$((fps * 2)) started=$SECONDS
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "testsrc2=size=${width}x${half_h}:rate=${fps}" \
    -f lavfi -i "mandelbrot=size=${width}x${half_h}:rate=${fps}:maxiter=256" \
    -filter_complex "[0:v][1:v]vstack=inputs=2,format=yuv420p[v]" \
    -map "[v]" -t "$length" -an \
    -g "$gop" -keyint_min "$gop" -sc_threshold 0 \
    -color_primaries bt709 -color_trc bt709 -colorspace bt709 \
    -movflags +faststart "$@" "$out"
  echo "built   $out ($((SECONDS - started)) s, $(du -h "$out" | cut -f1))"
}

x264=(-c:v libx264 -preset medium -crf 18 -profile:v high -pix_fmt yuv420p)
x265=(-c:v libx265 -preset medium -crf 20 -profile:v main -tag:v hvc1 -pix_fmt yuv420p)

for fps in 30; do
  width=$((1080 * 16 / 9))
  gen "h264-1080p${fps}" "$width" 1080 "$fps" "$seconds" "${x264[@]}"
  gen "hevc-1080p${fps}" "$width" 1080 "$fps" "$seconds" "${x265[@]}" -x265-params "keyint=$((fps * 2)):min-keyint=$((fps * 2)):scenecut=0"
done
for fps in 30 60; do
  width=$((2160 * 16 / 9))
  gen "h264-4kp${fps}" "$width" 2160 "$fps" "$seconds" "${x264[@]}"
  gen "hevc-4kp${fps}" "$width" 2160 "$fps" "$seconds" "${x265[@]}" -x265-params "keyint=$((fps * 2)):min-keyint=$((fps * 2)):scenecut=0"
done

if [ "$open_gop" = 1 ]; then
  # Seek fixture for the hardware spike: HEVC with open-GOP (CRA pictures),
  # 10 s, keyint 2 s, no scene cuts.
  width=$((1080 * 16 / 9))
  gen "hevc-1080p30-opengop" "$width" 1080 30 10 "${x265[@]}" \
    -x265-params "keyint=60:min-keyint=60:scenecut=0:open-gop=1"
fi

if [ "$long_seconds" != 0 ]; then
  for fps in 30; do
    width=$((1080 * 16 / 9))
    gen "h264-1080p${fps}-${long_seconds}s" "$width" 1080 "$fps" "$long_seconds" "${x264[@]}"
    gen "hevc-1080p${fps}-${long_seconds}s" "$width" 1080 "$fps" "$long_seconds" "${x265[@]}" -x265-params "keyint=$((fps * 2)):min-keyint=$((fps * 2)):scenecut=0"
  done
  width=$((2160 * 16 / 9))
  gen "h264-4kp30-${long_seconds}s" "$width" 2160 30 "$long_seconds" "${x264[@]}"
  gen "hevc-4kp30-${long_seconds}s" "$width" 2160 30 "$long_seconds" "${x265[@]}" -x265-params "keyint=60:min-keyint=60:scenecut=0"
fi

echo
for clip in "$media_dir"/*.mp4; do
  ffprobe -v error -select_streams v:0 \
    -show_entries stream=codec_name,profile,width,height,pix_fmt,r_frame_rate,nb_frames,bit_rate,color_space,color_range \
    -of default=noprint_wrappers=1 "$clip" | tr '\n' ' '
  echo " <- $(basename "$clip")"
done
