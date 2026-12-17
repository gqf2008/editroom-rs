#!/usr/bin/env bash
# Generates the audio fixtures of spike B with the ffmpeg command line tool.
#
# The signal marks time itself: a 1 kHz burst of 40 ms (5 ms raised edges)
# starts exactly at sample k * rate, i.e. on every whole second. The playhead
# in the spike crosses the "0" mark of its one-second ruler at the same
# moment, so sync can also be checked by eye and ear.
#
#   beeps-<rate>.wav  stereo pcm_s16le, the reference
#   beeps-<rate>.m4a  the same as AAC in MP4 (what phones and cameras record)
#   beeps-<rate>.aac  the same as AAC in ADTS
#
# SPIKE_AUDIO_RATE and SPIKE_AUDIO_SECONDS override rate and length; the
# rate should match the output device so the spike need not resample.
# Output: $SPIKE_MEDIA_DIR (default: .media next to this script; not committed).

set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
media_dir="${SPIKE_MEDIA_DIR:-$here/.media}"
rate="${SPIKE_AUDIO_RATE:-48000}"
seconds="${SPIKE_AUDIO_SECONDS:-65}"

command -v ffmpeg >/dev/null 2>&1 || { echo "ffmpeg not found: brew install ffmpeg" >&2; exit 1; }
mkdir -p "$media_dir"

wav="$media_dir/beeps-${rate}.wav"
m4a="$media_dir/beeps-${rate}.m4a"
adts="$media_dir/beeps-${rate}.aac"

if [ ! -f "$wav" ]; then
  # Gate: 5 ms fade in, open until 40 ms, 5 ms fade out; restarts every second.
  ffmpeg -hide_banner -loglevel error -y \
    -f lavfi -i "aevalsrc=0.5*min(max(mod(t\,1)/0.005\,0)\,1)*min(max((0.04-mod(t\,1))/0.005\,0)\,1)*sin(2*PI*1000*t):s=${rate}:d=${seconds}" \
    -ac 2 -c:a pcm_s16le "$wav"
  echo "built   $wav"
else
  echo "exists  $wav"
fi
[ -f "$m4a" ] || { ffmpeg -hide_banner -loglevel error -y -i "$wav" -c:a aac -b:a 192k -movflags +faststart "$m4a"; echo "built   $m4a"; }
[ -f "$adts" ] || { ffmpeg -hide_banner -loglevel error -y -i "$wav" -c:a aac -b:a 192k -f adts "$adts"; echo "built   $adts"; }

echo
for f in "$wav" "$m4a" "$adts"; do
  printf '%s  %s\n' "$(basename "$f")" "$(ffprobe -v error -show_entries stream=codec_name,sample_rate,channels,bit_rate,duration -of default=noprint_wrappers=1 "$f" | tr '\n' ' ')"
done
