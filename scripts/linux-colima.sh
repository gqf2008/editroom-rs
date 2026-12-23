#!/usr/bin/env bash
# Verifies editroom-rs inside a Linux container on a Colima VM (macOS host).
#
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-colima.sh
#   CARGO_JOBS=4 LINK_JOBS=1 LOG_FILE=docs/evidence/p2/wave3-platform/linux-colima.log scripts/linux-colima.sh
#   SKIP_SYNC=1 scripts/linux-colima.sh          # reuse the source already synced
#   STOP_AFTER=1 scripts/linux-colima.sh         # `colima stop` when done (VM data kept)
#   scripts/linux-colima.sh --selftest           # test the gate-verdict logic only
#
# Parameters (environment):
#   COLIMA_HOME  colima profile dir on the external disk (default /Volumes/DataExt/tmp/colima);
#                may not exist yet (created, then resolved with pwd -P); rejected if it
#                contains `..` or resolves outside /Volumes/DataExt/ (or is the root itself)
#   LINUX_DIR    host dir shared with the VM and the container (default
#                /Volumes/DataExt/tmp/editroom-linux; same external-dir guard)
#   CARGO_JOBS   cargo parallelism inside the container for check-only work (default 4)
#   LINK_JOBS    parallelism for the link-heavy `cargo build`/`cargo test` gates (default 1):
#                on the 6 GiB VM two concurrent GNU ld links of editroom-app /
#                spike-b-audio were SIGKILLed (`ld terminated with signal 9`); -j1
#                passes (observed 2026-12-18). Raise only if the VM has more RAM.
#   LOG_FILE     local summary (default docs/evidence/p2/wave3-platform/linux-colima.log)
#   SKIP_SYNC=1  do not rsync the worktree to $LINUX_DIR/vm/src
#   STOP_AFTER=1 run `colima stop` at the end (default: leave the VM running)
#
# VM creation (first run, outside this script, if the profile does not exist):
#   COLIMA_HOME=/Volumes/DataExt/tmp/colima colima start --cpu 4 --memory 6 --disk 40
# This script does the same `colima start --cpu 4 --memory 6 --disk 40` when
# $COLIMA_HOME/_lima/colima is absent and plain `colima start` (reusing the
# profile) when it exists. Minimum configuration the gates were validated on:
# 4 vCPU, 6 GiB RAM, 20 GiB root disk + 40 GiB data disk.
# Supply-chain notes: the FFmpeg 8.1.4 tarball is checked against the pinned
# SHA-256 below; the `ubuntu:24.04` base image and the rustup installer are
# NOT pinned by digest (residual risk recorded in REPORT.md).
#
# What it does (VM data, image and build products all stay on the external disk —
# COLIMA_HOME, LINUX_DIR and the container's CARGO_TARGET_DIR=$LINUX_DIR/vm/target):
#   1. start the colima VM if it is not running;
#   2. make sure the builder container `editroom-linux` exists (image
#      `editroom-linux-base:1.100.0` = Ubuntu 24.04 + apt dev libs + Rust 1.100.0;
#      built here if missing);
#   3. make sure LGPL-only FFmpeg 8.1.4 is installed in the container at
#      /opt/ffmpeg (shared libs, --disable-gpl --disable-nonfree --disable-version3,
#      tarball SHA-256 checked); the product links only these. The distributable
#      LGPL CLI with --enable-libopenh264 is built into /opt/ffmpeg-cli (step 3a;
#      its license texts go to share/licenses/ffmpeg for package-linux.sh). A
#      separate TEST-ONLY CLI is built into /opt/ffmpeg-test and symlinked as
#      /usr/local/bin/ffmpeg (+ffprobe), which locate_ffmpeg() finds before
#      /usr/bin: it has libopenh264 (BSD — the export planner's non-Apple
#      encoder), plus libx264/libx265 for fixture generation only (the planner
#      refuses GPL encoders). /opt/ffmpeg stays LGPL-only; Ubuntu's apt
#      `ffmpeg` CLI (GPL, 6.1.1) is still installed but is no longer the
#      fixture builder — the gates export FFMPEG_BIN=/usr/local/bin/ffmpeg
#      (FFmpeg 8.1.4): FFmpeg 6.1.1 was observed on 2026-12-20 to produce
#      editroom-media's old mid-stream colour-change fixture as bt601 YUV
#      inside a bt709 tag (the `-colorspace` flag only tagged the stream).
#      The fixture builder now pins the RGB→YUV matrix with
#      `scale=out_color_matrix` (issue 19); FFmpeg 6.x has not been
#      re-verified, and if it passes the 8.1.4 FFMPEG_BIN requirement can be
#      simplified;
#   4. rsync this worktree to $LINUX_DIR/vm/src (no .git / target / .media);
#   5. run, inside the container, each gate with its own log and exit code:
#      cargo fetch / fmt --check / build / test --no-fail-fast / clippy /
#      clippy (editroom-app --features evidence) / gen-test-media.sh --demo /
#      xvfb-run -a scripts/smoke.sh (on Linux the smoke takes its frame from
#      the X server — scripts/lib/x11-capture.sh — because gpui 0.3.0 cannot
#      read one back there; it needs imagemagick + x11-utils, installed on
#      demand in step 3d);
#   6. print a summary (tool versions, FFmpeg configure line, per-gate exit code and
#      seconds, failure excerpts, test result lines) and write it to LOG_FILE;
#   7. independently verify the result: the expected gate list below must each
#      appear in rc.txt exactly once with rc=0, no malformed/unexpected rows, and
#      the summary must carry its `=== end ===` marker (an early exit or a
#      dropped line is a failure, not a green run).
#
# Exit code: 0 only when the remote script reached its end marker AND every
# expected gate appears exactly once with exit code 0.

set -uo pipefail

expected_gates=(cargo-fetch fmt build test clippy clippy-evidence gen-media smoke)

say() { printf '%s\n' "$*"; }

# verify_gate_results <rc.txt> <summary.txt>
# Prints the reasons to stderr; returns 0 only when the run is complete and green.
verify_gate_results() {
  local rc_file="$1" summary_file="$2" name count rc unexpected failed=0
  if [ ! -s "$rc_file" ]; then
    echo "verify: missing or empty result table: $rc_file" >&2
    return 1
  fi
  if [ ! -s "$summary_file" ] || ! grep -qx '=== end ===' "$summary_file"; then
    echo "verify: summary missing or without its '=== end ===' marker: $summary_file" >&2
    failed=1
  fi
  for name in "${expected_gates[@]}"; do
    count=$(awk -F'\t' -v n="$name" '$1 == n { c++ } END { print c + 0 }' "$rc_file")
    if [ "$count" -ne 1 ]; then
      echo "verify: gate $name must appear exactly once (found $count)" >&2
      failed=1
      continue
    fi
    rc=$(awk -F'\t' -v n="$name" '$1 == n { print $2 }' "$rc_file")
    if [ -z "$rc" ] || ! printf '%s' "$rc" | grep -Eq '^-?[0-9]+$'; then
      echo "verify: gate $name has an empty or non-numeric exit code" >&2
      failed=1
    elif [ "$rc" -ne 0 ]; then
      echo "verify: gate $name exit=$rc" >&2
      failed=1
    fi
  done
  unexpected=$(awk -F'\t' -v expected="${expected_gates[*]}" '
    BEGIN {
      n = split(expected, list, " ")
      for (i = 1; i <= n; i++) known[list[i]] = 1
    }
    NF != 4 || !($1 in known) || $2 == "" || $4 == "" { print NR ": " $0 }
  ' "$rc_file")
  if [ -n "$unexpected" ]; then
    echo "verify: malformed or unexpected rows in $rc_file:" >&2
    printf '%s\n' "$unexpected" >&2
    failed=1
  fi
  return "$failed"
}

# Fixture self-test for verify_gate_results (no VM needed).
run_selftest() {
  local dir failures=0 rc
  dir=$(mktemp -d "${TMPDIR:-/tmp}/linux-colima-selftest.XXXXXX") || exit 1
  write_rc() { # write_rc <file> <skip-gate-or-empty> <dup-gate-or-empty> <bad-rc-gate-or-empty>
    local file="$1" skip="$2" dup="$3" bad="$4" name code
    : > "$file"
    for name in "${expected_gates[@]}"; do
      [ "$name" = "$skip" ] && continue
      code=0
      [ "$name" = "$bad" ] && code=1
      printf '%s\t%s\t1\tcmd %s\n' "$name" "$code" "$name" >> "$file"
      if [ "$name" = "$dup" ]; then
        printf '%s\t0\t1\tcmd %s\n' "$name" "$name" >> "$file"
      fi
    done
  }
  printf '=== end ===\n' > "$dir/good-summary.txt"
  printf 'summary cut short\n' > "$dir/no-end-summary.txt"
  : > "$dir/empty-summary.txt"

  write_rc "$dir/good-rc.txt" "" "" ""
  check() { # check <expect: ok|fail> <label> <rc_file> <summary_file>
    local expect="$1" label="$2" rc_file="$3" summary="$4"
    verify_gate_results "$rc_file" "$summary" 2> "$dir/$label.err"
    rc=$?
    if { [ "$expect" = ok ] && [ "$rc" -eq 0 ]; } || { [ "$expect" = fail ] && [ "$rc" -ne 0 ]; }; then
      say "selftest PASS $label (expect=$expect rc=$rc)"
    else
      say "selftest FAIL $label (expect=$expect rc=$rc)"
      failures=$((failures + 1))
    fi
  }
  check ok   good             "$dir/good-rc.txt" "$dir/good-summary.txt"
  write_rc "$dir/missing-rc.txt" "clippy-evidence" "" ""
  check fail missing-gate     "$dir/missing-rc.txt" "$dir/good-summary.txt"
  write_rc "$dir/dup-rc.txt" "" "fmt" ""
  check fail duplicate-gate   "$dir/dup-rc.txt" "$dir/good-summary.txt"
  write_rc "$dir/bad-rc.txt" "" "" "clippy"
  check fail non-zero-gate    "$dir/bad-rc.txt" "$dir/good-summary.txt"
  write_rc "$dir/empty-rc.txt" "" "" ""
  sed -i.bak $'s/^build\t0\t/build\t\t/' "$dir/empty-rc.txt"
  check fail empty-rc         "$dir/empty-rc.txt" "$dir/good-summary.txt"
  check fail summary-no-end   "$dir/good-rc.txt" "$dir/no-end-summary.txt"
  check fail empty-summary    "$dir/good-rc.txt" "$dir/empty-summary.txt"
  write_rc "$dir/extra-rc.txt" "" "" ""
  printf 'stray\t0\t1\tcmd stray\n' >> "$dir/extra-rc.txt"
  check fail unexpected-row   "$dir/extra-rc.txt" "$dir/good-summary.txt"
  # A legacy/non-tab "rustup_install=N" line in rc.txt must not be silently
  # accepted (the real script now writes it to rustup-install.rc instead).
  write_rc "$dir/rustup-rc.txt" "" "" ""
  printf 'rustup_install=0\n' >> "$dir/rustup-rc.txt"
  check fail legacy-rustup-line "$dir/rustup-rc.txt" "$dir/good-summary.txt"
  : > "$dir/empty-file.txt"
  check fail empty-file       "$dir/empty-file.txt" "$dir/good-summary.txt"
  check fail missing-file     "$dir/does-not-exist.txt" "$dir/good-summary.txt"

  rm -rf "$dir"
  if [ "$failures" -ne 0 ]; then
    say "linux-colima selftest: $failures case(s) failed"
    return 1
  fi
  say "linux-colima selftest: all cases passed"
  return 0
}

if [ "${1:-}" = "--selftest" ]; then
  run_selftest
  exit $?
fi

repo="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
cd "$repo" || exit 1
LINUX_DIR="${LINUX_DIR:-/Volumes/DataExt/tmp/editroom-linux}"
COLIMA_HOME="${COLIMA_HOME:-/Volumes/DataExt/tmp/colima}"
jobs="${CARGO_JOBS:-4}"
link_jobs="${LINK_JOBS:-1}"
log_file="${LOG_FILE-$repo/docs/evidence/p2/wave3-platform/linux-colima.log}"
container="editroom-linux"
base_image="editroom-linux-base:1.100.0"
ffmpeg_version="8.1.4"
# Pinned SHA-256 of https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz
ffmpeg_sha256="8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac"

# External-dir guard: reject `..`, resolve symlinks with pwd -P, require the real
# path (and the raw spelling) to be strictly inside /Volumes/DataExt/.
require_external_dir() { # require_external_dir <name> <path> <must-exist: 0|1>
  local label="$1" raw="$2" must_exist="$3" real
  case "$raw" in
    *..*) echo "linux-colima: $label must not contain '..' (got $raw)" >&2; return 2 ;;
  esac
  case "$raw" in
    /Volumes/DataExt/*) ;;
    *) echo "linux-colima: $label must be under /Volumes/DataExt/ (got $raw)" >&2; return 2 ;;
  esac
  if [ "$must_exist" = "1" ]; then
    [ -d "$raw" ] || { echo "linux-colima: $label does not exist: $raw" >&2; return 2; }
  else
    mkdir -p "$raw" || return 2
  fi
  real="$(cd "$raw" && pwd -P)" || { echo "linux-colima: cannot resolve $label: $raw" >&2; return 2; }
  case "$real" in
    /Volumes/DataExt/?*) ;;
    *) echo "linux-colima: $label resolves to $real, which is not strictly under /Volumes/DataExt/" >&2; return 2 ;;
  esac
  printf '%s' "$real"
}

LINUX_DIR="$(require_external_dir LINUX_DIR "$LINUX_DIR" 0)" || exit 2
# COLIMA_HOME may not exist yet: the guard creates it (mkdir -p) and checks the
# real path with pwd -P, so a fresh machine reaches the profile-creation branch.
COLIMA_HOME="$(require_external_dir COLIMA_HOME "$COLIMA_HOME" 0)" || exit 2

export COLIMA_HOME
export DOCKER_HOST="unix://$COLIMA_HOME/default/docker.sock"
mkdir -p "$LINUX_DIR/logs" "$LINUX_DIR/vm"

# 1. VM (create the profile with the validated minimum config when it is absent).
if ! colima status > "$LINUX_DIR/logs/colima-status.log" 2>&1; then
  if [ -d "$COLIMA_HOME/_lima/colima" ]; then
    say "linux-colima: starting existing colima profile (COLIMA_HOME=$COLIMA_HOME)"
    colima start > "$LINUX_DIR/logs/colima-start.log" 2>&1
  else
    say "linux-colima: creating a new colima profile (4 CPU / 6 GiB / 40 GB data disk) in $COLIMA_HOME"
    printf '%s\n' "# new profile: colima start --cpu 4 --memory 6 --disk 40" >> "$LINUX_DIR/logs/colima-start.log"
    colima start --cpu 4 --memory 6 --disk 40 >> "$LINUX_DIR/logs/colima-start.log" 2>&1
  fi
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: colima start failed (exit $status; see $LINUX_DIR/logs/colima-start.log)"
    exit "$status"
  fi
fi
colima status > "$LINUX_DIR/logs/colima-status.log" 2>&1

# 2. Builder container. Reuse an existing one (it carries the built FFmpeg);
#    a container left stopped by `colima stop` is started again.
if docker inspect "$container" > /dev/null 2>&1; then
  if [ "$(docker inspect -f '{{.State.Running}}' "$container" 2> /dev/null)" != "true" ]; then
    say "linux-colima: starting existing container $container"
    docker start "$container" > /dev/null
    status=$?
    if [ "$status" -ne 0 ]; then
      say "linux-colima: cannot start container $container (docker exit $status)"
      exit "$status"
    fi
  fi
else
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
      ffmpeg libopenh264-dev libx264-dev libx265-dev libvpx-dev libopus-dev python3-pil fonts-noto-cjk patchelf \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 501 -s /bin/bash builder \
    && mkdir -p /opt/ffmpeg /opt/ffmpeg-cli && chown builder:builder /opt/ffmpeg /opt/ffmpeg-cli
USER builder
WORKDIR /home/builder
RUN curl --proto '=https' --tlsv1.2 -sSf -o /tmp/rustup-init.sh https://sh.rustup.rs \
    && sh /tmp/rustup-init.sh -y \
      --default-toolchain 1.100.0 --profile minimal --component rustfmt --component clippy \
    && rm -f /tmp/rustup-init.sh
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

# 3. LGPL-only FFmpeg shared build inside the container (tarball sha256 pinned).
if ! docker exec "$container" test -f /opt/ffmpeg/lib/pkgconfig/libavutil.pc; then
  say "linux-colima: building LGPL-only FFmpeg $ffmpeg_version in $container (several minutes)"
  docker exec "$container" bash -c "
    set -e
    cd /tmp
    curl -sSfLO https://ffmpeg.org/releases/ffmpeg-$ffmpeg_version.tar.xz
    printf '%s  %s\\n' '$ffmpeg_sha256' 'ffmpeg-$ffmpeg_version.tar.xz' | sha256sum -c -
    mkdir -p /opt/ffmpeg/src
    mv ffmpeg-$ffmpeg_version.tar.xz /opt/ffmpeg/src/
    (cd /opt/ffmpeg/src && sha256sum ffmpeg-$ffmpeg_version.tar.xz > SHA256SUMS)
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

# 3a. Distributable LGPL ffmpeg/ffprobe CLI for package-linux.sh. Same pinned
#     source as /opt/ffmpeg, but with libopenh264 (BSD) so Linux H.264
#     re-encoding works; GPL/nonfree/version3 remain disabled. The package
#     script copies these two license texts into AppDir and refuses to package
#     if they are absent.
# Functional reuse check: libavutil.pc alone is installed early by `make install`
# and would permanently skip repair after a partial install, while none of the
# container gates below exercise /opt/ffmpeg-cli.
if ! docker exec "$container" sh -c '
  set -e
  test -x /opt/ffmpeg-cli/bin/ffmpeg
  test -x /opt/ffmpeg-cli/bin/ffprobe
  test -s /opt/ffmpeg-cli/share/licenses/ffmpeg/COPYING.LGPLv2.1
  test -s /opt/ffmpeg-cli/share/licenses/ffmpeg/LICENSE.md
  ver=$(/opt/ffmpeg-cli/bin/ffmpeg -hide_banner -version 2>/dev/null)
  cfg=$(printf "%s\n" "$ver" | sed -n "s/^ *configuration: //p")
  case "$cfg" in *--enable-libopenh264*) ;; *) exit 1 ;; esac
  case "$cfg" in *--enable-gpl*|*--enable-nonfree*|*--enable-version3*) exit 1 ;; esac
' > /dev/null 2>&1; then
  say "linux-colima: building distributable LGPL FFmpeg $ffmpeg_version CLI in $container"
  docker exec -u root "$container" sh -c \
    'mkdir -p /opt/ffmpeg-cli && chown builder:builder /opt/ffmpeg-cli' || {
    say "linux-colima: cannot prepare /opt/ffmpeg-cli ownership"
    exit 1
  }
  docker exec "$container" bash -c "
    set -e
    cd /opt/ffmpeg/src
    printf '%s  %s\\n' '$ffmpeg_sha256' 'ffmpeg-$ffmpeg_version.tar.xz' | sha256sum -c -
    cd /tmp
    rm -rf /tmp/ffmpeg-$ffmpeg_version
    tar xf /opt/ffmpeg/src/ffmpeg-$ffmpeg_version.tar.xz
    cd ffmpeg-$ffmpeg_version
    ./configure --prefix=/opt/ffmpeg-cli \\
      --disable-gpl --disable-nonfree --disable-version3 \\
      --disable-static --enable-shared \\
      --disable-doc --disable-htmlpages --disable-manpages --disable-podpages --disable-txtpages \\
      --enable-ffmpeg --enable-ffprobe --enable-libopenh264 \\
      --extra-ldflags='-Wl,-rpath,/opt/ffmpeg-cli/lib'
    make -j$jobs
    make install
    mkdir -p /opt/ffmpeg-cli/share/licenses/ffmpeg
    cp COPYING.LGPLv2.1 LICENSE.md /opt/ffmpeg-cli/share/licenses/ffmpeg/
    cd / && rm -rf /tmp/ffmpeg-$ffmpeg_version
  " > "$LINUX_DIR/logs/ffmpeg-cli-build.log" 2>&1
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: distributable LGPL FFmpeg CLI build failed (exit $status; see $LINUX_DIR/logs/ffmpeg-cli-build.log)"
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
    ./configure --prefix=/opt/ffmpeg-test \\
      --disable-nonfree --disable-version3 \\
      --disable-static --enable-shared \\
      --disable-doc --disable-htmlpages --disable-manpages --disable-podpages --disable-txtpages \\
      --enable-ffmpeg --enable-ffprobe \\
      --enable-gpl --enable-libx264 --enable-libx265 --enable-libopenh264 --enable-libvpx --enable-libopus \\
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

# 3c. python3-pil for scripts/analysis-clip-tagger.py (analysis clip_tagger tests).
if ! docker exec "$container" python3 -c 'import PIL' > /dev/null 2>&1; then
  say "linux-colima: installing python3-pil in $container"
  docker exec -u root "$container" sh -c \
    "apt-get update > '$LINUX_DIR/logs/apt-pil.log' 2>&1 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends python3-pil >> '$LINUX_DIR/logs/apt-pil.log' 2>&1"
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: apt-get install python3-pil failed (exit $status; see $LINUX_DIR/logs/apt-pil.log)"
    exit "$status"
  fi
fi

# 3d. Capture tools for the Linux smoke path (scripts/lib/x11-capture.sh:
#     ImageMagick `import` for the root-window grab, `xwininfo` to wait for
#     the window; an ffmpeg CLI for the blankness measure is already there)
#     and patchelf for package-linux.sh's packaged RUNPATH rewrite.
if ! docker exec "$container" sh -c 'command -v import > /dev/null && command -v xwininfo > /dev/null && command -v patchelf > /dev/null' 2> /dev/null; then
  say "linux-colima: installing imagemagick + x11-utils + patchelf in $container"
  docker exec -u root "$container" sh -c \
    "apt-get update > '$LINUX_DIR/logs/apt-capture-tools.log' 2>&1 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends imagemagick x11-utils patchelf >> '$LINUX_DIR/logs/apt-capture-tools.log' 2>&1"
  status=$?
  if [ "$status" -ne 0 ]; then
    say "linux-colima: apt-get install of imagemagick/x11-utils/patchelf failed (exit $status; see $LINUX_DIR/logs/apt-capture-tools.log)"
    exit "$status"
  fi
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
#    is the command's own (no pipes). FFMPEG_BIN is the TEST-ONLY FFmpeg 8.1.4
#    CLI (fixture generation only; GPL codecs allowed in test data); the
#    binaries link /opt/ffmpeg/lib (pkg-config and ld.so.conf point there).
docker exec -i \
  -e CARGO_TARGET_DIR="$LINUX_DIR/vm/target" \
  -e CARGO_BUILD_JOBS="$jobs" \
  -e PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig \
  -e FFMPEG_BIN=/usr/local/bin/ffmpeg \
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
  rc=$?
  # Keep rc.txt strictly one 4-column row per gate: record the rustup result in
  # its own file (not the gate table) and fail fast on non-zero exit.
  printf '%s\n' "$rc" > "$logs/rustup-install.rc"
  if [ "$rc" -ne 0 ]; then
    echo "rustup toolchain install 1.100.0 failed (exit $rc; see rustup-install.log)" >&2
    exit "$rc"
  fi
fi

run_gate cargo-fetch   cargo fetch
run_gate fmt           cargo fmt --all -- --check
run_gate build         cargo build --workspace -j "$link_jobs"
run_gate test          cargo test --workspace --no-fail-fast -j "$link_jobs"
run_gate clippy        cargo clippy --workspace --all-targets -j "$jobs" -- -D warnings
run_gate clippy-evidence cargo clippy -p editroom-app --features evidence --all-targets -j "$jobs" -- -D warnings
run_gate gen-media     scripts/gen-test-media.sh --demo
if command -v xvfb-run > /dev/null 2>&1; then
  run_gate smoke xvfb-run -a scripts/smoke.sh
else
  printf 'smoke\t127\t0\txvfb-run not found\n' >> "$rc_file"
fi

echo "=== editroom-rs Linux verification (colima container) ==="
echo "time:      $(date -Is)"
echo "host:      Linux container on a colima VM (kernel $(uname -srm)); macOS host outside"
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
  printf '%-16s exit=%-3s %5ss  %s\n' "$name" "$rc" "$secs" "$cmd"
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
echo "--- smoke verdict ---"
grep -E '^SMOKE ' "$logs/smoke.log" 2>/dev/null | tail -1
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

# 7. Independent verdict: never trust an empty/partial rc.txt or summary.
verify_gate_results "$LINUX_DIR/logs/rc.txt" "$LINUX_DIR/logs/summary.txt"
verify_status=$?

if [ -n "$log_file" ]; then
  mkdir -p "$(dirname "$log_file")"
  # shellcheck disable=SC2016  # literal $HOME is the replacement text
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
if [ "$verify_status" -ne 0 ]; then
  say "linux-colima: FAILED (gate results missing/duplicated/non-zero; see verify: lines above)"
  exit 1
fi
say "linux-colima: all ${#expected_gates[@]} gates present exactly once and exit 0"
exit 0
