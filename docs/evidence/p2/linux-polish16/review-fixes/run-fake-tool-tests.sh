#!/usr/bin/env bash
set -u
base=/Volumes/DataExt/tmp/editroom-release-linux15
export DOCKER_HOST=unix:///Volumes/DataExt/tmp/colima-editroom-release15/default/docker.sock
fake="$base/fake-tools/fake-appimagetool.sh"
fake_nonexec="$base/fake-tools/fake-appimagetool-nonexec.sh"
fake_sha="$(shasum -a 256 "$fake" | awk '{print $1}')"
appimage="$base/vm/target/dist/Editroom-0.1.0-aarch64.AppImage"
outdir="$base/logs/review-fixes"
mkdir -p "$outdir"
summary="$outdir/fake-tool-tests.txt"
: > "$summary"

run_case() { # run_case <name> <expected_rc> <expected_pattern> <path_mode: default|shims> <appimagetool> <sha_value> <fake_mode>
  local name="$1" exp_rc="$2" pat="$3" path_mode="$4" tool="$5" sha="$6" mode="$7"
  local path_val="/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
  case "$path_mode" in
    shims-stat) path_val="$base/fake-tools/shims-stat:$path_val" ;;
    shims-sha)  path_val="$base/fake-tools/shims-sha:$path_val" ;;
  esac
  local log="$outdir/$name.log"
  rm -f "$appimage"
  docker exec \
    -e CARGO_HOME="$base/cargo-home" \
    -e CARGO_TARGET_DIR="$base/vm/target" \
    -e CARGO_NET_OFFLINE=true \
    -e PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig \
    -e FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli \
    -e CARGO_JOBS=3 \
    -e HOME=/home/builder \
    -e PATH="$path_val" \
    -e APPIMAGETOOL="$tool" \
    ${sha:+-e APPIMAGETOOL_SHA256="$sha"} \
    -e FAKE_MODE="$mode" \
    -w "$base/vm/src" editroom-linux scripts/package-linux.sh \
    > "$log" 2>&1
  local rc=$?
  local absent=ok
  if [ -e "$appimage" ]; then absent=PRESENT; fi
  local pat_ok=yes
  grep -qF -- "$pat" "$log" || pat_ok=NO
  local verdict=PASS
  [ "$rc" = "$exp_rc" ] || verdict=FAIL
  [ "$pat_ok" = yes ] || verdict=FAIL
  [ "$absent" = ok ] || verdict=FAIL
  printf '%s\trc=%s (expect %s)\tpattern=%s\ttarget_absent=%s\t%s\n' "$name" "$rc" "$exp_rc" "$pat_ok" "$absent" "$verdict" >> "$summary"
  echo "$name: rc=$rc expect=$exp_rc pattern=$pat_ok absent=$absent $verdict"
}

run_case T01-require-sha   1 'APPIMAGETOOL_SHA256 is required to run appimagetool' default "$fake" '' nonelf
run_case T02-sha-mismatch  1 'appimagetool sha256 mismatch' default "$fake" "$(printf '0%.0s' $(seq 1 64))" nonelf
run_case T03-sha-malformed 1 'is not a hex SHA-256' default "$fake" "$(printf 'z%.0s' $(seq 1 64))" nonelf
run_case T04-sha-short     1 'must be 64 hex characters' default "$fake" 'abc123' nonelf
run_case T05-not-executable 1 'appimagetool is not executable' default "$fake_nonexec" "$(printf 'a%.0s' $(seq 1 64))" nonelf
run_case T06-non-elf       1 'AppImage is not an ELF file' default "$fake" "$fake_sha" nonelf
run_case T07-small         1 'is not plausible for an AppDir' default "$fake" "$fake_sha" small
run_case T08-tool-fails    3 'removed any partial AppImage' default "$fake" "$fake_sha" fail
run_case T09-no-output     1 'appimagetool produced no output' default "$fake" "$fake_sha" nooutput
run_case T10-empty-size    1 'cannot read a numeric AppImage size' shims-stat "$fake" "$fake_sha" bigelf
run_case T11-empty-sha     1 'cannot hash the AppImage' shims-sha "$fake" "$fake_sha" bigelf

fail=$(grep -c $'\tFAIL$' "$summary" || true)
echo "failures=$fail"
exit "$fail"
