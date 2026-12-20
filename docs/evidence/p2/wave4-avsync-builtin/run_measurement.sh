#!/usr/bin/env bash
set -uo pipefail
OUT=/Volumes/DataExt/tmp/avsync/run
mkdir -p "$OUT"
HELPER=/Volumes/DataExt/tmp/avsync/audio_default.swift
BIN=/Volumes/DataExt/tmp/cargo-targets/onscreen4-6f2376fc/release/spike-b-audio
WAV=/Volumes/DataExt/GitHub/editroom-rs/spikes/b-audio-sync/.media/beeps-48000.wav
LOG="$OUT/session.log"
: > "$LOG"
say() { printf '%s %s\n' "$(date '+%H:%M:%S')" "$*" | tee -a "$LOG"; }
lockstate() { ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c "import sys,json; d=json.load(sys.stdin)[0]; print('CGSSessionScreenIsLocked=', d.get('CGSSessionScreenIsLocked'))"; }
PRE_VOL="$(osascript -e 'get volume settings')"
PRE_VOL_N="$(printf '%s' "$PRE_VOL" | sed -E 's/.*output volume:([0-9]+).*/\1/')"
PRE_MUTED="$(printf '%s' "$PRE_VOL" | sed -E 's/.*output muted:([a-z]+).*/\1/')"
say "== pre-state $(date '+%F %T')"
say "volume(default): $PRE_VOL"
say "lock: $(lockstate)"
say "load: $(uptime | sed 's/.*load/load/')"
swift "$HELPER" 2>&1 | tee -a "$LOG"
say "binary: $BIN sha256=$(shasum -a 256 "$BIN" | cut -d' ' -f1)"
CAF=""
BI_VOL=""; BI_MUTED=""
restore() {
  say "== restore $(date '+%F %T')"
  if [ -n "$BI_VOL" ]; then
    osascript -e "set volume output volume $BI_VOL" >/dev/null 2>&1
    if [ "$BI_MUTED" = "true" ]; then osascript -e 'set volume output muted true' >/dev/null 2>&1; else osascript -e 'set volume output muted false' >/dev/null 2>&1; fi
    say "builtin volume restored to $BI_VOL muted=$BI_MUTED"
  fi
  swift "$HELPER" set "ToDesk Virtual Audio" 2>&1 | tee -a "$LOG"
  osascript -e "set volume output volume $PRE_VOL_N" >/dev/null 2>&1
  if [ "$PRE_MUTED" = "true" ]; then osascript -e 'set volume output muted true' >/dev/null 2>&1; else osascript -e 'set volume output muted false' >/dev/null 2>&1; fi
  [ -n "$CAF" ] && kill "$CAF" 2>/dev/null
  say "volume after restore: $(osascript -e 'get volume settings') (pre: $PRE_VOL)"
  swift "$HELPER" 2>&1 | tee -a "$LOG"
  trap - EXIT INT TERM
}
trap restore EXIT INT TERM
caffeinate -d -i -u -t 600 >/dev/null 2>&1 &
CAF=$!
sleep 1
say "== switch default output -> built-in speaker $(date '+%F %T')"
swift "$HELPER" set "MacBook Air扬声器" 2>&1 | tee -a "$LOG"
BI_BEFORE="$(osascript -e 'get volume settings')"
BI_VOL="$(printf '%s' "$BI_BEFORE" | sed -E 's/.*output volume:([0-9]+).*/\1/')"
BI_MUTED="$(printf '%s' "$BI_BEFORE" | sed -E 's/.*output muted:([a-z]+).*/\1/')"
say "builtin settings before tweak: $BI_BEFORE"
osascript -e 'set volume output muted false' -e 'set volume output volume 30' >/dev/null 2>&1
say "builtin settings after tweak: $(osascript -e 'get volume settings')"
swift "$HELPER" 2>&1 | tee -a "$LOG"
say "lock before run: $(lockstate)"
say "== spike-b live on built-in speaker, 60 s $(date '+%F %T')"
"$BIN" --json --label beeps-wav-builtin-live --mode live --input "$WAV" --seconds 60 > "$OUT/spike-b-live.log" 2>&1
rc=$?
say "spike-b exit=$rc"
grep -E '^RESULT_ROW |^RESULT_JSON ' "$OUT/spike-b-live.log" >> "$LOG" || true
say "lock after run: $(lockstate)"
say "load after run: $(uptime | sed 's/.*load/load/')"
exit "$rc"
