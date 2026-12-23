#!/usr/bin/env bash
# Notarizes and staples an Editroom macOS DMG whose app is Developer ID signed.
#
# This script UPLOADS the disk image to Apple's notary service. It is never
# called by scripts/package-macos.sh; run it explicitly, only after the Owner
# has authorized notarization. It creates no keychain item and changes no
# system setting.
#
#   scripts/notarize-macos.sh --dmg <dist>/Editroom-<v>-macos-<arch>.dmg \
#     --app <dist>/Editroom.app \
#     --identity "$MACOS_DEVELOPER_ID_APPLICATION" \
#     --apple-id-file <file> --team-id-file <file> --password-file <file>
#
#   # local signature/DMG checks only (no credentials, no network):
#   scripts/notarize-macos.sh --preflight --dmg <dmg> --app <app> --identity "$ID"
#
# Options:
#   --dmg FILE            signed DMG produced by scripts/package-macos.sh
#   --app DIR             the Developer ID signed Editroom.app placed in it
#   --identity ID         Developer ID Application identity used to sign the
#                         DMG (CODESIGN_IDENTITY is the fallback)
#   --apple-id-file FILE  file with the Apple ID (NOTARY_APPLE_ID_FILE)
#   --team-id-file FILE   file with the Team ID (NOTARY_TEAM_ID_FILE)
#   --password-file FILE  file with the app-specific password
#                         (NOTARY_PASSWORD_FILE)
#   --keychain-profile P  existing notarytool keychain profile instead of the
#                         three credential files (NOTARY_KEYCHAIN_PROFILE)
#   --output-dir DIR      directory for redacted logs and summary
#                         (default: <dmg directory>/notarize-evidence)
#   --volume-name NAME    volume name of the rebuilt DMG
#                         (default: "Editroom <version from Cargo.toml>")
#   --timeout DURATION    notarytool --wait timeout (default: 30m)
#   --preflight           verify app/DMG locally and exit (no upload)
#   --selftest            argument and redaction negative tests (no upload)
#   -h, --help
#
# Flow: sign the DMG, submit (1), staple the DMG and the app, rebuild the DMG
# from the stapled app, sign it, submit (2), staple the final DMG, then verify
# stapler validate, spctl, codesign and hdiutil. Any submission that is not
# Accepted fetches a redacted notarytool log and exits non-zero; the first
# stapled DMG and its DMG-SHA256.txt are left untouched if submission 2
# or final verification fails (the rebuilt DMG replaces $dmg only after all
# final checks pass). Credential
# values are never printed. Every log written under --output-dir is redacted:
# Apple ID emails become <APPLE_ID>, and the Apple ID, Team ID, password and
# signing identity become <REDACTED>.

set -uo pipefail
umask 022

repo="$(cd "$(dirname "$0")/.." && pwd)"

dmg=""
app=""
identity="${CODESIGN_IDENTITY:-}"
apple_id_file="${NOTARY_APPLE_ID_FILE:-}"
team_id_file="${NOTARY_TEAM_ID_FILE:-}"
password_file="${NOTARY_PASSWORD_FILE:-}"
keychain_profile="${NOTARY_KEYCHAIN_PROFILE:-}"
output_dir=""
volume_name=""
notary_timeout="30m"
preflight=0
selftest_mode=0
cli_cred_files=0
cli_keychain_profile=0

usage() {
  sed -n '2,/^$/p' "$0"
}

# Replace credentials and personal identifiers with placeholders.
redact() { # redact <src> <dst> <secrets-file> [extra-secret]
  python3 -I - "$1" "$2" "${3:-}" "${4:-}" <<'PY'
import os, re, sys
src, dst, secrets_path, extra = sys.argv[1:5]
try:
    with open(src, 'r', encoding='utf-8', errors='replace') as handle:
        text = handle.read()
except OSError as err:
    print(f"redact: cannot read {src}: {err}", file=sys.stderr)
    sys.exit(1)
text = re.sub(r'[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}', '<APPLE_ID>', text)
text = re.sub(r'(TeamIdentifier=)[A-Za-z0-9]+', r'\g<1><REDACTED>', text)
secrets = []
if secrets_path and os.path.isfile(secrets_path):
    for line in open(secrets_path, 'r', encoding='utf-8', errors='replace'):
        value = line.rstrip('\n')
        if len(value) >= 3:
            secrets.append(value)
if extra:
    secrets.append(extra)
for value in sorted(set(secrets), key=len, reverse=True):
    text = text.replace(value, '<REDACTED>')
with open(dst, 'w', encoding='utf-8') as handle:
    handle.write(text)
PY
}

json_field() { # json_field <key> <file>
  python3 -I - "$1" "$2" <<'PY'
import json, sys
key, path = sys.argv[1], sys.argv[2]
try:
    with open(path, 'r', encoding='utf-8') as handle:
        data = json.load(handle)
except Exception:
    sys.exit(1)
value = data.get(key)
if value is None:
    sys.exit(1)
print(value)
PY
}

selftest() {
  local option tmp
  for option in --dmg --app --identity --apple-id-file --team-id-file \
    --password-file --keychain-profile --output-dir --volume-name --timeout; do
    "$0" "$option" > /dev/null 2>&1
    if [ "$?" -ne 2 ]; then
      echo "notarize-macos: selftest failed: $option without a value" >&2
      return 1
    fi
    "$0" "$option" "" > /dev/null 2>&1
    if [ "$?" -ne 2 ]; then
      echo "notarize-macos: selftest failed: $option with an empty value" >&2
      return 1
    fi
    "$0" "$option" --preflight > /dev/null 2>&1
    if [ "$?" -ne 2 ]; then
      echo "notarize-macos: selftest failed: $option accepted another option as its value" >&2
      return 1
    fi
  done
  "$0" --no-such-option > /dev/null 2>&1
  if [ "$?" -ne 2 ]; then
    echo "notarize-macos: selftest failed: unknown option was not rejected" >&2
    return 1
  fi
  "$0" --keychain-profile kp --apple-id-file f > /dev/null 2>&1
  if [ "$?" -ne 2 ]; then
    echo "notarize-macos: selftest failed: conflicting credential flags were not rejected" >&2
    return 1
  fi
  "$0" --preflight --dmg /nonexistent.dmg --app /nonexistent.app --identity x > /dev/null 2>&1
  if [ "$?" -ne 2 ]; then
    echo "notarize-macos: selftest failed: missing DMG was not rejected" >&2
    return 1
  fi
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/notarize-selftest.XXXXXX")" || return 1
  printf 'hello user@example.com pw=SuperSecretValue123 team=TEAM123456 TeamIdentifier=TEAMID9999\n' > "$tmp/in.txt"
  printf 'user@example.com\nSuperSecretValue123\nTEAM123456\n' > "$tmp/secrets"
  if ! redact "$tmp/in.txt" "$tmp/out.txt" "$tmp/secrets" "Dev ID Test"; then
    echo "notarize-macos: selftest failed: redact returned non-zero on readable input" >&2
    rm -rf "$tmp"
    return 1
  fi
  if grep -q 'user@example.com\|SuperSecretValue123\|TEAM123456\|TEAMID9999' "$tmp/out.txt"; then
    echo "notarize-macos: selftest failed: redaction leaked a secret" >&2
    rm -rf "$tmp"
    return 1
  fi
  if ! grep -q '<APPLE_ID>' "$tmp/out.txt" || ! grep -q '<REDACTED>' "$tmp/out.txt"; then
    echo "notarize-macos: selftest failed: redaction placeholders missing" >&2
    rm -rf "$tmp"
    return 1
  fi
  rm -rf "$tmp" || return 1
  echo "notarize-macos: option and redaction selftest OK"
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dmg | --app | --identity | --apple-id-file | --team-id-file | \
      --password-file | --keychain-profile | --output-dir | --volume-name | --timeout)
      if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        echo "notarize-macos: $1 requires a non-empty value" >&2
        usage >&2
        exit 2
      fi
      case "${2:-}" in
        -*)
          echo "notarize-macos: $1 requires a value, got option-like '$2'" >&2
          usage >&2
          exit 2 ;;
      esac
      case "$1" in
        --dmg) dmg="$2" ;;
        --app) app="$2" ;;
        --identity) identity="$2" ;;
        --apple-id-file) apple_id_file="$2"; cli_cred_files=1 ;;
        --team-id-file) team_id_file="$2"; cli_cred_files=1 ;;
        --password-file) password_file="$2"; cli_cred_files=1 ;;
        --keychain-profile) keychain_profile="$2"; cli_keychain_profile=1 ;;
        --output-dir) output_dir="$2" ;;
        --volume-name) volume_name="$2" ;;
        --timeout) notary_timeout="$2" ;;
      esac
      shift 2
      ;;
    --preflight) preflight=1; shift ;;
    --selftest) selftest_mode=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "notarize-macos: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [ "$cli_keychain_profile" -eq 1 ] && [ "$cli_cred_files" -eq 1 ]; then
  echo "notarize-macos: --keychain-profile cannot be combined with --apple-id-file/--team-id-file/--password-file" >&2
  usage >&2
  exit 2
fi
if [ "$cli_cred_files" -eq 1 ]; then
  # Explicit credential files on the command line override an ambient
  # NOTARY_KEYCHAIN_PROFILE environment variable.
  keychain_profile=""
fi
if [ "$selftest_mode" = "1" ]; then
  selftest
  exit $?
fi

if [ -z "$dmg" ] || [ ! -f "$dmg" ]; then
  echo "notarize-macos: --dmg must name an existing disk image" >&2
  exit 2
fi
case "$dmg" in
  *.dmg) ;;
  *) echo "notarize-macos: --dmg must end in .dmg (hdiutil requires it)" >&2; exit 2 ;;
esac
if [ -z "$app" ] || [ ! -d "$app" ]; then
  echo "notarize-macos: --app must name an existing app bundle" >&2
  exit 2
fi
dmg="$(cd "$(dirname "$dmg")" && pwd -P)/$(basename "$dmg")"
app="$(cd "$app" && pwd -P)"
for tool in xcrun codesign hdiutil spctl python3; do
  if ! command -v "$tool" > /dev/null 2>&1; then
    echo "notarize-macos: required tool not found: $tool" >&2
    exit 1
  fi
done

if [ -z "$output_dir" ]; then
  output_dir="$(dirname "$dmg")/notarize-evidence"
fi
mkdir -p "$output_dir" || exit 1
output_dir="$(cd "$output_dir" && pwd -P)" || exit 1
raw_dir="$output_dir/.raw"
rm -rf "$raw_dir" || exit 1
mkdir -p "$raw_dir" || exit 1
chmod 700 "$raw_dir" || exit 1
secrets_file="$raw_dir/secrets"
: > "$secrets_file" || exit 1
chmod 600 "$secrets_file" || exit 1
cleanup() {
  rm -rf "$raw_dir"
}
trap cleanup EXIT

if [ "$preflight" = "1" ]; then
  rm -f "$output_dir"/preflight-*.txt || exit 1
  echo "notarize-macos: preflight app codesign verification"
  codesign --verify --deep --strict --verbose=2 "$app" > "$raw_dir/preflight-codesign-app.txt" 2>&1
  rc=$?
  redact "$raw_dir/preflight-codesign-app.txt" "$output_dir/preflight-codesign-app.txt" "$secrets_file" "$identity" || exit 1
  if [ "$rc" -ne 0 ]; then
    cat "$output_dir/preflight-codesign-app.txt" >&2
    echo "notarize-macos: app signature verification failed (exit $rc)" >&2
    exit "$rc"
  fi
  codesign -dv --verbose=2 "$app" > "$raw_dir/preflight-codesign-info.txt" 2>&1
  rc=$?
  redact "$raw_dir/preflight-codesign-info.txt" "$output_dir/preflight-codesign-info.txt" "$secrets_file" "$identity" || exit 1
  if [ "$rc" -ne 0 ] ||
      ! grep -q 'Authority=Developer ID Application:' "$raw_dir/preflight-codesign-info.txt" ||
      ! grep -Eq '[[:space:]]flags=.*[(,]runtime[,)]' "$raw_dir/preflight-codesign-info.txt"; then
    cat "$output_dir/preflight-codesign-info.txt" >&2
    echo "notarize-macos: preflight failed: --app must be signed with a Developer ID Application certificate and hardened runtime (--options runtime)" >&2
    exit 1
  fi
  hdiutil verify "$dmg" > "$raw_dir/preflight-hdiutil-verify.txt" 2>&1
  rc=$?
  redact "$raw_dir/preflight-hdiutil-verify.txt" "$output_dir/preflight-hdiutil-verify.txt" "$secrets_file" "$identity" || exit 1
  if [ "$rc" -ne 0 ]; then
    cat "$output_dir/preflight-hdiutil-verify.txt" >&2
    echo "notarize-macos: DMG verification failed (exit $rc)" >&2
    exit "$rc"
  fi
  codesign --verify --verbose=2 "$dmg" > "$raw_dir/preflight-codesign-dmg.txt" 2>&1
  rc=$?
  redact "$raw_dir/preflight-codesign-dmg.txt" "$output_dir/preflight-codesign-dmg.txt" "$secrets_file" "$identity" || exit 1
  if [ "$rc" -eq 0 ]; then
    echo "notarize-macos: preflight OK (Developer ID app and DMG signature valid); DMG would be re-signed before submission"
  else
    echo "notarize-macos: preflight OK (Developer ID app valid; DMG is unsigned and will be signed with --identity before submission)"
  fi
  exit 0
fi

if [ -z "$identity" ]; then
  echo "notarize-macos: --identity (or CODESIGN_IDENTITY) is required to sign the DMG" >&2
  exit 2
fi

apple_id=""
team_id=""
password=""
cred_args=()
if [ -n "$keychain_profile" ]; then
  cred_args+=(--keychain-profile "$keychain_profile")
else
  for entry in "apple-id:$apple_id_file" "team-id:$team_id_file" "password:$password_file"; do
    name="${entry%%:*}"
    file="${entry#*:}"
    if [ -z "$file" ] || [ ! -f "$file" ]; then
      echo "notarize-macos: provide --keychain-profile or --$name-file naming an existing file" >&2
      exit 2
    fi
  done
  apple_id="$(tr -d '\r\n' < "$apple_id_file")"
  team_id="$(tr -d '\r\n' < "$team_id_file")"
  password="$(tr -d '\r\n' < "$password_file")"
  if [ -z "$apple_id" ] || [ -z "$team_id" ] || [ -z "$password" ]; then
    echo "notarize-macos: a credential file is empty" >&2
    exit 2
  fi
  printf '%s\n%s\n%s\n' "$apple_id" "$team_id" "$password" > "$secrets_file" || exit 1
  cred_args+=(--apple-id "$apple_id" --team-id "$team_id" --password "$password")
fi

if [ -z "$volume_name" ]; then
  version=""
  if [ -f "$repo/Cargo.toml" ]; then
    version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)"
  fi
  volume_name="Editroom${version:+ $version}"
fi

# Remove outputs from any earlier run in this directory so a failure below can
# never leave a previous run's summary.json or logs looking current.
rm -f "$output_dir/summary.json" "$output_dir/DMG-SHA256.txt" \
  "$output_dir"/notarytool-submit-*.json "$output_dir"/notarytool-submit-*.stderr.txt \
  "$output_dir"/notarytool-log-*.json "$output_dir"/stapler-*.txt \
  "$output_dir"/validate-*.txt "$output_dir"/codesign-*.txt \
  "$output_dir"/spctl-*.txt "$output_dir/hdiutil-verify.txt" || exit 1

fail=0
summary_tsv="$raw_dir/checks.tsv"
: > "$summary_tsv" || exit 1
record_check() { # record_check <name> <rc>
  printf '%s\t%s\n' "$1" "$2" >> "$summary_tsv"
}

echo "notarize-macos: pre-submission verification"
codesign --verify --deep --strict --verbose=2 "$app" > "$raw_dir/codesign-app-pre.txt" 2>&1
rc=$?
redact "$raw_dir/codesign-app-pre.txt" "$output_dir/codesign-app-verify.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/codesign-app-verify.txt" >&2
  echo "notarize-macos: app signature verification failed (exit $rc)" >&2
  exit "$rc"
fi
hdiutil verify "$dmg" > "$raw_dir/hdiutil-verify-pre.txt" 2>&1
rc=$?
if [ "$rc" -ne 0 ]; then
  redact "$raw_dir/hdiutil-verify-pre.txt" "$output_dir/hdiutil-verify.txt" "$secrets_file" "$identity" || exit 1
  cat "$output_dir/hdiutil-verify.txt" >&2
  echo "notarize-macos: DMG verification failed (exit $rc)" >&2
  exit "$rc"
fi

echo "notarize-macos: signing DMG with the Developer ID identity"
codesign --force --timestamp --sign "$identity" "$dmg" > "$raw_dir/codesign-dmg.txt" 2>&1
rc=$?
redact "$raw_dir/codesign-dmg.txt" "$output_dir/codesign-dmg-sign.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/codesign-dmg-sign.txt" >&2
  echo "notarize-macos: DMG signing failed (exit $rc)" >&2
  exit "$rc"
fi
codesign --verify --verbose=2 "$dmg" > "$raw_dir/codesign-verify-dmg.txt" 2>&1
rc=$?
redact "$raw_dir/codesign-verify-dmg.txt" "$output_dir/codesign-dmg-verify.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/codesign-dmg-verify.txt" >&2
  echo "notarize-macos: DMG signature verification failed (exit $rc)" >&2
  exit "$rc"
fi

fetch_log() { # fetch_log <submission-id> <tag>
  local id="$1" tag="$2"
  local raw_out="$raw_dir/log-$tag.json"
  xcrun notarytool log "${cred_args[@]}" "$id" "$raw_out" > "$raw_dir/log-$tag.stdout" 2> "$raw_dir/log-$tag.stderr"
  if [ -s "$raw_out" ]; then
    redact "$raw_out" "$output_dir/notarytool-log-$tag.json" "$secrets_file" "$identity" || return 1
  else
    cat "$raw_dir/log-$tag.stdout" "$raw_dir/log-$tag.stderr" > "$raw_dir/log-$tag.combined" 2>/dev/null
    redact "$raw_dir/log-$tag.combined" "$output_dir/notarytool-log-$tag.json" "$secrets_file" "$identity" || return 1
  fi
  echo "notarize-macos: redacted notarization log: $output_dir/notarytool-log-$tag.json" >&2
}

submit_file() { # submit_file <file> <tag>
  local file="$1" tag="$2"
  local raw_json="$raw_dir/submit-$tag.json" raw_err="$raw_dir/submit-$tag.stderr"
  local rc status id
  xcrun notarytool submit "${cred_args[@]}" --wait --timeout "$notary_timeout" \
    --output-format json "$file" > "$raw_json" 2> "$raw_err"
  rc=$?
  redact "$raw_json" "$output_dir/notarytool-submit-$tag.json" "$secrets_file" "$identity" || return 1
  if [ -s "$raw_err" ]; then
    redact "$raw_err" "$output_dir/notarytool-submit-$tag.stderr.txt" "$secrets_file" "$identity" || return 1
  fi
  status="$(json_field status "$raw_json" 2>/dev/null)" || status=""
  id="$(json_field id "$raw_json" 2>/dev/null)" || id=""
  echo "notarize-macos: submit $tag rc=$rc status=${status:-unknown} id=${id:-none} ($(basename "$file"))"
  if [ "$rc" -ne 0 ] || [ "$status" != "Accepted" ]; then
    if [ -n "$id" ]; then
      fetch_log "$id" "$tag" || true
    fi
    if [ -s "$raw_err" ]; then
      cat "$output_dir/notarytool-submit-$tag.stderr.txt" >&2
    fi
    echo "notarize-macos: submit $tag was not Accepted; see redacted logs in $output_dir" >&2
    return 1
  fi
  return 0
}

if ! submit_file "$dmg" 1; then
  exit 1
fi

echo "notarize-macos: stapling the notarized DMG and app"
xcrun stapler staple "$dmg" > "$raw_dir/stapler-dmg-1.txt" 2>&1
rc=$?
redact "$raw_dir/stapler-dmg-1.txt" "$output_dir/stapler-dmg-1.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/stapler-dmg-1.txt" >&2
  echo "notarize-macos: stapling the DMG failed (exit $rc)" >&2
  exit "$rc"
fi
xcrun stapler staple "$app" > "$raw_dir/stapler-app.txt" 2>&1
rc=$?
redact "$raw_dir/stapler-app.txt" "$output_dir/stapler-app.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/stapler-app.txt" >&2
  echo "notarize-macos: stapling the app failed (exit $rc); DMG 1 remains stapled at $dmg" >&2
  exit "$rc"
fi

echo "notarize-macos: rebuilding DMG with the stapled app"
new_dmg="${dmg%.dmg}.new.dmg"
rm -f "$new_dmg" || exit 1
stage="$raw_dir/dmg-stage"
mkdir -p "$stage" || exit 1
cp -R "$app" "$stage/Editroom.app" || exit 1
ln -s /Applications "$stage/Applications" || exit 1
hdiutil create -volname "$volume_name" -srcfolder "$stage" -ov -format UDZO "$new_dmg" > "$raw_dir/hdiutil-create.txt" 2>&1
rc=$?
if [ "$rc" -ne 0 ]; then
  cat "$raw_dir/hdiutil-create.txt" >&2
  echo "notarize-macos: hdiutil create failed (exit $rc); DMG 1 remains stapled at $dmg" >&2
  exit "$rc"
fi
codesign --force --timestamp --sign "$identity" "$new_dmg" > "$raw_dir/codesign-dmg-2.txt" 2>&1
rc=$?
redact "$raw_dir/codesign-dmg-2.txt" "$output_dir/codesign-dmg-2-sign.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/codesign-dmg-2-sign.txt" >&2
  echo "notarize-macos: signing the rebuilt DMG failed (exit $rc); DMG 1 remains stapled at $dmg" >&2
  exit "$rc"
fi
if ! submit_file "$new_dmg" 2; then
  echo "notarize-macos: keeping the first stapled DMG at $dmg; rejected candidate at $new_dmg" >&2
  exit 1
fi
xcrun stapler staple "$new_dmg" > "$raw_dir/stapler-dmg-2.txt" 2>&1
rc=$?
redact "$raw_dir/stapler-dmg-2.txt" "$output_dir/stapler-dmg-2.txt" "$secrets_file" "$identity" || exit 1
if [ "$rc" -ne 0 ]; then
  cat "$output_dir/stapler-dmg-2.txt" >&2
  echo "notarize-macos: stapling the final DMG failed (exit $rc); candidate at $new_dmg" >&2
  exit "$rc"
fi
echo "notarize-macos: final verification of the rebuilt candidate DMG"
verify() { # verify <name> <out-file> <command...>
  local name="$1" out="$2" rc
  shift 2
  "$@" > "$raw_dir/$name.txt" 2>&1
  rc=$?
  redact "$raw_dir/$name.txt" "$output_dir/$out" "$secrets_file" "$identity" || exit 1
  record_check "$name" "$rc"
  return "$rc"
}
if verify validate-app validate-app.txt xcrun stapler validate "$app"; then :; else fail=1; fi
if verify validate-dmg validate-dmg.txt xcrun stapler validate "$new_dmg"; then :; else fail=1; fi
if verify spctl-app spctl-app.txt spctl -a -vv -t exec "$app"; then :; else
  cat "$output_dir/spctl-app.txt" >&2
  fail=1
fi
if verify spctl-dmg-open spctl-dmg-open.txt spctl -a -t open --context context:primary-signature -v "$new_dmg"; then :; else
  cat "$output_dir/spctl-dmg-open.txt" >&2
  fail=1
fi
# Plain `spctl -a -vv <dmg>` rejects a disk image as "not an app"; record it
# for completeness without treating it as a failure.
spctl -a -vv "$new_dmg" > "$raw_dir/spctl-dmg-raw.txt" 2>&1
redact "$raw_dir/spctl-dmg-raw.txt" "$output_dir/spctl-dmg-raw.txt" "$secrets_file" "$identity" || exit 1
if verify codesign-dmg codesign-dmg-verify.txt codesign --verify --verbose=2 "$new_dmg"; then :; else
  cat "$output_dir/codesign-dmg-verify.txt" >&2
  fail=1
fi
if verify hdiutil-dmg hdiutil-verify.txt hdiutil verify "$new_dmg"; then :; else
  cat "$output_dir/hdiutil-verify.txt" >&2
  fail=1
fi
if verify codesign-app codesign-app-verify.txt codesign --verify --deep --strict --verbose=2 "$app"; then :; else
  cat "$output_dir/codesign-app-verify.txt" >&2
  fail=1
fi

# Candidate bytes and hash equal the final DMG once moved into place on the
# same filesystem. Pin /usr/bin/stat so Homebrew GNU stat in PATH cannot alter it.
sha="$(/usr/bin/shasum -a 256 "$new_dmg" | cut -d' ' -f1)" || exit 1
bytes="$(/usr/bin/stat -f %z "$new_dmg")" || exit 1
status1="$(json_field status "$output_dir/notarytool-submit-1.json" 2>/dev/null)" || status1=""
id1="$(json_field id "$output_dir/notarytool-submit-1.json" 2>/dev/null)" || id1=""
status2="$(json_field status "$output_dir/notarytool-submit-2.json" 2>/dev/null)" || status2=""
id2="$(json_field id "$output_dir/notarytool-submit-2.json" 2>/dev/null)" || id2=""
python3 -I - "$output_dir/summary.json" "$summary_tsv" "$dmg" "$bytes" "$sha" \
  "$status1" "$id1" "$status2" "$id2" <<'PY' || exit 1
import json, sys
out, tsv, dmg, size, sha, s1, id1, s2, id2 = sys.argv[1:10]
checks = {}
for line in open(tsv, 'r', encoding='utf-8'):
    name, rc = line.rstrip('\n').split('\t', 1)
    checks[name] = int(rc)
data = {
    'submissions': [
        {'step': 'dmg_with_unstapled_app', 'status': s1, 'id': id1},
        {'step': 'dmg_with_stapled_app', 'status': s2, 'id': id2},
    ],
    'dmg': dmg,
    'bytes': int(size),
    'sha256': sha,
    'checks': checks,
}
with open(out, 'w', encoding='utf-8') as handle:
    json.dump(data, handle, indent=2, sort_keys=True)
    handle.write('\n')
PY
if [ "$fail" -ne 0 ]; then
  echo "notarize-macos: one or more final verification checks failed; keeping first stapled DMG at $dmg and DMG-SHA256.txt (candidate at $new_dmg; see $output_dir/summary.json)" >&2
  exit 1
fi
mv -f "$new_dmg" "$dmg" || exit 1
printf '%s  %s\n' "$sha" "$(basename "$dmg")" > "$output_dir/DMG-SHA256.txt" || exit 1
printf '%s  %s\n' "$sha" "$(basename "$dmg")" > "$(dirname "$dmg")/DMG-SHA256.txt" || exit 1
echo "notarize-macos: dmg $dmg ($bytes bytes, sha256 $sha)"
echo "notarize-macos: submissions ${status1:-unknown}/${id1:-none} and ${status2:-unknown}/${id2:-none}"
echo "notarize-macos: evidence $output_dir/summary.json"
echo "notarize-macos: notarization and stapling complete"
exit 0
