#!/usr/bin/env bash
# Builds the Swift helpers used by run.sh into /Volumes/DataExt/tmp/appquit14/bin.
set -eu
EV="$(cd "$(dirname "$0")/.." && pwd)"
BIN=/Volumes/DataExt/tmp/appquit14/bin
mkdir -p "$BIN"
swiftc -O "$EV/tools/winctl.swift" -o "$BIN/winctl"
swiftc -O "$EV/tools/terminate.swift" -o "$BIN/terminate"
swiftc -O "$EV/tools/frontpid.swift" -o "$BIN/frontpid"
ls -la "$BIN"
