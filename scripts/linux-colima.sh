#!/usr/bin/env bash
# Verifies editroom-rs inside a Linux container on a Colima VM (macOS host).
#
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-colima.sh
#   CARGO_JOBS=4 LOG_FILE=docs/evidence/p2/wave3-platform/linux-colima.log scripts/linux-colima.sh
#   SKIP_SYNC=1 scripts/linux-colima.sh          # reuse the source already synced
#   STOP_AFTER=1 scripts/linux-colima.sh         # `colima stop` when done (VM data kept)
#
# Parameters (environment):
#   COLIMA_HOME  colima profile dir on the external disk (default /Volumes/DataExt/tmp/colima)
#   LINUX_DIR    host dir shared with the VM and the container (default
#                /Volumes/DataExt/tmp/editroom-linux; must be under /Volumes/DataExt)
#   CARGO_JOBS   cargo parallelism inside the container for check-only work (default 4)
#   LINK_JOBS    parallelism for the link-heavy `cargo build`/`cargo test` gates (default 1):
#                on the 6 GiB VM two concurrent GNU ld links of editroom-app /
#                spike-b-audio were SIGKILLed (`ld terminated with signal 9`); -j1
#                passes (observed 2026-12-18). Raise only if the VM has more RAM.
#   LOG_FILE     local summary (default docs/evidence/p2/wave3-platform/linux-colima.log)
#   SKIP_SYNC=1  do not rsync the worktree to $LINUX_DIR/vm/src
#   STOP_AFTER=1 run `colima stop` at the end (default: leave the VM running)
#
# What it does (VM data, image and build products all stay on the external disk —
# COLIMA_HOME, LINUX_DIR and the container's CARGO_TARGET_DIR=$LINUX_DIR/vm/target):
#   1. start the colima VM if it is not running (existing profile is reused;
#      cpu/memory/disk come from the profile: 4 CPU / 6 GiB);
#   2. make sure the builder container `editroom-linux` exists (image
#      `editroom-linux-base:1.100.0` = Ubuntu 24.04 + apt dev libs + Rust 1.100.0;
#      built here if missing);
#   3. make sure LGPL-only FFmpeg 8.1.4 is installed in the container at
#      /opt/ffmpeg (shared libs, --disable-gpl --disable-nonfree --disable-version3);
#      the product links only these. Ubuntu's apt `ffmpeg` CLI (GPL, libx264/x265)
#      is used only to GENERATE test media (AGENTS.md §11), never linked;
#      a second, TEST-ONLY CLI is built into /opt/ffmpeg-test and symlinked as
#      /usr/local/bin/ffmpeg (+ffprobe), which locate_ffmpeg() finds before
#      /usr/bin: it has libopenh264 (BSD — the export planner's non-Apple
#      encoder), plus libx264/libx265 for fixture generation only (the planner
#      refuses GPL encoders). /opt/ffmpeg (what the Rust binary links) stays
#      LGPL-only;
#   4. rsync this worktree to $LINUX_DIR/vm/src (no .git / target / .media);
#   5. run, inside the container, each gate with its own log and exit code:
#      cargo fetch / fmt --check / build / test --no-fail-fast / clippy /
#      gen-test-media.sh --demo / xvfb-run -a scripts/smoke.sh;
#   6. print a summary (tool versions, FFmpeg configure line, per-gate exit code and
#      seconds, failure excerpts, test result lines) and write it to LOG_FILE.
#
# Exit code: 0 only when every gate returned 0.

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
LINUX_DIR="${LINUX_DIR:-/Volumes/DataExt/tmp/editroom-linux}"
COLIMA_HOME="${COLIMA_HOME:-/Volumes/DataExt/tmp/colima}"
jobs="${CARGO_JOBS:-4}"
link_jobs="${LINK_JOBS:-1}"
log_file="${LOG_FILE-$repo/docs/evidence/p2/wave3-platform/linux-colima.log}"
container="editroom-linux"
base_image="editroom-linux-base:1.100.0"
ffmpeg_version="8.1.4"

case "$LINUX_DIR" in
  /Volumes/DataExt/*) ;;
  *) echo "linux-colima: LINUX_DIR must be under /Volumes/DataExt (got $LINUX_DIR)" >&2; exit 2 ;;
esac
case "$COLIMA_HOME" in
  /Volumes/DataExt/*) ;;
  *) echo "linux-colima: COLIMA_HOME must be under /Volumes/DataExt (got $COLIMA_HOME)" >&2; exit 2 ;;
esac

export COLIMA_HOME
export DOCKER_HOST="unix://$COLIMA_HOME/default/docker.sock"
mkdir -p "$LINUX_DIR/logs" "$LINUX_DIR/vm"

say() { printf '%s\n' "$*"; }

# 1. VM
if ! colima status > "$LINUX_DIR/logs/colima-status.log" 2>&1; then
  say "linux-colima: starting colima (COLIMA_HOME=$COLIMA_HOME)"
  colima start > "$LINUX_DIR/logs/colima-start.log" 2>&1
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: colima start failed (exit $status; see $LINUX_DIR/logs/colima-start.log)"
    exit "$status"
  fi
fi
colima status > "$LINUX_DIR/logs/colima-status.log" 2>&1

# 2. Builder container. Reuse an existing one (it carries the built FFmpeg).
if ! docker inspect "$container" > /dev/null 2>&1; then
  if ! docker image inspect "$base_image" > /dev/null 2>&1; then
    say "linux-colima: building base image $base_image (Ubuntu 24.04 + dev libs + Rust 1.100.0)"
    docker build -t "$base_image" - > "$LINUX_DIR/logs/base-image-build.log" 2>&1 <<'DOCKERFILE'
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
ENV PATH=/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential pkg-config clang libclang-dev cmake ninja-build git curl ca-certificates xz-utils nasm yasm \
      python3 \
      libx11-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
      libgl1-mesa-dev libegl1 libgles2 libgl1-mesa-dri mesa-vulkan-drivers libvulkan1 \
      libfontconfig1-dev libfreetype6-dev libasound2-dev \
      libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libwayland-cursor0 libwayland-egl1 \
      xvfb xauth fonts-dejavu-core fonts-liberation \
      ffmpeg libopenh264-dev libx264-dev libx265-dev libvpx-dev libopus-dev fonts-noto-cjk \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 501 -s /bin/bash builder \
    && mkdir -p /opt/ffmpeg && chown builder:builder /opt/ffmpeg
USER builder
WORKDIR /home/builder
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y \
      --default-toolchain 1.100.0 --profile minimal --component rustfmt --component clippy
DOCKERFILE
    status=$?
    if [ "$status" -ne 0 ]; then
      say "linux-colima: base image build failed (exit $status; see $LINUX_DIR/logs/base-image-build.log)"
      exit "$status"
    fi
  fi
  docker run -d --name "$container" \
    -v "$LINUX_DIR:$LINUX_DIR" \
    "$base_image" sleep infinity > /dev/null
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: cannot create container $container (docker exit $status)"
    exit "$status"
  fi
fi

# 3. LGPL-only FFmpeg shared build inside the container.
if ! docker exec "$container" test -f /opt/ffmpeg/lib/pkgconfig/libavutil.pc; then
  say "linux-colima: building LGPL-only FFmpeg $ffmpeg_version in $container (several minutes)"
  docker exec "$container" bash -c "
    set -e
    cd /tmp
    curl -sSfLO https://ffmpeg.org/releases/ffmpeg-$ffmpeg_version.tar.xz
    mkdir -p /opt/ffmpeg/src
    mv ffmpeg-$ffmpeg_version.tar.xz /opt/ffmpeg/src/
    sha256sum /opt/ffmpeg/src/ffmpeg-$ffmpeg_version.tar.xz > /opt/ffmpeg/src/SHA256SUMS
    tar xf /opt/ffmpeg/src/ffmpeg-$ffmpeg_version.tar.xz
    cd ffmpeg-$ffmpeg_version
    ./configure --prefix=/opt/ffmpeg \\
      --disable-gpl --disable-nonfree --disable-version3 \\
      --disable-static --enable-shared \\
      --disable-doc --disable-htmlpages --disable-manpages --disable-podpages --disable-txtpages \\
      --enable-ffmpeg --enable-ffprobe \\
      --extra-ldflags='-Wl,-rpath,/opt/ffmpeg/lib'
    make -j$jobs
    make install
    cd / && rm -rf /tmp/ffmpeg-$ffmpeg_version /tmp/ffmpeg-$ffmpeg_version.tar.xz
  " > "$LINUX_DIR/logs/ffmpeg-build.log" 2>&1
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: FFmpeg build failed (exit $status; see $LINUX_DIR/logs/ffmpeg-build.log)"
    exit "$status"
  fi
fi
# Register /opt/ffmpeg/lib with the dynamic loader (idempotent; needed by the
# test binaries and editroom-app without LD_LIBRARY_PATH).
if ! docker exec "$container" grep -q '^/opt/ffmpeg/lib$' /etc/ld.so.conf.d/opt-ffmpeg.conf 2> /dev/null; then
  docker exec -u root "$container" sh -c \
    'echo /opt/ffmpeg/lib > /etc/ld.so.conf.d/opt-ffmpeg.conf && ldconfig' \
    > "$LINUX_DIR/logs/ldconfig.log" 2>&1
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: ldconfig failed (exit $status; see $LINUX_DIR/logs/ldconfig.log)"
    exit "$status"
  fi
fi

# 3b. Test-only ffmpeg CLI, symlinked as /usr/local/bin/ffmpeg (+ffprobe) because
#     editroom-export's locate_ffmpeg() checks /usr/local/bin before /usr/bin.
#     It carries libopenh264 (BSD; the only non-VideoToolbox encoder the export
#     planner accepts) plus libx264/libx265 (GPL; test-data generators only —
#     the planner refuses GPL encoders) and a CJK font is installed for the
#     render text test. The Rust binary still links ONLY the LGPL-only libs in
#     /opt/ffmpeg; this CLI is never linked into the product.
if ! docker exec "$container" sh -c 'e=$(/usr/local/bin/ffmpeg -hide_banner -encoders 2>/dev/null); for x in libopenh264 libx264 libx265 libvpx-vp9 libopus; do echo "$e" | grep -q "$x" || exit 1; done' 2> /dev/null; then
  say "linux-colima: building test-only FFmpeg $ffmpeg_version CLI in $container"
  docker exec -u root "$container" sh -c \
    "DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libopenh264-dev libx264-dev libx265-dev libvpx-dev libopus-dev fonts-noto-cjk > '$LINUX_DIR/logs/apt-test-cli.log' 2>&1"
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: apt-get install of test-CLI packages failed (exit $status; see $LINUX_DIR/logs/apt-test-cli.log)"
    exit "$status"
  fi
  docker exec -u root "$container" sh -c 'mkdir -p /opt/ffmpeg-test && chown builder:builder /opt/ffmpeg-test'
  docker exec "$container" bash -c "
    set -e
    cd /tmp
    tar xf /opt/ffmpeg/src/ffmpeg-$ffmpeg_version.tar.xz
    cd ffmpeg-$ffmpeg_version
    ./configure --prefix=/opt/ffmpeg-test \
      --disable-nonfree --disable-version3 \
      --disable-static --enable-shared \
      --disable-doc --disable-htmlpages --disable-manpages --disable-podpages --disable-txtpages \
      --enable-ffmpeg --enable-ffprobe \
      --enable-gpl --enable-libx264 --enable-libx265 --enable-libopenh264 --enable-libvpx --enable-libopus \
      --extra-ldflags='-Wl,-rpath,/opt/ffmpeg-test/lib'
    make -j$jobs
    make install
    cd / && rm -rf /tmp/ffmpeg-$ffmpeg_version
  " > "$LINUX_DIR/logs/ffmpeg-test-build.log" 2>&1
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: test-only FFmpeg CLI build failed (exit $status; see $LINUX_DIR/logs/ffmpeg-test-build.log)"
    exit "$status"
  fi
  docker exec -u root "$container" sh -c \
    'ln -sf /opt/ffmpeg-test/bin/ffmpeg /usr/local/bin/ffmpeg && ln -sf /opt/ffmpeg-test/bin/ffprobe /usr/local/bin/ffprobe'
fi

# 4. Source sync (rsync --delete only touches $LINUX_DIR/vm/src).
if [ "${SKIP_SYNC:-0}" != "1" ]; then
  mkdir -p "$LINUX_DIR/vm/src"
  rsync -a --delete \
    --exclude '.git' --exclude 'target' --exclude '.media' --exclude '.worktrees' \
    ./ "$LINUX_DIR/vm/src/"
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: rsync failed (exit $status)"
    exit "$status"
  fi
fi

# 5. Gates inside the container. Each command writes its own log; the exit code
#    is the command's own (no pipes). /usr/bin/ffmpeg is the apt GPL CLI, used
#    only to generate test media; the binaries link /opt/ffmpeg/lib (pkg-config
#    and ld.so.conf point there).
docker exec -i \
  -e CARGO_TARGET_DIR="$LINUX_DIR/vm/target" \
  -e CARGO_BUILD_JOBS="$jobs" \
  -e PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig \
  -e FFMPEG_BIN=/usr/bin/ffmpeg \
  -e CARGO_JOBS="$jobs" \
  -e HOME=/home/builder \
  -e PATH="/home/builder/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
  "$container" bash -s -- "$LINUX_DIR" "$jobs" "$link_jobs" > "$LINUX_DIR/logs/summary.txt" 2> "$LINUX_DIR/logs/summary.stderr" <<'REMOTE'
set -uo pipefail
linux_dir="$1"
jobs="$2"
link_jobs="$3"
src="$linux_dir/vm/src"
logs="$linux_dir/logs"
cd "$src" || { echo "no source at $src"; exit 1; }
rc_file="$logs/rc.txt"
: > "$rc_file"
run_gate() { # run_gate <name> <command...>
  local name="$1"; shift
  local started=$SECONDS
  # stdin is /dev/null: the gate script itself arrives on stdin (bash -s),
  # and a child that read the shared stdin (a test binary, cargo) would eat
  # the rest of the script (observed: clippy/gen-media lines were swallowed).
  "$@" < /dev/null > "$logs/$name.log" 2>&1
  local rc=$?
  printf '%s\t%s\t%s\t%s\n' "$name" "$rc" "$((SECONDS - started))" "$*" >> "$rc_file"
  return 0
}

if ! rustup toolchain list 2>/dev/null | grep -q '^1\.100\.0'; then
  rustup toolchain install 1.100.0 --profile minimal --component rustfmt --component clippy \
    > "$logs/rustup-install.log" 2>&1
  echo "rustup_install=$?" >> "$rc_file"
fi

run_gate cargo-fetch   cargo fetch
run_gate fmt           cargo fmt --all -- --check
run_gate build         cargo build --workspace -j "$link_jobs"
run_gate test          cargo test --workspace --no-fail-fast -j "$link_jobs"
run_gate clippy        cargo clippy --workspace --all-targets -j "$jobs" -- -D warnings
run_gate gen-media     scripts/gen-test-media.sh --demo
if command -v xvfb-run > /dev/null 2>&1; then
  run_gate smoke xvfb-run -a scripts/smoke.sh
else
  echo "smoke$'\t'127$'\t'0$'\txvfb-run not found" >> "$rc_file"
fi

echo "=== editroom-rs Linux verification (colima container) ==="
echo "time:      $(date -Is)"
echo "host:      macOS host, colima VM $(uname -srm)"
echo "os:        $(. /etc/os-release 2>/dev/null; echo "${PRETTY_NAME:-unknown}")"
echo "cpus:      $(nproc)"
echo "disk:      $(df -h "$linux_dir" | awk 'NR==2 {print $4 " free on " $6}')"
echo "rustc:     $(rustc --version 2>&1)"
echo "cargo:     $(cargo --version 2>&1)"
echo "target:    $CARGO_TARGET_DIR"
echo "jobs:      clippy/smoke -j $jobs; build/test -j $link_jobs (6 GiB VM: parallel links OOM)"
echo
echo "--- ffmpeg ---"
echo "linked libs (pkg-config): $PKG_CONFIG_PATH"
for lib in libavcodec libavformat libavutil libswscale libswresample; do
  echo "pkg-config $lib: $(pkg-config --modversion "$lib" 2>&1)"
done
echo "configure: $(/opt/ffmpeg/bin/ffmpeg -version 2>&1 | sed -n 's/^ *configuration: //p' | cut -c1-240)"
echo "gpl libs linked into /opt/ffmpeg: $(ls /opt/ffmpeg/lib/libavcodec.so.* /opt/ffmpeg/lib/libavformat.so.* 2>/dev/null | xargs -r ldd 2>/dev/null | grep -ci -E 'x264|x265') (expect 0)"
echo
echo "--- gates ---"
while IFS=$'\t' read -r name rc secs cmd; do
  printf '%-14s exit=%-3s %5ss  %s\n' "$name" "$rc" "$secs" "$cmd"
done < "$rc_file"
echo
echo "--- failure excerpts ---"
while IFS=$'\t' read -r name rc secs cmd; do
  [ "$rc" = "0" ] && continue
  echo "### $name (exit $rc)"
  grep -n -i -E 'error(\[|:)|could not|not found|No package|failed to|panicked' "$logs/$name.log" 2>/dev/null | head -15
  echo "--- tail ---"
  tail -10 "$logs/$name.log" 2>/dev/null
  echo
done < "$rc_file"
echo "--- test result lines ---"
if [ -f "$logs/test.log" ]; then
  grep -E '^test result:' "$logs/test.log" | head -40
  echo "totals: $(grep -E '^test result:' "$logs/test.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}')"
fi
echo
echo "=== end ==="
REMOTE
status=$?

say "----- remote output -----"
cat "$LINUX_DIR/logs/summary.txt"
say "-------------------------"
if [ -s "$LINUX_DIR/logs/summary.stderr" ]; then
  say "linux-colima: container stderr:"
  cat "$LINUX_DIR/logs/summary.stderr" >&2
fi

failed_names="$(grep -E '^[a-z0-9-]+ +exit=[1-9]' "$LINUX_DIR/logs/summary.txt" 2>/dev/null | awk '{print $1}')"

if [ -n "$log_file" ]; then
  mkdir -p "$(dirname "$log_file")"
  sed -E 's#/home/[A-Za-z0-9._-]+/#$HOME/#g' "$LINUX_DIR/logs/summary.txt" > "$log_file"
  say "linux-colima: summary written to $log_file"
fi

if [ "${STOP_AFTER:-0}" = "1" ]; then
  colima stop > "$LINUX_DIR/logs/colima-stop.log" 2>&1
  say "linux-colima: colima stop exit $?"
fi

if [ "$status" -ne 0 ]; then
  say "linux-colima: docker exec exited $status"
  exit "$status"
fi
if [ -n "$failed_names" ]; then
  say "linux-colima: FAILED gates: $(echo $failed_names)"
  exit 1
fi
say "linux-colima: all gates exit 0"
exit 0
