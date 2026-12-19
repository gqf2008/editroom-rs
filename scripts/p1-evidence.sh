#!/usr/bin/env bash
# One-command P1 evidence: generate the test media (if missing), build the
# evidence-feature app, run the scripted CLI chain over three videos + audio
# (append / split / markers / linked trim / save .room / export mp4), probe
# the exported file with ffprobe, capture a/b/c offscreen, and write
# docs/evidence/p1/{a_media_library.png,b_timeline.png,c_playback.png,
# d_ffprobe.txt,chain.log}.
#
# The offscreen captures are the app's own renderer (`--capture`, evidence
# feature), not `screencapture`. The gates summary is written separately by
# `CARGO_JOBS=4 LOG_DIR=docs/evidence/p1 scripts/gates.sh`.
#
#   scripts/p1-evidence.sh
#   CARGO_JOBS=4 scripts/p1-evidence.sh
#
# Needs: macOS/Metal + FFmpeg (ffmpeg/ffprobe on PATH or Homebrew) and the
# normal GPUI build prerequisites (AGENTS.md §11). Test media is generated
# into `.media` by scripts/gen-test-media.sh (git-ignored data).

set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-8}"
out_dir="docs/evidence/p1"
mkdir -p "$out_dir"

# 1. Test media: clip-a.mp4 (12 s), clip-b.mp4 (10 s), clip-c.mov (8 s),
#    music.m4a (20 s) in .media (idempotent generator).
need_media=0
for file in clip-a.mp4 clip-b.mp4 clip-c.mov music.m4a; do
  if [ ! -f ".media/$file" ]; then
    need_media=1
  fi
done
if [ "$need_media" -eq 1 ]; then
  scripts/gen-test-media.sh
fi

# 2. Build the evidence binary.
cargo build -p editroom-app --features evidence -j "$jobs"
target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
app="$target_dir/debug/editroom-app"
if [ ! -x "$app" ]; then
  echo "p1-evidence: app binary missing at $app" >&2
  exit 1
fi

work="$target_dir/p1-evidence"
rm -rf "$work"
mkdir -p "$work"

ffmpeg_bin=""
for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
  if [ -x "$candidate" ]; then
    ffmpeg_bin="$candidate"
    break
  fi
done
if [ -z "$ffmpeg_bin" ] && command -v ffmpeg > /dev/null 2>&1; then
  ffmpeg_bin="$(command -v ffmpeg)"
fi
if [ -z "$ffmpeg_bin" ]; then
  echo "p1-evidence: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"
if [ ! -x "$ffprobe_bin" ]; then
  ffprobe_bin="$(command -v ffprobe || true)"
fi
if [ -z "$ffprobe_bin" ] || [ ! -x "$ffprobe_bin" ]; then
  echo "p1-evidence: ffprobe not found next to $ffmpeg_bin" >&2
  exit 1
fi

chain="$out_dir/chain.log"
: > "$chain"
{
  echo "# P1 evidence chain (team/app-wiring) — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git rev-parse HEAD: $(git rev-parse HEAD)"
  echo "app: $app"
  echo "ffprobe: $ffprobe_bin"
  echo "lock state: $(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys; users=json.load(sys.stdin); locked=any(u.get("CGSSessionScreenIsLocked") for u in users); print("locked" if locked else "unlocked")' 2>/dev/null || echo unknown)"
  echo "git status --porcelain (excluding .media):"
  git status --porcelain -- . ':(exclude).media' || true
  echo
} >> "$chain"

run_step() { # run_step <name> <command...>
  local name="$1"; shift
  local stdout="$work/$name.stdout"
  local stderr="$work/$name.stderr"
  {
    echo "## $name"
    printf '$'
    printf ' %q' "$@"
    printf '\n'
  } >> "$chain"
  set +e
  "$@" > "$stdout" 2> "$stderr"
  local rc=$?
  set -e
  local out_bytes
  out_bytes="$(wc -c < "$stdout" | tr -d ' ')"
  {
    echo "exit=$rc stdout=${out_bytes} bytes"
    if [ -s "$stderr" ]; then
      echo "--- stderr ---"
      cat "$stderr"
      echo "--- end stderr ---"
    fi
    if [ "$out_bytes" != "0" ]; then
      echo "--- stdout ---"
      cat "$stdout"
      echo "--- end stdout ---"
    fi
    echo
  } >> "$chain"
  if [ "$rc" -ne 0 ]; then
    echo "p1-evidence: $name failed with exit $rc (see $stderr)" >&2
    exit "$rc"
  fi
  if [ "$name" != "d-ffprobe" ] && [ "$out_bytes" != "0" ]; then
    echo "p1-evidence: $name wrote $out_bytes bytes to stdout; stdout must stay clean" >&2
    exit 1
  fi
}

# 3. Scripted edit chain: import 3 videos + audio, append them to V1/A1,
#    split the first clip at 2 s, add two markers, trim the first clip's tail
#    to 1.5 s (with its linked audio half), save a .room and export p1.mp4.
run_step chain-export "$app" --new \
  --import "$repo/.media/clip-a.mp4" \
  --import "$repo/.media/clip-b.mp4" \
  --import "$repo/.media/clip-c.mov" \
  --import "$repo/.media/music.m4a" \
  --append \
  --select 0 --split 2.0 \
  --marker 1.0:Intro --marker 3.5:Beat \
  --trim 0:tail:1.5 \
  --save "$work/p1.room" \
  --export "$work/p1.mp4"
if [ ! -s "$work/p1.mp4" ] || [ ! -s "$work/p1.room" ]; then
  echo "p1-evidence: the chain did not produce p1.mp4 / p1.room" >&2
  exit 1
fi

{
  echo "## p1.room summary"
  python3 - "$work/p1.room" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1]))
project = doc["project"]
assets = [(a.get("name"), round(a.get("duration", 0), 3), a.get("kind")) for a in project.get("assets", [])]
print("assets:", assets)
clips = []
for c in project.get("clips", []):
    clips.append((
        c.get("kind"),
        round(c.get("start", 0), 3),
        round(c.get("duration", 0), 3),
        c.get("linkID"),
    ))
clips.sort(key=lambda row: (row[1], str(row[0])))
print("clips (kind, start, duration, linkID):")
for row in clips:
    print(" ", row)
markers = [(round(m.get("time", 0), 3), m.get("name")) for m in project.get("markers", [])]
print("markers:", markers)
PY
  echo
} >> "$chain"

# 4. d: raw ffprobe output of the exported file.
run_step d-ffprobe "$ffprobe_bin" -v error \
  -show_entries "format=format_name,duration,size,bit_rate:stream=index,codec_name,codec_type,width,height,r_frame_rate,avg_frame_rate,sample_rate,channels,duration" \
  -of default=noprint_wrappers=1 \
  "$work/p1.mp4"
cp "$work/d-ffprobe.stdout" "$out_dir/d_ffprobe.txt"
for expected in "codec_type=video" "codec_type=audio" "sample_rate=" "channels=" "duration="; do
  if ! grep -q "$expected" "$out_dir/d_ffprobe.txt"; then
    echo "p1-evidence: d_ffprobe.txt is missing $expected" >&2
    exit 1
  fi
done

# 5. a: media library with the imported real videos (full-resolution PNG).
run_step a-library "$app" --new \
  --import "$repo/.media/clip-a.mp4" \
  --import "$repo/.media/clip-b.mp4" \
  --import "$repo/.media/clip-c.mov" \
  --import "$repo/.media/music.m4a" \
  --at 0.5 \
  --capture "$out_dir/a_media_library.png"

# 6. b: saved timeline with >=3 video clips, audio track, playhead, markers.
run_step b-timeline "$app" --open "$work/p1.room" --at 1.0 \
  --capture "$out_dir/b_timeline.png"

# 7. c: playing real decoded frame (Pause icon / advancing timecode / frame).
run_step c-playback "$app" --open "$work/p1.room" --play \
  --capture "$out_dir/c_playback.png"

for file in a_media_library.png b_timeline.png c_playback.png d_ffprobe.txt chain.log; do
  if [ ! -s "$out_dir/$file" ]; then
    echo "p1-evidence: missing evidence file $out_dir/$file" >&2
    exit 1
  fi
done
echo "P1 EVIDENCE OK: $out_dir/{a_media_library.png,b_timeline.png,c_playback.png,d_ffprobe.txt,chain.log}"
