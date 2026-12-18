# P2 Magic 证据 — `team/magic-parity`

本目录由 `scripts/magic-evidence.sh` 一条命令重建：生成测试素材 → 构建 `editroom-app` 与 `editroom-magic` →
用 `editroom-app --new --import … --append --save` 建基础工程（3 视频 + 音乐）→ 本地规则规划器 dry-run
→ apply 保存 `.room` → 可导出的提示词导出 mp4 并 ffprobe。完整转录（精确 argv、退出码、stderr/stdout）在
[`magic.log`](magic.log)。证据生成时 HEAD 为 `aff15e9`，会话状态 `unlocked`。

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
 1. [Delete] Delete clip-a (ca018649), clip-a (d3ca703c), clip-b (be11cc4e), clip-b (6ae6fe3c), clip-c (2165efab), clip-c (e5862358), music (08f0e388) (leave gap)
 2. [Place] Place 2 clip(s): video clip-a on V1 from 0s for 2s; audio clip-a on A1 from 0s for 2s  (after: 1)  (at: 0.14s)
 3. [Place] Place 2 clip(s): video clip-b on V1 from 2s for 2s; audio clip-b on A1 from 2s for 2s  (after: 1)  (at: 0.14s)
 4. [Dissolve] Add Dissolve (0.5s) into 1ca147a8  (after: 2, 3)  (at: 0.64s)
 5. [Place] Place 2 clip(s): video clip-c on V1 from 4s for 2s; audio clip-c on A1 from 4s for 2s  (after: 4)  (at: 1.10s)
 6. [Dissolve] Add Dissolve (0.5s) into 1264058f  (after: 5)  (at: 1.60s)
 7. [Place] Place 2 clip(s): video clip-a on V1 from 6s for 2s; audio clip-a on A1 from 6s for 2s  (after: 6)  (at: 2.06s)
 8. [Dissolve] Add Dissolve (0.5s) into 074ba0fc  (after: 7)  (at: 2.56s)
 9. [Place] Place 2 clip(s): video clip-b on V1 from 8s for 2s; audio clip-b on A1 from 8s for 2s  (after: 8)  (at: 3.02s)
10. [Dissolve] Add Dissolve (0.5s) into 1a4ddfc0  (after: 9)  (at: 3.52s)
11. [Fade out] Fade out 1a4ddfc0 over 0.6s  (after: 10)  (at: 3.98s)
12. [Title] Place 1 clip(s): text title on V2 from 0s for 2s
13. [Trip] Type "Trip" into title 0973bef4  (after: 12)  (at: 0.50s)
14. [Fade in] Fade in 0973bef4 over 0.4s  (after: 13)  (at: 0.80s)
15. [Fade out] Fade out 0973bef4 over 0.5s  (after: 14)  (at: 1.02s)
16. [Music] Place 1 clip(s): audio music on A2 from 0s for 10s
17. [Fade in] Fade in 5ec0421b over 0.3s  (after: 16)  (at: 0.50s)
18. [Fade out] Fade out 5ec0421b over 0.8s  (after: 17)  (at: 0.72s)
19. [−2 dB] Set gain of 5ec0421b to -2.0 dB  (after: 18)  (at: 0.94s)
20. [Frame] Set frame to 1080×1920  (after: 11, 15, 19)  (at: 4.20s)
```

### 可导出提示词（apply → save → export → ffprobe）

```text
剪成 10 秒，竖屏，配乐
```

- 应用：`changed=true`，一步撤销；保存 `export.room`。
- 导出：`magic.mp4`，strategy `reencode:h264_videotoolbox`，1.79 s，输出时长 10.000 s。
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
size=682055
bit_rate=545644
```

### 完整提示词的导出尝试

P1 的 `editroom-export` 拒绝对文本片段/转场导出（`ExportError::Unsupported`；合成器由 P2 的 `editroom-render` 提供），
所以 `magic.room` 的 `--export` 尝试会失败并以退出码 1 + 明确原因记录在 `magic.log` 的 `full-export-attempt` 段；
这不是静默失败，也不影响自然语言 → 编辑 → 结果的闭环（可导出提示词已经导出并用 ffprobe 校验）。

### 提示词历史

`history.json` 记录最近提示词（不含 API key）：['剪成 10 秒，竖屏，配乐', '剪成 10 秒，竖屏，配乐，开头加标题『Trip』，加一个叠化']

## 复现

```bash
scripts/magic-evidence.sh
```

## 未验证 / 局限

- **`Editor` 内的一步撤销未实现**：`editroom-editor::Editor` 没有公开的「整体替换 project」入口，
  `apply_plan(&mut Editor, &plan)` 只能走现有公开 API（追加到轨尾、trim、split、delete、gain、marker、
  轨静音、in/out），每个成功的 Editor 调用各占一步撤销，grade/look/transition/speed/标题文本/画幅/定帧/
  zoom/move 等步骤报告为 `unsupported` 并给出原因（`editroom-magic` 的 `apply` 模块测试覆盖）；
  需要 core-parity 在 `editroom-editor` 提供 `Editor::apply_project(Project, label)` 或等价的 `edit_with`。
  本证据的 apply 走的是 Project 草稿 + `History` 一步撤销路径（`apply_plan_with_history`，单测覆盖）。
- **AutoPlanner 是基础版**：没有原版的画面分析（人脸/美学/节拍），镜头是确定性的轮转窗口；
  LocalImprover 只做倍速收紧/放松，没有镜头评分与按拍重剪。
- **远端 provider 的 HTTPS 未实现**：标准库 HTTP/1.1 客户端只支持 `http://`；
  `EDITROOM_MAGIC_BASE_URL` 指向本机/内网端点可用，默认 `https://api.openai.com` / `https://api.anthropic.com`
  在 provider 列表里标为不可用并注明原因（不新增 TLS 依赖）。远端仍默认关闭（`EDITROOM_MAGIC_REMOTE=1` + key 才列出可用）。
- **Apple 本地模式**：`apple-local` feature + macOS 的占位实现只返回 `Unsupported`（FoundationModels 无跨平台 API），
  本机未启用该 feature 编译测试。
- **未在 Linux/Windows 上运行**：只在 macOS 验证。

