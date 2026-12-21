# REFERENCE-MAP — Editroom 功能 / 模块清单与跨平台方案

> 参照物：`/Volumes/DataExt/GitHub/Editroom`（上游 `robbietilton/Editroom`，MIT，v1.3.7 build 38，
> Swift 5.0 语言模式，macOS 14.0 部署目标，Xcode 26）。只读，不得修改。
> 统计口径：`Editroom/` 下 87 个 Swift 源文件 46 763 行；另有 `design/` 2 个、`scripts/` 2 个 Swift 文件
> 共 513 行，合计 91 个文件 47 276 行。行数由 `wc -l` 得出。

## 0. 怎么读这张表

原版是 Swift + Apple 框架，不存在「代码复用」；每一行的结论都是指**行为与逻辑能否带到 Rust 版**：

| 标记 | 含义 |
| --- | --- |
| **保留** | 纯逻辑 / 数据模型，不依赖 Apple 框架；算法与数据结构可直译为 Rust（文件里只有 `Foundation`/`CoreGraphics` 级别的类型） |
| **替换为 X** | 能力依赖 Apple 框架；用 X 实现同样的行为，接口语义照原版 |
| **部分不可移植** | 文件里混有两类代码：可保留的逻辑 + 必须替换的平台调用，分别说明 |
| **暂不可移植** | 依赖 Apple 独占的硬件 / 系统模型，没有等价的跨平台方案；给出回退 |

「Apple 依赖」一列取自文件的 `import` 和实际用到的符号。分期（P1–P4）见 `docs/ARCHITECTURE.md`。

## 1. 原版是什么

一个 7.5 MB 的 Mac 原生视频编辑器：AVFoundation 负责解码和播放，CoreImage（跑在 Metal 上）负责合成与调色，
VideoToolbox 负责导出编码，FFmpeg 只作为一个独立小程序去转封装 macOS 自己打不开的格式。
主界面是 SwiftUI/AppKit，时间线画布是一个自绘的 `NSView`。

```
Editroom/
  App/      8 files   5 238 行   应用入口、自测、快捷键、更新
  Engine/  24 files  10 132 行   播放、合成、音频、导出、媒体库、后台分析
  Magic/   21 files   7 404 行   「说一句话就剪好」的规划、本地规划器、演示动画
  MCP/      6 files   3 053 行   给 AI 代理用的 MCP 服务器与工具
  Model/   11 files   6 728 行   项目 / 轨道 / 片段数据模型、编辑器状态机
  UI/      17 files  14 208 行   SwiftUI 视图与自绘控件
design/     17 项                 HTML/PNG 视觉稿（accent、clip 颜色、首次启动、markers、polish、redesign、波形）
scripts/    FFmpeg 构建、测试片源、图标、发布（release / publish / notarize / DMG）
Vendor/     ffmpeg 9.1（LGPL-2.1+ 构建，随包分发，独立进程运行）
```

## 2. App（8 files，5 238 行）

| 文件 | 行数 | 职责 | Apple 依赖 | 跨平台方案 |
| --- | ---: | --- | --- | --- |
| `App/EditroomApp.swift` | 365 | `@main`、`AppDelegate`、窗口与文档打开、全屏填充、菜单清理、关于面板、`EditroomApp` 文档控制器绑定 | SwiftUI, AppKit | 替换为 GPUI 应用入口 + 自建菜单（`Menu`/`MenuItem`）与关于窗口；多文档 = 多 `WindowHandle` |
| `App/SelfTest.swift` | 3 915 | 内置自测：导出像素比对、转场、调色、字幕、标记、音频响度、基准帧生成 | AppKit, AVFoundation | **部分不可移植**：断言逻辑保留；被测对象（合成器、导出器）替换为 Rust 实现后重写为 `cargo test` 集成测试（`tests/` + 基准帧 PNG）。这是全仓最大的单一文件，原版把它当回归网 |
| `App/SelfTest+Captions.swift` | 130 | 字幕像素自测（文字落点、描边） | AppKit, AVFoundation, CoreImage | 同上：替换为合成器输出的图像 diff 测试 |
| `App/Shortcuts.swift` | 334 | 可编辑快捷键：`KeyCombo`、`ShortcutAction`、分组、持久化 | AppKit, SwiftUI | **保留**（数据模型）+ 替换为 GPUI `KeyBinding`/`Action` 系统；录入控件用 GPUI 重写 |
| `App/FormatCheck.swift` | 165 | 命令行触发的格式探测（导入测试） | AVFoundation, AppKit | 替换为 FFmpeg probe 的 CLI 子命令（`editroom-app --format-check`） |
| `App/EqualizerSelfTest.swift` | 42 | 均衡器响度自测 | Foundation | **保留**：数值断言 |
| `App/UpdateDriver.swift` | 244 | Sparkle 更新对话框的定制 UI（找到更新、下载、解压、安装、重启） | Sparkle, AppKit | **暂不可移植**（Sparkle 是 macOS 专用）；回退：macOS 仍用 Sparkle 的等价物（Rust 侧可用 `self_update` 或自写 appcast 检查 + DMG 替换），Windows 用 MSIX / Inno Setup 升级包，Linux 交给 Flatpak / AppImage 的更新通道 |
| `App/Updates.swift` | 43 | `SPUUpdater` 启动与检查 | Combine, Sparkle | 同上，**替换为**跨平台更新抽象（`Updater` trait：`check()` / `download()` / `install()`），各平台各一个实现 |

## 3. Engine（24 files，10 132 行）— 媒体引擎

这是移植的主战场：原版把「解码、合成、播放、导出」全交给 AVFoundation + CoreImage + VideoToolbox。
Rust 版要自己造这一层（见 `ARCHITECTURE.md` 的媒体引擎一节）。

| 文件 | 行数 | 职责 | Apple 依赖 | 跨平台方案 |
| --- | ---: | --- | --- | --- |
| `Engine/PlaybackEngine.swift` | 1 291 | 播放总控：`AVPlayer` 换装新合成、`AVPlayerItemVideoOutput` 拉 `CVPixelBuffer`、seek、循环交接、启动延迟补偿（音频输出延迟 + 余量）、卡顿检测 | AVFoundation, CoreImage, QuartzCore | **替换为**自研播放引擎：FFmpeg 解码 → 帧时钟 → 显示刷新对齐；音频为主时钟（原版也是：`AudioStream` 的时钟驱动画面）。循环交接、启动余量、卡顿守卫的**策略保留** |
| `Engine/AudioStream.swift` | 1 221 | 每条音轨一条「lane」，用 `AVAssetReader` 从合成里读 PCM，经 `AVSampleBufferAudioRenderer` + `AVSampleBufferRenderSynchronizer` 在同一个连续时钟上播放；边播边换编辑不中断；输出延迟探测（蓝牙 0.15–0.3 s）；`AudioKeepAlive` 维持输出 IOProc | AVFoundation, AudioToolbox, CoreAudio, Accelerate | **替换为** cpal 输出（CoreAudio / WASAPI / ALSA）+ 自己的拉取式音频图；「lane / 队列领先量 / 按采样边界交接 / 预热」的**设计保留**；输出延迟用各平台设备属性查询 |
| `Engine/AudioScrubber.swift` | 170 | 拖动播放头即时出声：后台把整条时间线的混音渲染进内存，低延迟渲染回调直接读 | AVFoundation | **替换为** cpal 低延迟回调 + 内存混音缓冲 |
| `Engine/AudioEnhancer.swift` | 538 | Voice Isolation 的离线分轨（人声 / 润色人声 / 背景），对齐、测量、限幅 | AVFoundation, Accelerate | **暂不可移植**（人声分离用 Apple 的 `AVAudioUnit` 语音隔离，其它平台无等价物）；回退：用开源分离模型（如 Demucs / MDX 系，MIT 权重）做离线分轨，或该功能只在 macOS 提供。分轨后的「对齐 / 响度匹配 / 限幅」逻辑**保留** |
| `Engine/EqualizerFilter.swift` | 110 | 三段 EQ + 低切：4 个串联双二阶滤波器（`vDSP_biquadm`），参数逐样本滑变防爆音 | Accelerate | **保留**（数学）+ **替换为** Rust 双二阶实现（`rustfft` 做验证，`std::simd`/`wide` 做向量化） |
| `Engine/EqualizedMix.swift` | 107 | 导出 / 响度测量用的带 EQ 混音（48 kHz 交错 float） | AVFoundation, Accelerate | **替换为** FFmpeg `swresample` + 自研混音器 |
| `Engine/Meters.swift` | 140 | 电平表状态：电平、回落释放、最近峰值、是否触顶 | Foundation, QuartzCore | **保留** |
| `Engine/Loudness.swift` | 206 | 由波形峰值估算响度与 `LoudnessMeter`（LUFS 表） | AVFoundation | **替换为** EBU R128 / ITU-R BS.1770 实现：`ebur128` crate（MIT）或自研；导出用两遍测量 + 增益 |
| `Engine/Limiter.swift` | 130 | 真峰值检测（样本间四点插值）+ 峰值限幅器 | Foundation | **保留**（纯数学） |
| `Engine/Exporter.swift` | 766 | 导出队列：`AVAssetReader`（经自定义合成器与混音）→ `AVAssetWriter` + VideoToolbox 编码；响度目标（−14 LUFS 等，−1 dBTP 限幅）；任意画幅裁切（reframe） | AVFoundation, VideoToolbox, Combine | **替换为**「解码 → 自研合成器 → FFmpeg 独立进程编码」；队列 / 状态机 / 进度估算**保留**；编码器按平台选硬件编码（VideoToolbox / MediaFoundation / VAAPI 或 NVENC），软件回退 OpenH264 |
| `Engine/FCPXMLExporter.swift` | 484 | 导出 FCPXML 1.10（Final Cut Pro / DaVinci Resolve 可读） | Foundation | **保留**：纯字符串生成，直译为 Rust（`quick-xml` 或手写转义） |
| `Engine/CompositionBuilder.swift` | 697 | 把 `Project` 编译成 `AVMutableComposition` + `AVMutableVideoComposition`（指令、图层、转场、字幕层）+ `AVAudioMix`（增益、闪避、淡入淡出、变速）；`TextRenderer` 把标题画成 `CGImage` | AVFoundation, CoreImage, AppKit | **部分不可移植**：`RenderLayer`/`TimelineInstruction` 的**编译逻辑保留**（这是时间线 → 渲染指令的中间表示，Rust 版沿用同样的 IR）；产出物替换为自研合成器的指令；`TextRenderer` 替换为 GPUI 文本系统或 `cosmic-text`/`swash` 排版 + GPU 渲染（跨平台字体一致性问题在 P2 处理） |
| `Engine/TimelineCompositor.swift` | 478 | `AVVideoCompositing` 实现：每个请求取各图层帧 → `CIContext`（Metal）上按图层顺序合成（缩放、变换、蒙版、绿幕、混合模式、颗粒、字幕、LUT）→ HDR 变体 | AVFoundation, CoreImage, Metal | **替换为**自研 GPU 合成器（wgpu / Metal / D3D11，WGSL/MSL/HLSL 着色器）；`RenderLayer.opacity/wipe` 等**逐帧状态计算保留**。这是 P2 最大的移植风险 |
| `Engine/ClipEffects.swift` | 392 | 片段效果：蒙版、绿幕（色键表）、投影；一次计算、逐帧拼装 | CoreImage | **保留**（参数与查表逻辑）+ **替换为**合成器着色器 |
| `Engine/SourceColor.swift` | 382 | 源色彩空间识别（HDR HLG/PQ、Apple Log）并转成 Rec.709；每类一个色彩立方 | AVFoundation, CoreImage | **保留**（分类与 3D LUT 生成）+ **替换为** FFmpeg 解码输出的色彩元数据 + 自研 GPU 色彩变换 / 3D LUT 着色器 |
| `Engine/Upscaler.swift` | 96 | 导出时用 `MTLFXSpatialScaler` 放大 | CoreImage, Metal, MetalFX | **暂不可移植**（MetalFX 是 Apple GPU 专用）；回退：Lanczos / 双三次放大，或 FSR 类着色器（AMD FidelityFX Super Resolution 1.0，MIT 着色器代码，可移植到 wgpu） |
| `Engine/Reverser.swift` | 469 | 倒放：镜像时间映射；`ReverseFrames` 逆向解码；`ReverseAudio` 反向音频 | AVFoundation, VideoToolbox | **保留**（`SourceClock` 镜像映射）+ **替换为**逆向解码器（长 GOP 需从前一个关键帧解到目标帧再倒序输出，P2 实现为「解码到内存环 + 倒放」） |
| `Engine/ScrubCache.swift` | 222 | 拖动播放头用的预解码帧缓存（每秒 12 帧），规避长 GOP 精确 seek 的几十毫秒延迟 | AVFoundation, ImageIO | **保留**（缓存策略）+ **替换为** FFmpeg seek + 缩略帧缓冲池 |
| `Engine/ScrubStrips.swift` | 125 | 媒体库悬停刮擦用的 480 px JPEG 条带帧 | AVFoundation, ImageIO | **保留** + **替换为** FFmpeg 解码 + `image`/`jpeg-encoder` 编码 |
| `Engine/MediaStore.swift` | 881 | 媒体库：探测、导入（AVFoundation 打不开就走 FFmpeg 转封装）、波形、缩略图、倒放音频、增强音频、文件变更检测、离线媒体 | AVFoundation, ImageIO, Accelerate, UniformTypeIdentifiers | **替换为** FFmpeg probe + 独立进程转封装（原版 `FFmpeg.makePlayable` 的三级回退：流拷贝 → 音轨转 AAC → `h264_videotoolbox` 转码，**策略保留**）；波形用 `swresample` 下混 + 峰值包络 |
| `Engine/ReadGuard.swift` | 236 | 后台任务（缩略图、场景标签、分析、转写）与前台播放争抢解码器 / GPU / 磁盘的协调；`StallGuard` | AVFoundation, CoreImage | **保留**（调度思想：播放时让路）；替换为 Rust 的优先级队列 + `Semaphore`/令牌桶 |
| `Engine/SceneTags.swift` | 393 | 场景标签（「泳池」「海滩」「狗」）：`VNClassifyImageRequest` + 人脸矩形 + 美学评分，结果落盘 | Vision, FoundationModels, ImageIO | **暂不可移植**（Vision 与 FoundationModels 是 Apple 独占）；回退：ONNX Runtime / `candle` + 开源模型（CLIP 类做标签、RetinaFace/YuNet 做人脸），或非 Apple 平台不提供内容搜索 |
| `Engine/Transcripts.swift` | 387 | 逐词转写（带时间戳），后台生成并落盘 | Speech | **暂不可移植**（Apple 语音识别）；回退：whisper.cpp（`whisper-rs`，MIT）或 CTranslate2，逐词时间戳用 whisper 的 token 级时间戳 |
| `Engine/CaptionRenderer.swift` | 211 | 字幕绘制：当前词高亮，按输出画幅排布 | CoreImage, AppKit | **保留**（`CaptionLayout` 分行与短语切分）+ **替换为** GPUI/合成器文本渲染 |

## 4. Magic（21 files，7 404 行）— 「说一句话就剪好」

三种后端：Claude（经 Claude Code CLI）、ChatGPT（经 Codex CLI）/ Gemini（经 Antigravity CLI）、Local（Apple 基础模型）。

| 文件 | 行数 | 职责 | Apple 依赖 | 跨平台方案 |
| --- | ---: | --- | --- | --- |
| `Magic/MagicPlan.swift` | 425 | `MagicEdit`（编辑动作集）、`MagicTask`、`MagicPlan`、`Choreographer`（把计划排成带节奏的步骤） | Foundation | **保留**：这是 Magic 的 IR，直译为 Rust 枚举 |
| `Magic/MCPDraft.swift` | 334 | 代理编辑用的隐藏项目副本；工具调用改草稿，完成后由「蜂群」一次性应用到真时间线（一步撤销） | Foundation | **保留** |
| `Magic/MagicAgent.swift` | 890 | 运行外部 AI CLI（Claude Code / Codex / Antigravity），读写其输出，登录态处理 | AppKit, Foundation | **保留**（流程）+ **替换为** `std::process::Command`；**Owner 约束：默认不调用付费 AI 服务** → 这条后端做成可选插件，默认关闭 |
| `Magic/LocalBrain.swift` | 441 | Local 的意图解析（`LocalRecipe`：时长、节奏、画幅、音乐、点名素材），FoundationModels 只用来判断意图 | FoundationModels | **部分不可移植**：`LocalRecipe` **保留**；意图判断替换为规则 / 关键词解析器（原版 `LocalBrain` 里已有大量 `says(...)` 规则），或可选本地 LLM（`llama-cpp-2`，MIT） |
| `Magic/LocalImprover.swift` | 631 | 「剪得更紧凑 / 换顺序 / 重新配速」：镜头评分、节奏 | Foundation | **保留** |
| `Magic/LocalPointed.swift` | 351 | 指向性修改（某个片段放大、加标题、调色） | Foundation | **保留** |
| `Magic/LocalAdd/LocalCaptions/LocalRamp/LocalSpeech/LocalTitle/LocalZoom/LocalCombined.swift` | 663 | 各类「加东西」的规划：加素材、加字幕、加变速、加音效、加标题、加推拉、组合 | Foundation | **保留** |
| `Magic/AutoPlanner.swift` | 401 | 自动剪辑：镜头、节拍、最佳窗口、评分、标题 | Foundation | **保留** |
| `Magic/MediaAnalyzer.swift` | 459 | 媒体分析：人脸、美学、镜头切点、音乐节拍（`vDSP` 做包络与自相关） | AVFoundation, Vision, Accelerate | **部分不可移植**：节拍 / 镜头切点 / 响度分析**保留**（数学）；人脸与美学评分**暂不可移植**，回退同 `SceneTags` |
| `Magic/MediaNotes.swift` | 39 | AI 对媒体的一句话笔记，按文件落盘 | Foundation | **保留** |
| `Magic/MagicHistory.swift` | 24 | 最近 20 条提示词 | Foundation | **保留** |
| `Magic/MagicMentions.swift` | 339 | `@片段`、`@文件夹`、`@标记`、`@playhead` 的解析与上下文收集 | Foundation | **保留** |
| `Magic/MagicShow.swift` | 1 645 | 魔法「蜂群」演示动画：代理光标拖着片段落到时间线、卡片、观众闪烁 | AppKit, QuartzCore, SwiftUI | **替换为** GPUI 自绘动画（P4 再决定是否保留这种演示形式） |
| `Magic/MagicThinking.swift` | 640 | 思考阶段的扫描 / 幽灵 / 点阵覆盖层 | AppKit, QuartzCore | **替换为** GPUI 动画 |
| `Magic/AgentPresence.swift` | 122 | 代理光标在时间线上的驻留 | AppKit, QuartzCore | **替换为** GPUI |

## 5. MCP（6 files，3 053 行）— 给 AI 代理的编辑接口

原版在本机 `127.0.0.1:47920/mcp` 起一个 HTTP 服务器（`NWListener`），讲 MCP 的 Streamable HTTP 传输、JSON-RPC 2.0、
纯 JSON 回复；只接受 `Host`/`Origin` 为本机的请求；`Editroom --mcp` 作为 stdio 桥。约 50 个工具
（`add_clip`、`split_clip`、`trim_clip`、`set_grade`、`set_transition`、`export`、`list_media`、`search_media`、`get_transcript`、`undo`、`redo` …）。

| 文件 | 行数 | 职责 | Apple 依赖 | 跨平台方案 |
| --- | ---: | --- | --- | --- |
| `MCP/MCPServer.swift` | 476 | HTTP 服务器、握手、会话、忙时回复、工具调用限时 | Network, Foundation | **替换为**绑死 `127.0.0.1` 的 HTTP 服务（标准库 `TcpListener` + 手写 HTTP/1.1，或 `hyper`/`axum`），同样校验 `Host`/`Origin`；**安全策略保留** |
| `MCP/MCPTools.swift` | 1 754 | 工具定义（JSON Schema）、参数解析、调用进 `EditorModel`、结果 JSON | AppKit, Foundation | **保留**（schema 与参数校验）+ **替换为** Rust 的 `serde` 结构体 + 调用 Rust 版 `EditorModel` |
| `MCP/MCPBridge.swift` | 125 | `--mcp` stdio 桥，应用关闭时只回非工具类请求 | AppKit, Foundation | **保留**（协议行为）+ `std::process` |
| `MCP/AgentConnect.swift` | 518 | 一键连接 Claude / Claude Desktop / Codex / Antigravity：写配置、起 CLI | AppKit, Foundation | **替换为**写各 CLI 的配置文件（跨平台路径）；仅作为可选插件 |
| `MCP/ContactSheet.swift` | 70 | 给代理看的联系表（视频抽帧网格 JPEG） | AppKit, AVFoundation | **替换为** FFmpeg 抽帧 + `image` 拼图 |
| `MCP/MediaDownload.swift` | 110 | 代理找到的音频下载到「Downloaded Music」，记录来源与许可证 | AVFoundation, Foundation | **保留**（流程与许可证记录）+ HTTP 客户端（`ureq`） |

## 6. Model（11 files，6 728 行）— 数据模型与编辑器状态

几乎全是纯逻辑，是移植中最省力的部分。

| 文件 | 行数 | 职责 | Apple 依赖 | 跨平台方案 |
| --- | ---: | --- | --- | --- |
| `Model/Project.swift` | 1 414 | `Project`/`Track`/`Clip`/`MediaAsset`/`Transition`/`TextStyle`/`SpeedRamp` 相关类型、吸附、修剪限制、间隙闭合、工程读写（Codable）、时码 | Foundation, CoreGraphics | **保留**：逐类型译为 Rust `serde` 模型；工程文件格式保持与原版兼容（`Codable` ↔ `serde_json` 字段名对齐，P1 验证互读） |
| `Model/EditorModel.swift` | 3 437 | 编辑器总状态机：撤销栈、自动保存、导入、分割/波纹/复制粘贴、标记与入出点、轨道管理、序列设置、HDR 开关、工程打开保存 | SwiftUI, AppKit, AVFoundation, Combine | **部分不可移植**：全部编辑命令与撤销语义**保留**（拆成多个 Rust 模块）；通知机制替换为 GPUI `Entity`/`cx.notify()` |
| `Model/ColorGrade.swift` | 393 | 调色参数、内置 looks（filmPrint、goldenHour、bleachBypass、pastel…）、`CubeLUT` 与 `.cube` 读写 | Foundation | **保留**：纯数学 |
| `Model/SpeedRamp.swift` | 186 | 变速曲线与 `SourceClock`（时间线时间 ↔ 源时间） | Foundation | **保留** |
| `Model/ZoomMove.swift` | 222 | 推拉镜头与轴向移动的关键帧插值 | Foundation | **保留** |
| `Model/Captions.swift` | 314 | 字幕轨、样式、对齐、增删改 | Foundation | **保留** |
| `Model/Equalizer.swift` | 113 | EQ 三段参数与预设 | Foundation | **保留** |
| `Model/MediaFolders.swift` | 210 | 链接文件夹、安全书签（`Bookmark`）、媒体文件枚举 | Foundation, UniformTypeIdentifiers | **部分不可移植**：目录扫描与移动处理**保留**（`editroom-project::folders`）；书签在 macOS 用 `NSURL` minimal bookmark（`editroom-media::bookmark`，base64 与 `bookmark` 字段同原版 JSON），Windows/Linux 无对应机制返回 `None`，降级为路径与 `relativePath` 解析（issue 39） |
| `Model/Workspace.swift` | 173 | 多标签工作区、面板布局、自动保存 | SwiftUI, AppKit, Combine | **保留**（状态）+ GPUI |
| `Model/PromisedMedia.swift` | 165 | 拖放中的「承诺媒体」占位 | AppKit | **替换为** GPUI 拖放事件 |
| `Model/SourcePreview.swift` | 101 | 媒体库悬停预览状态 | Foundation, CoreGraphics | **保留** |

## 7. UI（17 files，14 208 行）— 视图层

全部替换为 GPUI；这里的「保留」指交互语义与布局算法。

| 文件 | 行数 | 职责 | 跨平台方案 |
| --- | ---: | --- | --- |
| `UI/ContentView.swift` | 416 | 根布局、键盘命令、Magic 按钮 | **替换为** GPUI；`KeyCommands` 映射到 GPUI `Action` |
| `UI/TimelineCanvas.swift` | 2 510 | 时间线画布（自绘 `NSView`）：轨道、片段、波形、转场标记、播放头、拖动 / 修剪 / 刮擦 / 缩放手势、自动滚动 | **替换为** GPUI 自绘（`canvas` + `paint_quad`/`paint_path`）与手势；命中测试与拖动状态机**保留**。性能是 P1 的关键风险（需要在 GPUI 里流畅绘制上千个片段） |
| `UI/TimelinePanel.swift` | 866 | 时间线面板：工具栏、入出点条、轨道头、电平表、增益 | **替换为** GPUI |
| `UI/TimelineLayout.swift` | 106 | 行高、表头宽度、带区布局 | **保留** |
| `UI/InspectorView.swift` | 4 063 | 检查器：变换、字幕、EQ、语音隔离、效果、混合、速度、转场、淡入淡出、调色、LUT、文本样式 | **替换为** GPUI；分区状态**保留** |
| `UI/LibraryView.swift` | 924 | 媒体库：列表 / 网格、搜索、文件夹、缺失文件、拖入占位 | **替换为** GPUI |
| `UI/PreviewView.swift` | 626 | 节目监视器：`PreviewSurface`（显示合成帧）、变换手柄、传输条、时码 | **替换为** GPUI + 视频显示路径（见 `ARCHITECTURE.md` 低拷贝一节） |
| `UI/ExportSheet.swift` | 804 | 导出面板：格式 / 画质 / 编码 / 响度目标 / 画幅裁切预览 / 进度 | **替换为** GPUI |
| `UI/ExportProgress.swift` | 128 | 导出进度胶囊与列表 | **替换为** GPUI |
| `UI/SettingsView.swift` | 956 | 设置：通用、语音语言、主题、快捷键、Magic、更新 | **替换为** GPUI |
| `UI/MagicPopover.swift` | 1 538 | Magic 输入框、`@` 提及、模型 / 力度选择、历史、Local 想法菜单 | **替换为** GPUI |
| `UI/MentionField.swift` | 197 | `NSTextView` 实现的富文本 `@` 提及输入框 | **替换为** GPUI 文本输入 + 内联标签 |
| `UI/TabStrip.swift` | 226 | 多标签条 | **替换为** GPUI |
| `UI/Theme.swift` | 503 | 调色板、明暗主题、主题存储、图标绘制 | **保留**（调色板数值）+ GPUI |
| `UI/EditroomAlert.swift` | 110 | 定制警告框 / sheet | **替换为** GPUI 提示层 |
| `UI/WindowDrops.swift` | 151 | 窗口级拖放捕获与路由 | **替换为** GPUI 拖放 |
| `UI/ViewerScreen.swift` | 84 | 全屏监视器覆盖层 | **替换为** GPUI 全屏窗口 |

## 8. Apple 框架清单与替代候选

| 框架 | 原版里的用途（代表文件） | 替代候选 | 结论 |
| --- | --- | --- | --- |
| **AVFoundation** | 解码 / 播放 / 合成 / 导出读写（`PlaybackEngine`、`AudioStream`、`Exporter`、`CompositionBuilder`、`MediaStore`） | FFmpeg：`libavformat` `libavcodec` `swscale` `swresample`（LGPL，动态链接或独立进程）；播放与合成自研 | 替换；工作量最大 |
| **VideoToolbox** | 导出编码 `h264_videotoolbox`、逆向解码 | 解码：FFmpeg hwaccel（macOS `videotoolbox`，Windows `d3d11va`/`dxva2`，Linux `vaapi`/`nvdec`/`qsv`）；编码：`h264_videotoolbox` / `h264_mf`、`hevc_mf` / `h264_nvenc` / `h264_vaapi`，软件回退 `libopenh264`（不能用 `libx264`/`libx265`：GPL） | 替换 |
| **CoreImage** | 合成、调色 LUT（`CIColorCube`）、混合模式、色键、颗粒（`TimelineCompositor`、`ClipEffects`、`SourceColor`） | 自研 GPU 合成器：wgpu（WGSL）或直接用 GPUI 的渲染后端（Metal / D3D11）；ICC / 色彩管理用 `moxcms` 或 `lcms2` | 替换；P2 最大风险 |
| **Metal / MetalFX** | `CIContext` 的设备；导出放大 `MTLFXSpatialScaler` | Metal → wgpu / D3D11 / Vulkan。MetalFX **暂不可移植**；回退：Lanczos、FSR 1.0 着色器（MIT），或各平台驱动的超分 | 部分不可移植 |
| **CoreMedia / CoreVideo** | `CMTime`、`CMSampleBuffer`、`CVPixelBuffer`、`CVPixelBufferPool` | 自研有理数时间类型；帧池包 `AVFrame`；macOS 零拷贝路径上仍是 `CVPixelBuffer`/`IOSurface` | 替换 |
| **CoreAudio / AudioToolbox** | 输出延迟查询、IOProc 保活、刮擦播放回调（`AudioStream`、`AudioScrubber`） | cpal（CoreAudio / WASAPI / ALSA）+ 各平台延迟属性查询 | 替换 |
| **Accelerate** | 双二阶滤波、FFT、峰值 / 均值、卷积（`EqualizerFilter`、`MediaAnalyzer`、`WaveformReader`） | 纯 Rust：`rustfft`、`rubato`、自研双二阶；`std::simd` / `wide` 向量化 | 替换 |
| **Vision** | 场景分类、人脸、美学评分（`SceneTags`、`MediaAnalyzer`） | ONNX Runtime（`ort` crate）或 `candle` + 开源模型（CLIP 类、RetinaFace / YuNet）；都带模型体积与延迟成本 | **暂不可移植**；回退见 §10 |
| **Speech** | 逐词转写（`Transcripts`） | whisper.cpp（`whisper-rs`，MIT）、CTranslate2、Vosk | **暂不可移植**；回退 whisper |
| **FoundationModels** | Local Magic 的意图判断与标签命名（`LocalBrain`、`SceneTags`） | 规则解析器（原版已大量存在）；可选本地 LLM（`llama-cpp-2`，MIT，模型体积大）；**不接付费云服务** | **暂不可移植**；回退规则规划器 |
| **AppKit / SwiftUI / QuartzCore** | 全部界面、`CALayer` 合成帧显示、`CADisplayLink` | GPUI（Metal / D3D11 / wgpu 后端） | 替换 |
| **Network** | MCP 的本机 HTTP 服务器（`MCPServer`） | 标准库 `TcpListener` + 手写 HTTP，或 `hyper`/`axum`；只绑 `127.0.0.1` | 替换 |
| **ImageIO** | 缩略图、JPEG 编解码（`MediaStore`、`ScrubStrips`、`ContactSheet`） | `image`（PNG/JPEG）、`jpeg-encoder`；HEIC/HEIF 走 FFmpeg | 替换 |
| **UniformTypeIdentifiers** | 媒体类型判断 | 扩展名 / MIME 表（`infer`、`mime_guess`）+ FFmpeg probe | 替换 |
| **Sparkle** | 应用更新（`Updates`、`UpdateDriver`） | `self_update`（MIT）；Windows：MSIX / Inno + 自更新；Linux：Flatpak / AppImage | **暂不可移植**（框架本身）；回退为跨平台更新抽象 |
| **FFmpeg（第三方，LGPL）** | 转封装 / 转码独立进程（`Vendor/ffmpeg` 9.1） | 同样是 FFmpeg，但 Rust 版还把它用作解码 / 导出核心 | 保留（许可义务见 `ARCHITECTURE.md`） |

## 9. 用户可见功能 → 跨平台结论 → 分期

| 功能（README） | 原版实现 | 跨平台结论 | 分期 |
| --- | --- | --- | --- |
| 4K 实时播放、无代理 | AVFoundation 硬解 + CoreImage 合成 | 可行；硬解抽象 + GPU 合成，软解回退 | P1 |
| 打开任意格式（MXF、MKV、WebM…） | FFmpeg 独立进程转封装 | 可行，方案不变（FFmpeg 直接解码） | P1 |
| 标记、入出点 | `EditorModel` | 保留 | P1 |
| 分割、波纹删除、闭合间隙、分离音频、复制、冻结帧、倒放 | `EditorModel` / `Reverser` | 保留；倒放需要逆向解码器 | P1（倒放 P2） |
| 文本与纯色、多轨道 | `CompositionBuilder` / `TextRenderer` | 替换为自研合成器 + 文本排版 | P1（基础）/ P2 |
| 透明叠加（ProRes 4444、HEVC alpha） | `TimelineCompositor` | ProRes 4444 走 FFmpeg 软解（`prores`，输出 yuva444p10le）；带 alpha 的 HEVC 在 macOS 走 VideoToolbox，其它平台没有软解路径（FFmpeg 的 `hevc` 解码器不出 alpha 平面，`libkvazaar` 是编码器），回退为不支持 | P2 |
| 可编辑快捷键 | `Shortcuts` | 保留 + GPUI 键绑定 | P1 |
| 调色（LUT、曝光、对比、白平衡、饱和度）、复制粘贴调色 | `ColorGrade` + `CIColorCube` | 替换为合成器着色器 | P2 |
| 速度曲线 | `SpeedRamp` | 保留 + 变速解码 / 音频重采样 | P2 |
| 转场（叠化、黑场、划像）、淡入淡出 | `Transition` + 合成器 | 替换为合成器 | P2 |
| 卡点剪辑（Cut to the beat） | `MediaAnalyzer.beats` | 保留（节拍检测是纯 DSP） | P2 / P3 |
| 独奏 / 静音 / 电平 / 波形 | `AudioStream` / `Meters` | 替换为 cpal 音频图 | P3 |
| 响度拉平 | `EditorModel.evenOutLevels` | 保留 | P3 |
| 均衡器 | `EqualizerFilter` | 保留数学 + Rust 实现 | P3 |
| Voice Isolation | `AudioEnhancer`（Apple 语音隔离） | **暂不可移植**；回退开源分离模型或仅 macOS | P3（macOS）/ 回退 |
| 响度目标导出（−14 LUFS 等） | `Loudness` + `Limiter` | 替换为 R128 实现 | P1 |
| 任意画幅导出（reframe） | `Exporter` + `ExportSheet` | 替换为合成器裁切 | P1（基础）/ P2 |
| 内容搜索（人、地、物） | `SceneTags`（Vision） | **暂不可移植**；回退开源模型 | P3 |
| 转写搜索 | `Transcripts`（Speech） | **暂不可移植**；回退 whisper.cpp | P3 |
| Magic（Claude / ChatGPT） | 外部 CLI + MCP 草稿 | 流程可移植；**默认不接付费 AI**，作为可选插件 | P4 |
| Magic（Local） | FoundationModels 意图判断 + 规则规划器 | 规划器保留；意图判断换规则 / 本地 LLM | P4 |
| MCP 代理直接编辑 | `MCPServer` + 约 50 个工具 | 可移植（本机 HTTP + JSON-RPC） | P4 |
| 自更新 | Sparkle | **暂不可移植**；回退跨平台更新抽象 | 发布期 |

## 10. 明确做不到跨平台的（汇总）

| Apple 独占能力 | 为什么没有等价物 | 回退方案 | 状态 |
| --- | --- | --- | --- |
| FoundationModels 本地 Magic | 系统内置 LLM，只在 Apple Intelligence 机型上有 | 规则规划器（原版 `Local*` 已是主体）+ 可选本地 LLM（`llama-cpp-2`） | 待 P4 决策 |
| Voice Isolation | `AVAudioUnit` 语音隔离，私有模型 | 开源人声分离（Demucs / MDX）离线分轨，或仅 macOS | 待 P3 决策 |
| MetalFX 超分 | Apple GPU 专用 | Lanczos / FSR 1.0 | P2 用 Lanczos |
| Vision 场景标签 / 人脸 / 美学 | 系统模型 | ONNX / candle + 开源模型；不带模型则没有内容搜索 | 待 P3 决策 |
| Speech 逐词转写 | 系统语音识别 | whisper.cpp | P3 |
| Sparkle | macOS 专用 | `self_update` + 各平台包格式 | 发布期 |
| 安全书签（沙盒路径授权） | macOS 沙盒机制 | 其它平台用普通路径 + 最近文件记录 | P1 |
