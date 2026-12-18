#!/usr/bin/env bash
# Generates the desktop shell's demo media into `.media/demo` (plus the shared
# audio-only `music.m4a` / `voice.wav` one level above, which the demo cut uses
# for its A2 music bed and library): a thin wrapper around
# scripts/gen-test-media.sh --demo. Git-ignored test data; every file is
# skipped when it already exists.
#
#   scripts/gen-demo-media.sh
#   MEDIA_DIR=/path/to/dir scripts/gen-demo-media.sh
#   FFMPEG_BIN=/path/to/ffmpeg scripts/gen-demo-media.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
exec env DEMO=1 "$here/gen-test-media.sh" --demo "$@"
