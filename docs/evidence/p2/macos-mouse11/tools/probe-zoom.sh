#!/usr/bin/env bash
# Control: does a synthetic .cghidEventTap double-click on a standard AppKit
# NSWindow title bar zoom it? (probe-mouse.swift: 400x332 titled window at
# (300,324); our synthetic double-click zooms it to 1470x923@(0,33).)
set -u
. "$(dirname "$0")/lib.sh"
rm -f "$T/probe-zoom.log"
"$T/bin/probe-mouse" "$T/probe-zoom.log" >/dev/null 2>&1 &
PP=$!
sleep 1.5
"$T/bin/appctl" activate "$PP" >/dev/null
BEFORE=$("$WINCTL" info "$PP" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $3,$4,$5,$6; exit}')
read -r PX PY PW PH <<< "$BEFORE"
echo "probe window before: $BEFORE"
"$WINCTL" click $((PX + PW / 2)) $((PY + 12)) 2 hid >/dev/null
sleep 1.0
AFTER=$("$WINCTL" info "$PP" | awk '$1 ~ /^[0-9]+$/ && $2==1 && $5+0>100 {print $3,$4,$5,$6; exit}')
echo "probe window after double-click on title bar: $AFTER"
kill "$PP" 2>/dev/null
