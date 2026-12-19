#!/usr/bin/env bash
# One-command P2 Magic evidence (docs/evidence/p2/magic/):
#
#   1. generate the shared test media into a scratch folder (clip-a 12 s,
#      clip-b 10 s, clip-c 8 s, music 20 s) with scripts/gen-test-media.sh;
#   2. build editroom-app and editroom-magic;
#   3. build a base project the way a person would: import three videos and
#      the music, append them (editroom-app --new --import … --append --save);
#   4. the full prompt "剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化":
#      dry-run (preview only, base.room hash unchanged), then apply → save
#      magic.room; inspect the saved document (1080×1920, cut at 10 s, music
#      bed, title "Trip", dissolves). An export attempt of this project is
#      logged: the P1 exporter refuses text clips/transitions (video-render
#      P2 work), so it is expected to fail and is not hidden;
#   5. the exportable prompt "剪成 10 秒，竖屏，配乐": apply → save
#      export.room → export magic.mp4 → ffprobe (H.264 1080×1920, ~10 s);
#   6. the prompt history file holds the two applied prompts and no keys
#      (a dry run writes nothing);
#   7. the macOS-only `apple-local` feature builds and passes clippy/tests
#      (`--features apple-local`), still reporting the placeholder as
#      unavailable;
#   8. writes magic.log (full transcript) and REPORT.md (generated from the
#      run's outputs; no hand-copied numbers).
#
# Only the local rule provider is used — nothing here touches the network.
#
#   scripts/magic-evidence.sh
#   CARGO_JOBS=2 scripts/magic-evidence.sh
#
# Needs: a Rust toolchain (rust-toolchain.toml), FFmpeg/ffprobe on PATH or
# in Homebrew (scripts/gen-test-media.sh finds it), python3. The scratch
# folder is under CARGO_TARGET_DIR (outside the checkout).

set -uo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo" || exit 1
# Sourced after the cd: target-dir.sh picks the target directory
# from the repository it is run in (scripts/lib/target-dir.sh).
. "$repo/scripts/lib/target-dir.sh"
jobs="${CARGO_JOBS:-2}"
out_dir="docs/evidence/p2/magic"
mkdir -p "$out_dir"
log="$out_dir/magic.log"
report="$out_dir/REPORT.md"

target_dir="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
work="$target_dir/magic-evidence"
rm -rf "$work"
mkdir -p "$work"
: > "$log"

say() { printf '%s\n' "$*" >> "$log"; }
show() { printf '%s\n' "$*"; printf '%s\n' "$*" >> "$log"; }

ffmpeg_bin=""
for candidate in /opt/homebrew/bin/ffmpeg /usr/local/bin/ffmpeg; do
  if [ -x "$candidate" ]; then ffmpeg_bin="$candidate"; break; fi
done
if [ -z "$ffmpeg_bin" ] && command -v ffmpeg > /dev/null 2>&1; then
  ffmpeg_bin="$(command -v ffmpeg)"
fi
if [ -z "$ffmpeg_bin" ]; then
  echo "magic-evidence: ffmpeg not found" >&2
  exit 1
fi
ffprobe_bin="$(dirname "$ffmpeg_bin")/ffprobe"
if [ ! -x "$ffprobe_bin" ]; then
  ffprobe_bin="$(command -v ffprobe || true)"
fi
if [ -z "$ffprobe_bin" ] || [ ! -x "$ffprobe_bin" ]; then
  echo "magic-evidence: ffprobe not found" >&2
  exit 1
fi

lock_state="$(ioreg -n Root -d1 -a 2>/dev/null | plutil -extract IOConsoleUsers json -o - - 2>/dev/null | python3 -c 'import json,sys; users=json.load(sys.stdin); locked=any(u.get("CGSSessionScreenIsLocked") for u in users); print("locked" if locked else "unlocked")' 2>/dev/null || echo unknown)"

{
  echo "# P2 Magic evidence (team/magic-parity) — $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "cwd: $repo"
  echo "git rev-parse HEAD: $(git rev-parse HEAD 2>/dev/null || echo n/a)"
  echo "lock state: $lock_state"
  echo "rustc: $(rustc --version)"
  echo "cargo: $(cargo --version | cut -d' ' -f1-2)"
  echo "ffmpeg: $("$ffmpeg_bin" -version | head -1)"
  echo "ffprobe: $ffprobe_bin"
  echo "target dir: $target_dir"
  echo "work dir: $work"
  echo
} >> "$log"

FAILED=0

run_step() { # run_step <name> <command...> <expect: zero|any>
  local args=("$@")
  local count="${#args[@]}"
  local expect="${args[$((count - 1))]}"
  unset "args[$((count - 1))]"
  local name="${args[0]}"
  local cmd=("${args[@]:1}")
  local stdout="$work/$name.stdout"
  local stderr="$work/$name.stderr"
  {
    echo "## $name"
    # Plain quoting rather than `printf %q`: bash 3.2's %q splits multibyte
    # characters into raw and escaped bytes, which makes the log invalid UTF-8.
    printf '$'
    for a in "${cmd[@]}"; do
      case "$a" in
        *" "*) printf " '%s'" "$a" ;;
        *) printf ' %s' "$a" ;;
      esac
    done
    printf '\n'
  } >> "$log"
  "${cmd[@]}" > "$stdout" 2> "$stderr"
  local rc=$?
  {
    echo "exit=$rc (expected $expect) stdout=$(wc -c < "$stdout" | tr -d ' ') bytes"
    if [ -s "$stderr" ]; then
      echo "--- stderr ---"
      cat "$stderr"
      echo "--- end stderr ---"
    fi
    if [ -s "$stdout" ]; then
      echo "--- stdout (first 48 lines) ---"
      head -48 "$stdout"
      echo "--- end stdout ---"
    fi
    echo
  } >> "$log"
  if [ "$expect" = "zero" ] && [ "$rc" -ne 0 ]; then
    show "STEP $name FAILED (exit $rc)"
    FAILED=1
  fi
  return 0
}

show "== 1. test media"
run_step media env MEDIA_DIR="$work/media" scripts/gen-test-media.sh zero
media="$work/media"

show "== 2. build editroom-app and editroom-magic"
run_step build-app cargo build -p editroom-app -j "$jobs" zero
run_step build-magic cargo build -p editroom-magic -j "$jobs" zero
if [ "$(uname -s)" = "Darwin" ]; then
  run_step apple-local-clippy cargo clippy -p editroom-magic --features apple-local --all-targets -j "$jobs" -- -D warnings zero
  run_step apple-local-test cargo test -p editroom-magic --features apple-local -j "$jobs" zero
fi
app="$target_dir/debug/editroom-app"
magic="$target_dir/debug/editroom-magic"
if [ ! -x "$app" ] || [ ! -x "$magic" ]; then
  show "missing binaries: app=$app magic=$magic"
  exit 1
fi

show "== 3. base project: import 3 videos + music, append, save"
# editroom-app runs headless when --export is given; the export of the
# untouched base project is a side effect we keep (and ignore) so the import
# and append run without a window.
run_step base-project "$app" --new \
  --import "$media/clip-a.mp4" --import "$media/clip-b.mp4" \
  --import "$media/clip-c.mov" --import "$media/music.m4a" \
  --append --save "$work/base.room" --export "$work/base-export.mp4" zero
base_sha_before="$(shasum -a 256 "$work/base.room" | cut -d' ' -f1)"
say "base.room sha256: $base_sha_before"
python3 - "$work/base.room" >> "$log" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1]))
p = doc["project"]
kinds = {}
for c in p["clips"]:
    kinds[c["kind"]] = kinds.get(c["kind"], 0) + 1
print(f"base.room: {p['width']}x{p['height']} fps={p['fps']} clips={kinds} assets={len(p['assets'])}")
print("base.room duration:", max(c["start"] + c["duration"] for c in p["clips"]))
PY

history_file="$work/history.json"
prompt_full='剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化'

show "== 4. full prompt: dry-run, then apply"
run_step full-dry-run "$magic" --open "$work/base.room" --prompt "$prompt_full" \
  --dry-run --json --history-file "$history_file" zero
base_sha_after="$(shasum -a 256 "$work/base.room" | cut -d' ' -f1)"
say "base.room sha256 after dry-run: $base_sha_after (unchanged: $([ "$base_sha_before" = "$base_sha_after" ] && echo yes || echo NO))"
if [ "$base_sha_before" != "$base_sha_after" ]; then
  show "DRY RUN MODIFIED base.room"
  FAILED=1
fi
python3 - "$work/full-dry-run.stdout" >> "$log" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
print(f"dry-run: mode={r['mode']} provider={r['provider']} steps={len(r['steps'])} changed={r['changed']}")
for line in r["preview"]:
    print("  " + line)
PY

run_step full-apply "$magic" --open "$work/base.room" --prompt "$prompt_full" \
  --apply --save "$work/magic.room" --json --history-file "$history_file" zero
python3 - "$work/full-apply.stdout" >> "$log" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
p = r["project"]
clips = p["clips"]
titles = [c for c in clips if c["kind"] == "text"]
transitions = [c for c in clips if c.get("transition")]
music = [c for c in clips if c["kind"] == "audio" and not c.get("linked")]
print(f"apply: changed={r['changed']} undo_steps={r['undo']['steps']} undo_label={r['undo']['label']!r} saved={r['saved']}")
print(f"project: {p['width']}x{p['height']} fps={p['fps']} duration={p['duration']:.3f} clips={len(clips)}")
print(f"  title(s): {[(t.get('text'), t['start'], t['duration']) for t in titles]}")
print(f"  transitions: {[(t['name'], t['transition']) for t in transitions]}")
print(f"  music bed(s): {[(m['name'], m['start'], m['duration'], m['gain_db']) for m in music]}")
print(f"  shots: {[(c['name'], c['start'], c['duration']) for c in clips if c['kind'] in ('video','image')]}")
latest_ends = [c["start"] + c["duration"] for c in clips]
print(f"  last clip end: {max(latest_ends):.3f}")
PY
run_step full-export "$magic" --open "$work/magic.room" --export "$work/magic-full.mp4" \
  --overwrite --json zero
run_step ffprobe-full "$ffprobe_bin" -v error \
  -show_entries format=format_name,duration,size,bit_rate:stream=codec_name,codec_type,width,height,r_frame_rate,avg_frame_rate,sample_rate,channels,duration \
  -of default=noprint_wrappers=1 "$work/magic-full.mp4" zero
cp "$work/ffprobe-full.stdout" "$out_dir/ffprobe-full.txt"
python3 - "$work/full-export.stdout" >> "$log" <<'PY2'
import json, sys
r = json.load(open(sys.argv[1]))
print(f"full prompt export: mode={r.get('mode')} strategy={r.get('export', {}).get('strategy')} output={r.get('export', {}).get('output', {}).get('duration')}s")
PY2

prompt_export='剪成 10 秒，竖屏，配乐'
show "== 5. exportable prompt: apply, save, export mp4, ffprobe"
run_step export-apply "$magic" --open "$work/base.room" --prompt "$prompt_export" \
  --apply --save "$work/export.room" --export "$work/magic.mp4" --overwrite --json \
  --history-file "$history_file" zero
run_step ffprobe "$ffprobe_bin" -v error \
  -show_entries format=format_name,duration,size,bit_rate:stream=codec_name,codec_type,width,height,r_frame_rate,avg_frame_rate,sample_rate,channels,duration \
  -of default=noprint_wrappers=1 "$work/magic.mp4" zero
cp "$work/ffprobe.stdout" "$work/ffprobe.txt"
cp "$work/ffprobe.stdout" "$out_dir/ffprobe.txt"

show "== 6. prompt history"
if [ -f "$history_file" ]; then
  python3 - "$history_file" >> "$log" <<'PY'
import json, sys
h = json.load(open(sys.argv[1]))
texts = [e["text"] for e in h["entries"]]
print(f"history entries: {len(texts)}")
for e in h["entries"]:
    print(f"  [{e['tab']}] {e['text']}")
raw = json.dumps(h, ensure_ascii=False).lower()
print("history looks key-free:", all(w not in raw for w in ("api_key", "sk-", "sk_", "token", "secret")))
PY
else
  say "history file missing"
  FAILED=1
fi

# 7. Generate REPORT.md from the run's outputs.
python3 - "$log" "$work" "$out_dir/ffprobe.txt" "$out_dir/REPORT.md" "$(git rev-parse --short HEAD 2>/dev/null || echo n/a)" "$lock_state" <<'PY'
import json, sys, re, subprocess
from pathlib import Path

log_path, work, ffprobe_copy, report_path, head, lock_state = sys.argv[1:7]
work = Path(work)
log = Path(log_path).read_text()
read = lambda name: (work / name).read_text() if (work / name).exists() else ""

def sha(path):
    return subprocess.run(["shasum", "-a", "256", str(path)], capture_output=True, text=True).stdout.split()[0]

base_unchanged = "unchanged: yes" in log
dry = json.loads(read("full-dry-run.stdout")) if read("full-dry-run.stdout").strip().startswith("{") else None
full = json.loads(read("full-apply.stdout")) if read("full-apply.stdout").strip().startswith("{") else None
exp = json.loads(read("export-apply.stdout")) if read("export-apply.stdout").strip().startswith("{") else None
ffprobe = read("ffprobe.stdout")
history = json.loads(read("history.json")) if read("history.json").strip().startswith("{") else {"entries": []}

def step_ok(name):
    m = re.search(r"^## " + re.escape(name) + r"\n[^\n]*\nexit=(\d+)", log, re.M)
    return bool(m and m.group(1) == "0")

apple_ok = (step_ok("apple-local-clippy") and step_ok("apple-local-test")) if "Darwin" in log or "apple-local" in log else None
if apple_ok is None:
    apple_ok = "apple-local-clippy" in log and step_ok("apple-local-clippy") and step_ok("apple-local-test")

lines = []
lines.append("# P2 Magic 证据 — `team/magic-parity`")
lines.append("")
lines.append("本目录由 `scripts/magic-evidence.sh` 一条命令重建：生成测试素材 → 构建 `editroom-app` 与 `editroom-magic` →")
lines.append("用 `editroom-app --new --import … --append --save` 建基础工程（3 视频 + 音乐）→ 本地规则规划器 dry-run")
lines.append("→ apply 保存 `.room` → 可导出的提示词导出 mp4 并 ffprobe。完整转录（精确 argv、退出码、stderr/stdout）在")
lines.append("[`magic.log`](magic.log)。证据生成时 HEAD 为 `%s`，会话状态 `%s`。" % (head, lock_state))
lines.append("")
lines.append("## 自然语言 → 编辑 → 结果 闭环")
lines.append("")
lines.append("基础工程：`editroom-app --new --import clip-a.mp4 clip-b.mp4 clip-c.mov music.m4a --append --save base.room`")
lines.append("（P1 已有 CLI；导入 3 个视频与音乐并追加到时间线）。")
lines.append("")
lines.append("### 完整提示词（dry-run + apply）")
lines.append("")
lines.append("```text")
lines.append("剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化")
lines.append("```")
lines.append("")
if dry and full:
    p = full["project"]
    clips = p["clips"]
    titles = [c for c in clips if c["kind"] == "text"]
    transitions = [c for c in clips if c.get("transition")]
    music = [c for c in clips if c["kind"] == "audio" and not c.get("linked")]
    shots = [c for c in clips if c["kind"] in ("video", "image")]
    lines.append(f"- **dry-run**：{len(dry['steps'])} 步计划、`changed={str(dry['changed']).lower()}`、provider `{dry['provider']}`；`base.room` 的 sha256 前后一致：`{str(base_unchanged).lower()}`。")
    lines.append(f"- **apply**：`undo.steps={full['undo']['steps']}`（Project 草稿 + History 一步撤销），undo label `{full['undo']['label']}`；保存到 `magic.room`。")
    lines.append(f"- **结果**：画幅 {p['width']}×{p['height']}，时长 {p['duration']:.3f} s，镜头 {len(shots)} 个："
                 + "、".join(f"{s['name']}@{s['start']:.2f}+{s['duration']:.2f}s" for s in shots) + "；")
    lines.append(f"  标题 {[(t.get('text'), round(t['start'],2), round(t['duration'],2)) for t in titles]}；"
                 f"转场 {[(t['name'], t['transition']['kind'], t['transition']['duration']) for t in transitions]}；"
                 f"音乐床 {[(m['name'], round(m['start'],2), round(m['duration'],2), m['gain_db']) for m in music]}。")
    lines.append("")
    lines.append("规划出的步骤（每步一行：动作、目标、参数 + 依赖/时间）：")
    lines.append("")
    lines.append("```text")
    for line in full["preview"]:
        lines.append(line)
    lines.append("```")
else:
    lines.append("- 本次运行没有生成 apply 结果（见 `magic.log`）。")
lines.append("")
lines.append("### 可导出提示词（apply → save → export → ffprobe）")
lines.append("")
lines.append("```text")
lines.append("剪成 10 秒，竖屏，配乐")
lines.append("```")
lines.append("")
if exp:
    ex = exp.get("export") or {}
    out = ex.get("output") or {}
    lines.append(f"- 应用：`changed={str(exp['changed']).lower()}`，一步撤销；保存 `export.room`。")
    lines.append(f"- 导出：`magic.mp4`，strategy `{ex.get('strategy')}`，{ex.get('elapsed_seconds', 0):.2f} s，"
                 f"输出时长 {out.get('duration', 0):.3f} s。")
    lines.append("- `ffprobe` 原始输出（`ffprobe.txt`）：")
    lines.append("")
    lines.append("```text")
    lines.append(ffprobe.strip())
    lines.append("```")
else:
    lines.append("- 本次运行没有生成导出结果（见 `magic.log`）。")
lines.append("")
lines.append("### 完整提示词的导出（含标题与转场）")
lines.append("")
full_export = json.loads(read("full-export.stdout")) if read("full-export.stdout").strip().startswith("{") else None
if full_export:
    fe = full_export.get("export") or {}
    fo = fe.get("output") or {}
    lines.append(f"- `magic --open magic.room --export magic-full.mp4` 经 `editroom-editor` 的合成导出（`start_composed_export_from_settings` → editroom-render 合成器）+ ffmpeg：")
    lines.append(f"  strategy `{fe.get('strategy')}`，输出时长 {fo.get('duration', 0):.3f} s，{fe.get('elapsed_seconds', 0):.2f} s。")
    lines.append("- `ffprobe` 原始输出（`ffprobe-full.txt`）：")
    lines.append("")
    lines.append("```text")
    lines.append(read("ffprobe-full.stdout").strip())
    lines.append("```")
else:
    lines.append("- 本次运行没有生成完整提示词导出结果（见 `magic.log`）。")
lines.append("")
lines.append("### 提示词历史")
lines.append("")
lines.append(f"`history.json` 记录最近提示词（不含 API key）：{[e['text'] for e in history.get('entries', [])]}")
lines.append("dry-run 不写 `history.json`（无磁盘副作用）；只有 `--apply` 配 `--save`/`--export` 的成品运行才记录提示词。")
lines.append("")
lines.append("### apple-local feature 检查（macOS）")
lines.append("")
lines.append(f"- `cargo clippy -p editroom-magic --features apple-local --all-targets -- -D warnings` 与 `cargo test -p editroom-magic --features apple-local`：退出码见 `magic.log` 的 `apple-local-clippy` / `apple-local-test` 段（本次 `{str(apple_ok).lower()}`）。")
lines.append("  `apple-local` 是占位实现：`available()` 标 `false` 并给出 reason，构造 provider 返回 `Unsupported`，直接调用其 `plan` 也返回 `Unsupported`。")
lines.append("")
lines.append("## 与原版的差距（未移植 / 降级）")
lines.append("")
lines.append("- **意图理解**：原版 `LocalBrain` 用 Apple FoundationModels 把请求转成 `LocalRecipe`，规则只做二次校验；这里全部由手写中/英规则解析（无模型、无网络、确定性）。`LocalBrain.wantsLevels`（按波形把音轨电平拉平）未移植。")
lines.append("- **`MagicMentions.markersAsTimes`**：原版把所有 `@marker` 改写成它的时间戳供后续时间解析；这里只支持把 `@marker` 用作分割时间与标记时刻，不重写整段提示。")
lines.append("- **内容检索**：`SceneTags`/`LocalBrain.showing()`（按画面内容选素材）与 `MediaAnalyzer`（人脸、美学、镜头切点、节拍）未移植；`AutoPlanner` 用按素材轮转的确定性等长窗口，无“最佳时刻”评分与按拍剪。")
lines.append("- **`MCPDraft`**：`inSteps`（连续 ripple delete 合并成多光标 + 一次 Close gaps）与 `resultPlan`（从前后时间线反推展示计划）未移植；这里提供 `MagicDraft` 的 apply/undo/redo 与 `plan_from_edits` 依赖图。")
lines.append("- **`Choreographer`**：原版先把粗剪铺在 V2、再修剪/用剪刀切头/拖到 V1 的演示编排未移植，这里直接生成最终布局（同一 `EditDecision` → `Place`/修剪/转场/标题/音乐/画幅步骤，保留 `after`/`delay`/`at` 纯数据排程）。")
lines.append("- **演示动画与代理编排**：`MagicShow`/`MagicThinking`/`AgentPresence`（GPUI 动画）不在本 crate；`MagicAgent`（拉起 Claude Code/Codex/Antigravity CLI）未移植，改为 OpenAI/Anthropic 兼容 HTTP provider。")
lines.append("- **`LocalCaptions`/`LocalSpeech`/`LocalRamp`/`LocalAdd`/`LocalCombined`**：字幕/转写、语音隔离、音效未移植；变速曲线只支持显式 `SetSpeedRamp`，本地规则不生成自动 ramp；`LocalCombined` 的多部分组合由规则累加实现基础版。")
lines.append("- **`LocalImprover`**：只做倍速收紧/放松（`LocalImprover::{tighten,relax,repace}`），原版的镜头评分、重排序与按拍重剪未移植。")
lines.append("- **`MagicEdit.change` 闭包**：Swift 闭包不能序列化，改为显式 `MagicEdit` 变体（速度、变速曲线、画幅、定帧、静音、响度、标记、zoom、in/out、加轨、relayout）；`MagicHistory` 存在用户级文件而不是项目的 `magicHistory` 字段。")
lines.append("")
lines.append("## 复现")
lines.append("")
lines.append("```bash")
lines.append("scripts/magic-evidence.sh")
lines.append("```")
lines.append("")
lines.append("## 未验证 / 局限")
lines.append("")
lines.append("- **Magic apply 路径**：`Editor::apply_project(Project, label)` 已在 editroom-editor 提供，`apply_plan(&mut Editor, &plan)` 把整份草稿作为一步撤销装入 Editor，24 种 `MagicEdit` 全部生效（`editroom-magic` 的 `apply` 单测覆盖）；其中 clip 级 `SetMute` 写入 `clip.other[\"muted\"]` 并被 `editroom-export` 的音频计划读取（静音、不解码），导出静音由 `muted_clip_is_skipped_by_the_audio_plan_and_typed_eq_has_no_legacy_fallback` 覆盖。本证据的 CLI apply 走 Project 草稿 + `History` 一步撤销路径（`apply_plan_with_history`），两条路径产出同一目标工程。")
lines.append("- **远端 HTTPS provider 未对真实服务调用**：`ureq =2.12.1` + `rustls 0.23`（+ ring / webpki-roots）提供 TLS，")
lines.append("  默认 `https://api.openai.com` / `https://api.anthropic.com` 的 URL 构造、开关与 key 注入有单测（mock HTTP 与")
lines.append("  https URL 校验；未向收费服务发请求，遵守 Owner「不调用付费 AI 服务」）；真实远端响应未实测。")
lines.append("- **本地端点密钥规则**：本地端点（loopback/私网，设置项 `magic.baseUrl`）只附加 `EDITROOM_MAGIC_LOCAL_KEY`，绝不注入")
lines.append("  `OPENAI_API_KEY`/`ANTHROPIC_API_KEY`；非 loopback 的明文 `http://` 携带 key 默认拒绝，需显式")
lines.append("  `magic.allowInsecureHttp`（设置文件开关）；link-local/云元数据地址（169.254/16）不算本地端点。")
lines.append("- **AutoPlanner 是基础版**：没有原版的画面分析（人脸/美学/节拍），镜头是确定性的轮转窗口；")
lines.append("  `LocalImprover` 只做倍速收紧/放松，没有镜头评分与按拍重剪。")
lines.append("- **Apple 本地模式**：`apple-local` feature + macOS 的占位实现只返回 `Unsupported`（FoundationModels 无跨平台 API），")
lines.append("  编译/clippy/测试见上面的 apple-local feature 检查段。")
lines.append("- **未在 Linux/Windows 上运行**：只在 macOS 验证。")
lines.append("")
Path(report_path).write_text("\n".join(lines) + "\n")
PY
if [ ! -s "$report" ]; then
  show "REPORT.md was not written"
  FAILED=1
fi

if [ "$FAILED" -ne 0 ]; then
  show "MAGIC EVIDENCE FAILED"
  exit 1
fi
show "MAGIC EVIDENCE OK"
exit 0
