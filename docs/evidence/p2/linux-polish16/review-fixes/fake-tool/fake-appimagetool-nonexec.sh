#!/bin/sh
# Fake appimagetool used only to exercise package-linux.sh guard failures.
out="${2:-}"
case "${FAKE_MODE:-nonelf}" in
  nonelf) printf 'not an ELF\n' > "$out"; exit 0 ;;
  small) printf '\177ELF' > "$out"; i=0; while [ "$i" -lt 100 ]; do printf 'x' >> "$out"; i=$((i + 1)); done; exit 0 ;;
  bigelf) printf '\177ELF' > "$out"; dd if=/dev/zero bs=1024 count=2048 >> "$out" 2>/dev/null; exit 0 ;;
  fail) printf 'partial' > "$out"; exit 3 ;;
  nooutput) exit 0 ;;
  *) exit 97 ;;
esac
