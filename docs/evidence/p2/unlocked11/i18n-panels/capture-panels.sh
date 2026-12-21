#!/usr/bin/env bash
# Real-window (compositor, `screencapture -l`) captures of the Settings, MCP
# and unsaved-changes panels in the four interface languages, for the
# remaining part of issue 33.  Adapted from scripts/onscreen-capture.sh
# (same window selection, MARK synchronisation, stable-capture rule, isolated
# settings file); it does not replace that script.
#
#   EDITROOM_APP=/path/to/release/editroom-app capture-panels.sh <out-dir>
#
# Needs an unlocked session, Screen Recording permission, and an `evidence`
# build of editroom-app.  Each launch gets its own settings file under
# <out-dir> with `app.language` written to it (a file, never an env var).
set -uo pipefail
repo="/Volumes/DataExt/GitHub/editroom-rs/.worktrees/unlocked11"
cd "$repo" || exit 1
out_dir="${1:?usage: capture-panels.sh <out-dir>}"
mkdir -p "$out_dir" || exit 1
out_dir="$(cd "$out_dir" && pwd)"
bin="${EDITROOM_APP:?set EDITROOM_APP to the release evidence build of editroom-app}"
media="${MEDIA_DIR:-$repo/.media}"
attempts="${PANELS_ATTEMPTS:-1}"
mark_tries="${PANELS_MARK_TRIES:-320}"
window_tries="${PANELS_WINDOW_TRIES:-60}"
no_import="${PANELS_NO_IMPORT:-0}"

log() { printf '%s\n' "$*" | tee -a "$out_dir/capture.log"; }
lock_state() {
  if ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - - \
      | grep -q 'CGSSessionScreenIsLocked'; then echo locked; else echo unlocked; fi
}
window_info() { # window_info <pid> -> "id onscreen x y w h owner" (largest on-screen layer-0 window)
  swift - "$1" <<'SWIFT' 2>/dev/null
import CoreGraphics
import Foundation
let pid = Int32(CommandLine.arguments[1]) ?? 0
if let list = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] {
  var best: (onscreen: Int, area: Double, line: String)?
  for w in list where (w["kCGWindowOwnerPID"] as? Int32) == pid && (w["kCGWindowLayer"] as? Int) == 0 {
    let id = w["kCGWindowNumber"] as? Int ?? 0
    let onscreen = (w["kCGWindowIsOnscreen"] as? Bool ?? false) ? 1 : 0
    let b = w["kCGWindowBounds"] as? [String: Any] ?? [:]
    let x = (b["X"] as? Double) ?? 0, y = (b["Y"] as? Double) ?? 0
    let width = (b["Width"] as? Double) ?? 0, height = (b["Height"] as? Double) ?? 0
    let owner = w["kCGWindowOwnerName"] as? String ?? ""
    let area = width * height
    let line = "\(id) \(onscreen) \(Int(x)) \(Int(y)) \(Int(width)) \(Int(height)) \(owner)"
    if best == nil || (onscreen, area) > (best!.onscreen, best!.area) {
      best = (onscreen: onscreen, area: area, line: line)
    }
  }
  if let best = best { print(best.line) }
}
SWIFT
}
wait_window() {
  local pid="$1" tries="$2" info=""
  for _ in $(seq 1 "$tries"); do
    info="$(window_info "$pid")"
    if [ -n "$info" ] && [ "$(printf '%s' "$info" | awk '{print $2}')" = "1" ]; then
      printf '%s' "$info"; return 0
    fi
    if ! kill -0 "$pid" 2>/dev/null; then break; fi
    sleep 0.5
  done
  printf '%s' "$info"
}
wait_mark() { # wait_mark <logfile> <marker> <tries>
  local logfile="$1" marker="$2" tries="$3"
  for _ in $(seq 1 "$tries"); do
    if grep -q "script MARK $marker" "$logfile" 2>/dev/null; then return 0; fi
    if ! kill -0 "$APP_PID" 2>/dev/null; then
      log "FAIL: the app exited before MARK $marker: $(tail -2 "$logfile" | tr '\n' ' ')"
      return 1
    fi
    sleep 0.25
  done
  log "FAIL: timed out waiting for MARK $marker (see $logfile)"
  return 1
}
capture_stable() { # capture_stable <name> <info> <settle>
  local name="$1" info="$2" settle="${3:-0.6}"
  local id x y w h
  id="$(printf '%s' "$info" | awk '{print $1}')"
  read -r x y w h <<< "$(printf '%s' "$info" | awk '{print $3, $4, $5, $6}')"
  sleep "$settle"
  local png="$out_dir/$name.png"
  local prev="" sum="" stable=0 attempt=0 tries=6
  while [ "$attempt" -lt "$tries" ]; do
    attempt=$((attempt + 1))
    if ! screencapture -x -o -l "$id" "$png"; then
      log "SHOT FAIL $name: screencapture -l $id failed (session locked, or no Screen Recording permission)"
      return 1
    fi
    sum="$(shasum -a 256 "$png" | awk '{print $1}')"
    if [ -n "$prev" ] && [ "$sum" = "$prev" ]; then stable=1; break; fi
    prev="$sum"
    sleep 0.4
  done
  local bytes dims
  bytes="$(stat -f %z "$png")"
  dims="$(sips -g pixelWidth -g pixelHeight "$png" 2>/dev/null | awk '/pixelWidth/ {w=$2} /pixelHeight/ {h=$2} END {print w "x" h}')"
  if [ "$bytes" -lt 50000 ]; then
    log "SHOT FAIL $name: $png is only $bytes bytes"; return 1
  fi
  if [ "$stable" -ne 1 ]; then
    log "SHOT FAIL $name: the window kept changing across $tries captures (sha256=$sum)"; return 1
  fi
  log "SHOT OK $name: window $id bounds ${w}x${h}+${x}+${y} pts -> $png ${dims}px $bytes bytes sha256=$sum stable=yes (captures=$attempt)"
}

APP_PID=""
cleanup_app() {
  if [ -n "${APP_PID:-}" ] && kill -0 "$APP_PID" 2>/dev/null; then
    kill "$APP_PID" 2>/dev/null; wait "$APP_PID" 2>/dev/null
  fi
  APP_PID=""
}
trap cleanup_app EXIT INT TERM

shot_panel() { # shot_panel <lang> <shot-name> <marker> <script body on stdin>
  local lang="$1" name="$2" marker="$3"
  local body; body="$(cat)"
  local settings="$out_dir/settings-$lang.json"
  printf '{\n  "app.language": "%s"\n}\n' "$lang" > "$settings"
  local script="$out_dir/$name.txt" applog="$out_dir/$name.app.log"
  local ok=1 attempt=0 info=""
  while [ "$attempt" -lt "$attempts" ]; do
    attempt=$((attempt + 1))
    { printf '%s\n' "$body"; printf 'mark %s\nwait 60000\n' "$marker"; } > "$script"
    if [ "$no_import" = 1 ]; then
      EDITROOM_SETTINGS_PATH="$settings" "$bin" --size 1480x940 \
        --script "$script" > "$applog" 2>&1 &
    else
      EDITROOM_SETTINGS_PATH="$settings" "$bin" --size 1480x940 \
        --import "$media/clip-a.mp4" --append --script "$script" > "$applog" 2>&1 &
    fi
    APP_PID=$!
    info="$(wait_window "$APP_PID" "$window_tries")"
    ok=0
    if [ -z "$info" ]; then
      log "FAIL $name (attempt $attempt): no window (see $applog)"; ok=1
    elif ! wait_mark "$applog" "$marker" "$mark_tries"; then
      log "FAIL $name (attempt $attempt): no MARK (stalled or exited; see $applog)"; ok=1
    fi
    if [ "$ok" -eq 0 ]; then
      capture_stable "$name" "$info" 0.6 || ok=1
      if grep -q 'script \[.*\] FAIL' "$applog"; then
        log "FAIL $name (attempt $attempt): $(grep 'script \[.*\] FAIL' "$applog" | tail -1)"; ok=1
      fi
    fi
    kill "$APP_PID" 2>/dev/null; wait "$APP_PID" 2>/dev/null; APP_PID=""
    if [ "$ok" -eq 0 ]; then
      log "ATTEMPT OK $name (attempt=$attempt)"
      return 0
    fi
    log "RETRY $name: attempt $attempt failed"
  done
  return 1
}

uncommitted="$(git status --porcelain 2>/dev/null | awk '$2 != ".media"' | wc -l | tr -d ' ')"
state="$(lock_state)"
log "=== capture-panels $(date '+%Y-%m-%dT%H:%M:%S%z') session=$state"
if [ "$state" != "unlocked" ]; then log "FAIL: the session is locked"; exit 1; fi
log "HEAD $(git rev-parse --short HEAD) uncommitted=$uncommitted host=$(sysctl -n hw.model) $(sw_vers -productVersion) display=$(system_profiler SPDisplaysDataType 2>/dev/null | awk '/Resolution/ {print $2 "x" $4 " " $6 " " $7; exit}')"
log "app $bin ($("$bin" --no-such-flag 2>&1 | head -1))"

langs="${PANELS_LANGS:-en zh-Hans zh-Hant ja}"
shots="${PANELS_SHOTS:-settings mcp unsaved}"
status_all=0
for lang in $langs; do
  for shot in $shots; do
    name="${lang}_${shot}"
    case "$shot" in
      settings) body=$'panel settings\nassert ui.panel=settings\n' ;;
      mcp) body=$'panel mcp\nassert ui.panel=mcp\n' ;;
      unsaved) body=$'command addMarker\ncommand new\nwait 400\n' ;;
      *) log "FAIL: unknown shot $shot"; status_all=1; continue ;;
    esac
    if ! printf '%s\n' "$body" | shot_panel "$lang" "$name" "${name}_ready"; then
      status_all=1
    fi
    log "after $name: session=$(lock_state)"
  done
done
log "end: session=$(lock_state) $(uptime)"
if [ "$status_all" -ne 0 ]; then log "PANELS FAILED"; exit 1; fi
log "PANELS OK: $(ls "$out_dir"/*.png 2>/dev/null | wc -l | tr -d ' ') shots"
exit 0
