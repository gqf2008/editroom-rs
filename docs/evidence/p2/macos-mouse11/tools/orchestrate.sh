#!/usr/bin/env bash
# Runs the given scenario scripts one after another (each scenario activates
# its own window before interacting and kills its app on exit). A scenario
# that exits 75 (could not make its window frontmost) is retried after a pause.
set -u
. "$(dirname "$0")/lib.sh"
PROGRESS="$T/orchestrate-progress.log"
: > "$PROGRESS"
for t in "$@"; do
  attempt=0
  while :; do
    attempt=$((attempt + 1))
    echo "$(date +%H:%M:%S) start $t (attempt $attempt)" >> "$PROGRESS"
    tmp="$LOGS/.$t.tmp.log"
    ( cd "$(dirname "$0")" && "./$t" ) > "$tmp" 2>&1
    rc=$?
    if [ "$rc" -eq 0 ]; then
      mv "$tmp" "$LOGS/${t%.sh}.log"
      echo "$(date +%H:%M:%S) DONE $t rc=0" >> "$PROGRESS"
      break
    elif [ "$rc" -eq 75 ]; then
      echo "$(date +%H:%M:%S) RETRY $t (not frontmost)" >> "$PROGRESS"
      rm -f "$tmp"
      sleep 2
    else
      echo "$(date +%H:%M:%S) FAIL $t rc=$rc (see $tmp)" >> "$PROGRESS"
      break
    fi
  done
  sleep 1
done
echo "$(date +%H:%M:%S) ORCHESTRATE COMPLETE" >> "$PROGRESS"
