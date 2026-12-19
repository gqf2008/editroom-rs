# Sourced by every script that runs cargo: keeps build products on the
# external disk, in a directory of this repository's own.
#
# `~/.cargo-external-target.sh` gives interactive zsh a per-repository
# CARGO_TARGET_DIR through its `cargo` function, but a bash script only sees
# the shared `.../_direct` fallback. Re-derive the per-repository directory
# with the same rule (<repo>-<sha1 of the repo root, first 8 hex digits>).
# An explicitly chosen CARGO_TARGET_DIR is left alone.
#
# Convention (issue 14): source this only AFTER the script has cd'd to its
# own repository root (`repo="$(cd "$(dirname "$0")/.." && pwd)"; cd "$repo"`).
# The directory is derived from `git rev-parse --show-toplevel` of the
# *current* directory, so a script sourced before its own cd would pick the
# target of whatever checkout the caller happened to be in (or none at all
# outside a repository, leaving the shared fallback directory). The scripts
# run the same from the repository root either way.

_target_dir_script_set() {
  local root
  root="$(git rev-parse --show-toplevel 2>/dev/null)" || return 0
  local base="/Volumes/DataExt/tmp/cargo-targets"
  if [ ! -d "$base" ] || [ ! -w "$base" ]; then
    # Say so: the next build may write into the checkout, which the project
    # forbids when that is on the internal disk.
    printf 'target-dir.sh: %s is missing or not writable; CARGO_TARGET_DIR stays %s\n' \
      "$base" "${CARGO_TARGET_DIR:-<unset>}" >&2
    return 0
  fi
  case "${CARGO_TARGET_DIR:-}" in
    "$base/_direct" | "")
      CARGO_TARGET_DIR="$base/$(basename "$root")-$(printf '%s' "$root" | shasum -a 1 | cut -c1-8)"
      export CARGO_TARGET_DIR
      ;;
  esac
}

_target_dir_script_set
