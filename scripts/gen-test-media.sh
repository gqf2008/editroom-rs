#!/usr/bin/env bash
# Generates the shared test/demo clips into MEDIA_DIR (default `.media` at
# the repo root, git-ignored). Every file is skipped when it already exists,
# so the script is idempotent and can be re-run by any member or test.
#
#   scripts/gen-test-media.sh                 # into ./.media
#   scripts/gen-test-media.sh --demo          # also the seven shell demo clips
#   DEMO=1 scripts/gen-test-media.sh          #   (same as --demo)
#   MEDIA_DIR=/path/to/dir scripts/gen-test-media.sh
#   FFMPEG_BIN=/path/to/ffmpeg scripts/gen-test-media.sh
#
# `--demo` / DEMO=1 additionally writes the media the desktop shell's demo
# cut uses (`crates/editroom-app/src/backend/demo.rs`) into `$MEDIA_DIR/demo`:
# dillama-{arrival,fence,jump,night}.mp4, bbb-butterfly.mp4,
# sintel-{snow,sunset}.mp4. They are synthetic lavfi test patterns with the
# same names, shapes and durations as the cut's references (never real
# footage); `scripts/gen-demo-media.sh` is the one-line wrapper for it.
#
# What each clip carries and why:
#
#   clip-a.mp4   H.264 1280x720@30, 12 s, GOP 2 s. Picture: lavfi `testsrc`
#                with a burned-in running timestamp. Audio: one short beep
#                per second (pitch rises per second) over a noise floor —
#                decode/seek/waveform tests key on the beeps.
#   clip-b.mp4   H.264 1920x1080@30, 10 s, GOP 2 s. Picture: `gradients`
#                animation with a `testsrc` timestamp strip overlaid at the
#                bottom. Audio: slow dual-tone sweep + noise floor.
#   clip-c.mov   HEVC (-tag:v hvc1) 1280x720@25, 8 s, GOP 2 s, `testsrc`
#                timestamp. Audio: one beep per second, another scale.
#   music.m4a    audio-only AAC, 20 s: a synthesized C-major chord with a
#                slow tremolo.
#   voice.wav    audio-only PCM s16, 6 s, mono: a loud 100 ms beep each
#                second over a quiet hum — clean landmarks for the
#                decode-audio seek test and the waveform bucket test.
#
# Burned-in timecode, a note on drawtext: Homebrew's FFmpeg 8.1 on this
# machine is built without libfreetype, so `drawtext` (and `%{pts:hms}`) is
# unavailable. The lavfi `testsrc` source renders its running timestamp with
# an internal bitmap font, which serves the same purpose: a screenshot of a
# decoded frame shows the source time it was taken at, proving decode and
# seek correctness. Clip titles live in the files' `-metadata title` and in
# the visually distinct bottom bar (drawbox) per clip.
#
# Test media is data, not linked code: encoding uses libx264/libx265 from the
# Homebrew ffmpeg CLI; nothing GPL is linked into the product (AGENTS.md §11).

set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
MEDIA_DIR="${MEDIA_DIR:-$repo/.media}"
gen_demo="${DEMO:-0}"
for arg in "$@"; do
  case "$arg" in
    --demo) gen_demo=1 ;;
  esac
done
mkdir -p "$MEDIA_DIR"

# Locate ffmpeg: FFMPEG_BIN wins, then the usual Homebrew paths, then PATH.
ffmpeg_bin() {
  local candidate
  if [ -n "${FFMPEG_BIN:-}" ] && [ -x "$FFMPEG_BIN" ]; then
    printf '%s' "$FFMPEG_BIN"
    return 0
  fi
  for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
    if [ -x "$candidate" ]; then
      printf '%s' "$candidate"
      return 0
    fi
  done
  if command -v ffmpeg > /dev/null 2>&1; then
    command -v ffmpeg
    return 0
  fi
  echo "gen-test-media: no ffmpeg found (set FFMPEG_BIN)" >&2
  return 1
}
FF="$(ffmpeg_bin)"

# Runs ffmpeg unless the output already exists (idempotent regeneration).
gen() { # gen <output> <args...>
  local out="$1"
  shift
  if [ -f "$out" ]; then
    echo "skip $(basename "$out") (exists)"
    return 0
  fi
  echo "gen   $(basename "$out")"
  "$FF" -y -hide_banner -loglevel error -nostdin "$@" "$out"
}

# --- clip-a: H.264 720p30 12 s, testsrc timestamp, per-second beeps ---------
gen "$MEDIA_DIR/clip-a.mp4" \
  -f lavfi -i "testsrc=size=1280x720:rate=30:decimals=2" \
  -f lavfi -i "aevalsrc=if(between(mod(t\,1)\,0.05\,0.25)\,(0.40+0.03*mod(floor(t)\,12))*sin(2*PI*(180+120*mod(floor(t)\,12))*t)\,0)+0.04*(2*random(0)-1)+0.04*sin(2*PI*60*t):s=48000:c=stereo:d=12" \
  -filter_complex "[0:v]drawbox=x=0:y=ih-36:w=iw:h=36:color=DarkRed@0.55:t=fill[title]" \
  -map "[title]" -map 1:a \
  -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p \
  -g 60 -keyint_min 60 -sc_threshold 0 \
  -c:a aac -b:a 128k \
  -metadata title="clip-a: testsrc 1280x720 30fps 12s, beeps rising per second" \
  -movflags +faststart -t 12

# --- clip-b: H.264 1080p30 10 s, gradients + timestamp strip ---------------
gen "$MEDIA_DIR/clip-b.mp4" \
  -f lavfi -i "gradients=size=1920x1080:rate=30:speed=0.05" \
  -f lavfi -i "testsrc=size=1920x136:rate=30:decimals=2" \
  -filter_complex "[1:v]drawbox=x=0:y=0:w=iw:h=136:color=DarkBlue@0.55:t=fill[title];[0:v][title]overlay=0:944:format=auto[v]" \
  -f lavfi -i "aevalsrc=0.35*sin(2*PI*(330+220*sin(2*PI*0.5*t))*t)+0.05*(2*random(0)-1)+0.03*sin(2*PI*90*t):s=48000:c=stereo:d=10" \
  -map "[v]" -map 2:a \
  -c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p \
  -g 60 -keyint_min 60 -sc_threshold 0 \
  -c:a aac -b:a 128k \
  -metadata title="clip-b: gradients 1920x1080 30fps 10s, timestamp strip" \
  -movflags +faststart -t 10

# --- clip-c: HEVC 720p25 8 s, another beep scale ---------------------------
gen "$MEDIA_DIR/clip-c.mov" \
  -f lavfi -i "testsrc=size=1280x720:rate=25:decimals=2" \
  -f lavfi -i "aevalsrc=if(between(mod(t\,1)\,0.1\,0.35)\,0.45*sin(2*PI*(240+100*mod(floor(t)\,8))*t)\,0)+0.03*(2*random(0)-1)+0.03*sin(2*PI*55*t):s=48000:c=stereo:d=8" \
  -filter_complex "[0:v]drawbox=x=0:y=ih-36:w=iw:h=36:color=DarkGreen@0.55:t=fill[title]" \
  -map "[title]" -map 1:a \
  -c:v libx265 -preset veryfast -crf 26 -pix_fmt yuv420p \
  -x265-params log-level=error \
  -g 50 -keyint_min 50 -sc_threshold 0 \
  -tag:v hvc1 \
  -c:a aac -b:a 128k \
  -metadata title="clip-c: HEVC testsrc 1280x720 25fps 8s" \
  -movflags +faststart -t 8

# --- music.m4a: audio-only AAC 20 s ----------------------------------------
gen "$MEDIA_DIR/music.m4a" \
  -f lavfi -i "aevalsrc=0.20*sin(2*PI*261.63*t)+0.20*sin(2*PI*329.63*t)+0.20*sin(2*PI*392.00*t)+0.16*sin(2*PI*523.25*t)*(0.6+0.4*sin(2*PI*0.25*t))+0.02*(2*random(0)-1):s=44100:c=stereo:d=20" \
  -c:a aac -b:a 128k \
  -metadata title="music: C-major chord with slow tremolo, 20s" \
  -movflags +faststart -t 20

# --- voice.wav: audio-only PCM 6 s, loud beeps over a quiet hum ------------
gen "$MEDIA_DIR/voice.wav" \
  -f lavfi -i "aevalsrc=if(between(mod(t\,1)\,0.2\,0.3)\,0.8*sin(2*PI*(280+60*mod(floor(t)\,6))*t)\,0.08*sin(2*PI*140*t)):s=48000:c=mono:d=6" \
  -c:a pcm_s16le \
  -metadata title="voice: 100ms beeps each second over a quiet hum, 6s mono" \
  -t 6

# --- Shell demo clips (--demo): same names the demo cut references ----------
if [ "$gen_demo" = "1" ]; then
  DEMO_DIR="$MEDIA_DIR/demo"
  mkdir -p "$DEMO_DIR"
  # Synthetic patterns: distinct pictures, 16:9, each with its own tone bed so
  # the A1 twins have a waveform. 1920x1080 at 24/25 fps for the first five,
  # 854x480 for the two sintel clips (same as the previous demo data).
  gen "$DEMO_DIR/dillama-arrival.mp4" \
    -f lavfi -i "testsrc=size=1920x1080:rate=24:decimals=2" \
    -f lavfi -i "aevalsrc=0.25*sin(2*PI*220*t)+0.12*sin(2*PI*440*t)+0.03*(2*random(0)-1):s=48000:c=stereo:d=12" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 48 -keyint_min 48 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 12

  gen "$DEMO_DIR/dillama-fence.mp4" \
    -f lavfi -i "gradients=size=1920x1080:rate=24:speed=0.03" \
    -f lavfi -i "aevalsrc=0.25*sin(2*PI*262*t)+0.10*(2*random(0)-1):s=48000:c=stereo:d=10" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 48 -keyint_min 48 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 10

  gen "$DEMO_DIR/dillama-jump.mp4" \
    -f lavfi -i "smptebars=size=1920x1080:rate=24" \
    -f lavfi -i "aevalsrc=0.24*sin(2*PI*330*t)+0.12*sin(2*PI*660*t):s=48000:c=stereo:d=10" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 48 -keyint_min 48 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 10

  gen "$DEMO_DIR/dillama-night.mp4" \
    -f lavfi -i "testsrc=size=1920x1080:rate=24:decimals=2" \
    -f lavfi -i "aevalsrc=0.22*sin(2*PI*174*t)+0.03*(2*random(0)-1):s=48000:c=stereo:d=12" \
    -vf "eq=brightness=-0.28:saturation=0.5" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 48 -keyint_min 48 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 12

  gen "$DEMO_DIR/bbb-butterfly.mp4" \
    -f lavfi -i "testsrc=size=1920x1080:rate=25:decimals=2" \
    -f lavfi -i "aevalsrc=0.25*sin(2*PI*392*t)+0.10*sin(2*PI*784*t):s=48000:c=stereo:d=10" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 50 -keyint_min 50 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 10

  gen "$DEMO_DIR/sintel-snow.mp4" \
    -f lavfi -i "gradients=size=854x480:rate=24:speed=0.05" \
    -f lavfi -i "aevalsrc=0.25*sin(2*PI*294*t)+0.08*(2*random(0)-1):s=48000:c=stereo:d=9" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 48 -keyint_min 48 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 9

  gen "$DEMO_DIR/sintel-sunset.mp4" \
    -f lavfi -i "testsrc=size=854x480:rate=24:decimals=2" \
    -f lavfi -i "aevalsrc=0.25*sin(2*PI*349*t)+0.08*sin(2*PI*698*t):s=48000:c=stereo:d=10" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p \
    -g 48 -keyint_min 48 -sc_threshold 0 -c:a aac -b:a 96k \
    -movflags +faststart -t 10
fi

echo "done: $MEDIA_DIR"
