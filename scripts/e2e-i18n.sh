#!/usr/bin/env bash
# i18n E2E: drives the evidence build of editroom-app with `--script` in all
# four interface languages (en, zh-Hans, zh-Hant, ja), switching
# `app.language` through the settings file (`setting-set`, the Settings
# panel's write path) and through an external file edit (`setting-external`,
# hot reload). For each language it checks the localized snapshot fields
# (`ui.i18n.*`: title pills, menu/command titles, inspector, timeline,
# dialogs, panels) and captures offscreen shots of the main window,
# inspector, export sheet, Settings / Search / Magic / MCP panels and the
# unsaved-changes panel into <out>/shots/<lang>/.
#
#   scripts/e2e-i18n.sh
#   CARGO_JOBS=2 scripts/e2e-i18n.sh
#   E2E_OUT_DIR=docs/evidence/p2/i18n scripts/e2e-i18n.sh
#
# The settings file is isolated under the work tree's target dir via
# EDITROOM_SETTINGS_PATH (a file location, never the user's real settings
# file). On-screen (compositor) captures are a separate, optional step:
# scripts/onscreen-capture.sh needs an unlocked session; see
# docs/evidence/p2/i18n/REPORT.md and docs/I18N.md.

set -uo pipefail

. "$(cd "$(dirname "$0")" && pwd)/lib/target-dir.sh"
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
jobs="${CARGO_JOBS:-2}"
out="${E2E_OUT_DIR:-docs/evidence/p2/i18n}"
shots="$out/shots"
head_sha="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
uncommitted="$(git status --porcelain 2>/dev/null | wc -l | tr -d ' ')"
mkdir -p "$shots"
rm -rf "$shots/en" "$shots/zh-Hans" "$shots/zh-Hant" "$shots/ja"
mkdir -p "$shots/en" "$shots/zh-Hans" "$shots/zh-Hant" "$shots/ja"

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/e2e-i18n"
rm -rf "$work"
mkdir -p "$work"

find_ff() {
  for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
    if [ -x "$candidate" ]; then echo "$candidate"; return 0; fi
  done
  command -v ffmpeg 2>/dev/null || true
}
ffmpeg_bin="$(find_ff)"
if [ -z "$ffmpeg_bin" ]; then
  echo "e2e-i18n: ffmpeg not found" >&2
  exit 1
fi

# 1. Build the evidence binary.
cargo build -p editroom-app --features evidence -j "$jobs"
status=$?
if [ "$status" -ne 0 ]; then
  echo "e2e-i18n FAIL: build exit $status"
  exit "$status"
fi
app="$target_dir/debug/editroom-app"
if [ ! -x "$app" ]; then
  echo "e2e-i18n FAIL: app binary missing at $app" >&2
  exit 1
fi

# 2. Fixture: one 2-second clip (plus an audio tone) so the timeline has a
# clip to select and the inspector shows its controls.
"$ffmpeg_bin" -y -hide_banner -loglevel error \
  -f lavfi -i "smptebars=size=320x180:rate=30" -t 2 \
  -c:v libx264 -pix_fmt yuv420p -g 30 "$work/clip.mp4" \
  || { echo "e2e-i18n: fixture failed"; exit 1; }

settings_path="$work/settings.json"
rm -f "$settings_path"

log="$out/e2e.log"
: > "$log"
{
  echo "# i18n E2E — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git HEAD: $head_sha"
  echo "uncommitted files: $uncommitted"
  echo "E2E_OUT_DIR: $out"
  echo "app: $app"
  echo "settings file (isolated): $settings_path"
  echo "shots: $shots"
  echo "lock state: $(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys; users=json.load(sys.stdin); print("locked" if any(u.get("CGSSessionScreenIsLocked") for u in users) else "unlocked")' 2>/dev/null || echo unknown)"
  echo
} >> "$log"

fail=0
run_lang() { # run_lang <code> <title_settings> <title_export> <menu_file> <import_media> <exposure> <grade_section> <timeline_split> <library_media> <unsaved_title> <search_title> <settings_file_label> <lang_doc_word> <export_quality> <magic_apply> <mcp_start> <trimmed_word>
  local code="$1" title_settings="$2" title_export="$3" menu_file="$4" import_media="$5" exposure="$6" grade="$7" split="$8" media="$9"
  local unsaved="${10}" search="${11}" settings_file="${12}" lang_word="${13}" quality="${14}" magic_apply="${15}" mcp_start="${16}" trimmed="${17}"
  local dir="$shots/$code"
  local script="$work/script-$code.txt"
  case "$code" in
    en) project_title="Untitled"
        unsaved_body='{} has unsaved changes. Save them before {}?'
        bool_yes="yes"; bool_no="no" ;;
    zh-Hans) project_title="未命名"
        unsaved_body='{} 有未保存的更改。要在{}之前保存吗？'
        bool_yes="是"; bool_no="否" ;;
    zh-Hant) project_title="未命名"
        unsaved_body='{} 有未儲存的變更。要在{}之前儲存嗎？'
        bool_yes="是"; bool_no="否" ;;
    ja) project_title="名称未設定"
        unsaved_body='{} に未保存の変更があります。{}前に保存しますか？'
        bool_yes="はい"; bool_no="いいえ" ;;
  esac
  cat > "$script" <<SCRIPT
# i18n: $code — switch app.language through the settings file and check the
# localized snapshot strings, then capture the main surfaces offscreen.
setting-set app.language $code
assert ui.i18n.language=$code
assert ui.i18n.title_settings=$title_settings
assert ui.i18n.title_export=$title_export
assert ui.i18n.menu_file=$menu_file
assert ui.i18n.command_import_media=$import_media
assert ui.i18n.inspector_exposure=$exposure
assert ui.i18n.inspector_grade_section=$grade
assert ui.i18n.timeline_split=$split
assert ui.i18n.library_media=$media
assert ui.i18n.dialog_unsaved_title=$unsaved
assert ui.i18n.search_title=$search
assert ui.i18n.settings_file_label=$settings_file
assert ui.i18n.settings_doc_language=$lang_word
assert ui.i18n.export_quality_high=$quality
assert ui.i18n.magic_confirm_apply=$magic_apply
assert ui.i18n.mcp_start_label=$mcp_start
assert ui.i18n.dialog_unsaved_body=$unsaved_body
assert ui.i18n.project_title=$project_title
assert ui.i18n.search_bool_yes=$bool_yes
assert ui.i18n.search_bool_no=$bool_no
shot ${code}_01_main
select 0
shot ${code}_02_inspector
command export
assert ui.export.open=true
shot ${code}_03_export
key escape
panel settings
assert ui.panel=settings
shot ${code}_04_settings
settings-scroll 100000
shot ${code}_04b_settings_language
panel search
assert ui.panel=search
shot ${code}_05_search
panel magic
assert ui.panel=magic
shot ${code}_06_magic
panel mcp
assert ui.panel=mcp
shot ${code}_07_mcp
panel none
# Unsaved-changes panel: a new-project request on the dirty project asks first.
command new
shot ${code}_08_unsaved
assert ui.i18n.md_trimmed_to=$trimmed
SCRIPT
  {
    echo "## language $code"
    cat "$script"
    echo
  } >> "$log"
  set +e
  EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 \
    --import "$work/clip.mp4" --append \
    --script "$script" --capture-dir "$dir" \
    > "$work/stdout-$code.txt" 2> "$work/stderr-$code.txt"
  local rc=$?
  {
    echo "exit=$rc"
    echo "--- stderr ---"
    cat "$work/stderr-$code.txt"
    echo "--- end stderr ---"
    echo "stdout bytes: $(wc -c < "$work/stdout-$code.txt" | tr -d ' ')"
    echo
  } >> "$log"
  if [ "$rc" -ne 0 ]; then
    echo "e2e-i18n FAIL: $code app exit $rc"
    fail=1
  fi
  if [ -s "$work/stdout-$code.txt" ]; then
    echo "e2e-i18n FAIL: $code stdout was not clean"
    fail=1
  fi
  local want
  for want in 01_main 02_inspector 03_export 04_settings 04b_settings_language 05_search 06_magic 07_mcp 08_unsaved; do
    if [ ! -s "$dir/${code}_${want}.png" ]; then
      echo "e2e-i18n FAIL: missing shot $dir/${code}_${want}.png"
      fail=1
    fi
  done
}

run_lang en \
  "Settings" "Export" "File" "Import Media…" "Exposure" "GRADE" "Split" "MEDIA" \
  "Unsaved Changes" "Search & Transcripts" "SETTINGS FILE (hot reload)" \
  "The interface language: system (follows the OS), en, zh-Hans, zh-Hant or ja." \
  "High" "Confirm Apply" "START THE LOCAL MCP SERVER" "Trimmed to {:.2}s"
run_lang zh-Hans \
  "设置" "导出" "文件" "导入媒体…" "曝光" "调色" "分割" "媒体" \
  "未保存的更改" "搜索与转录" "设置文件（热加载）" \
  "界面语言：system（跟随系统）、en、zh-Hans、zh-Hant 或 ja。" \
  "高" "确认应用" "启动本地 MCP 服务器" "已修剪到 {:.2}s"
run_lang zh-Hant \
  "設定" "匯出" "檔案" "匯入媒體…" "曝光" "調色" "分割" "媒體" \
  "未儲存的變更" "搜尋與轉錄" "設定檔案（熱載入）" \
  "介面語言：system（跟隨系統）、en、zh-Hans、zh-Hant 或 ja。" \
  "高" "確認套用" "啟動本機 MCP 伺服器" "已修剪到 {:.2}s"
run_lang ja \
  "設定" "書き出し" "ファイル" "メディアをインポート…" "露出" "カラーグレーディング" "分割" "メディア" \
  "未保存の変更" "検索とトランスクリプト" "設定ファイル（ホットリロード）" \
  "インターフェース言語：system（OS に追従）、en、zh-Hans、zh-Hant、ja。" \
  "高画質" "適用を確認" "ローカル MCP サーバーを起動" "{:.2}s にトリムしました"

# 3. Hot reload through an external edit of the settings file: the next
# render picks up the new language without a restart.
hot_script="$work/script-hot.txt"
cat > "$hot_script" <<'SCRIPT'
setting-set app.language en
assert ui.i18n.language=en
assert ui.i18n.title_settings=Settings
setting-external app.language zh-Hant
wait 200
assert ui.i18n.language=zh-Hant
assert ui.i18n.title_settings=設定
assert ui.i18n.menu_file=檔案
setting-external app.language ja
wait 200
assert ui.i18n.language=ja
assert ui.i18n.title_export=書き出し
setting-external app.language zh-Hans
wait 200
assert ui.i18n.language=zh-Hans
assert ui.i18n.title_settings=设置
shot hot_reload_zh_hans
SCRIPT
{
  echo "## hot reload (setting-external app.language)"
  cat "$hot_script"
  echo
} >> "$log"
set +e
EDITROOM_SETTINGS_PATH="$settings_path" "$app" --size 1480x940 \
  --script "$hot_script" --capture-dir "$shots" \
  > "$work/stdout-hot.txt" 2> "$work/stderr-hot.txt"
hot_rc=$?
{
  echo "exit=$hot_rc"
  echo "--- stderr ---"
  cat "$work/stderr-hot.txt"
  echo "--- end stderr ---"
  echo "stdout bytes: $(wc -c < "$work/stdout-hot.txt" | tr -d ' ')"
  echo
} >> "$log"
if [ "$hot_rc" -ne 0 ]; then
  echo "e2e-i18n FAIL: hot-reload run exit $hot_rc"
  fail=1
fi
if [ -s "$work/stdout-hot.txt" ]; then
  echo "e2e-i18n FAIL: hot-reload stdout was not clean"
  fail=1
fi

if [ "$fail" -eq 0 ]; then
  echo "e2e-i18n OK ($(ls "$shots"/*/*.png 2>/dev/null | wc -l | tr -d ' ') offscreen shots)"
else
  echo "e2e-i18n FAIL"
fi
exit "$fail"
