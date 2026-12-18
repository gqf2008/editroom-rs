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

## 1. 调色（原版 `Model/ColorGrade.swift`、`UI/InspectorView.swift`、SelfTest）
- [x] Exposure / Contrast / White Balance / Saturation / Temperature / Tint 参数模型 + 真实像素渲染（core + render `color.rs`；证据 p2/render、p2/integration）
- [x] Shadows / Midtones / Highlights 色轮（core `WheelPoint` + render `GradeRecipe`；inspector 可拖）
- [x] 内置 looks（8+1，`color.rs` 对照原版；像素测试）
- [x] LUT 加载/套用 `.cube`（`lut.rs` 1D/3D、domain、上限 128³/64MiB、trilinear+strength；单测与 Editor 预览测试）
- [x] 色调整组复制/粘贴（core `copy_grade/paste_grade` + 命令表 + inspector 按钮）
- [x] 监视器实时预览（app 预览 worker 走 `editroom_render`；调色前后像素 diff 2.034，证据 p2/ui）
- [x] 导出 mp4 生效（导出 vs 预览 mean abs diff 2.03–2.12/255；ffprobe/ebur128 证据 p2/integration、p2/ui）
验收：同一帧 raw vs graded 像素差非零且方向符合参数；LUT identity vs 已知变换可复现；导出文件抽帧与预览一致性阈值内；撤销恢复。

## 2. 转场与变速 / 叠加与文字
- [x] Speed ramp（core `ramp.rs`/`source_time_at`、render `source.rs`、导出/预览路径；带 ramp 的 clip trim/split 仍按 P1 拒绝）
- [x] 转场：dissolve / wipe / dipToBlack（方向/softness/curve；`transition.rs`+渲染+inspector+导出）
- [x] 叠加层：ProRes 4444 alpha 实测合成（`alpha.rs` + integration 导出）；HEVC alpha ⚠ 本机 FFmpeg 8.1 解不出 alpha → 回退记录；画中画 transform/blend 18 种
- [x] 标题/文字片段（模型+渲染+中文回退+描边/阴影；inspector 文本样式控件目前只读，见遗留）
- [x] 定格帧（core `freeze_frame` + 命令 + render SourceClock + 导出）
- [~] 倒放：模型/命令/时间镜像/向后 seek 渲染已做；未做 Reverser 内存缓冲与独立性能测量（标注未验证）
- [~] ClipEffects：模型 + IR + MCP set_effects；渲染消费未实现（mask/greenScreen/grain/hueSat/levels/dropShadow 在 API 响应中列 unsupported_effects）

## 3. 音频
- [x] 每轨音量/静音/独奏、电平表（editroom-audio `mixer/meter` + inspector 真实读数）
- [x] 镜像波形 + fade 曲线（linear/easeIn/easeOut/smooth，`fade.rs` 与原版 fadeGain 对齐）
- [~] 节拍检测 + cut-to-beat 纯函数/测试已做（`beat.rs`，合成 120/90 BPM）；UI 按拍剪辑入口未接（命令/菜单未接）
- [x] EQ 预设（RBJ 双二阶 4 段、5 预设与原版一致、~3ms 滑变；inspector 预设与测试）
- [x] 响度归一化（BS.1770/R128；−23 LUFS 参考测 −22.993；−14 目标实测 −14.0 LUFS）
- [x] 导出响度目标 + reframe（vertical/square/custom；ffprobe 480×854/1080×1920 与 ebur128 证据）
- [x] Voice Isolation ⚠ 跨平台降噪/人声增强**替代**（谱减+带通+压缩/扩展；明确标注非 Apple Voice Isolation）
- [~] ducking（A1 下压、可听性判断）已做并有测试；AudioScrubber 引擎已做（`scrub.rs`），UI Audio Scrubbing 未接（明确未实现）

## 4. 编辑能力补全（原版 `EditorModel.swift`、`commands`）
- [x] move_clips（core `ops.rs` + 命令 + UI 拖动/吸附/链接组/undo；测试）
- [x] ripple trim start/end（core + 命令 Q/W + UI 预览）
- [x] sticky trim（core `sticky_trim` + UI 拖动经 preview delta + 单测/E2E）
- [x] detach audio（core + 命令 + UI）
- [x] freeze frame（core + 命令 + UI）
- [x] duplicate（core + 命令 + UI）
- [x] Add Text（core + 命令 + UI；文本样式编辑只读，见 §10）
- [x] 58 条命令表全接通（49 ShortcutAction + 9 菜单项）；tabs 为单工程明确 no-op
- [x] relink + offline 即时刷新 + 媒体库 Relink 入口
- [x] 所有编辑一步撤销语义 + 回归测试

## 5. 媒体与格式 / 性能
- [x] 格式矩阵 7/7（MXF MPEG2/DNxHD、MKV、WebM、AVI、MOV）：probe/缩略图/导出；证据 p2/analysis/format-matrix.log（注：导出目标仅 H.264/AAC mp4/mkv/webm/mov）
- [x] 400 片段压测（snapshot ~46µs、hit_test ~3.6µs、编辑 ~1.5ms、内存 +10.8MiB；p2/analysis/stress.log，受并行负载）
- [x] 内容搜索框架 + 可选本地 tagger（CLI/loopback HTTP 契约、假 CLI 测试）+ 降级关键词/元数据/转写搜索 + UI degraded 标注；未用真实 ONNX/CLIP 模型运行
- [x] 转写框架（whisper.cpp/ctranslate2/openai-whisper CLI 探测、JSON/SRT/VTT 解析、缓存失效、假 CLI 测试）；未装真实模型运行
- [x] 转写搜索 + Captions 模型/CaptionLayout/渲染 API/命令；UI 字幕编辑有限

## 6. Magic AI（原版 `Magic/`）
- [x] MagicPlan/MagicEdit/Choreographer + 中英规则规划器（证据 p2/magic）
- [x] dry-run/preview 无副作用 + 确认应用（`Editor::apply_project` 一步撤销；24 种 MagicEdit 全生效）
- [x] Provider：LocalRules 默认；openai-compat/anthropic-compat（本地端点 http、远端 HTTPS 经 pinned ureq+rustls，BYO env key、默认关、错误脱敏、路径不泄漏）；apple-local 仅 macOS feature-gate 占位（未编译验证）
- [x] 证据 p2/magic：中文完整提示词 dry-run/apply → 1080×1920 10s + 标题/4 dissolve/音乐；合成导出 mp4 ffprobe

## 7. MCP 服务器（原版 `MCP/`）
- [x] 127.0.0.1 HTTP + stdio 桥、Host/Origin/超时/上限/会话校验（`editroom-mcp`）
- [x] 77 工具定义（含原版 schema 修正 + 13 个补全工具；原版 45/45 全部接通；7 个 ◐ 受限项补完，限制项见 p2/mcp/REPORT §10）
- [x] `download_media` 受设置键 `mcp.allowDownload` 门控（文件设置热加载，无 env 开关）；`analyze_media`/`get_transcript`/`search_media` 走 `editroom-analysis` + `analysis.*` 设置并降级
- [x] `export` 走合成导出（`ComposedExportOptions`）并支持原版导出选项（shape/height/range_only/loudness/include_audio/reframe/wait + WAV 音频）
- [x] `scripts/mcp-smoke.sh/.py` **323 checks PASS**（p2/mcp/mcp.log 脱敏）；lib/integration tests 64 个
- [x] 长工程导出内存实验（p2/wave3-mcp-export/REPORT.md）：1 h 视频多轨受控（+1.2 MiB）；音频混音随 PCM 线性增长（1 h 双轨外推 ~7.8 GiB，已知技术债）

## 8. 跨平台与打包
- [~] Linux 172：真机已连、Rust 1.100.0 安装、project 58 测试通过；workspace 构建被缺 FFmpeg/ALSA 系统开发库阻塞（apt 清单在 docs/PLATFORM.md，未 sudo）；Xvfb 开窗未到达
- [~] Linux colima 容器（2026-12-18 续做，`scripts/linux-colima.sh` + `docs/evidence/p2/wave3-platform/`）：合并 main 8e4c5fb 后 build/fmt/clippy/clippy-evidence 通过（LGPL-only FFmpeg 8.1.4，tarball sha256 固定；8 门禁裁决含 `--selftest`）；测试 999/1000（**推算，未重跑整轮**：run14 为 998/1000，随后修好 `render` kerning 测试口径并在 host 与 Linux 容器验证 `editroom-render --lib` 156/156；剩 1 failed 为 virtiofs 大小写不敏感挂载属性，容器 ext4 单测通过 `linux-colima-test-ext4.log`）；Xvfb 窗口打开并渲染（`linux-xvfb-demo.jpg`，`linux-xvfb-capture.sh` 可复跑）；`scripts/smoke.sh` 仍失败于 GPUI 0.3.0 Linux 未实现 `render_to_image`；`package-linux.sh`/AppImage 未跑
- [~] Windows：`cargo metadata --filter-platform`、`editroom-project`/`editroom-audio`/`editroom-settings` 的 windows-gnu check 通过；完整 check 停缺 Windows FFmpeg 前缀；静态发现 `spikes/a-video-to-gpui` 用 `libc::rusage`、`locate_ffmpeg` 无 `.exe` 等（`windows-crosscheck.log`）；**未在 Windows 实机验证**，package-windows.ps1 未运行
- [x] macOS DMG 脚本实跑（6.6MB ad-hoc，包内 headless 导出冒烟通过）；Linux/Windows 脚本与配方（Linux 缺系统库未产出）

## 9. 交互 E2E 自动化与播放指标
- [x] 脚本驱动窗口（`--script` 指令：key/command/click/drag-edge/... 走真实 Workspace 逻辑）：89 步 E2E（trim/move/⌘K split/undo/redo/调色+look/dissolve/text/Magic/marker/save/open/导出/range/sticky/搜索）exit 0，证据 `docs/evidence/p2/e2e/` 与 `docs/E2E.md`
- [x] 播放质量（`scripts/playback-metrics.sh`，player_bench 10s×4 组）：1080p software 240 shown/1 late/p50 0.66ms/p95 2.42ms/1 underrun(cpu 34.4%)；1080p videotoolbox 240/3/5.19/9.15/1(14.4%)；720p software 301/0/0.47/1.18/0；720p videotoolbox 301/2/0.74/1.19/0；`silent:true` 墙钟口径、含启动 lead-in（`docs/evidence/p2/e2e/playback.{log,json}`）
- [~] 解锁后 `screencapture -x` / `capture-window.sh` 成功（`docs/evidence/p2/e2e/editroom-app-screencapture.png`，抓的是 `--demo` 对齐壳窗口）；真实 editor 窗口上屏截屏、可听设备时钟下的音画同步与真上屏 present 帧率未测（已注明）；2026-12-18 21:36 复测会话仍锁屏（`screencapture -x` 全黑 2940×1912，记录 `wave3-platform/onscreen-probe-locked.log`），阻塞项保留

## 10. 最终遗留矩阵（完整复刻后仍存在，均已在各 REPORT/REVIEW-P2 记录）
| 项 | 现状 | 说明/回退 |
| --- | --- | --- |
| 文本样式 / 几何变换 inspector 控件 | 只读 | `editroom-editor` 缺 set_text_style/set_transform 公开 setter；模型/渲染/导出/MCP 已支持 |
| ClipEffects 渲染（mask/greenScreen/grain/hueSat/levels/dropShadow） | 仅模型+IR+MCP | render 不消费；MCP 响应列 `unsupported_effects` |
| HDR / Log 源色彩管理、倒放内存 Reverser、HEVC alpha | 未实现 / 回退 | SDR 处理；倒放向后 seek；HEVC alpha 本机 FFmpeg 解不出→不透明回退 |
| Audio Scrubbing UI / 按拍剪辑 UI / 多标签页 | 未接 UI | 引擎/纯函数/命令表已有；单工程明确 no-op |
| 真实 whisper/CLIP 模型 | 未运行 | 框架+假 CLI/loopback HTTP 契约+降级已验证；模型不入库 |
| 跨平台 | Linux 容器已验证 build/fmt/clippy/clippy-evidence 与 Xvfb 渲染；测试 999/1000（推算，未重跑整轮：run14 998/1000，kerning 测试修复后 host 与 Linux 容器 `editroom-render --lib` 156/156；唯一余项为 virtiofs 大小写不敏感挂载属性，容器 ext4 单测通过）；smoke 受 GPUI `render_to_image` 限制；Windows 仅交叉检查（未实机验证） | 见 `docs/PLATFORM.md` §1.5/§2.4；DMG ad-hoc 未公证 |
| 解锁真上屏/可听设备音画同步 | 部分 | `--demo` 壳窗口 screencapture 已拿；真实 editor 窗口与可听设备同步未测 |

## 11. 已知不可移植 / 降级（明确标注）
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
