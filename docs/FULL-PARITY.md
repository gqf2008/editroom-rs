# FULL-PARITY — 原版 Editroom 功能逐项复刻清单

> 基线：main @ 2813703（P1）。参照：`/Volumes/DataExt/GitHub/Editroom`（只读，v1.3.7）。
> 本清单按 Owner 的「完整复刻」指令维护：每项给状态与验收判据；状态：☐ 未做 / ◐ 进行中 / ☑ 已合并 / ⚠ 平台不可移植或降级（写明回退）。
> 每次合并回填状态、commit、证据路径与门禁结果。证据放 `docs/evidence/p2/` 各子目录，原图全分辨率入库。

## 0. 工作流（并行 worktree，独立评审 + 门禁 + 合并）

| 工作流 | 范围（crate/目录） | 状态 |
| --- | --- | --- |
| core-parity | editroom-project + editroom-editor：模型补全、编辑命令、调色/转场/变速/文本/音频参数、render IR、命令表对齐原版 | ☑ 7aaa592（评审 R1 修复后合并） |
| audio-parity | 新 editroom-audio + editroom-export + media 音频：EQ、淡入淡出、电平/限幅、LUFS 归一化、节拍、Voice Isolation 替代、导出响度/画幅 | ☑ c16651d（评审修复后合并） |
| video-render | 新 editroom-render：合成器（调色/LUT/转场/叠加/画中画/alpha/标题/定格/变速/reframe）+ 合成导出 | ☑ e9b0b2b（评审修复后合并） |
| analysis-parity | 新 editroom-analysis：转写（whisper 兼容 CLI）、内容搜索（场景/物体，可选本地模型 + 降级）、格式矩阵、长工程压测 | ☑ d817bb4（评审修复后合并） |
| mcp-parity | 新 editroom-mcp：本机 HTTP + stdio 桥 + 工具集，客户端脚本证据 | ☑ 0a9ebc9（评审修复+core 适配后合并） |
| magic-parity | 新 editroom-magic：MagicPlan/规则规划器、预演/确认/应用、provider（本地可配端点 / 自带 key 远端，默认关 / Apple 仅 macOS feature-gate）、自然语言→编辑证据 | ☑ 263d3ac（评审修复+typed 适配后合并） |
| platform-parity | Linux（172 真机构建/测试/Xvfb）日志、Windows 配置检查文档、打包脚本（DMG/AppImage） | ☑ 908cf3d（Linux 被系统开发库阻塞，如实记录） |
| ui-parity（Wave 2） | editroom-app：检查器（调色/LUT/转场/变速/文本/EQ/响度/画幅）、导出面板选项、Magic、搜索/转写、MCP 状态、标签页/设置、时间线绘制、E2E 脚本钩子 | ◐ 并行中 |
| e2e-parity（Wave 2） | 交互 E2E 脚本驱动（trim/split/undo/save/export/调色/转场）、播放质量指标、解锁会话真上屏 | ◐ 由 ui-parity 内置钩子 + 待做指标/上屏 |
| integration-parity（Wave 2） | editroom-editor 合成预览/合成导出、Magic/MCP 接通 core 新能力、render adapter | ◐ 并行中 |

## 1. 调色（原版 `Model/ColorGrade.swift`、`UI/InspectorView.swift`、SelfTest）
- [ ] Exposure / Contrast / White Balance / Saturation / Temperature / Tint 参数模型 + 真实像素渲染
- [ ] Shadows / Midtones / Highlights 色轮
- [ ] 内置 looks（filmPrint/goldenHour/bleachBypass/pastel…）
- [ ] LUT 加载/套用 `.cube`（含 1D/3D 解析、错误处理）
- [ ] 色调整组复制/粘贴（⇧⌘C / ⇧⌘V，撤销步）
- [ ] 监视器实时预览（播放/静止帧均生效）
- [ ] 导出 mp4 生效（ffprobe + 像素证据）
验收：同一帧 raw vs graded 像素差非零且方向符合参数；LUT identity vs 已知变换可复现；导出文件抽帧与预览一致性阈值内；撤销恢复。

## 2. 转场与变速 / 叠加与文字
- [ ] Speed ramp（SpeedRamp 模型 + SourceClock 映射 + 播放/导出生效）
- [ ] 转场：dissolve / wipe / black（+ 方向、时长、曲线、可调 fade 曲线）
- [ ] 叠加层：透明 overlay（ProRes 4444 实测；HEVC alpha 在 macOS 测/其它平台降级并标注）、画中画（位置/缩放/不透明度/混合）
- [ ] 标题/文字片段（TextStyle/字体/位置/描边/时间范围）+ 渲染
- [ ] 定格帧（freeze frame）
- [ ] 倒放（原版 Reverser；至少 P2 范围：镜像时间映射 + 逆向解码/内存缓冲）
- [ ] 蒙版/绿幕/投影等 ClipEffects（如范围允许）

## 3. 音频
- [ ] 每轨音量/静音/独奏、电平表（真实 RMS/峰值/回落/触顶）
- [ ] 镜像波形与混音一致、淡入淡出曲线
- [ ] 按拍剪辑 cut-to-beat（节拍检测 + 按拍切/对齐）
- [ ] EQ 预设（3 段 + 低切，双二阶，参数滑变防爆音）
- [ ] 响度归一化：测量（EBU R128 LUFS）+ 拉平 + 导出目标（如 −14 LUFS，−1 dBTP 限幅）
- [ ] 导出响度目标与竖屏/方形 reframing
- [ ] Voice Isolation：跨平台降噪/人声增强替代（或 macOS feature-gate）并明确标注
- [ ] 音频刮擦（Audio Scrubbing）与 ducking（A1 下压，如原版）

## 4. 编辑能力补全（原版 `EditorModel.swift`、`commands`）
- [ ] move_clips（含吸附与链接组）
- [ ] ripple trim start/end（Q/W）
- [ ] sticky trim（R）
- [ ] detach audio（⇧⌘L）
- [ ] freeze frame（⌥F）
- [ ] duplicate（⇧⌘D）
- [ ] Add Text（⌃T）
- [ ] 其它原版快捷键/菜单（addDissolve ⌘D、reverse ⌥R、copy/paste properties ⌥⌘C/V、copy/paste grade ⇧⌘C/V、tabs 等）
- [ ] `Editor::relink` 与应用内入口、offline 即时刷新
- [ ] 所有操作可撤销（每步一标签），有回归测试

## 5. 媒体与格式 / 性能
- [ ] MXF / MKV / WebM 等 FFmpeg 可读格式：探测、缩略图、播放、导出（测试生成夹具）
- [ ] 长工程（数百片段）绘制/命中/内存压测（有时间/内存数字）
- [ ] 内容搜索：按物体/场景检索 clip（可选本地模型/CLI；无模型降级 + UI 标注；模型不入库）
- [ ] 全量转写（whisper 兼容 CLI，逐词时间戳、缓存；缺失时降级 + 标注）
- [ ] 转写搜索 / 字幕（Captions）如范围允许

## 6. Magic AI（原版 `Magic/`）
- [ ] MagicPlan / MagicEdit / Choreographer IR；规则规划器（时长/节奏/画幅/音乐/点名素材/指向修改）
- [ ] 预演（plan/preview）→ 用户确认 → 应用（一步撤销）
- [ ] Provider：本地规则默认；可配置本地 OpenAI/Anthropic 兼容端点；远端 Claude/OpenAI 由用户自带 key（默认关、隐私说明、不入库）；Apple 本地模式仅 macOS feature-gate
- [ ] 自然语言→编辑→结果证据（docs/evidence/p2/magic）

## 7. MCP 服务器（原版 `MCP/`）
- [ ] 127.0.0.1:47920 HTTP Streamable MCP + `--mcp` stdio 桥；Host/Origin 校验；JSON-RPC 2.0
- [ ] 工具集：读工程、定位、加/移/剪片段、trim/split、标记、入出点、调色/转场/变速、导出、媒体列表/搜索、撤销重做、保存等（对齐原版 50 工具中可移植者）
- [ ] 外部 MCP 客户端脚本跑通并留证据

## 8. 跨平台与打包
- [ ] Linux（172 真机）：构建/测试日志、Xvfb 下开窗/截图尝试、未验证项写明
- [ ] Windows：target/cfg 配置检查与文档（不声称已验证）
- [ ] 打包：macOS DMG 脚本 + 本机构建证据；Linux AppImage/tar 配方；Windows 安装器脚本/文档

## 9. 交互 E2E 自动化与播放指标
- [ ] 脚本驱动窗口：trim/split/undo/save/export/调色/转场 回放 + 回归证据
- [ ] 播放质量：PlayerStats frames shown/late p50/p95、audio underruns
- [ ] 解锁会话时补真上屏截图与音画同步测量（未解锁则注明）

## 10. 已知不可移植 / 降级（明确标注）
| 原版能力 | 状态 | 回退 |
| --- | --- | --- |
| Vision 场景标签/人脸/美学 | ⚠ | 本地可选模型/CLI；无模型仅关键词/元数据搜索并 UI 标注 |
| Apple Speech 转写 | ⚠ | whisper.cpp 兼容 CLI；缺失时禁用并标注 |
| Voice Isolation | ⚠ | 跨平台降噪替代；标注为替代品 |
| FoundationModels 本地 Magic | ⚠ | 规则规划器 + 可选本地 LLM 端点；Apple 模式仅 macOS feature-gate |
| MetalFX 超分 | ⚠ | Lanczos/双三次 |
| Sparkle 自更新 | ⚠ | 包装脚本/文档（不做在线更新） |
| 安全书签 | ⚠ | 普通路径 + 最近文件 |

## 11. 各工作流证据与门禁（合并记录）

| 工作流 | 合并提交 | 证据目录 | 门禁 | 关键未验证/限制 |
| --- | --- | --- | --- | --- |
| core-parity | `7aaa592` | `docs/evidence/p2/core/` | GATES GREEN（b2ee3cf，10 项） | 未用原版 App 实测互读；像素渲染/导出在 render/audio 路 |
| audio-parity | `c16651d` | `docs/evidence/p2/audio/` | GATES GREEN（602bfad，10 项） | 变速为 tape 重采样；Voice Isolation 为降噪替代；仅 macOS；AAC 过冲至 −1.0 dBFS |
| video-render | `e9b0b2b` | `docs/evidence/p2/render/` | GATES GREEN（3ac7794，10 项） | HEVC alpha 本机不可用回退；无字体 shaping；HDR/Log 未移植；benchmark 受并行负载影响 |
| analysis-parity | `d817bb4` | `docs/evidence/p2/analysis/` | GATES GREEN（638686e，10 项） | 无真实 whisper/CLIP 模型运行（假 CLI + loopback HTTP）；格式矩阵依赖本机 ffmpeg 编码器 |
| mcp-parity | `0a9ebc9` | `docs/evidence/p2/mcp/` | GATES GREEN（10d08cf，10 项；合并后复跑 GREEN） | 仅 macOS；未接 GUI 进程（独立 headless Editor）；部分工具在 core 合并后已可用（待 integration 补） |
| magic-parity | `263d3ac` | `docs/evidence/p2/magic/` | GATES GREEN（dc56528，10 项；合并后复跑 GREEN） | 远端 HTTPS 未调用真实收费服务；Apple 本地仅占位；AutoPlanner/Improver 基础版 |
| platform-parity | `908cf3d` | `docs/evidence/p2/platform/`、`docs/PLATFORM.md` | GATES GREEN | Linux 缺系统开发库（apt 清单已列）；Windows 仅配置检查；DMG ad-hoc 未公证 |
