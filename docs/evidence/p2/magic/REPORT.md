# P2 Magic 证据 — `team/magic-parity`

本目录由 `scripts/magic-evidence.sh` 一条命令重建：生成测试素材 → 构建 `editroom-app` 与 `editroom-magic` →
用 `editroom-app --new --import … --append --save` 建基础工程（3 视频 + 音乐）→ 本地规则规划器 dry-run
→ apply 保存 `.room` → 可导出的提示词导出 mp4 并 ffprobe。完整转录（精确 argv、退出码、stderr/stdout）在
[`magic.log`](magic.log)。证据生成时 HEAD 为 `7bfc757`，会话状态 `locked`。

## 自然语言 → 编辑 → 结果 闭环

基础工程：`editroom-app --new --import clip-a.mp4 clip-b.mp4 clip-c.mov music.m4a --append --save base.room`
（P1 已有 CLI；导入 3 个视频与音乐并追加到时间线）。

### 完整提示词（dry-run + apply）

```text
剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化
```

- **dry-run**：20 步计划、`changed=false`、provider `local`；`base.room` 的 sha256 前后一致：`true`。
- **apply**：`undo.steps=1`（Project 草稿 + History 一步撤销），undo label `Magic: 剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化`；保存到 `magic.room`。
- **结果**：画幅 1080×1920，时长 10.000 s，镜头 5 个：clip-a@0.00+2.00s、clip-b@2.00+2.00s、clip-c@4.00+2.00s、clip-a@6.00+2.00s、clip-b@8.00+2.00s；
  标题 [('Trip', 0.0, 2.0)]；转场 [('clip-b', 'dissolve', 0.5), ('clip-c', 'dissolve', 0.5), ('clip-a', 'dissolve', 0.5), ('clip-b', 'dissolve', 0.5)]；音乐床 [('music', 0.0, 10.0, -2.0)]。

规划出的步骤（每步一行：动作、目标、参数 + 依赖/时间）：

```text
 1. [Delete] Delete clip-a (ed3b4496), clip-a (0526dc4e), clip-b (70be48f8), clip-b (a5959ecf), clip-c (685d42f3), clip-c (89fcc1ef), music (161c8427) (leave gap)
 2. [Place] Place 2 clip(s): video clip-a on V1 from 0s for 2s; audio clip-a on A1 from 0s for 2s  (after: 1)  (at: 0.14s)
 3. [Place] Place 2 clip(s): video clip-b on V1 from 2s for 2s; audio clip-b on A1 from 2s for 2s  (after: 1)  (at: 0.14s)
 4. [Dissolve] Add Dissolve (0.5s) into 99a207be  (after: 2, 3)  (at: 0.64s)
 5. [Place] Place 2 clip(s): video clip-c on V1 from 4s for 2s; audio clip-c on A1 from 4s for 2s  (after: 4)  (at: 1.10s)
 6. [Dissolve] Add Dissolve (0.5s) into c0370a55  (after: 5)  (at: 1.60s)
 7. [Place] Place 2 clip(s): video clip-a on V1 from 6s for 2s; audio clip-a on A1 from 6s for 2s  (after: 6)  (at: 2.06s)
 8. [Dissolve] Add Dissolve (0.5s) into b09217ad  (after: 7)  (at: 2.56s)
 9. [Place] Place 2 clip(s): video clip-b on V1 from 8s for 2s; audio clip-b on A1 from 8s for 2s  (after: 8)  (at: 3.02s)
10. [Dissolve] Add Dissolve (0.5s) into c1b8eebb  (after: 9)  (at: 3.52s)
11. [Fade out] Fade out c1b8eebb over 0.6s  (after: 10)  (at: 3.98s)
12. [Title] Place 1 clip(s): text title on V2 from 0s for 2s
13. [Trip] Type "Trip" into title 969e92aa  (after: 12)  (at: 0.50s)
14. [Fade in] Fade in 969e92aa over 0.4s  (after: 13)  (at: 0.80s)
15. [Fade out] Fade out 969e92aa over 0.5s  (after: 14)  (at: 1.02s)
16. [Music] Place 1 clip(s): audio music on A2 from 0s for 10s
17. [Fade in] Fade in 9fe8178a over 0.3s  (after: 16)  (at: 0.50s)
18. [Fade out] Fade out 9fe8178a over 0.8s  (after: 17)  (at: 0.72s)
19. [−2 dB] Set gain of 9fe8178a to -2.0 dB  (after: 18)  (at: 0.94s)
20. [Frame] Set frame to 1080×1920  (after: 11, 15, 19)  (at: 4.20s)
```

### 可导出提示词（apply → save → export → ffprobe）

```text
剪成 10 秒，竖屏，配乐
```

- 应用：`changed=true`，一步撤销；保存 `export.room`。
- 导出：`magic.mp4`，strategy `reencode:h264_videotoolbox`，8.02 s，输出时长 10.000 s。
- `ffprobe` 原始输出（`ffprobe.txt`）：

```text
codec_name=h264
codec_type=video
width=1080
height=1920
r_frame_rate=30/1
avg_frame_rate=30/1
duration=10.000000
codec_name=aac
codec_type=audio
sample_rate=48000
channels=2
r_frame_rate=0/0
avg_frame_rate=0/0
duration=10.000000
format_name=mov,mp4,m4a,3gp,3g2,mj2
duration=10.000000
size=657312
bit_rate=525849
```

### 完整提示词的导出（含标题与转场）

- `magic --open magic.room --export magic-full.mp4` 经 `editroom-editor` 的合成导出（`start_composed_export_from_settings` → editroom-render 合成器）+ ffmpeg：
  strategy `reencode:h264_videotoolbox`，输出时长 10.000 s，8.77 s。
- `ffprobe` 原始输出（`ffprobe-full.txt`）：

```text
codec_name=h264
codec_type=video
width=1080
height=1920
r_frame_rate=30/1
avg_frame_rate=30/1
duration=10.000000
codec_name=aac
codec_type=audio
sample_rate=48000
channels=2
r_frame_rate=0/0
avg_frame_rate=0/0
duration=10.000000
format_name=mov,mp4,m4a,3gp,3g2,mj2
duration=10.000000
size=860312
bit_rate=688249
```

### 提示词历史

`history.json` 记录最近提示词（不含 API key）：['剪成 10 秒，竖屏，配乐', '剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化']
dry-run 不写 `history.json`（无磁盘副作用）；只有 `--apply` 配 `--save`/`--export` 的成品运行才记录提示词。

### apple-local feature 检查（macOS）

- `cargo clippy -p editroom-magic --features apple-local --all-targets -- -D warnings` 与 `cargo test -p editroom-magic --features apple-local`：退出码见 `magic.log` 的 `apple-local-clippy` / `apple-local-test` 段（本次 `true`）。
  `apple-local` 是占位实现：`available()` 标 `false` 并给出 reason，构造 provider 返回 `Unsupported`，直接调用其 `plan` 也返回 `Unsupported`。

## 与原版的差距（未移植 / 降级）

- **意图理解**：原版 `LocalBrain` 用 Apple FoundationModels 把请求转成 `LocalRecipe`，规则只做二次校验；这里全部由手写中/英规则解析（无模型、无网络、确定性）。`LocalBrain.wantsLevels`（按波形把音轨电平拉平）未移植。
- **`MagicMentions.markersAsTimes`**：原版把所有 `@marker` 改写成它的时间戳供后续时间解析；这里只支持把 `@marker` 用作分割时间与标记时刻，不重写整段提示。
- **内容检索**：`SceneTags`/`LocalBrain.showing()`（按画面内容选素材）与 `MediaAnalyzer`（人脸、美学、镜头切点、节拍）未移植；`AutoPlanner` 用按素材轮转的确定性等长窗口，无“最佳时刻”评分与按拍剪。
- **`MCPDraft`**：`inSteps`（连续 ripple delete 合并成多光标 + 一次 Close gaps）与 `resultPlan`（从前后时间线反推展示计划）未移植；这里提供 `MagicDraft` 的 apply/undo/redo 与 `plan_from_edits` 依赖图。
- **`Choreographer`**：原版先把粗剪铺在 V2、再修剪/用剪刀切头/拖到 V1 的演示编排未移植，这里直接生成最终布局（同一 `EditDecision` → `Place`/修剪/转场/标题/音乐/画幅步骤，保留 `after`/`delay`/`at` 纯数据排程）。
- **演示动画与代理编排**：`MagicShow`/`MagicThinking`/`AgentPresence`（GPUI 动画）不在本 crate；`MagicAgent`（拉起 Claude Code/Codex/Antigravity CLI）未移植，改为 OpenAI/Anthropic 兼容 HTTP provider。
- **`LocalCaptions`/`LocalSpeech`/`LocalRamp`/`LocalAdd`/`LocalCombined`**：字幕/转写、语音隔离、音效未移植；变速曲线只支持显式 `SetSpeedRamp`，本地规则不生成自动 ramp；`LocalCombined` 的多部分组合由规则累加实现基础版。
- **`LocalImprover`**：只做倍速收紧/放松（`LocalImprover::{tighten,relax,repace}`），原版的镜头评分、重排序与按拍重剪未移植。
- **`MagicEdit.change` 闭包**：Swift 闭包不能序列化，改为显式 `MagicEdit` 变体（速度、变速曲线、画幅、定帧、静音、响度、标记、zoom、in/out、加轨、relayout）；`MagicHistory` 存在用户级文件而不是项目的 `magicHistory` 字段。

## 复现

```bash
scripts/magic-evidence.sh
```

## 未验证 / 局限

- **Magic apply 路径**：`Editor::apply_project(Project, label)` 已在 editroom-editor 提供，`apply_plan(&mut Editor, &plan)` 把整份草稿作为一步撤销装入 Editor，24 种 `MagicEdit` 全部生效（`editroom-magic` 的 `apply` 单测覆盖）；其中 clip 级 `SetMute` 写入 `clip.other["muted"]` 并被 `editroom-export` 的音频计划读取（静音、不解码），导出静音由 `muted_clip_is_skipped_by_the_audio_plan_and_typed_eq_has_no_legacy_fallback` 覆盖。本证据的 CLI apply 走 Project 草稿 + `History` 一步撤销路径（`apply_plan_with_history`），两条路径产出同一目标工程。
- **远端 HTTPS provider 未对真实服务调用**：`ureq =2.12.1` + `rustls 0.23`（+ ring / webpki-roots）提供 TLS，
  默认 `https://api.openai.com` / `https://api.anthropic.com` 的 URL 构造、开关与 key 注入有单测（mock HTTP 与
  https URL 校验；未向收费服务发请求，遵守 Owner「不调用付费 AI 服务」）；真实远端响应未实测。
- **本地端点密钥规则**：本地端点（loopback/私网）只附加 `EDITROOM_MAGIC_LOCAL_KEY`，绝不注入
  `OPENAI_API_KEY`/`ANTHROPIC_API_KEY`；非 loopback 的明文 `http://` 携带 key 默认拒绝，需显式
  `EDITROOM_MAGIC_ALLOW_INSECURE_HTTP=1`；link-local/云元数据地址（169.254/16）不算本地端点。
- **AutoPlanner 是基础版**：没有原版的画面分析（人脸/美学/节拍），镜头是确定性的轮转窗口；
  `LocalImprover` 只做倍速收紧/放松，没有镜头评分与按拍重剪。
- **Apple 本地模式**：`apple-local` feature + macOS 的占位实现只返回 `Unsupported`（FoundationModels 无跨平台 API），
  编译/clippy/测试见上面的 apple-local feature 检查段。
- **未在 Linux/Windows 上运行**：只在 macOS 验证。

