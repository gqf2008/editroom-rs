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
| ui-parity（Wave 2） | editroom-app：检查器（调色/LUT/转场/变速/文本/EQ/响度/画幅）、导出面板选项、Magic、搜索/转写、MCP 状态、标签页/设置、时间线绘制、E2E 脚本钩子 | ☑ e3a1013（评审 P1/P2 修复后合并） |
| e2e-parity（Wave 2） | 交互 E2E 脚本驱动（trim/split/undo/save/export/调色/转场）、播放质量指标、解锁会话真上屏 | ☑ ac7434c（89 步 E2E、播放指标、解锁 screencapture） |
| integration-parity（Wave 2） | editroom-editor 合成预览/合成导出、Magic/MCP 接通 core 新能力、render adapter | ☑ def7308（评审 3 P1 + P2 修复后合并） |
| i18n（Wave 5） | editroom-app：`zh-Hans` / `zh-Hant`（台湾用语）/ `ja` / `en` 四语界面；`app.language` 设置键（默认 `system`，`sys-locale` 只读系统 locale）；399 key × 4 穷尽翻译表；菜单/59 条命令/26 条 key doc 在 app 层映射；CJK 字体回退与排版 | ☑ 0bef378（评审修复后合并） |

## 1. 调色（原版 `Model/ColorGrade.swift`、`UI/InspectorView.swift`、SelfTest）
- [x] Exposure / Contrast / White Balance / Saturation / Temperature / Tint 参数模型 + 真实像素渲染（core + render `color.rs`；证据 p2/render、p2/integration）
- [x] Shadows / Midtones / Highlights 色轮（core `WheelPoint` + render `GradeRecipe`；inspector 可拖）
- [x] 内置 looks（8+1，`color.rs` 对照原版；像素测试）
- [x] LUT 加载/套用 `.cube`（`lut.rs` 1D/3D、domain、上限 128³/64MiB、trilinear+strength；单测与 Editor 预览测试；Wave 3 A 界面可选择 `.cube` 文件、显示 `1D|3D · size` 或错误、导出像素生效 `diff 73.378/255, 265225/409920 px`，证据 `p2/wave3-ui/`）
- [x] 色调整组复制/粘贴（core `copy_grade/paste_grade` + 命令表 + inspector 按钮）
- [x] 监视器实时预览（app 预览 worker 走 `editroom_render`；调色前后像素 diff 2.034，证据 p2/ui）
- [x] 导出 mp4 生效（导出 vs 预览 mean abs diff 2.03–2.12/255；ffprobe/ebur128 证据 p2/integration、p2/ui）
验收：同一帧 raw vs graded 像素差非零且方向符合参数；LUT identity vs 已知变换可复现；导出文件抽帧与预览一致性阈值内；撤销恢复。

## 2. 转场与变速 / 叠加与文字
- [x] Speed ramp（core `ramp.rs`/`source_time_at`、render `source.rs`、导出/预览路径；带 ramp 的 clip trim/split 仍按 P1 拒绝）
- [x] 转场：dissolve / wipe / dipToBlack（方向/softness/curve；`transition.rs`+渲染+inspector+导出）
- [x] 叠加层：ProRes 4444 alpha 实测合成（`alpha.rs` + integration 导出）；HEVC alpha ✅ Wave 3 B 实测可用路径（`hevc_videotoolbox -pix_fmt ayuv` 编出 `yuva420p` 真 alpha，中心 alpha 0.498、合成 0.498/0/0.502、导出保留；`hevc_alpha_capability = Unknown`；证据 `p2/wave3-render/`）；画中画 transform/blend 18 种
- [x] 标题/文字片段（模型+渲染+中文回退+描边/阴影；Wave 3 A inspector 文本样式可编辑（字体/字号/颜色/位置/跟踪/描边/阴影，一步撤销）；Wave 3 B 文字 shaping：`swash`+`unicode-bidi` 连字/kerning/阿拉伯连接/RTL 混排，Indic/Thai 未验证；证据 `p2/wave3-ui/`、`p2/wave3-render/`）
- [x] 定格帧（core `freeze_frame` + 命令 + render SourceClock + 导出）
- [x] 倒放：模型/命令/时间镜像/向后 seek 渲染；Wave 3 B `ReverseStore` 有界预取缓冲（默认 128 MiB，溢出只写外盘 spill，无外盘则回退逐帧 seek），基准 470.3 ms → 67.4+27.9 ms（≈4.9×），60/60 像素一致（`p2/wave3-render/reverse_bench.log`）；局限：预览禁用预取、全部 HEVC 与 alpha 层走旧逐帧路径
- [x] ClipEffects：模型 + IR + MCP set_effects + Wave 3 B 渲染消费 mask/greenScreen/grain/hueSat/levels/dropShadow/blend（`effects.rs` 与 compositor 接线；MCP 不再列 unsupported_effects；127→156 render 测试；证据 `p2/wave3-render/`）

## 3. 音频
- [x] 每轨音量/静音/独奏、电平表（editroom-audio `mixer/meter` + inspector 真实读数）
- [x] 镜像波形 + fade 曲线（linear/easeIn/easeOut/smooth，`fade.rs` 与原版 fadeGain 对齐）
- [x] 节拍检测 + cut-to-beat：`editroom_audio::detect_beats` + `Editor::cut_to_beats` + `cutToBeat` 命令/菜单 + app backend 解码选中音频剪辑按拍切分（E2E 用 120 BPM 点击轨验证）；证据 `p2/wave3-ui/e2e.log`
- [x] EQ 预设（RBJ 双二阶 4 段、5 预设与原版一致、~3ms 滑变；inspector 预设与测试）
- [x] 响度归一化（BS.1770/R128；−23 LUFS 参考测 −22.993；−14 目标实测 −14.0 LUFS）
- [x] 导出响度目标 + reframe（vertical/square/custom；ffprobe 480×854/1080×1920 与 ebur128 证据）
- [x] Voice Isolation ⚠ 跨平台降噪/人声增强**替代**（谱减+带通+压缩/扩展；明确标注非 Apple Voice Isolation）
- [x] ducking（A1 下压、可听性判断）已做并有测试；AudioScrubber 引擎 + Wave 3 A UI（`app.audioScrubbing` 设置开关热加载、拖动播放头走 `editroom_audio::scrub` + cpal 输出、无设备优雅降级、40 ms 节流、关闭时关流；**可听性未耳听验证**）

## 4. 编辑能力补全（原版 `EditorModel.swift`、`commands`）
- [x] move_clips（core `ops.rs` + 命令 + UI 拖动/吸附/链接组/undo；测试）
- [x] ripple trim start/end（core + 命令 Q/W + UI 预览）
- [x] sticky trim（core `sticky_trim` + UI 拖动经 preview delta + 单测/E2E）
- [x] detach audio（core + 命令 + UI）
- [x] freeze frame（core + 命令 + UI）
- [x] duplicate（core + 命令 + UI）
- [x] Add Text（core + 命令 + UI；Wave 3 A 文本样式与几何变换控件可编辑，走公开 setter + 单步撤销）
- [x] 59 条命令表全接通（49 ShortcutAction + 9 菜单项 + `cutToBeat`）；Wave 3 A 多标签页（每标签独立 Editor session/undo/播放，切换不丢状态，离场暂停+停 scrub，保存续作绑定标签）
- [x] relink + offline 即时刷新 + 媒体库 Relink 入口
- [x] 所有编辑一步撤销语义 + 回归测试

## 5. 媒体与格式 / 性能
- [x] 格式矩阵 7/7（MXF MPEG2/DNxHD、MKV、WebM、AVI、MOV）：probe/缩略图/导出；证据 p2/analysis/format-matrix.log（注：导出目标仅 H.264/AAC mp4/mkv/webm/mov）
- [x] 400 片段压测（snapshot ~46µs、hit_test ~3.6µs、编辑 ~1.5ms、内存 +10.8MiB；p2/analysis/stress.log，受并行负载）
- [x] 内容搜索框架 + 可选本地 tagger + 降级关键词/元数据/转写搜索 + UI degraded 标注；Wave 3 D 真实 CLIP ONNX（Xenova/clip-vit-base-patch32 量化 150 MB，外盘不入库）经 `analysis.taggerCmd/taggerArgs` 实跑打标与搜索（`coast.jpg`→ocean 0.29、`slideshow.mp4`→mountain 0.63、搜索 `beach/mountain/sunset/red` 命中；38 固定 prompt、非校准、未评准确率；`taggerUrl` 未实跑；App 搜索面板 tagger 仍硬编码 unavailable）；证据 `p2/wave3-analysis/`
- [x] 转写框架 + Wave 3 D 真实 whisper.cpp 1.9.6-dev 实跑（外盘 base.en/small）：英文 WER 0.0444/0.0222、中文 CER 0.0000（59 字母数字字符，标点差异未计入）；cold 0.84–1.94 s、RTF 0.0509–0.0917、warm ~0.1 ms、RSS 342–851 MiB；视频先抽 16 kHz 单声道 WAV；中文 ASCII 标点并入前词且跨标点可搜；6 个降级场景 exit 0；证据 `p2/wave3-analysis/`（仅 whisper.cpp flavor / 2 模型 / 单次运行波动 ±30–50%；ctranslate2/openai-whisper 仅单测）
- [x] 转写搜索 + Captions 模型/CaptionLayout/渲染 API/命令；UI 字幕编辑有限

## 6. Magic AI（原版 `Magic/`）
- [x] MagicPlan/MagicEdit/Choreographer + 中英规则规划器（证据 p2/magic）
- [x] dry-run/preview 无副作用 + 确认应用（`Editor::apply_project` 一步撤销；24 种 MagicEdit 全生效）
- [x] Provider：LocalRules 默认；openai-compat/anthropic-compat（本地端点 http、远端 HTTPS 经 pinned ureq+rustls，BYO env key、默认关、错误脱敏、路径不泄漏）；apple-local 仅 macOS feature-gate 占位（未编译验证）
- [x] 证据 p2/magic：中文完整提示词 dry-run/apply → 1080×1920 10s + 标题/4 dissolve/音乐；合成导出 mp4 ffprobe

## 7. MCP 服务器（原版 `MCP/`）
- [x] 127.0.0.1 HTTP + stdio 桥、Host/Origin/超时/上限/会话校验（`editroom-mcp`）
- [x] 77 工具定义（含原版 schema 修正 + 13 个补全工具；原版 45/45 全部接通；7 个 ◐ 受限项补完，限制项见 p2/mcp/REPORT §10）
- [x] `download_media` 受设置键 `mcp.allowDownload` 门控（文件设置热加载，无 env 开关；**MCP 客户端不可自行打开**，`set_setting` 只允许 `mcp.port`）；重定向逐跳校验（仅 https 或 loopback http，拒私有/链路本地/ULA/CGNAT 等，≤5 跳）；`Sources.txt` 拒符号链接；`analyze_media`/`get_transcript`/`search_media` 走 `editroom-analysis` + `analysis.*` 设置并降级
- [x] `export` 走合成导出（`ComposedExportOptions`）并支持原版导出选项（shape/height/range_only/loudness/include_audio/reframe/wait + WAV 音频）
- [x] `scripts/mcp-smoke.sh/.py` **336 checks PASS**（p2/mcp/mcp.log 脱敏）；lib/integration tests 75 个（lib 61 + flow 1 + http 9 + stdio 4）
- [x] 长工程导出内存实验（p2/wave3-mcp-export/REPORT.md）：1 h 视频多轨受控（+1.2 MiB）；音频混音随 PCM 线性增长（1 h 双轨外推 ~7.8 GiB，已知技术债）

## 8. 跨平台与打包
- [~] Linux 172：真机已连、Rust 1.100.0 安装、project 58 测试通过；workspace 构建被缺 FFmpeg/ALSA 系统开发库阻塞（apt 清单在 docs/PLATFORM.md，未 sudo）；Xvfb 开窗未到达
- [~] Linux colima 容器（2026-12-18 续做，`scripts/linux-colima.sh` + `docs/evidence/p2/wave3-platform/`）：合并 main 8e4c5fb 后 build/fmt/clippy/clippy-evidence 通过（LGPL-only FFmpeg 8.1.4，tarball sha256 固定；8 门禁裁决含 `--selftest`）；测试 999/1000（**推算，未重跑整轮**：run14 为 998/1000，随后修好 `render` kerning 测试口径并在 host 与 Linux 容器验证 `editroom-render --lib` 156/156；剩 1 failed 为 virtiofs 大小写不敏感挂载属性，容器 ext4 单测通过 `linux-colima-test-ext4.log`）；Xvfb 窗口打开并渲染（`linux-xvfb-demo.jpg`，`linux-xvfb-capture.sh` 可复跑）；`scripts/smoke.sh` 仍失败于 GPUI 0.3.0 Linux 未实现 `render_to_image`；`package-linux.sh`/AppImage 未跑
- [~] Windows：`cargo metadata --filter-platform`、`editroom-project`/`editroom-audio`/`editroom-settings` 的 windows-gnu check 通过；完整 check 停缺 Windows FFmpeg 前缀；静态发现 `spikes/a-video-to-gpui` 用 `libc::rusage`、`locate_ffmpeg` 无 `.exe` 等（`windows-crosscheck.log`）；**未在 Windows 实机验证**，package-windows.ps1 未运行
- [x] macOS DMG 脚本实跑（6.6MB ad-hoc，包内 headless 导出冒烟通过）；Linux/Windows 脚本与配方（Linux 缺系统库未产出）

## 9. 交互 E2E 自动化与播放指标
- [x] 脚本驱动窗口（`--script` 指令：key/command/click/drag-edge/... 走真实 Workspace 逻辑）：89 步 E2E（trim/move/⌘K split/undo/redo/调色+look/dissolve/text/Magic/marker/save/open/导出/range/sticky/搜索）exit 0，证据 `docs/evidence/p2/e2e/` 与 `docs/E2E.md`；Wave 3 A 新增 `scripts/e2e-wave3.sh` 206 步（Settings 写文件+外部热加载、文本/几何控件、滑杆/色轮、转场控件、`.cube` 3D/1D/无效+LUT 导出像素、导出取消、cut-to-beat、relink、多标签、scrub 开关）8 张离屏截图 `docs/evidence/p2/wave3-ui/`（HEAD f67e3c6、uncommitted 0、stdout 0 字节）
- [x] 播放质量（`scripts/playback-metrics.sh`，player_bench 10s×4 组）：1080p software 240 shown/1 late/p50 0.66ms/p95 2.42ms/1 underrun(cpu 34.4%)；1080p videotoolbox 240/3/5.19/9.15/1(14.4%)；720p software 301/0/0.47/1.18/0；720p videotoolbox 301/2/0.74/1.19/0；`silent:true` 墙钟口径、含启动 lead-in（`docs/evidence/p2/e2e/playback.{log,json}`）
- [x] 真实 editor 窗口上屏截屏（2026-12-19 解锁会话，`team/onscreen4`）：`scripts/onscreen-capture.sh` 修两处（`window_info` 取 onscreen 且面积最大的 layer-0 窗口——GPUI 另有 4×1470×33 与 500×500 辅助窗口；04 magic 提示改 `0:05 Intro` 避开已有 `2:Intro` 标记）后 6 张 2940×1846 真窗口 PNG（`docs/evidence/p2/wave3-onscreen/shots/`，`screencapture -x -o -l <windowid>`，paused/playing/later/export/magic/graded，YAVG 49.7–66.8 非空白）；工程 `real-media.room` 由 app CLI 从 `.media` 真实素材建；修复前失败与三轮原文在 `logs/onscreen-capture-attempt1.log`、`shots/capture.log`；另有早期 `--demo` 壳窗口 `docs/evidence/p2/e2e/editroom-app-screencapture.png`
- [x] 真上屏 present 帧率（解锁会话 `spikes/a-video-to-gpui/run_all.sh`，60 Hz 显示，12 s×10 live 运行，`docs/evidence/p2/wave3-onscreen/logs/spike-a/`）：realtime 1080p30/4K30 四档均 30.0 fps（360 帧/12 s、drop 2；进程 CPU 27.5–29.5% / 99.9–113.2%，cpu/f 9.2–37.7 ms）；max 1080p 60.0 fps、4K 58.4–58.5 fps（CPU 199–636%）；upload 1080p/4K 60.0 fps（CPU 24.8/45.9%）；无 exit 2 行
- [~] 可听设备时钟下音画同步（解锁会话 `spikes/b-audio-sync/run_all.sh`，`docs/evidence/p2/wave3-onscreen/logs/spike-b/`）：`live` 3600 帧/60 s，display 60 Hz，默认输出设备 **ToDesk Virtual Audio**（`latency_ms 5.33 = buffer 256 + device 0 + safety 0`）：同步误差 mean +4.02 ms（含设计 lead 4.17 ms）、|e| p50 4.02 / p95 4.14 / p99 4.14 / max 9.39、drift −0.12 ms，回调 11833（jitter p95 0.02 ms）；**未测**：可听的内置扬声器路径（系统默认输出是虚拟设备且 `output muted:true`，未改系统设置）与绝对对齐物理校准（§9 U2 / issue 3）（内置扬声器路径 2026-12-20 已补测，见 `docs/evidence/p2/wave4-avsync-builtin/`；仍无耳听验证）

## 10. 最终遗留矩阵（Wave 3 合并后仍存在，均已在各 REPORT/REVIEW-P3 记录）

| 项 | 现状 | 说明/回退 |
| --- | --- | --- |
| 真窗口上屏截屏 / present 帧率 / 可听设备音画同步 | 截屏 + present 帧率已测；设备时钟同步已在虚拟设备与内置扬声器上实测 | `docs/evidence/p2/wave3-onscreen/`（2026-12-19 解锁会话）：6 张 2940×1846 真窗口 PNG、Spike A realtime 30.0 fps（1080p/4K）、max 1080p 60.0 / 4K 58.4–58.5 fps、upload 60.0 fps；Spike B `live` 60 Hz ToDesk Virtual Audio：mean +4.02 ms（lead 4.17）、drift −0.12 ms。`docs/evidence/p2/wave4-avsync-builtin/`（2026-12-20，Owner 批准临时切默认输出并已还原）：内置扬声器 `live` 60 s：latency 7.58 ms、1800 帧（该轮刷新回调 30 Hz）、mean +3.88 ms、|e| p95 4.06 / max 4.11 ms、drift +0.02 ms；**仍未做**：绝对物理校准（issue 3）、耳听验证、显示管线固有延迟；`--lead-ms` 固定 4.17 ms 未随实测刷新率推导（issue 22） |
| Audio Scrubbing 可听性 | 未耳听验证 | 输出流打开 + snippet 构建/播放已验证，40 ms 节流；无设备优雅静音并记一次 stderr；cpal error 回调节流（首条 + 每 10 s 带计数，Wave 4 U） |
| `app.theme` 切换 | 已实现（Wave 4 U） | 五档 `dark`（缺省，原版 `AppTheme.saved ?? .dark`）/`system`（原版 `auto`，按 `window.appearance()`）/`grey`/`amber`/`light`；四套非 system 调色板逐值移植原版 `Palette.*`；Settings 步进 + 外部改文件热加载；缺省/未知值回退 dark。未验证：运行中切换系统 Dark↔Light 的实时跟随；原生菜单栏仍随系统外观 |
| 时间线 skimming | 已修正（Wave 4 U） | 独立 skim 线 + 6×6 头 + 预览帧、不动播放头、Space 从 skimmer 起播、`duration>0` 守卫、`snapFrame` 对齐；UI 单测 hover 只 `set_skim` 不 `seek`；未做：skim 出声、`playFromSkimmer` 设置键（issue 16） |
| 导出面板裁剪中心（reframe centre） | 已实现（Wave 4 U，issue 7） | 导出面板可拖裁剪框 + X/Y 步进 → `ExportRequest.reframe` → `RenderSpec::reframe`；`--export-vertical`(0.3,0.5) 原版、`--export-reframe` 扩展；像素证据 252/0/0、126/0/126、0/0/253；headless `cli.rs --export` 不带中心 |
| HDR / Log 源色彩管理 | 部分（Wave 4 R） | HLG/PQ→Rec.709 拟合 tone-map；显式 `other.sourceColor="appleLog"/"appleLog2"` 现做真实转换（移植原版 `SourceColor.swift` 曲线/矩阵/Log camera/knee，金值 1e-5；`keepsLog` 的 Log `.cube` look 保留 Log 像素，baked cube 缓存上限 40）；**自动检测仍不支持**（ffprobe 8.1 对 Apple Log 只报 bt709/bt2020 无 side data，需显式设置）；**HDR 工程输出未实现**（8-bit BGRA 合成器；最小路径见 `p2/wave4-render/REPORT.md` §4）；复杂文字 shaping 已对 CoreText 验证 Devanagari/Gujarati/Gurmukhi/Tamil/Khmer/Myanmar（修 4 处；swash 对 Gurmukhi 预合、Kannada 两处顺序有差异；其他文字/Linux/Windows 未实跑） |
| 倒放缓冲覆盖范围 | 已补（Wave 4 R） | 无 alpha 的 HEVC 按解码输出像素格式判定后走缓冲（`yuva*` 仍走逐帧 pipe）；预览播放同 revision 复用带缓冲 provider（每层 128 MiB 内存、不写外盘，超预算回退逐帧）；spill 只写外部 `<mount>/tmp`（跨平台，可写性探测顺延）；基准 4 夹具：H.264 720p 8.5×、1080p 7.4×、360p 13.1×、HEVC 720p 17.3×（像素全一致）。限：alpha 层无缓冲；editor 的 `render_preview_at` 仍 disabled（`MediaProvider` 非 Send）；Linux/Windows spill 仅纯逻辑单测；1080p 每层预算≈15 帧 |
| 长工程多轨音频导出内存 | 已修复（Wave 4 X） | 流式分块混音 + 10 s 窗口解码（PCM 源，窗口对齐源采样网格）+ 32 MiB 内存上限后落临时文件；1 h×2 轨实测峰值 73.0 MiB（delta 62.7）、1 h 1 轨 65.3/55.0、1 h 2 视频+2 音频合成导出峰值 74.0 MiB（delta 63.8）、ebur128 −14.0 LUFS / −13.3 dBFS；`render_audio` 保留为流式收集进 Vec，测试内保留旧整段实现逐位对比（44.1k 非对齐/8k/speed 16/AAC/voice-isolation/响度全部一致）；**残余**：压缩源与 voice-isolation 仍整段解码；app 导出面板路径未换（issue 21）；1 h 实测用 8 kHz 源（44.1k 由单测覆盖） |
| MCP 导出/下载限制 | 部分（Wave 4 C+D+X） | HEVC ✅（`hevc_videotoolbox`，mp4/mov/mkv，`hvc1`；无编码器明确报错，从不使用 GPL x265）；`quality` ✅（high/web 映射码控：VT `-q:v` 65/45、65/50，libopenh264 码率按原版 bpp，AAC 256k/160k，`-g` 2 s；`not_applied` 不再列 quality）；`format:"audio"` ✅ 后台作业（`wait:false`/`timeout_seconds`/`export_status`/取消，与视频同 job）；范围不带 `range_only` 为整条时间线；下载：DNS 固定校验地址、`Sources.txt` 句柄检查（Unix O_NOFOLLOW）、重定向逐跳校验、`mcp.allowDownload` 只能设置文件改；**仍存**：Windows `Sources.txt` 无 `O_NOFOLLOW` 实机验证、真实外网 https 未实测、HDR 工程输出未实现 |
| 真实模型覆盖 | 已补（Wave 4 A + U 接入 App 搜索面板） | whisper.cpp 4 个模型（base.en、small、large-v3-turbo-q5_0、large-v3-turbo）+ 第二种 flavor `ctranslate2`（whisper-ctranslate2 0.5.9 + CT2 small，实跑；`--model_directory` 修正）；英文/中文/中英混说/10 dB 噪声片段 ×3 次运行（WER/CER、RTF、RSS，`p2/wave4-analysis/model-bench.txt`）；抽音频 60 s 窗口流式 WAV（60 min 峰值 RSS 32.7 MiB vs 旧 355.1 MiB；AAC 窗口边界裁掉 pre-roll、与整段解码同长，`p2/wave4-analysis/REPORT.md` §2），`analysis.whisperTimeoutSecs` 成为整次调用墙钟预算；CLIP 标签 38→87、分组 softmax（内容 / 颜色光线分开）+ 30 图评估（micro F1 0.68、top-1 0.80；阈值 content 0.20 / attribute 0.40）；`analysis.taggerUrl` 用真实回环 CLIP 服务实跑（7 素材、与 CLI 阈值一致、关服降级连接拒绝）。**App 搜索面板**（Wave 4 U）：后台线程按库签名或 `AnalysisConfig` 摘要重建，whisper CLI + `taggerCmd`/`taggerUrl`，先缓存后分析、降级与进度可见（真机 `mountain`→视频标签、`quick brown`→转写命中）；在途子进程不可立即取消（issue 15）。**未做**：medium 未测、openai-whisper 未实跑、CLIP 物体类/人脸/美学未评、真实外网/WAL 端到端未测 |
| 跨平台 | Linux 容器已验证（Wave 4 P；Windows 仍未实机） | colima 容器：build/fmt/clippy/clippy-evidence + **8 门禁全 0（1034 passed，`faf8d16` run4）**；`smoke.sh` Linux 走 X11 抓新窗口 id 非空白；`package-linux.sh` 产出 tar.gz（74.6 MB，LGPL ffmpeg CLI 捆绑、GPL 前缀 fail-closed 拒绝、ldd 无缺失、AppRun 无头导出、Xvfb 窗口非空白）；**AppImage 未产出**（无 appimagetool）；Wayland：headless cage 截图非空白，weston 缺 `wl_seat`；Xvfb 下 `e2e-p2` 89 步 rc 0（w3 在无声卡容器第 37 步失败，诊断跑 206 步通过）；Windows 仅静态修复 + windows-gnu 类型检查（`GetProcessTimes`、`locate_ffmpeg` `.exe`/PATH 绝对项、`home_dir`/`LOCALAPPDATA`、`taskkill` System32、打包拷贝 ffmpeg），**未在 Windows 实机验证** |
| 小项（issue 8） | 已完成（Wave 4 U） | 四项均已修并测试 |

## 11. 已知不可移植 / 降级（明确标注）
| 原版能力 | 状态 | 回退 |
| --- | --- | --- |
| Vision 场景标签/人脸/美学 | ⚠ | 本地 CLIP ONNX 标签器：87 标签分组 softmax + 30 图评估（micro F1 0.68）+ 回环 HTTP 服务（Wave 4 A）；无模型仅关键词/元数据/转写搜索并标注；人脸/美学未移植 |
| Apple Speech 转写 | ⚠ | whisper.cpp 兼容 CLI（4 模型实测）+ ctranslate2 flavor（whisper-ctranslate2 0.5.9 实跑）；抽音频流式 + 墙钟预算；缺失时禁用并标注；openai-whisper 未实跑 |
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
| platform-parity | `908cf3d` | `docs/evidence/p2/platform/`、`docs/PLATFORM.md` | GATES GREEN | Linux 缺系统开发库（apt 清单已列）；Windows 仅配置检查；DMG 当时 ad-hoc 未公证（2026-12-22 `team/notarize16` 已完成 Developer ID 签名、公证与 staple，见 `docs/evidence/p2/notarize16/`） |
| ui-parity | `e3a1013` | `docs/evidence/p2/ui/`（REPORT、e2e.log 89 步、8 张 PNG、gates） | GATES GREEN | 文本/变换控件只读；单工程 tab；Audio Scrubbing 未接 UI；E2E 合成 1080p 正确性为主 |
| integration-parity | `def7308` | `docs/evidence/p2/integration/`（ffprobe/ebur128 −14.0 LUFS/compare 2.03/255）、刷新 p2/mcp（210 checks）与 p2/magic | GATES GREEN | mask/greenScreen/grain/hueSat/levels/dropShadow 仅模型；HEVC alpha 回退；mkv/webm/mov 仅单测；reframe 单次缩放 |
| e2e-parity | `ac7434c` | `docs/evidence/p2/e2e/`、`docs/E2E.md` | GATES GREEN | 可听设备同步/真上屏 present/真实 editor 窗口截屏未测；每负载单次 10 s |

## 12. Wave 3 — 完整复刻收尾（可行性预扫，2026-12-18 17:25 CST；17:40 补充 Owner 铁律）

**Owner 铁律（立即生效）**：行为开关禁止用环境变量；一律文件式设置（`editroom-settings` + Settings 面板 + 热加载 + 界面可见）。Wave 3 增设基座路 `settings-base`（新 crate + 迁移 `EDITROOM_MAGIC_REMOTE`/`EDITROOM_MAGIC_ALLOW_INSECURE_HTTP`），A/C/D 三路随后接入。

预扫事实：main @ `cdfd6a2` 干净；本机 10 核 / 16 GB，内盘余 30 GiB、外盘余 681 GiB；`colima 0.10.1`/`limactl`/`podman 5.8.1` 已装（colima 未运行；`~/.lima/siptest` 属其它任务，不动）；无 whisper CLI；会话**已解锁**（`CGSSessionScreenIsLocked` 键消失）；FFmpeg 8.1（Homebrew，GPL 构建，仅本机测试用）。

| 路 | 范围 | 阻挡物 / 风险 | 处置与回退 | 需 Owner 决定 |
| --- | --- | --- | --- | --- |
| A 编辑器与界面 | editor setter（text style/transform/opacity/blend）、检查器可编辑、Audio Scrubbing、cut-to-beat、多标签、`.cube` 文件加载、滑杆/色轮控件、Magic provider 可操作 | UI 改动需真窗口截图（已解锁，可 screencapture）；多标签涉及工作区状态机（先做「每标签一个 Editor」最小实现） | 做不了的控件如实标只读并写原因 | 无 |
| B 渲染 | mask/greenScreen/grain/hueSat/levels/dropShadow 渲染、reframe 改 cover 画布合成后裁剪、文字 shaping、Reverser 内存缓冲、HEVC alpha、HDR/Log | shaping 需新增 shaping 依赖（rustybuzz/swash，固定版本+许可评估）；HEVC alpha 取决于本机 FFmpeg 无 alpha 解码 → 只能验证回退；HDR/Log 需色彩变换（自实现 PQ/HLG→Rec.709 传递函数，无新依赖）或明确不支持 | 像素测试 + 导出证据；做不了的写原因 | 无（新增依赖按 §8 由 Leader 决定并留痕） |
| C MCP 与导出 | 原版剩余 13 工具 + 7 个 ◐ 受限项、export plan 测试夹具并行冲突、长工程导出内存数字、E2E 扩覆盖、门禁证据归并 | `download_media`/`analyze_media` 涉及外网与媒体下载 → 默认关闭、显式开关；`get_transcript/search_media` 依赖 D 的真实模型才能出真实结果（先用契约/假 CLI 验证）；E2E 扩覆盖属 app（归 A） | 工具逐项标注「已实现/受限/未移植原因」 | `download_media` 默认关：开关为设置项 `mcp.allowDownload`（Owner 铁律：行为开关禁用环境变量，一律文件式设置 + Settings 面板 + 热加载）；是否允许外网下载由 Owner 事后确认 |
| D 分析真实模型 | 在外盘装 whisper.cpp + ggml 模型、本地 CLIP/场景模型，跑真实转写与内容搜索 | 需联网下载源码与权重（外盘 `/Volumes/DataExt/tmp/models`，不入库）；模型许可需逐一核对；16 GB 内存下用 base/small 级模型；Metal 构建需 cmake + Xcode Metal 工具链（已具备） | 记录耗时/抽检准确率/降级体验；拿不到模型的项如实写「未运行」 | 无（权重不入库；若需大模型再议） |
| E 平台与真上屏 | colima 一次性 Linux（外盘）跑 build/test/Xvfb smoke；Windows 交叉检查与打包脚本；真实 editor 窗口上屏截屏、present 帧率、可听设备音画同步 | colima 首启需虚拟化权限与外盘 `COLIMA_HOME`；Lima `siptest` 不动；Windows 无真机；可听设备同步会短暂出声 | 镜像/数据全落外盘、用完清理；Windows 标「未在实机验证」 | Windows 真机验证需 Owner 提供机器（本路只做交叉检查） |

并行与资源：A/B/C 各 `-j 2`；**全 workspace 构建/门禁**（会编 GPUI）用 `/Volumes/DataExt/tmp/wave3-heavy.lock`（mkdir 互斥）串行错开；colima VM 限 4 vCPU / 6 GB；门禁运行期间该路不改树、不起旁路编译。


### Wave 3 收尾结果（2026-12-18，全部合并入 main）

| 路 | 合并提交 | 完成内容 | 证据目录 | 独立评审 |
| --- | --- | --- | --- | --- |
| settings-base + 迁移 | `f00d2a0` `65b49f4` `d8b6a48` `88270ea` | `editroom-settings` 25 键（原子写/热加载/校验）；magic/analysis/MCP 行为开关全部文件式（无 env 开关）；`get_settings`/`set_setting` | `docs/SETTINGS.md`、`crates/editroom-settings` | 配额中断期间单会话复核并合并 |
| D 真实模型分析 | `6de223e` | whisper.cpp base.en/small 真实转写（WER 0.0444/0.0222、zh CER 0.0000）；CLIP ONNX 真实打标/搜索；6 降级场景；CJK 标点/搜索修复 | `docs/evidence/p2/wave3-analysis/` | ACCEPT（P1×2 修复后） |
| B 渲染缺口 | `3abc2fa` | ClipEffects 渲染；文字 shaping（swash/bidi）；cover 画布 reframe；Reverser 有界缓冲+外盘 spill；HEVC alpha 实测；HLG/PQ→Rec.709 | `docs/evidence/p2/wave3-render/` | ACCEPT（P1×4 修复后） |
| C MCP 与导出 | `53f7037` | 13 新工具 + 7 受限项（77 定义，45/45 原版工具）；`download_media` settings 闸门+重定向 SSRF 防护；合成导出选项；长工程内存；smoke 336 checks | `docs/evidence/p2/mcp/`、`p2/wave3-mcp-export/` | ACCEPT（P1×2 修复后） |
| A 界面与编辑器 | `d009251` | Settings 面板 25 键+热加载；检查器文本/几何可编辑；`.cube` LUT UI；Audio Scrubbing；多标签；Magic provider 行；E2E 206 步+8 截图 | `docs/evidence/p2/wave3-ui/` | ACCEPT（P1×2 修复后） |
| E 平台与真上屏 | `72150a4` | colima Linux build/test/clippy/clippy-evidence/Xvfb 截图；Linux `kill --` 修复；Windows 交叉检查；锁屏探测如实记录 | `docs/evidence/p2/wave3-platform/` | ACCEPT（P1×1+3 P2 修复后） |
| 最终门禁 | 见 `docs/evidence/p2/wave3-final-gates/` | 干净 main `scripts/gates.sh` 10 项全 0；GATES GREEN | `docs/evidence/p2/wave3-final-gates/summary.txt` | Leader 复跑 |

未完成/阻塞项（不写成已做）：真窗口上屏截屏/present 帧率/可听设备音画同步（锁屏阻塞）；Windows 实机验证；Linux `smoke.sh`（GPUI 未实现 `render_to_image`）；`package-linux.sh`/AppImage；长工程 1h 多轨音频导出实跑；见 §10 与 `docs/REVIEW-P3.md`。

## 13. 国际化（i18n，Wave 5；`docs/I18N.md`）

- [x] `app.language` 设置键（`system`/`en`/`zh-Hans`/`zh-Hant`/`ja`，默认 `system`；Settings 面板步进、文件热加载、非法值拒绝；非环境变量开关）；`sys-locale = "=0.3.2"`（已在 Cargo.lock，MIT OR Apache-2.0；`editroom-app` 保持 `#![forbid(unsafe_code)]`）
- [x] 纯函数系统语言解析（`zh-Hans*`/`zh-CN`/`zh-SG`/裸 `zh`→ZhHans；`zh-Hant*`/`zh-TW`/`zh-HK`/`zh-MO`→ZhHant；`ja*`→Ja；`en*`→En；其余→En）
- [x] 翻译表：`enum Key` 399 条（`define_keys!` 宏生成 `ALL`/`COUNT` + 穷尽覆盖测试）+ 四语穷尽 `match`；占位符 `{}`/精度说明符四语一致；英文单复数 5 对成对 key
- [x] app 渲染路径全量文案：标题栏/库/预览/时间线/检查器 8 section/导出面板/对话框/未保存确认/状态 toast/四个侧面板/MCP/Search、26 条 settings key doc、5 菜单名 + 59 条命令标题 + 动态 Add/Remove Captions（app 层映射，不改 editor/settings 公开契约）；`Untitled` 显示标题本地化
- [x] 字体与排版：按语言 CJK `FontFallbacks`；`label_tracked` 非 ASCII 跳过；日文检查器/导出标签列加宽；Settings 说明换行；Magic 面板可滚动
- [x] E2E：`scripts/e2e-i18n.sh`（四语 `setting-set app.language` 断言 + 36 张离屏截图 + 热加载）；旧 `e2e-wave3/4/p2` 固定 `app.language=en`；`scripts/onscreen-capture.sh` 支持 `ONSCREEN_LANG`，四语真窗口 core 6 镜头 24 张 PNG（`docs/evidence/p2/i18n/onscreen/`）
- [ ] 未做：后端 crate 状态/错误文本与 Magic 计划预览行仍英文（`docs/I18N.md`「未翻译」）；译文未经母语者人工校对（issue 28）；Linux/Windows CJK fallback、`system` 运行中跟随系统语言切换、其余面板真窗口四语截图（issue 29）

## 14. 界面控件接线与标记面板（Wave 6，2026-12-20）

- [x] 媒体面板头部 Text / Solid 按钮 → `addText` / `addSolid`（原版 `LibraryView.swift:95-96`）
- [x] 轨道头：`+ 视频` / `+ 音频` 加轨；M / S / 眼 / 锁 → `Editor::set_track_switch`（一步 undo）；音频增益药丸水平拖动 → `Editor::set_track_gain`（原版 `GainPill` 0.15 dB/pt、3 pt 起步、−60…+12 dB）
- [x] lanes：`+ 轨道` 条点击（4 pt 容差）加轨；fade 手柄拖动（`snap_frame`+clamp、预览、一步 undo、保留 curve）；gain 线拖动（`gain_norm`/`gain_db`、−60 dB、预览、一步 undo）并补画 gain 线
- [x] 分隔条：1 pt 布局线 + 9 pt 透明命中带拖动改面板尺寸（带内/带外 move/up 均覆盖）
- [x] 真实鼠标派发修复（既有缺陷）：`lanes_up_core` 只在 lanes 归属拖动时接管 mouse-up，root 的 TrackGain / Slider / Wheel / Reframe / 分隔条拖动不再被吞（inspector 滑块/色轮/导出裁剪框真实鼠标拖动恢复落值）
- [x] 标记（marker）：标尺单击 → seek + 标记面板（名称输入 `TextFocus::MarkerName`、6 色点（原版色值）、删除、全部标记列表切换、Esc/Enter/点别处/其它对话框或面板/切 tab/undo 移除时关闭）；拖动超 3 px 改时间（6 px 吸附 + `snap_frame`、⌘ 关吸附、一步 undo、跨 lanes/分隔条带/根只结束一次）；`ShellRequest::EditMarker` 打开面板；editor `rename_marker`/`set_marker_tint`/`move_marker`/`end_live_edit`（原版 `live`/`commitLive` 延迟提交：改回起点不入栈不 dirty；`finish_save` 先结算 live；`can_undo/can_redo` 计入待提交 live）；`--script drag-marker`
- [x] i18n：Key 490→496（wire +4、marker −1+3），四语同步；`docs/I18N.md` 同步
- [x] 独立评审：`team/ui-wire6` ACCEPT WITH CHANGES（P0 真实鼠标派发吞拖拽 + 后续 occlude 新 P0）→ 修复 `77b1867`、`db34e19` → ACCEPT，合并 `b0f6638`；`team/ui-marker6` ACCEPT WITH CHANGES（P1 空 undo 步/误 dirty、P1-A 保存/live 不一致）→ 修复 `e5e7dc7`、`6a8bf14`、`c7b67cf` 并吸收 main（`f0e04e8`、`8903559`）→ ACCEPT，合并 `273f75c`；干净 main 门禁 10/10 exit 0（1164 passed / 0 failed / 4 ignored）
- [x] 上述 Wave 6 遗留项已在 Wave 7 完成（见 §15）；剩余项见 §15「未做」与 issues 39/40。原清单：：交互小项（gain 线 hover 高亮/双击归零/数值气泡/GainPill 单击输入、marker 0.8 s 空闲自动提交）；字幕 UI 与转写接入（「添加字幕」只改模型、界面不显示）；媒体库与轨道头右键菜单/资产删除重载/媒体文件夹/列表布局/轨道重命名；预览缩放档位菜单、tab 关闭/新建按钮、导出面板 WAV/FCPXML；本轮新接线的真窗口鼠标复验（ToDesk 远控会话吞合成鼠标事件）

## 15. Wave 7 — issues 34–37 与 issue 38 真输入验证（2026-12-21）

- [x] **issue 34**（`team/ui-polish7`，合并 `946aeb7`）：gain 线 hover 高亮、双击归 0 dB；fade/gain 拖动数值气泡；GainPill 单击输入 dB（`TextFocus::TrackGain`）；marker 改名 0.8 s 空闲自动提交；`switch_tab`/关 tab 清理（`clear_transient_ui`、`discard_live_edit`、每标签 `media_folder` 保留）
- [x] **issue 35**（`team/captions-engine7` 合并 `c0257fa` + `team/captions-ui7` 合并 `e62f2bc`）：whisper 转写接入（复用缓存/后台/single-flight/has_audio/离线重扫/notes）、编辑器字幕样式/隐藏/重置/文本 live API、渲染（reframe 裁剪后按输出帧绘制、原版锚点/帧内夹紧/0.86W 换行、TextCache 48 MiB 预算、预览缓存键、app+MCP 视频导出字幕）、时间线 C1 轨/头（`header_cells` 与 YLayout 逐段对齐）、块选择/框选/双击聚焦、检查器 Caption/Style/Shadow/Transform（live 合并、文字与样式各自一步 undo）、状态文案四语（+41 keys；合并后 Key 597）、`scripts/e2e-captions-ui.sh` 离屏证据 `docs/evidence/p2/captions-ui7/`
- [x] **issue 36**（`team/library-track7`，合并 `19cbc09`）：库项/文件夹/面板/轨道头共用 `context_menu`；资产右键菜单（Locate…/Add to Timeline/Match Sequence/Show in Finder/Reload from Disk/Delete 确认）；引擎 typed `folders`/`hiddenMedia`/`MediaTree`、`remove_assets`/`remove_folder`/`reload_assets`；文件夹树/面包屑/过滤/删除；`app.mediaLayout`（thumbnails/list）；轨道头显示名/双击内联重命名/右键菜单（Rename/Clear、Duck Under、Add/Delete Track）；`reveal.rs`
- [x] **issue 37**（`team/ui-polish7` 合并 `946aeb7` + `team/export-formats7` 合并 `586156e`）：预览缩放档位菜单（Fit/25/50/100/200%，per-tab，可滚动画布）；TabStrip 关闭/新建/右键菜单（Close Others、未保存流程、单标签 +/✕、标题窗口居中 190 pt 截断）；导出面板 WAV（48 kHz 24-bit 流式，range/loudness/true-peak）与 FCPXML（移植 `FCPXMLExporter`，`export.fcpxmlEnabled` 设置键，设置共 28 键）；e2e-p2 118 步
- [x] **issue 38**（`docs/evidence/p2/wave6-ui/`）：Linux Xvfb + xdotool/XTEST 真实 X11 输入（正常模式窗口）17/17 断言通过——轨道头 M/S/眼/锁、增益药丸、Exposure 滑块、Shadows 色轮、fade/gain 拖动、标记面板+拖动、两条分隔条（松手不粘滞）、+视频/+音频、导出裁剪框拖动（松手不粘滞）；macOS 合成鼠标被 ToDesk 远控会话拦截（issue 32 同因）
- [x] 独立评审：五路均 ACCEPT WITH CHANGES → 修复 → 复核 ACCEPT（含 `export_overlay` occlude 回归 P0、`composite_region` 重复偏移 P0、字幕裁剪/锚点 P1×2、轨道头对齐 P1、双击聚焦 P1、TabStrip 越界/标题居中 P1）；干净 main 门禁逐轮 10/10（最终 `ec2dc44` 前 `e62f2bc`：1282 passed / 0 failed / 4 ignored）
- [ ] 未做/后续（issues 39–40）：文件夹磁盘操作（Locate…/Reload Folder from Disk/导入文件夹/bookmark/syncFolders）；字幕文本框单行/无光标选区、Font 文本框/颜色 hex 替代原版选择器、字幕块右键菜单、滑杆草稿而非 live 预览；`editroom-magic` CLI/headless `--export`/MCP `get_frame` 已接字幕（`team/caption-export9`，见 issue 40）；tooltip/hover 样式与 “N more tabs” 溢出菜单；FCPXML 未在 FCP/Final Cut/Resolve 实机打开、Windows 实机；macOS 原生窗口层真鼠标人工复验（issue 32/38）

## 16. Wave 8 — issues 15/16、17/21、14/18/19/20/23/25/30/31、39（2026-12-21）

- [x] **issue 15**（`team/audio-cancel-skim8`，合并 `8acb61b`）：`CancelToken` 贯穿 whisper/tagger provider、store 与等待循环（杀进程组/taskkill、回收）；HTTP tagger 50 ms 轮询 token、共享 deadline、取消优先；app 丢弃 `SearchJob`/`CaptionJob` 并在构建 provider 前查 token
- [x] **issue 16**（同上）：skim 经 `ScrubAudio` 限频出声（`app.audioScrubbing`）；新增 `app.playFromSkimmer` 设置键（默认 true、热加载、面板；设置 29 键）
- [x] **issue 17**（`team/media-export-path8`，合并 `bc23f9d`）：open-GOP HEVC seek 回退到前一个关键帧（初始落点 + 最多 4 次回退）；open-GOP 夹具测试（缓存命中校验、非 open-GOP 重建）
- [x] **issue 21**（同上）：app 合成导出走 `render_audio_wav` 流式 + 输出目录 scratch；`editroom-media` 公开 `AudioStream`/`AudioChunk`/`ClipAudioReader`；压缩源顺序流式解码、voice-isolation 三趟流式（逐位一致）；惰性 reader/读完释放、顺序窗口计入 48 MiB LRU
- [x] **issue 14**（`team/small-fixes8`，合并 `a32d86c`）：`probe_addresses_with`/`run_provider_check_with` 可注入，测试不再用 loopback 端口
- [x] **issue 18**（同上）：cube 缓存 thread-local；HEVC 输出缓存 key 含 ffmpeg 路径且只缓存 Ok；显式 `-loglevel info`
- [x] **issue 19**（同上）：换色夹具显式 `out_color_matrix`/`out_range`；**issue 20**（同上）：假 CLI 脚本原子 rename
- [x] **issue 23**（同上）：`check-spike-tables.py` 覆盖内置扬声器表；**issue 25**（同上）：range 导出只合成请求区间（红/绿内容测试，e2e-p2 干净树 exit 0）
- [x] **issue 30**（同上）：Save As 相对路径按工程目录/`$HOME` 解析（CLI `--save` 保持 cwd）；**issue 31**（同上）：⌘D/Ctrl+D Discard
- [x] **issue 39**（`team/folders-disk8`，合并 `6e9ab8d`）：`Locate…`、`Reload Folder from Disk`、拖入/选择导入（隐藏文件/包过滤）、bookmark 解析（macOS NSURL，`/private/...` 归一）、打开/激活 `syncFolders`；backend `io`/`media_io` 双槽按序轮询 + 守卫；MCP `import_media` 可读根检查；i18n +13 keys（合并后 Key 611）
- [x] 独立评审：四路均 ACCEPT WITH CHANGES（小项合集无 P0/P1）→ 修复 → 复核 ACCEPT，合并 main 后两路复审 ACCEPT；干净 main 门禁 10/10（`8acb61b` 1296 → `6e9ab8d` 1348 → `bc23f9d` 1357 passed / 0 failed / 6 ignored）
- [ ] 残余（issue 41）：`Editor::open` cwd 相对路径；MCP 不可读子文件夹只记 warning；文件夹激活同步/Locate/Reload 真窗口实拍；Windows/Linux bookmark 路径回退实机；30 min/1 h 压缩源音频导出；open-GOP VideoToolbox；顺序流重开性能；SIGKILL 残留溢出文件

## 17. Wave 9 — issue 40 残余、issues 22/41、应用图标（2026-12-21）

- [x] **issue 40 字幕 UI**（`team/captions-ui9`，合并 `b7ee11a`）：多行 `TextInput`（光标/选区/剪贴板/1–4 行）、FontPicker 弹层、12 色色板+hex、字幕块右键菜单（Edit/Delete Caption(s)/Remove Captions from Clip/Show·Hide/Delete Track）、标签省略号截断、`CAPTION` 折叠、滑杆 live 预览+松手一步 undo；`remove_captions_from_clip`；修复共享 `context_menu::overlay` 不可见与弹层 mouse-down 穿透
- [x] **issue 40 导出/取帧**（`team/caption-export9`，合并 `61c4afc`）：`editroom-analysis::captions` 共享管线；`editroom-magic` 合成导出、app headless `--export`（有可见字幕块切合成导出并保留 in/out 范围，否则简单路径）、MCP `get_frame` 接字幕
- [x] **issue 40 界面外壳**（`team/ui-shell9`，合并 `a85c90e`）：tooltip 机制（轨道头 M/S/眼/锁、C1 眼、预览缩放）+ hover_bg；TabStrip “N more tabs” 溢出菜单；文件夹 `is_dir` `DirCache`；reveal 测试与 Linux 裸相对路径修复；离屏视觉 7 图
- [x] **issue 22**（`team/misc9`，合并 `3fedf99`）：Spike B live lead = 实测帧间隔中位数/2（`--lead-ms` 覆盖），逐帧来源、JSON `live_lead_source`/`refresh_ms`/`refresh_hz`、`RESULT_ROW` 第 16 列
- [x] **issue 41**（同上，部分）：`Editor::open` 拒绝相对路径 + `resolve_open_path`（D-019），CLI/脚本 `--open` 保持 cwd 语义；MCP `import_media` `warnings` 回报不可读子目录；剩余见 issues 41/43
- [x] **应用图标**（`team/app-icon9`，合并 `29d1b9e`）：原版 AppIcon 资产（MIT）入库；`editroom-platform` 设 macOS Dock 图标；`WindowOptions.icon`（X11）；打包 `.icns`/`CFBundleIconFile`、Linux 真实 png、Windows `AppIcon.ico`（exe 内嵌仅原生 Windows 构建，未实机）；PLATFORM §3.3/§3.4
- [x] 独立评审：五路均 ACCEPT / ACCEPT WITH CHANGES → 修复 → 复核 ACCEPT（caption-export9 2 P2；ui-shell9 P2；misc9 P2；captions-ui9 P1 点击穿透 + P2；app-icon P2 打磨）；逐路合并 main 门禁 10/10（`61c4afc` 1366 → `a85c90e` 1380 → `3fedf99` 1397 → `29d1b9e` 1402 → `b7ee11a` 1423 passed / 0 failed / 6 ignored）；i18n 合并后 Key 623
- [ ] 残余（issues 42–43）：`editroom-media` pool 并行测试 `BIG_ALLOCATIONS` flake；字幕文本框鼠标定位/拖选；弹层下层 hover；E2E `cmd-z` 偶发未复现；真窗口鼠标验证（弹层/菜单/输入/剪贴板/tooltip/溢出菜单）归 issue 32/38；overflow 固定宽度预算；headless/get_frame 同步转写无调用级超时；30 min/1 h 压缩源；spike B 60 s 重测；Linux/Windows 图标与 reveal 实机

## 18. Wave 10 — issue 42、issue 43 残余、issue 5 剩余 spike（2026-12-21）

- [x] **issue 42**（`team/media-flake10`，合并 `35698f5`）：分配计数测试迁入独立集成测试二进制 `tests/pool_allocations.rs` 并互斥串行；50 轮 ×2 与 workspace ×3 稳定
- [x] **issue 43 界面**（`team/caption-polish10`，合并 `f304013`）：字幕文本框鼠标点击定位/拖选/Shift 点击；TabStrip 溢出按实测宽度求解（首帧/失败回退常量）；E2E `cmd-z` 根因修复（`apply_folder_plan` 仅确有变化时 `commit_live()`，空 Sync 不拆 live 编辑；直接导入素材改名激活重链接回归测试）
- [x] **issue 43/41 媒体**（`team/media-long10`，合并 `3e22fff`）：30 min / 1 h 压缩源导出证据（活字节 36.3 MiB 恒定、RSS 63.5/73.1 MiB、30 min 全量逐位一致）；VideoToolbox open-GOP 验证；顺序流淘汰保留 mixer 2 帧 overlap 尾部（分配降 8.6–9.5×）
- [x] **issue 5 ③ 硬解 spike**（`team/spike5`，合并 `77a9538`）：Spike A 加 `--hwaccel videotoolbox`、seek、multi（1/2/4 路）；修正后全部 `hw_engaged=yes`/`sw_frames=0`/`background_decoders=0`；吞吐/CPU/RSS/seek/并发数字 + 70 s 不循环片源 60 s 播放 0 丢帧
- [x] **issue 5 ④ 时间线画布 spike**（同上）：`spikes/c-timeline` 500 片段 3+3 轨，live 上屏 frame p95 1.07/1.33 ms、60.0 fps（≤20 ms 达标）
- [ ] **issue 5 ②** 音频延迟物理校准（issue 3 / §9 U2）仍待办（需物理设备/人工）
- [x] 独立评审：四路均 ACCEPT / ACCEPT WITH CHANGES → 修复 → 复核 ACCEPT（spike5 评审发现并修正 seek/multi 后台解码线程污染 P1 与重测）；逐路合并 main 门禁 10/10（`35698f5` 1423 → `f304013` 1435 → `3e22fff` 1426 → `77a9538` 1452 passed / 0 failed / 10 ignored）
- [ ] 残余（issue 44）：文本框无拖动自动滚动/双击选词；TabStrip 一帧滞后与每帧 shaping；1 h 整段一致性；硬解仅 macOS/单次非空载；Spike C 为合成画布；真窗口鼠标（ToDesk 限制，issue 32/38）；Linux/Windows 实机项；同步转写无调用级总超时（评估保留）。**已由 `team/core13` 处置**（待合并；证据 `docs/evidence/p2/core13/REPORT.md`）：顺序流 overlap 常量共享 + mixer 级 speed≠1/淘汰逐位一致测试、`no-evict` 标签更正、PSNR identical 如实报告、预览 source-colour 探测缓存、MCP `get_frame` partial 转写 note、app 4 s 片源范围合成导出测试、`pool_allocations.rs` 锁提示

## 19. Wave 11 — 解锁会话测量与 macOS 真窗口鼠标复验（2026-12-21）

- [x] **issue 22 复测**（`team/unlocked11`，合并 `4b6187d`）：Spike B `live` 60 s 上屏——60 Hz 干净轮 lead 8.33 / mean +8.27 / drift 0.01，30 Hz 干净轮 lead 16.66 / mean +16.50 / drift 0.03（内置扬声器，未改系统设置）；漏刷新轮与看门狗轮如实留痕；README/ARCHITECTURE 表格由 `check-spike-tables.py` 逐格核对
- [x] **issue 5 软解 60 s 上屏对照**（同上）：三个 70 s 片源 `realtime` 30 fps、丢帧 0–1/1862，注明实际刷新回调 ~30 Hz 且非前台
- [x] **issue 33 部分**（同上）：Settings / MCP / 未保存面板四语真窗口 12 张；剩余：物理切系统语言、Windows CJK、后端英文
- [x] **issue 32/38/41/44 macOS 真窗口鼠标**（`team/macos-mouse11`，合并 `99b29b1`）：`.cghidEventTap` 送达；pills/拖动/未保存面板/字幕右键菜单与弹层不穿透/FontPicker/色板/文本框鼠标选区/滑杆/tooltip/TabStrip 溢出菜单全部 PASS
- [x] **标题栏双击缩放修复**（同上）：纯双击调用 `Window::titlebar_double_click()`，控件双击不缩放且保留自身点击，单标签标题双击缩放；TestWindow 测试 + 红→绿
- [x] 修复后真窗口复验（2026-12-22 解锁会话）：`orchestrate.sh tJ-titlebar-zoom.sh tA-titlebar.sh` 全通过（`docs/evidence/p2/macos-mouse11/postfix/`），issue 32 该项关闭

## 20. Wave 12 — macOS 真窗口 Wave 6 与链接文件夹复验（2026-12-22）

- [x] **issue 38 残余 macOS 真窗口**（`team/macos-parity12`，合并 `82a9957`）：Wave 6 17/17 PASS（轨道头 M/S/眼/锁、增益药丸、Exposure 滑块、Shadows 色轮、淡入手柄、增益线、标记面板+拖动、两条分隔条不粘滞、+Video/+Audio、导出裁剪框拖动不粘滞），20 张 PNG + sha256；首轮锁屏前 13/17 有效通过如实披露
- [x] **issue 41 残余 macOS 真窗口**（同上）：链接文件夹 11/11 断言 PASS——Reload Folder from Disk（增/删→精确集合 + toast）、缺失 banner/Offline/缺失菜单、Locate 对话框重链 + Online、顶层缺失右键 Locate、激活 sync 增删；20 张 PNG + sha256
- [ ] 残余：切 tab 触发刷新分支；Reload 改名/移动分支真窗口；中文输入法路径输入；真人手点（全为 `.cghidEventTap` 合成输入）

## 21. Wave 13 — issue 44/41 无需特殊环境的低优先小项（2026-12-22）

- [x] **core13**（合并 `f0142cc`）：`MAX_CLIP_READ_OVERLAP_FRAMES` 共享常量 + speed≠1 真实 mixer 2 帧重叠/淘汰逐位测试；`near-budget/over-budget` 测量标签；PSNR identical 逐位断言（不再打印 99.0 dB）；`PreviewProbeCache` 复用 HDR 探测；MCP `get_frame` partial transcripts note；app 4 s 源 1..3 s 范围合成导出测试；pool 锁提示注释；调用级转写总超时评估后不做
- [x] **ui13**（合并 `32574d4`）：字幕文本框双击选词/三击选行、拖选越界自动滚动、未聚焦点击定位光标（>4 行顶部窗口修复）、聚焦多击拖动保留选区；TabStrip 更多按钮宽度缓存 + 下一帧补帧；弹层下层 hover 评估保留（GPUI 几何决定）并加守卫
- [ ] 仍留低优先/环境项：弹层下层 hover 外观；TabStrip 首帧回退常量与固有 1 帧滞后；字幕文本框保守字宽估算；切 tab 刷新分支/Reload 改名移动分支真窗口；中文输入法路径输入；物理音频延迟校准；母语者校对；Windows/Linux 实机；上游 GPUI 退出限制；发版 LGPL FFmpeg 打包

## 22. Wave 14 — issue 26 外部终止拦截（2026-12-22）

- [x] **issue 26**（`team/appquit14`，合并 `53be4fb`）：`editroom-platform` 运行时补 `applicationShouldTerminate:`，Dock Quit/AppleEvent/注销/关机走既有未保存面板（Later→Cancel/Escape NO、Save/Discard YES，`--stats` 一次，安全网与 tab 切换 reconcile）；D-020；真窗口 7/7 PASS（13 张新截图）
- [ ] 仍未字面实测：Dock 图标右键 Quit、注销、关机、最小化/遮挡窗口外部终止（文档已列限制）、未命名 Save As/多标签外部终止真窗口、x86_64/Linux/Windows

## 23. Wave 15 — 三平台自包含发布包与门禁 flake（2026-12-22）

- [x] **macOS 自包含包**（`team/release-macos15`，合并 `659186e`）：LGPL FFmpeg 8.1.4 + OpenH264 2.7.0 固定源码构建、`@rpath` 打包、许可/源码文本、Developer ID hardened runtime 签名；DMG 25.1 MB、`env -i` 隔离导出与两种 H.264 编码、真窗口解码；当时未公证（后由 `team/notarize16` 完成公证/staple，见下）
- [x] **Linux 自包含包**（`team/release-linux15`，合并 `90e6860`）：完整共享库闭包、8 份许可/源码文本、GPL fail-closed 守卫、strip（tar 34.3 MB）、RUNPATH `$ORIGIN`、无网络干净 ubuntu:24.04 11 步验证（含 App→libopenh264 强制重编码）、X11 图标像素核对；AppImage 未产出
- [x] **Windows 打包准备**（`team/release-windows15`，合并 `e07a704`）：脚本 fail-closed（DLL/CLI/许可/OpenH264/GPL 名守卫）、NOTICE/MANIFEST/哈希、根 MIT LICENSE、`docs/WINDOWS-VALIDATION.md` 实机清单；未实机
- [x] **门禁 flake 根治**（`team/captions-wait15`，合并 `81533f4`）：captions offline-recovery 测试改为 10 s 时间界等待并断言 job 结束（注入延迟复现/300 次压测/门禁全绿）
- [x] **macOS 公证与装订**（`team/notarize16`，2026-12-22，Owner 授权；`docs/evidence/p2/notarize16/`）：`scripts/notarize-macos.sh` 显式调用才上传；两次 notarytool 提交均 Accepted（`37c8196e-1818-4422-b167-3540d6806a91`、`3b46418d-82db-47aa-87b1-cf1173f90e66`）；签名 DMG 与 stapled app 均为 `source=Notarized Developer ID`，最终 DMG 25,151,708 B / SHA-256 `4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`；从 DMG 拷出的 app 隔离 `env -i` 导出通过
- [ ] 发布前剩余（issue 47）：macOS 第二台干净 Mac 带 quarantine 断网双击实测、从未装 Homebrew 的实体机/x86_64/旧系统；Linux 实体机/其它发行版/x86_64/AppImage/Wayland 桌面；Windows 全量实机验证；第三方许可全文与法务审核；版本/CHANGELOG/正式发布动作（Owner 确认）

## 24. Wave 16 — macOS 公证、发布文档、Linux AppImage 与随包版权（2026-12-22）

- [x] **macOS 公证**（`team/notarize16`，合并 `c74a961`）：DMG 与 app 两次 Accepted、staple + `spctl` Notarized Developer ID、`scripts/notarize-macos.sh`（显式调用、日志脱敏）、最终 DMG 25,151,708 B sha `4ed63b85…8158`
- [x] **发布文档与第三方 Rust 声明**（`team/release-docs16`，合并 `730873c`）：`CHANGELOG.md`、`docs/RELEASE.md`、README 安装/运行、`scripts/gen-third-party-notices.py` + `docs/THIRD-PARTY-RUST.md`（728 包 0 NOASSERTION）
- [x] **Linux AppImage + 版权全文**（`team/linux-polish16`，合并 `c7dc6e2`）：AppImage 34,775,424 B sha `c7d9ce0c…a1fa0ee`（SHA 锁定的 appimagetool）、tar 34,293,163 B sha `a6f10bd0…97acac`、23 库完整 copyright/INDEX；干净容器 extract-and-run 验证
- [ ] 仍待（issue 47）：macOS 无 Homebrew 实体机/macOS 13/x86_64/quarantine 断网双击；Linux FUSE 直接运行/实体机/x86_64/其它发行版/Wayland；Windows 全量实机（`docs/WINDOWS-VALIDATION.md`）；OpenH264 专利与最终法务审核；正式发布动作（版本确认/tag/对外发布，Owner 确认）
