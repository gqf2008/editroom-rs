# Sourced by every script that runs cargo: keeps build products on the
# external disk, in a directory of this repository's own.
#
# `~/.cargo-external-target.sh` gives interactive zsh a per-repository
# CARGO_TARGET_DIR through its `cargo` function, but a bash script only sees
# the shared `.../_direct` fallback. Re-derive the per-repository directory
# with the same rule (<repo>-<sha1 of the repo root, first 8 hex digits>).
# An explicitly chosen CARGO_TARGET_DIR is left alone.

_target_dir_script_set() {
  local root
  root="$(git rev-parse --show-toplevel 2>/dev/null)" || return 0
  local base="/Volumes/DataExt/tmp/cargo-targets"
  [ -d "$base" ] && [ -w "$base" ] || return 0
  case "${CARGO_TARGET_DIR:-}" in
    "$base/_direct" | "")
      CARGO_TARGET_DIR="$base/$(basename "$root")-$(printf '%s' "$root" | shasum -a 1 | cut -c1-8)"
      export CARGO_TARGET_DIR
      ;;
  esac
}

_target_dir_script_set
