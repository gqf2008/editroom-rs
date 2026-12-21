# ARCHITECTURE — editroom-rs

> 状态：Phase 0（2026-12-18，独立评审之后修订）。本文写的是**已经验证的事实**与**据此做的设计决定**；
> 凡是还没验证的，都写在 §9「风险与未验证」里，不混进设计结论。
> 依据：`spikes/a-video-to-gpui/README.md`、`spikes/b-audio-sync/README.md` 的实测，
> 以及只读参照 `/Volumes/DataExt/GitHub/Editroom`（原版）与 `/Volumes/DataExt/GitHub/aerodesk`（硬解）。

## 1. 目标与约束

| 项 | 内容 |
| --- | --- |
| 目标 | 用 **Rust + GPUI** 复刻 Editroom（MIT，Swift/AppKit）为跨平台桌面应用；先 macOS，再 Linux / Windows |
| 范围 | Phase 0 只做脚手架、章程、参照映射、架构文档、性能 spike、独立评审；不做产品功能 |
| 编解码 | 只用 **FFmpeg**（LGPL-2.1+），动态链接或独立进程，与原版相同；**不链接任何 GPL 组件**（§8） |
| UI | GPUI：crates.io 的 `gpui` / `gpui_platform`，版本钉死 |
| AI | 不调用付费 AI 服务；Magic 的本地规划器是规则系统 |
| 构建 | 产物只落外盘；并发 ≤ `-j 8`；工具链由 `rust-toolchain.toml` 钉死 |
| 仓库 | 不建远端、不推送 |

## 2. 工作区与分层

```
                    ┌────────────────────────────────────────────┐
  UI 层             │ crates/editroom-app          (GPUI 二进制)   │  窗口、菜单、视图、输入
                    │   现有：壳窗口（viewer / timeline / inspector 占位）│
                    └───────────────┬────────────────────────────┘
                                    │ 只传值类型 + 帧句柄，不传 FFmpeg / 平台类型
                    ┌───────────────┴────────────────────────────┐
  编辑器内核        │ crates/editroom-editor                      │  文档会话（工程 + 撤销栈 + 脏标记）
                    │   导入 / 素材缓存 / 工程存取 / 导出任务      │  命令表、交互规则（骨架）、播放控制
                    └───────────────┬────────────────────────────┘  在界面与 project / media / export 之间
                    ┌───────────────┴────────────────────────────┐
  媒体引擎          │ crates/editroom-media                       │
                    │   decode（FFmpeg + 硬解抽象）  audio（cpal） │
                    │   timeline（模型 + 时钟）     compositor(GPU)│
                    └───────────────┬────────────────────────────┘
                                    │
                    ┌───────────────┴───────────────┐  ┌──────────┴─────────┐
  导出              │ crates/editroom-export         │  │ FFmpeg（LGPL）      │
                    │   渲染 → 编码 → 封装 → 响度     │  │ libavcodec/format…  │
                    └───────────────────────────────┘  │ 以及 ffmpeg 独立进程 │
                                                       └────────────────────┘
```

- `editroom-editor` 是界面无关的编辑器内核：界面持有它，它调 `editroom-project`（文档与剪辑）、`editroom-media`（探测、解码、波形）、`editroom-export`（导出），并补上它们没有的会话职责（一步撤销、脏标记、后台任务与缓存、原子存盘）；无任何 GUI 类型。
- `editroom-media` 与 `editroom-export` 在 Phase 0 是**占位**（只导出能力查询函数，保证工作区可测试）。
- 分层规则：FFmpeg 类型、平台句柄（`CVPixelBuffer`、`ID3D11Texture2D`…）不出 `editroom-media`；
  跨边界的是 `DecodedFrame` 这种带平台句柄的枚举（句柄是不透明 `Send + Sync` 的引用计数对象）。
- Phase 0 的两个 spike 是独立二进制（`spikes/`），不进产品 crate；它们验证过的路径再搬进 `editroom-media`。

## 3. UI 层：GPUI

### 3.1 版本与构建事实（已验证）

| 事实 | 证据 |
| --- | --- |
| 使用 crates.io 的 `gpui = "=0.3.0"`、`gpui_platform = "=0.3.0"`（Apache-2.0），**没有**退回 Zed 仓库的 git 依赖 | `Cargo.toml`、`Cargo.lock` |
| GPUI 不声明 MSRV（`rust-version: unknown`，README 写「跟随最新 stable」）。实测 **Rust 1.100 才能编**：stable 1.99.1 报 `error[E0658]: use of unstable library feature trim_prefix_suffix`（`gpui-macros-0.3.0/src/derive_inspector_reflection.rs:169`） | `rust-toolchain.toml`（钉 1.100.0）；`docs/evidence/` |
| 构建期用 `xcrun metal` 编译着色器。本机首次构建报 `cannot execute tool 'metal' due to missing Metal Toolchain`；组件其实已安装，只是 cryptex 没挂载，执行 `xcodebuild -showComponent MetalToolchain` 后恢复（未下载任何东西） | `AGENTS.md` §11 构建前提 |
| **不开 `gpui_platform/font-kit` 就不出文字**：GPUI 只打一条 `WARN ... compiled without the font-kit feature, so no text will be rendered` | `docs/evidence/editroom-app-window.png`（开启后）；现象记录在 `docs/decisions.md` D-002 |
| 渲染后端：macOS = Metal（`gpui_platform_apple`），Windows = D3D11（`gpui_renderer_d3d11`），Linux / Web = wgpu | 各 crate 的 `Cargo.toml` |
| 图像元素 `img()` / `Window::paint_image` 接受 `Arc<RenderImage>`（BGRA8，`image::RgbaImage` 包装），每帧是 CPU 缓冲；大于 512 px 的图各占一张**专用 Metal 纹理**，用 `replaceRegion` 从 CPU 拷到 GPU，旧帧在引用计数归零后释放 | `gpui-0.3.0/src/window.rs`、`gpui_platform_apple/src/metal_atlas.rs` |
| 自带零拷贝原语 `surface(CFRetained<CVPixelBuffer>)` / `Window::paint_surface`（仅 macOS/iOS）：用 `CVMetalTextureCache` 直接把 IOSurface 当纹理。**但着色器写死只接受 `420YpCbCr8BiPlanarFullRange`（NV12 全范围）和 BT.601 矩阵** | `gpui_platform_apple/src/metal_renderer.rs:1214`、`shaders.metal:953` |
| 支持嵌入原生视图 `NativeView`（仅 macOS）：视图合成为 GPUI 内容**之下**，GPUI 在该处画「洞」，之后画的元素盖在它上面 | `gpui-0.3.0/src/window/native_view.rs` |
| **窗口被遮挡时刷新回调会停**：macOS 14+ 用视图自己的 `CADisplayLink`，`NSWindowOcclusionState` 不含 `Visible` 时暂停。锁屏会话里由刷新回调驱动的模式在测量窗口内一次回调都没有 | `docs/evidence/spike-a-run.log` 里 `realtime` / `max` / `upload` 各行：`vsync_fps 0.0`，以退出码 2 结束 |

### 3.2 视频显示面的设计

节目监视器（program monitor）有三种显示路径，按平台与场景选。P1 全平台先用 A；B 跟 P2 的合成器一起做（D-014）；C 不进产品：

| 路径 | 机制 | 拷贝次数 | 用途 |
| --- | --- | --- | --- |
| **A. CPU 上传（全平台）** | 解码 → `sws_scale` 转 BGRA → `RenderImage` → `paint_image` | YUV→BGRA 一次 + CPU→GPU 一次 | **P1 全平台的默认路径**（单轨软解播放实测到 4K60，§4.3）；缩略图、胶片条；软解回退 |
| **B. 原生 Metal 视图（macOS，P2 起给合成器用）** | `NativeView` 里放自有的 `CAMetalLayer`/`MTKView`；VideoToolbox 解出 `CVPixelBuffer` → IOSurface 直接当纹理（`CVMetalTextureCache`）→ 自有着色器做 YUV→RGB、色彩空间、HDR 色调映射、LUT | **0 次**（统一内存） | 多轨合成、调色、HDR 时的节目监视器与全屏播放；叠加物（安全框、变换手柄、字幕）由 GPUI 画在上面 |
| **C. GPUI `surface` 原语** | `paint_surface`，零拷贝 | 0 次 | 只适合「NV12 全范围 + BT.601」的素材；编辑器需要正确的 BT.709/2020、limited range、HDR，**不作为产品路径**。可作为向上游提 PR 的起点 |

Windows / Linux 的零拷贝（D3D11 解码纹理与 GPUI 的 D3D11 设备共享、VAAPI 的 dmabuf 导入 wgpu）需要 GPUI 暴露设备或图集接口，目前没有公开 API；
P1 先用路径 A，P2 评估「子窗口交换链」与「给 GPUI 提补丁」两个办法（§9 R3）。

### 3.3 UI 结构（P1 已实现）

- 一个根视图 `Workspace`（`crates/editroom-app/src/content.rs`）：左侧媒体库、中间监视器 + transport、右侧检查器、底部时间线；
  标题栏显示工程名与 dirty 点（demo 外壳仍显示 "Editroom"）。视图只读 `backend::Backend::snapshot()` 的视图模型（`view_model.rs`），
  不在 UI 线程解码或 probe。
- 两个后端实现同一 `Backend` trait（`crates/editroom-app/src/backend.rs`）：
  - `backend::editor::EditorBackend`（`backend/editor.rs`）：**默认后端**（无参数启动为 `Editor::empty()`，或 `--open/--new/--import`
    的工程）。持有 `editroom_editor::Editor` + `Playback`。`snapshot()` 每帧 `poll_io()`（后台 import 探测 / 读 `.room` /
    写盘+fsync 的结果经 channel 回 UI 线程应用）与 `Editor::poll_jobs()`，对可见内容发
    `request_thumbnail / request_filmstrip / request_waveform / request_frame`，把
    `project()` / `timeline_snapshot()` / `library()` / `clip_visuals()` 映射成 `WorkspaceView`；播放时显示 `Playback::frame()`，
    暂停/定位用 `Editor::frame()`（仅当 `StillFrame::t` 等于当前 playhead，否则继续显示播放器最后解码帧直到新静帧到达）；
    缺失文件的素材由 `Editor::missing_assets()` 标为 offline（库条目与时间线片段）；工程 revision 变化后清理已消失片段/素材的
    视图缓存与 IdTable 并 `Playback::sync_timeline`。`File › New/Open/Close` 在 `is_dirty()` 时先弹 Save / Discard / Cancel 确认。
    导出走 `Editor::start_export_with` 的 `ExportJob`（目标存在需覆盖确认或 CLI `--overwrite`；拒绝工程文件/源素材；同目录临时
    文件成功后 rename），导出面板与 CLI `--export` 共用。
  - `backend::real::RealBackend`：只读 demo 外壳（`.media/demo` 经 `editroom-media` 解码），**仅显式 `--demo` 使用**
    （默认启动不再走它）；`scripts/smoke.sh` 与 `scripts/ui-align.sh` 调用时带 `--demo`，保证对齐画面不变。
- 时间线画布是自绘元素（`canvas` + `paint_quad` / `paint_path`，`timeline/lanes.rs`），鼠标交互经
  `editroom_editor::interaction`：`hit_test`、`apply_click`、`marquee`、`scrub_time`、`cut_at_with`、`TrimDrag`
  （`content.rs` 的 lanes/ruler 监听器；trim 拖动有竖线预览、松手一步 `Editor::trim_group`）。选中的片段在快照里高亮。
- 命令与快捷键以 `editroom_editor::commands::commands()` 为唯一事实源：菜单（File/Edit/Clip/Marker/View，`main.rs`）与
  `Workspace::on_key_down` 都按命令 id 走同一张表；运行前用 `CommandContext { playhead, selection, pointer }` 判 `enabled`，
  `run` 返回的 `CommandOutcome.playhead` 与 `ShellRequest` 由 shell 处理。文本输入聚焦时不触发纯字母快捷键（`typesText` 规则）；
  `cmd-` 在非 macOS 映射为 `ctrl-`。菜单项目前不带快捷键显示（键位经 `on_key_down` 匹配命令表；未绑定 GPUI KeyBinding）。
- 文件选择：GPUI 0.3 无内置对话框，且本次不新增外部依赖（未引入 `rfd`），因此用应用内路径输入面板 + 拖拽（`ExternalPaths` on_drop，
  `.room/.cutplay` 打开工程，媒体导入库）+ CLI 参数三种途径。导出面板显示路径输入、Start/Cancel、进度条与完成/失败结果。
- 启动/CLI（`capture.rs` 的 `Args`、`cli.rs`）：`--open/--new/--import/--append/--select/--split/--marker/--trim/--save` 在
  headless 与开窗前都经 `cli::apply_actions` 作用于同一个 `Editor`；`--export` 无窗口运行（`cli::run_headless`）；
  `--capture` 保留离屏语义，`--play` 在 `Playback` 运行且有真实解码帧后才就绪。退出/窗口关闭时先停 `Playback` 再关 `Editor`
  （其 Drop 取消导出并收尾工作线程）。
- **未验证**：键位/菜单/鼠标交互/拖拽/面板点击在锁定屏幕的离屏截图之外没有做端到端驱动测试（自动化只覆盖 CLI、后端映射与
  截图就绪路径）；全屏切换（`Window::toggle_fullscreen`）与拖拽在真实窗口中的行为未手工验证；sticky trim、片段拖动
  （`Editor::move_clips` 仍是 Unimplemented）未接。

## 4. 媒体引擎（`editroom-media`，Phase 0 之后实现）

### 4.1 FFmpeg 解码管线（Spike A 已验证）

```text
demux 线程 ──packet──▶ 解码器（libavcodec，frame 线程；或硬解后端）──▶ YUV 帧 ──▶ sws_scale ──▶ BGRA ──▶ RenderImage ──▶ UI 线程 paint_image
                                                                        （路径 A 才有这两步）
```

- 绑定：`ffmpeg-next = 9.1.0`（`ffmpeg-sys-next 9.1.1`），只开 `codec`、`format`、`software-scaling`、`software-resampling`；
  动态链接系统的 `libavcodec 62 / libavformat 62 / libavutil 60`（Homebrew ffmpeg 8.1）。
- **线程数必须显式设**：`AVCodecContext.thread_count` 的默认值是 1，`Context::set_threading(Config { kind: Frame, count: 0 })`
  才是 libavcodec 的自动线程数（aerodesk 的软解路径 `FfmpegDecoder::new` 没有设，也就是单线程解码）。
- `AVERROR(EAGAIN)` 在 ffmpeg-next 9 里是 `Error::Other { errno }`，`errno` 是**正的** POSIX 码（macOS 35、Linux 11），
  不是负的 AVERROR；EOF 是 `Error::Eof`。按错符号会把「需要更多输入」当成解码失败。
- `sws_scale` 的输出行有对齐填充（例如宽 1470 时 stride 5888 ≠ 5880），必须按 stride 逐行打包，否则斜向错位（aerodesk #487）。
- 色彩：swscale 默认 BT.601；HD 片源要按帧的 `color_space` 调 `sws_setColorspaceDetails`。HDR（PQ/HLG）在 CPU 上传路径上**没有**色调映射，必须走 GPU 路径。

### 4.2 硬解抽象

借鉴 aerodesk 的抽象方式（`crates/aerodesk-core/src/platform.rs` 的 `Decoder` trait，
`VideoFrame { platform, handle, raw, width, height, pts_ms }` 的「平台零拷贝句柄优先、原始像素兜底」），按编辑器的需要改造：

```rust
/// 一个压缩包的借用视图：数据不拷贝，时间戳和标志随包走（VFR、seek 都靠它们）。
pub struct PacketRef<'a> {
    pub data: &'a [u8],
    pub pts: Option<i64>,               // 单位是流的 time_base
    pub dts: Option<i64>,
    pub time_base: Rational,
    pub duration: Option<i64>,
    pub is_keyframe: bool,
    pub side_data: &'a [PacketSideData], // HDR 静态元数据等
}

/// 从容器探出来的流信息，开解码器之前就要知道。
pub struct VideoStreamInfo {
    pub codec: CodecId,
    pub profile: Option<Profile>,
    pub bit_depth: u8,
    pub width: u32,
    pub height: u32,
    pub rotation: u16,                 // 顺时针度数
    pub frame_rate: Option<Rational>,  // VFR 片源没有固定值
    pub color: ColorDescription,       // 基色 / 传递函数 / 矩阵（601、709、2020）、limited / full
    pub hdr: Option<HdrMetadata>,      // PQ / HLG 的静态元数据
    pub extradata: Vec<u8>,            // avcC / hvcC
}

/// 解码输出的一帧。像素要么在平台 GPU 表面上，要么在系统内存里。
pub struct DecodedFrame {
    pub storage: FrameStorage,
    pub pts: Option<i64>,
    pub duration: Option<i64>,
    pub time_base: Rational,
    /// 帧级的色彩描述（覆盖流级的）。硬解回读时最容易丢的就是它，所以显式带着。
    pub color: ColorDescription,
    pub rotation: u16,
    pub hdr: Option<HdrMetadata>,
    pub is_keyframe: bool,
}

pub enum FrameStorage {
    /// macOS CVPixelBuffer(IOSurface) / Windows ID3D11Texture2D(NV12) / Linux VASurface 或 dmabuf。
    Platform(PlatformSurface),          // 不透明、Send + Sync、引用计数
    /// 系统内存里的 YUV（软解，或硬解回读）。
    System(PooledYuvFrame),             // 帧池里的一格，避免每帧分配
}

pub trait VideoDecoder: Send {
    fn open(&mut self, stream: &VideoStreamInfo, prefs: &DecodePrefs) -> Result<(), DecodeError>;
    fn send_packet(&mut self, packet: PacketRef<'_>) -> Result<(), DecodeError>;
    /// Ok(NeedInput) | Ok(Frame) | Ok(Eof)。分辨率或参数集变了返回 Err(Reconfigure)，
    /// 之后要用新的 VideoStreamInfo 重新 open。
    fn receive_frame(&mut self, out: &mut DecodedFrame) -> Result<FrameStatus, DecodeError>;
    fn flush(&mut self) -> Result<(), DecodeError>;
}

pub enum Backend { VideoToolbox, D3D11Va, Dxva2, Vaapi, NvidiaCuvid, Software }

/// 启动时探测一次：每个后端对「编码格式 × profile × 位深 × 分辨率」的支持度。
pub struct DecoderRegistry { /* 按 (codec, profile, bit_depth) 给出有序的后端列表，最后一定是 Software */ }
```

这是草图，不是已实现的接口。P1 定稿时以 FFmpeg 的 `AVPacket` / `AVFrame` 包装类型落地，但包和帧两头的元数据
（时间戳、关键帧标志、色彩描述、旋转、HDR）必须在接口上有着落——只给一个 `&[u8]` 会把 VFR、seek 和 HDR 的坑
直接埋进 `editroom-media` 的公共边界。aerodesk 的 `EncodedUnit { data, keyframe, pts_ms }` 已经说明了这一点。

与 aerodesk 的差别（远程桌面用不到、编辑器必须有）：

| 维度 | aerodesk（远程桌面） | editroom-rs（编辑器） |
| --- | --- | --- |
| 输入 | 实时 Annex-B 流，无容器 | 任意容器（MP4/MOV/MKV/WebM/MXF…），要解 extradata（`avcC`/`hvcC`）、旋转、VFR |
| seek | 无（等下一个关键帧） | 精确 seek：关键帧索引 → 从最近关键帧解到目标帧再丢弃；拖动时只要近邻帧（`AVDISCARD_NONREF` 一类） |
| 并发 | 一路 | 多轨道多路同时解码 + 后台缩略图 / 刮擦缓存（要有解码器配额，对应原版 `ReadGuard`） |
| 输出 | RGBA（CPU 回读后交给 UI） | 优先零拷贝 GPU 表面；CPU 路径才转 BGRA |
| 色彩 | 不关心 | BT.601/709/2020、limited/full、10-bit、HLG/PQ、Apple Log、alpha |

各平台后端与已知坑（来自 aerodesk 的实现与文档，逐条核对过源码）：

- **macOS — VideoToolbox**（`aerodesk-platform/src/apple/vt_decode.rs`）：
  只有当 SPS/PPS **变化**时才重建 format description 与会话（否则每个 GOP 卡一下）；
  送进 VT 之前剔除非 VCL NAL（SEI/AUD），否则 `kVTVideoDecoderMalfunctionErr(-12909)`；
  最后一个 NAL 的末尾字节不能截断；解码是异步的，sample buffer 引用的内存要活到回调之后；
  等待回调要有超时（150 ms）并丢弃上一帧残留的旧回调帧。
  另一条路：FFmpeg 自带的 `h264_videotoolbox` / `hevc_videotoolbox`（输出 `AV_PIX_FMT_VIDEOTOOLBOX`，`AVFrame.data[3]` 是 `CVPixelBuffer`），
  好处是 seek / 容器 / extradata 全部复用同一套 FFmpeg 代码。**P1 先走 FFmpeg 的 VideoToolbox 后端，不行再上 VT 直连。**
- **Windows — D3D11VA / DXVA2**（`aerodesk-codec/src/hw_decode.rs`）：
  ffmpeg-next 没有现成的 hwaccel 封装，用 `ffmpeg_next::sys` 原始 FFI：
  `av_hwdevice_ctx_create`（D3D11VA 优先、DXVA2 回退）→ `get_format` 回调选硬解像素格式 → `send/receive` → `av_hwframe_transfer_data` 回读 NV12；
  FFmpeg 8 起 D3D11VA 用新的 `AV_PIX_FMT_D3D11`（旧的 `D3D11VA_VLD` 与 hwframes ctx 不匹配），DXVA2 仍是 `DXVA2_VLD`；
  **硬解必须 `thread_count = 1`**（frame threading 与 hwaccel 不兼容）；设备创建失败就返回 Err 让上层回退软解；
  无 GPU 的环境（CI）测试要明确跳过，不造假绿。Windows 上 MediaFoundation 编码器（`h264_mf` / `hevc_mf`）在部分机器上会卡死，探测不到就回退。
- **Linux — VAAPI**（`aerodesk-platform/src/linux/vaapi.rs`）：在解码器上下文设 `hw_device_ctx`（`/dev/dri/renderD128`，可用环境变量覆盖），
  FFmpeg 自动选 VAAPI hwaccel，收到 VAAPI surface 后 `av_hwframe_transfer_data` 回读；设备不可用返回 Err 回退软解。
  NVDEC（`h264_cuvid`，需要 NVIDIA 驱动与 ffnvcodec 头）作为 NVIDIA 显卡机器上的第二选择。
- **通用**：EAGAIN 的 errno 平台相关；sws 输出 stride 要逐行打包；测编解码性能时编码器会把核跑满，必须和被测解码分开测。

**回退顺序**：macOS `VideoToolbox → Software`；Windows `D3D11VA → DXVA2 → Software`；Linux `VAAPI → NVDEC → Software`。
硬解不支持的格式（比如 10-bit 的某些 profile、带 alpha 的 HEVC 在非 Apple 平台、ProRes）直接走软解。

### 4.3 帧到 GPUI 纹理的低拷贝路径

Phase 0 实测的是路径 A 的代价（§5）。结论与计划：

1. **P1 用路径 A 就能做单轨的软解播放，一直到 4K60**。Spike A 按 60 Hz 的播放节奏测：1080p30 是 30.00 fps、进程 CPU 36–37%；
   4K30 是 30.00 fps、76–85%；4K60 是 60.00 fps、145–163%（一个核 = 100%）。
   六次运行都没有出现「上一帧没画完、下一拍就到了」，每次运行里画面相对时间线的最大滞后在 3.4–7.2 ms 之间（上限是一帧的时长）；
   UI 线程在 4K60 下每 16.7 ms 里忙约 4.0–4.2 ms。
2. **硬解和零拷贝的理由不是「单轨放不动」**，而是多轨叠加与调色时的余量（P2 要 3 层 4K 叠加）、功耗（MacBook Air 没有风扇；功耗没有测）
   和低端机器。macOS 路径 B：`NativeView` + 自有 Metal 管线，VideoToolbox 输出的 `CVPixelBuffer` 通过 `CVMetalTextureCache` 零拷贝变纹理；
   合成、调色、LUT、色调映射都在这条管线里做（也就是原版 `TimelineCompositor` 的活）。
3. **消除 `pack` 这一次拷贝**：让 sws 直接写进 GPUI 持有的缓冲（用 `av_buffer_create` 把 `Vec<u8>` 包成 `AVBufferRef`），
   可省 1080p 约 0.6 ms / 4K 约 2.2 ms（按模拟播放的 p50）。
4. **帧缓冲池化是 P1 播放器的前置项，不是备选**（评审 A-8）。spike 每帧 `vec![0u8; …]` 新分配一块 BGRA（4K 是 33 MB），4K60 下约 2 GB/s 的分配器流量；
   它的开销含在各阶段的耗时里，没有单独计量。P1 的播放器按分辨率分档复用帧缓冲，帧不再被 GPUI 引用时归还（§9 R6）。
5. **缩略图 / 胶片条** 永远走路径 A，但降到小尺寸（原版刮擦帧是 480 px JPEG）。

### 4.4 cpal 音频与音画同步（Spike B 已验证）

- 输出：`cpal = 0.18.2`（CoreAudio / WASAPI / ALSA）。本机默认输出 48 kHz / 2 声道 / F32，请求 256 帧一个回调。
- **音频回调里不能等锁、不能分配内存**：回调只做两次原子写（帧数、时刻），统计走 `try_lock`，拿不到就跳过（Spike B 的 `Clock`）。
- **声音是主时钟**：输出回调记录「这一刻」和「已交给设备的帧数」，画面在任何线程都能问「时刻 X 听到的是时间线第几秒」：

  ```text
  submitted(X) = 上次回调后的帧数 + (X − 上次回调时刻) × 采样率
  heard(X)     = submitted(X) − 缓冲帧数 − 设备延迟 − 安全偏移      （单位：帧；后两项是平台报告的设备延迟）
  ```

  回调之间按名义采样率外推，每次回调重新锚定，所以设备时钟的快慢不会在这个时钟自己身上累积成漂移。
- 延迟三项目前**只有 macOS 有实现**（CoreAudio 属性），而且必须用 **输出作用域** 读
  （`kAudioDevicePropertyLatency`、`kAudioDevicePropertySafetyOffset` 用 Global 作用域会报 `'who?'`），
  默认输出设备的选择器是 `'dOut'`（不是 `'dout'`）。本机：256 + 60 + 48 = 364 帧 = 7.58 ms。
  Windows / Linux 上 Spike B 把后两项按 0 计，画面会整体比声音早一个设备延迟；P1 要补 WASAPI
  （`IAudioClient::GetStreamLatency` 加 `GetCurrentPadding`）和 ALSA（`snd_pcm_delay`）的查询。
- 实测（60 s，定时模式，三组输入）：每帧相对这个时钟的误差均值 −0.23 至 −0.22 ms，|误差| 的中位数 0.49–0.66 ms、
  p95 1.97–2.15 ms、p99 2.76–3.24 ms；回调间隔的抖动 p95 0.01 ms、最大 0.04–0.07 ms（见 Spike B README）。
- **这个同步误差对时钟模型的常量偏差不敏感，其「无漂移」也是构造出来的**：播放头时刻和「帧完成时听到的时刻」
  出自同一个 `heard(X)`，而它每次回调都按设备实际消费的帧数重新锚定，所以设备时钟的常量误差和快慢在相减时都会抵消。
  它量的是每帧相对这个时钟的抖动；绝对对齐只能靠物理校准回答（§9 U2）。
- AAC 解码：FFmpeg 会按容器的 edit list / `skip_samples` 去掉编码器预填充，实测 `.m4a` 与源 WAV 对齐（偏移 0.0 ms）；
  裸 ADTS 流（`.aac`）没有 edit list 可依，解码输出开头多出 1024 个采样（实测 −21.4 ms）。P1 对没有容器信息的流必须显式裁掉这段。

### 4.5 时间线模型

- 时间用「i64 tick + 每工程 timescale」（对应 `CMTime`），不用 f64；只在显示时转秒。
- 模型直译原版 `Model/Project.swift`（1 414 行）与 `SpeedRamp.SourceClock`：`Project → Track → Clip → {source, range, speed, transitions, effects, grade}`；
  工程文件保持与原版 JSON 兼容（`Codable` ↔ `serde`，P1 验证互读）。
- 播放的时间线 → 源时间映射、变速曲线、转场规划沿用原版 `CompositionBuilder` 编译出的中间表示（`RenderLayer` / `TimelineInstruction`），
  作为自研合成器的输入。

### 4.6 导出：FFmpeg 进程

- 产品里有两条导出通道，**默认用独立进程**（与原版「FFmpeg 作为独立程序」的许可思路一致）：
  1. **独立进程**：合成器渲染出的帧经管道（stdin，`-f rawvideo`，NV12 或 BGRA）交给 `ffmpeg` 命令行做编码、封装、响度。
     进程边界意味着即使用户自带 GPL 构建的 `ffmpeg`，我们的 MIT 代码也不与它链接。代价是带宽：4K BGRA 每帧 33 MB，
     30 fps 约 1 GB/s；改送 NV12（每帧 12.4 MB）可降到约 370 MB/s。
  2. **进程内编码**（可选的快路径）：通过同一套 LGPL 动态库直接编码，省掉管道拷贝。只在链接的是我们自己构建的 LGPL FFmpeg 时启用。
- 编码器选择：macOS `h264_videotoolbox` / `hevc_videotoolbox`；Windows `h264_mf` / `hevc_mf`，有 N 卡加 `h264_nvenc`；
  Linux `h264_vaapi`（Intel / AMD）/ `h264_nvenc`。没有硬件编码器时 H.264 回退 `libopenh264`（BSD，动态链接）。
  **不用任何 GPL 编码器**：`libx264`、`libx265` 都不行；HEVC / AV1 暂无合格的软件回退，只能靠硬件编码器。
- 响度：ITU-R BS.1770 / EBU R128 两遍测量 + 增益 + 真峰值限幅（原版 `Limiter.swift` 的四点插值法直译），目标 −14 LUFS / −1 dBTP 可配。

## 5. 性能基线（Phase 0 实测）

机器：MacBook Air（Apple M4，10 核 = 4 性能 + 6 能效，16 GB），macOS 27.2.1，Release 构建，
FFmpeg 8.1（`libavcodec 62.28.100`），Rust 1.100.0。**下面这张表是锁屏轮次（2026-12-18）的离屏数字**：
GPUI 的窗口刷新回调在锁屏时不触发，所以那一轮的 GPUI 数字都来自离屏模式——同一套 GPUI 布局、绘制、`paint_image` 上传代码，
由定时器或紧凑循环驱动，不等显示器刷新。真实上屏（按刷新对齐）的数字在同机 2026-12-19 的**解锁会话**里补测了（见本节末尾
「上屏（2026-12-19 解锁会话补测）」）；离屏数字仍不能外推成上屏结论。

片源：六个 10 秒的 MP4，yuv420p BT.709，上半 `testsrc2`、下半 `mandelbrot`，GOP 2 秒；四个 30 fps，两个 4K60。
完整命令、原始输出、复现方法和各数字的口径见 `spikes/a-video-to-gpui/README.md` 与 `spikes/b-audio-sync/README.md`；
一轮完整运行的输出在 `docs/evidence/spike-a-run.log`、`docs/evidence/spike-b-run.log`。

| 片源 | 只解码（fps / 进程 CPU%） | GPUI 全管线离屏、不限速（fps / CPU%） | 模拟播放，60 Hz 网格（fps / 进程 CPU%） |
| --- | ---: | ---: | ---: |
| H.264 1080p30（13.2 Mbps） | 993 / 726% | 157.7 / 521% | 30.00 / 36% |
| HEVC 1080p30（11.7 Mbps） | 768 / 629% | 152.8 / 622% | 30.00 / 37% |
| H.264 4K30（44.0 Mbps） | 237 / 607% | 56.8 / 659% | 30.00 / 76% |
| HEVC 4K30（40.5 Mbps） | 218 / 718% | 56.5 / 774% | 30.00 / 85% |
| H.264 4K60（72.7 Mbps） | 236 / 577% | — | 60.00 / 145% |
| HEVC 4K60（68.0 Mbps） | 222 / 697% | — | 60.00 / 163% |
| 只有 GPUI（合成帧 1080p，不解码） | — | 255.4 / 83% | — |
| 只有 GPUI（合成帧 4K，不解码） | — | 95.7 / 85% | — |

CPU% 以一个核为 100%，整机是 1000%。三列的意思：

- **只解码**：不开窗口，媒体这一侧跑满时的吞吐（预热不计入）。它回答「解码自己有多快」，不代表播放时的负载。
- **不限速**：解码与 GPUI 全管线背靠背跑，每帧渲染并读回像素，是这条**测量管线**的上限（读回是测量开销，真实播放没有）。
- **模拟播放**：定时器每 16.67 ms 敲一拍，每一拍按时间戳挑该显示的帧，解码线程被有界队列节流。这是锁屏下最接近真实播放的测法，
  CPU% 就是播放这个片源的代价；它不读回像素、不等显示器。

**读法**：软件路径做**单轨**播放，1080p30、4K30、4K60 都跟得上（每次运行都一拍不差），代价分别是整机的 3.6–3.7%、
7.6–8.5%、14.5–16.4%。
每显示一帧的进程 CPU 时间随分辨率跳（1080p 约 12.0–12.2 ms，4K 约 24.2–28.4 ms），和片源帧率基本无关，
所以播放的 CPU% ≈ 每帧成本 × 帧率。硬解与零拷贝是为了多轨叠加、调色的余量和功耗（§4.3），不是因为单轨放不动。

同一档在不同轮之间的出入：不限速的各行跑了六轮，帧率最大出入 5.7%、CPU% 最大出入 4.8%；
「只解码不计预热」和「模拟播放」的现行口径各只有两轮，CPU% 出入分别是 2.0% 和 1.3%。都相对最终一轮，明细在 `docs/evidence/earlier-runs/`。

每帧耗时（模拟播放，p50，ms，Release）的量级，足够做设计判断：

| 阶段 | 1080p30 | 4K30 | 4K60 |
| --- | ---: | ---: | ---: |
| `sws_scale` YUV420P → BGRA（解码线程） | 0.60–0.67 | 1.43 | 1.43 |
| `pack`：按 stride 打包成紧凑缓冲（解码线程） | 0.60–0.62 | 2.24–2.31 | 2.31–2.34 |
| `paint_image`：建专用纹理 + CPU → GPU 拷贝（UI 线程） | 1.26–1.40 | 3.97–4.05 | 3.96–4.13 |
| GPUI 整帧（render → paint 结束，UI 线程） | 0.78–0.84 | 3.06–3.14 | 3.98–4.16 |
| 进程 CPU 时间 / 显示一帧（ms） | 12.0–12.2 | 25.3–28.4 | 24.2–27.2 |

UI 线程在 4K60 下每 16.7 ms 里忙约 4.0–4.2 ms，余量很大；
吃 CPU 的是软件解码和颜色转换（解码线程加 libavcodec 的工作线程），不在 GPUI 这一侧。
只造帧不解码时 `paint_image` 是 1080p 0.76 ms、4K 2.79 ms，放进全管线后涨到
1080p 1.26–1.40 ms、4K 3.96–4.13 ms（和解码线程抢内存带宽）。

音画同步（Spike B，60 秒，**锁屏轮次**，定时模式，WAV / AAC-MP4 / AAC-ADTS 三组）：播放头时刻与「帧完成那一刻听到的时刻」之差
均值 −0.23 至 −0.22 ms，|误差| 中位数 0.49–0.66 ms、p95 1.97–2.15 ms、p99 2.76–3.24 ms；
音频回调间隔的抖动 p95 0.01 ms、最大 0.04–0.07 ms。
**这个误差量的是每帧相对音频时钟的抖动**：两边出自同一个每次回调重新锚定的时钟，设备时钟的常量偏差在相减时抵消，
所以它既不说明绝对对齐，也不能把「首末无漂移」当作音画同步的验证（§4.4、§9 U2）；它也不含显示管线。
五轮之间 p95 的出入在 0.2 ms 内（`docs/evidence/earlier-runs/`）。

### 上屏（2026-12-19 解锁会话补测）

同一台机器、2026-12-19 凌晨的解锁会话（与 Spike B 同一轮；上表是 2026-12-18 的锁屏轮次）、**会话已解锁**（`ioreg … IOConsoleUsers` 的 `CGSSessionScreenIsLocked` 不存在，测量前后都查过），
显示器 60 Hz（`refresh_hz=60.0`），`window_active_ratio=1.0`，每个运行 1 次；测量期间本路不编译，但机器非空载（别的会话进程）。
证据：`docs/evidence/p2/wave3-onscreen/REPORT.md` §2–§3、原始日志 `docs/evidence/p2/wave3-onscreen/logs/spike-a/`、`…/logs/spike-b/`；
两个 spike README 的「解锁会话补测」一节；表里每一格由 `docs/evidence/p2/wave4-tools/check-spike-tables.py` 对日志核对。

| Spike A：片源 | 模式 | 显示帧率 | 进程 CPU% | 每帧进程 CPU ms | shown / received / dropped | lateness p50 / p95 / max ms |
| --- | --- | ---: | ---: | ---: | --- | --- |
| H.264 1080p30 | realtime | 30.0 | 28 | 9.2 | 360 / 423 / 2 | 13.2 / 16.6 / 17.0 |
| HEVC 1080p30 | realtime | 30.0 | 29 | 9.8 | 360 / 423 / 2 | 12.7 / 12.8 / 16.7 |
| H.264 4K30 | realtime | 30.0 | 100 | 33.3 | 360 / 423 / 2 | 6.3 / 6.6 / 16.7 |
| HEVC 4K30 | realtime | 30.0 | 113 | 37.7 | 360 / 423 / 2 | 2.8 / 16.7 / 16.7 |
| H.264 1080p30 | max | 60.0 | 199 | 33.2 | 720 / 3352 / 2514 | — |
| HEVC 1080p30 | max | 60.0 | 247 | 41.1 | 720 / 3356 / 2517 | — |
| H.264 4K30 | max | **58.4** | 545 | 93.3 | 701 / 1462 / 645 | — |
| HEVC 4K30 | max | **58.5** | 636 | 108.8 | 702 / 1507 / 688 | — |
| 合成帧 1080p | upload | 60.0 | 25 | 4.1 | 720 / 0 / 0 | — |
| 合成帧 4K | upload | 60.0 | 46 | 7.6 | 720 / 0 / 0 | — |

- `realtime`（按片源帧率上屏）四档都稳在 30.0 fps（12 s 窗口 360 个不同帧、丢 2 帧）；`max`（能画多快画多快）
  1080p 到 60.0 fps，4K 只到 58.4–58.5 fps（present 槽开始迟到）；`upload`（纯 GPUI 图像路径）1080p / 4K 都跟上 60 Hz。
  这与锁屏表里 `offscreen --pace-fps 60` 的 30.0 / 60.0 不是一回事：那是模拟网格，不是 present。CPU% 口径同上（整进程、一核 = 100%）。
- Spike B `live`（`beeps-wav`，60 s，3600 帧 = 每拍一帧，11833 次回调）：同步误差 mean **+4.02 ms**、|误差| p50 4.02、p95 4.14、p99 4.14、max 9.39 ms、
  drift −0.12 ms、`latency_ms` 5.33。**其中 4.17 ms 是 `live` 故意画上的 `--lead-ms` 提前量**（比 lead 小 0.15 ms），
  所以这一行说的是「播放头比 `heard(now)` 领先约 4 ms、60 s 内不漂」；屏幕上真实看到的时刻还要加显示管线的固有延迟（未测）。
  （这一轮用的是 issue 22 之前写死的缺省 lead 4.167 ms；issue 22 起未显式传 `--lead-ms` 时缺省为实测帧间隔中位数的一半，
  见 `spikes/b-audio-sync/README.md`「live lead 的推导」。）
  测量时默认输出设备是 ToDesk Virtual Audio（`output muted:true`，未改系统设置），**不是内置扬声器**；也没有做物理校准（§9 U2 不变）。

### 硬解（VideoToolbox）与 60 s 不循环片源（2026-12-21，issue 5 ③）

同一台机器（Mac16,12 · Apple M4 · 10 核 · 16 GB · macOS 27.2.1，Release 构建，FFmpeg 8.1，Rust 1.100.0），
测量分两轮（见 `docs/evidence/p2/spike5/logs/session.log`、`REPORT.md` §0/§8）：**解锁轮**
（16:34–16:52，`run_hw.sh` 全矩阵，会话已解锁、显示器 60 Hz、load 5.49 → 1.92）的
decode / offscreen / 60 Hz 模拟播放 / 60 s 长片源 / 上屏 realtime（各只有一个管线解码器），
以及 **seek/multi 修复后轮**（17:17–17:19，`SPIKE_SKIP_SHORT=1 SPIKE_SKIP_LONG=1`，锁屏会话，
load 1.52 → 7.77，28 个无窗口运行，`background_decoders=0`）。锁屏下 60 s 离屏 paced 会被系统
合并计时器（实测 16.6 fps）、`realtime` 触发看门狗，所以这两组沿用解锁轮。测量期间本路不编译，
机器非空载（WindowServer / Edge / Lark 等常驻），每个运行 1 次；日志
`docs/evidence/p2/spike5/logs/spike-a-hw-unlocked.log`、`spike-a-hw-seek-multi.log`；表格由
`docs/evidence/p2/spike5/spike5-tables.py` 对日志逐格核对。完整表、口径与复现命令在
`spikes/a-video-to-gpui/README.md`「硬解（VideoToolbox）与 60 s 不循环片源」。

- **硬件后端真正 engaged**：所有 VideoToolbox 运行 `hw_engaged=yes`、`sw_frames=0`（逐帧按
  `AV_PIX_FMT_VIDEOTOOLBOX` 计数；请求了硬解却拿不到硬件帧会以退出码 3 失败、不出结果行）。
  `VTDecoderXPCService` 的 CPU 只有 0.03–1.11%（39 个硬解运行：非 multi 0.03–0.55%，multi
  0.37–1.11%；系统共享服务，近似读数），进程 CPU 已包含解码 CPU。
- **CPU 与吞吐**（10 s 片源，软解 → 硬解）：只解码 + 颜色转换的进程 CPU 569–705% →
  38–52%；60 Hz 模拟播放 1080p30 27.5–36.6% → 9.2–15.2%、4K30 78.6–89.0% → 34.4–41.3%、
  4K60 155.5–177.0% → 54.5–56.8%；窗口内丢帧率都是 0.000%、0 overrun。
  单路只解码吞吐软解更高（1080p H.264 822 vs 251 fps，软解吃满多核、硬解单路线程在等
  VideoToolbox），但解码 + sws + pack + `paint_image` + 读回的离屏全管线 4K 硬解更快
  （4K30 HEVC 69.0 vs 35.8 fps、4K60 H.264 50.2 vs 36.0、4K60 HEVC 59.8 vs 33.8），进程 CPU
  120–143% vs 547–735%。
- **多路并发**：1/2/4 路全部成功（4 路未触及 VideoToolbox 会话上限；`background_decoders=0`，
  恰好 N 个解码器）；硬解合计吞吐随路数上升（1080p H.264 262 → 632 → 1212 fps，4K H.264
  120 → 249 → 354，4K HEVC 153 → 322 → 356），进程 CPU 只有 9.8–29.5%，峰值 RSS 42–258 MiB；
  软解 1 路就吃满 CPU（709–921%）且多路几乎不涨（1080p H.264 1383 → 1444 → 1424 fps、4K H.264
  404 → 402 → 391、4K HEVC 282 → 323 → 323），4 路时 4K 峰值 RSS 1.40–1.68 GiB vs 硬解
  0.19–0.25 GiB。
- **seek**（裸 FFmpeg seek，20 目标/片）：硬解 seek 调用 0.03–0.07 ms vs 软解 5.4–29.4 ms；
  到目标帧 `reach` p50 硬解更慢：1080p H.264 126 vs 37 ms、HEVC 1080p 77 vs 53、4K H.264
  314 vs 118、HEVC 4K30 186 vs 174、open-GOP 夹具 92 vs 51 ms；进程 CPU 硬解 9.1–13.5% vs
  软解 464–816%；峰值 RSS 39–93 vs 115–452 MiB；10 组 200 目标 0 失败；HEVC 片源（x265
  默认 open-GOP）每片 1 个 `uncovered`（CRA 落点，软硬一致；产品的回退见 §4.1 / issue 17）。
- **60 s 不循环播放**（70 s 片源；码率约是 10 s 片源的 2.5 倍，见 spike README「片源」）：
  离屏 60 Hz 网格 8 个运行全部 30.0 fps、0 overrun、`dropped_window=0`（丢帧率 0.000%，显示
  1799–1801 帧），CPU 硬解 23.3–37.9% vs 软解 42.7–143.9%；上屏 `realtime` 60 s（三个 P1 片源，
  硬解，解锁会话）都是 30.0 fps、`shown=1800 / dropped=0`、窗口活跃 100%、CPU
  22.3 / 36.0 / 37.5%（1080p H.264 / 4K30 H.264 / 4K30 HEVC）。
- **内存**：只解码 10 s 片源峰值 RSS 硬解 79–257 MiB vs 软解 162–540 MiB；离屏 4K 硬解
  454–514 MiB vs 软解 804–860 MiB；60 s 播放硬解 215–582 MiB vs 软解 320–923 MiB；
  seek 39–93 vs 115–452 MiB；multi 42–258 vs 131–1725 MiB。

### 时间线画布（Spike C，2026-12-21，issue 5 ④）

同一台机器，会话**已解锁**（16:31:13 → 16:33:17），`SPIKE_JOBS=4 SPIKE_SECONDS=8 spikes/c-timeline/run_all.sh`
（rc=0；机器非空载，load 2.20 → 2.58）。原始日志 `docs/evidence/p2/spike5/logs/spike-c-timeline.log`，
表格由 `docs/evidence/p2/spike5/spike5-tables.py` 与 `spikes/c-timeline/README.md` 逐格核对。
画布（`spikes/c-timeline`，独立 crate，用与产品时间线相同的 GPUI 原语）：3 视频轨 + 3 音频轨、
500 个片段（整条 344.1 s；normal 视图 60 s 视口跟着播放头滚动，一帧约 93 个可见片段 / 626 quad /
56 条文字；full 视图 500 片段 / 1598 quad），带标尺、片段矩形与标签、filmstrip 示意格、波形示意柱、
字幕行、标记、播放头（每帧拖动）。

| 配置（500 片段，3+3 轨） | 模式 | fps | frame p50 / p95 / max ms | render_to_image p95 ms | 进程 CPU% |
| --- | --- | ---: | --- | ---: | ---: |
| normal | 离屏不限速（含读回） | 416.2 | 0.12 / 0.20 / 0.42 | 3.41 | 75 |
| full | 离屏不限速（含读回） | 355.1 | 0.24 / 0.28 / 0.53 | 2.95 | 77 |
| normal | 离屏 60 Hz 网格 | 60.0 | 0.83 / 1.44 / 2.51 | – | 12 |
| full | 离屏 60 Hz 网格 | 60.0 | 1.15 / 1.92 / 2.86 | – | 13 |
| normal | **live 上屏**（60 Hz 刷新回调） | 60.0 | 0.62 / 1.07 / 1.62 | – | 11 |
| full | **live 上屏** | 60.0 | 0.77 / 1.33 / 2.08 | – | 13 |

1000 片段（余量）：离屏 normal/full p95 0.14 / 0.41 ms，60 Hz 网格 normal 1.37 ms，
live normal 0.98 ms / 60.0 fps（full 视图一帧 3062 quad）。`frame` 是 render 开始到画布画完
（GPUI 布局 + 场景构建 + 文字 shaping），`render_to_image` 是 GPU 渲染 + 像素读回（只在离屏不限速，
测量开销）。**§6 的「500 个片段时拖动播放头 ≥ 50 fps（帧时间 p95 ≤ 20 ms）」满足**（上屏
live 三行 frame p95 1.07–1.33 ms、60.0 fps，窗口活跃 100%、帧间隔 p95 16.69 ms）。离屏数字
不外推成上屏结论；未测：产品真实时间线（P1 落地后同口径复测）、CJK 文字、极端缩放、Windows/Linux。

### 解锁会话复测（2026-12-21）：Spike B `live` 的 60/30 Hz（issue 22 残余）与 Spike A 软解 60 s 上屏（issue 5 补全）

同一台机器（Mac16,12 · Apple M4 · 10 核 · 16 GB · macOS 27.2.1，Release 构建，FFmpeg 8.1，Rust 1.100.0），
会话**已解锁**（每轮前后 `CGSSessionScreenIsLocked` 都不存在），默认输出设备是内置「MacBook Air扬声器」
（48000 Hz · 2 ch；latency 7.58 ms = buffer 256 + device 60 + safety 48 帧；**不是** ToDesk Virtual Audio，
测量没有切换默认设备），机器非空载、测量期间本路不编译（每轮 load 见日志）。用 issue 22 之后按实测帧间隔
中位数的一半推导 lead 的二进制跑 `--mode live --seconds 60 --warmup 5` 共 5 次（r1 被看门狗按期限结束、
`measured 0.00 s`、退出码 2、无结果行；r2–r5 是 60.0 s 窗口）。证据：`docs/evidence/p2/unlocked11/REPORT.md` §1、
`docs/evidence/p2/unlocked11/logs/spike-b-live-r{1..5}.log`；表由 `docs/evidence/p2/wave4-tools/check-spike-tables.py`
逐格核对。

| 轮次 | 刷新状态 | 帧数 | lead ms（来源） | mean | p95 | max | drift |
| --- | --- | ---: | --- | ---: | ---: | ---: | ---: |
| r5 | 60 Hz | 3600 | 8.33 (measured) | +8.27 | 8.31 | 8.32 | +0.01 |
| r3 | 30 Hz | 1800 | 16.66 (measured) | +16.50 | 16.62 | 16.65 | +0.03 |
| r2 | 60 Hz，漏刷新 | 2671 | 8.34 (measured) | +10.99 | 16.60 | 16.64 | +8.36 |
| r4 | 60 Hz，漏刷新 | 2820 | 8.33 (measured) | +10.51 | 16.62 | 16.65 | +8.36 |

（单位 ms；mean 带符号，p95/max 是 |误差|，drift = 末十分之一均值 − 初十分之一均值；四行 `live_lead_source`
都是 `measured`，回调 jitter p95 0.016–0.020 ms。）

- **干净的 60 Hz 轮（r5）**：每拍一帧 3600 帧，lead 自动取到 8.33 ms（16.67/2），mean +8.27（lead − 0.06）、
  |e| p50 8.29 / p95 8.31 / p99 8.32 / max 8.32、drift +0.01 ms——误差贴着帧中点，与 12-19 那轮固定 4.17 ms
  lead（mean +4.02）不是同一口径。
- **干净的 30 Hz 轮（r3）**：1800 帧（interval p50 33.33 ms），lead 16.66 ms（33.33/2），mean +16.50（lead − 0.17）、
  p95 16.62、max 16.65、drift +0.03 ms——issue 22 的 30 Hz 分支第一次在 60 s 上屏测量里实测到。
- **r2 / r4**：60 Hz 但窗口内约五分之一的拍被跳过（2671 / 2820 帧，interval p95 ≈ 33.4 ms），误差双峰
  （p50 ≈ 8.3、p95 ≈ 16.6 ms），drift 8.36 ms 是漏拍分布在首末十分之一造成的、不是时钟漂移；刷新回调被跳过时
  单帧误差可到一帧（16.7 ms）。漏拍原因未定位。30 Hz 状态的外部原因仍未查（issue 43）。

**Spike A 软解 60 s 上屏 `realtime`（issue 5 ①/③ 补全）**：spike5 的上屏 `realtime` 60 s 只有 VideoToolbox；
2026-12-21 解锁会话用同三个 70 s 片源补了软件解码（`--hwaccel software --mode realtime --seconds 60 --warmup 2`，
每片 1 次，load 3.56→2.69 / 2.69→2.53 / 2.53→3.42；日志 `docs/evidence/p2/unlocked11/logs/spike-a-soft-live-*.log`；
完整表在 spike A README「软解 60 s 上屏」）：

| 片源 | 刷新回调 fps | interval p50 ms | 窗口活跃 | 显示帧率 | 进程 CPU% | 每帧 CPU ms | shown / received / dropped | lateness p50 / p95 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| h264-1080p30-70s | 32.98 | 33.33 | 0.18 | 29.98 | 41 | 13.6 | 1799 / 1862 / 1 | 0.8 / 1.0 / 1.2 |
| h264-4kp30-70s | 30.38 | 33.33 | 0.03 | 30.00 | 123 | 41.1 | 1800 / 1862 / 0 | 31.5 / 31.6 / 31.7 |
| hevc-4kp30-70s | 30.37 | 33.33 | 0.03 | 30.00 | 143 | 47.8 | 1800 / 1862 / 0 | 15.4 / 15.4 / 15.6 |

- 三次都是解锁会话的真窗口（`timed_out=false`、`never_painted=false`），但**实测刷新回调约 30 Hz**
  （`vsync_fps` 30.4–33.0、`interval` p50 33.33 ms；`refresh_hz` 字段仍报显示器 60 Hz），且**窗口不是 key/前台窗口**
  （`window_active_ratio` 0.03–0.18，前台是别的应用）——**不是** spike5 硬解 60 s 行的 60 Hz / `window_active_ratio=1.0`
  口径，不能直接并排。30 Hz 刷新下三个片源都稳在 30.0 fps（窗口内丢帧 0–1 帧），CPU 41 / 123 / 143%、
  每帧 CPU 13.6 / 41.1 / 47.8 ms（整进程、窗口内、一核 = 100%），与 spike5 软解离屏 60 Hz 模拟同量级
  （42.7 / 125.6 / 143.9%）。**60 Hz 刷新下的软解 60 s 上屏本轮没有拿到**（焦点被别的应用抢回；把 spike 窗口设为
  frontmost 的试跑里 `interval` p50 回到 16.67 ms，但焦点不能保持，混跑未作为结果）。

## 6. 分期路线图与可度量验收标准

每期的「完成」都要求：行为达成 + 四门禁全绿 + 证据入库 + 未验证项写明（`AGENTS.md` §10）。
P1 的数字验收之前先做四项前置，顺序见表后。
性能类指标统一在 Release 构建、同一台基准机器、**未锁屏**会话下测，命令写进对应 spike 或 `scripts/`。

| 期 | 范围 | 可度量验收标准 |
| --- | --- | --- |
| **P0（本期）** | 脚手架、章程、参照映射、架构文档、性能 spike、独立评审 | `scripts/gates.sh` 四项退出码 0；`editroom-app` 开窗并渲染出非空白帧（证据图入库）；Spike A/B 有可复现的数字；四类独立评审各有结论 |
| **P1** | 导入 / 播放 / 时间线 / 裁剪 / 导出 | **导入**：MP4、MOV、MKV、WebM、MXF 各至少 1 个样本可打开；10 秒 4K 片探测 < 200 ms；首屏缩略图 < 500 ms。**播放**：1080p30 H.264 与 4K30 H.264/HEVC（硬解）各播 60 秒，丢帧率 < 0.5%；音频为主时钟，60 秒同步误差 \|e\| p95 ≤ 1 帧（60 Hz 下 16.7 ms），首末 5 秒均值差 ≤ 5 ms。**时间线**：≥ 3 视频轨 + 3 音频轨；500 个片段时拖动播放头 ≥ 50 fps（帧时间 p95 ≤ 20 ms）。**裁剪**：分割、波纹删除、闭合间隙、分离音频；撤销 ≥ 50 步，每步 < 16 ms。**导出**：1080p30 H.264 导出 ≥ 2× 实时（硬件编码）；`ffprobe` 可读；−14 LUFS 目标实测 ±1 LU，真峰值 ≤ −1 dBTP；工程文件与原版 JSON 互读（3 个样本工程） |
| **P2** | 调色 / 转场 / 变速 / 叠加 | **合成器**：3 层 4K 叠加 + LUT + 变换实时播放 ≥ 30 fps 无丢帧；10 种混合模式对 CPU 参考实现 PSNR ≥ 40 dB。**调色**：曝光 / 对比 / 白平衡 / 饱和度、`.cube` LUT、内置 looks，与原版同参数输出 ΔE2000 平均 ≤ 2（50 帧样本）。**转场**：叠化、黑场、划像，边界帧误差 ≤ 1 帧。**变速**：0.1×–8× + 速度曲线，音调保持（变速 2× 时基频误差 < 1%）。**叠加**：ProRes 4444 与 HEVC alpha 正确合成（alpha 渐变误差 ≤ 2/255）。**倒放**：10 秒 4K 片倒放准备 < 2 秒 |
| **P3** | 音频 + 内容搜索 | **音频**：多轨混音、独奏 / 静音、电平表（与离线测量误差 ≤ 0.5 dB）、波形；3 段 EQ + 低切（幅频响应与设计值误差 ≤ 0.5 dB）；响度拉平（片段间 LUFS 极差 < 1 LU）。**搜索**：场景标签在 50 个人工标注样本上准确率 ≥ 80%；转写在 1 分钟中英文样本上 WER ≤ 15%；后台索引速度 ≥ 5× 实时。**Voice Isolation**：仅 macOS 可用时提供，其它平台在 UI 中标明不可用 |
| **P4** | Magic / MCP | **本地规划器**：20 条固定提示词的测试集，生成的计划与期望一致 ≥ 18 条；每条 < 200 ms。**MCP**：约 50 个工具；`initialize` / `tools/list` / `tools/call` 协议测试全过；只绑 `127.0.0.1` 且校验 `Host` / `Origin`；非导出类工具调用 < 50 ms；每次代理编辑是独立的一步撤销。**外部 AI**：做成默认关闭的可选插件，不内置任何付费服务调用 |

**P1 的前置顺序**（评审 D-7）：下面四件事 Phase 0 都没有做，而 P1 的数字验收依赖它们，所以排在数字验收之前，按这个顺序做：
① U1 上屏补测——在解锁会话里跑两个 spike 的上屏模式，拿到帧率与同步误差的基线；
② U2 音频延迟的物理校准——它决定「同步误差」该怎么量（Spike B 的指标对常量偏差不敏感，§4.4）；
③ 硬解 spike——FFmpeg 的 VideoToolbox 后端：seek、多路解码、丢帧率，对照 §5 的软解基线；
④ 时间线画布 spike（R4）——500 个片段下的帧时间。
验收用的片源换成 ≥ 60 s、不循环的（Phase 0 的片源只有 10 s，循环处要重新打开文件）。

**前置进度（2026-12-21，`team/spike5`；issue 5）**：① 上屏补测完成（§5「上屏（2026-12-19 解锁会话补测）」）；
② 音频延迟的物理校准仍未做（§9 U2、issue 3，需要物理设备 / 人工）；③ 硬解 spike 完成
（§5「硬解（VideoToolbox）与 60 s 不循环片源」、`spikes/a-video-to-gpui/README.md`、
`docs/evidence/p2/spike5/`）；④ 时间线画布 spike 完成（§5「时间线画布（Spike C）」、
`spikes/c-timeline/README.md`）；验收片源已换成 70 s 不循环（`gen_media.sh --long`，60 s 播放
走不到片尾；§5「硬解…」）。因此 P1 的「硬解 60 秒播放丢帧率 < 0.5%」与「500 个片段拖动播放头
≥ 50 fps（帧时间 p95 ≤ 20 ms）」已有实测基线；② 未做意味着音画绝对对齐的物理口径仍未校准，
P1 音频验收的「同步误差」仍只能按 §4.4 的口径读，须在 P1 数字验收前补做。


## 7. 明确跨平台做不到的，以及回退

| 能力 | 原版依赖 | 为什么做不到 | 回退方案 |
| --- | --- | --- | --- |
| Local Magic 的意图理解 | FoundationModels（Apple Intelligence） | 系统内置模型，非 Apple 平台没有 | 规则规划器（原版 `Local*` 文件本身就是规则）；可选本地 LLM（`llama-cpp-2`，MIT），不接付费云 |
| Voice Isolation | `AVAudioUnit` 语音隔离 | Apple 私有模型 | 开源人声分离离线分轨，或仅 macOS 提供该功能 |
| MetalFX 超分 | MetalFX | Apple GPU 专用 | 导出放大用 Lanczos；可选 FSR 1.0（MIT 着色器） |
| 场景标签 / 人脸 / 美学评分 | Vision | 系统模型 | ONNX Runtime 或 `candle` + 开源模型；没有模型时不提供内容搜索 |
| 逐词转写 | Speech | 系统语音识别 | whisper.cpp |
| 自动更新 | Sparkle | macOS 专用 | `self_update` + 各平台包格式（MSIX / Inno、Flatpak / AppImage） |
| GPUI `surface` 零拷贝 | `CVPixelBuffer` | 只有 macOS/iOS 有 `paint_surface` | Windows / Linux 走 CPU 上传，P2 评估子窗口交换链或给 GPUI 提补丁 |
| 沙盒安全书签 | AppKit | macOS 沙盒机制 | 其它平台用普通路径 |

## 8. 许可证义务

| 组件 | 许可 | 义务与做法 |
| --- | --- | --- |
| editroom-rs 自身代码 | MIT | 保留版权声明；原版 Editroom 也是 MIT，移植其逻辑时在文件头注明来源 |
| FFmpeg 库（`libavcodec`、`libavformat`、`libavutil`、`swscale`、`swresample`） | LGPL-2.1+ | **动态链接**（现状）或独立进程：用户可自行替换 FFmpeg；分发时附 LGPL 文本、版权声明与 FFmpeg 源码获取方式（原版 `Vendor/ffmpeg/README.md` 的做法） |
| **不能启用的部分** | GPL / non-free | `--enable-gpl`（libx264、libx265、libvmaf、libpostproc 等）、`--enable-nonfree`。**注意：Homebrew 的 ffmpeg 是 `--enable-gpl` 构建**（本机 `ffmpeg -version` 可见 libx264 / libx265 / libvmaf）。开发期动态链接它没有把 GPL 代码并入本仓库，但**发布包必须换成本仓库自己构建的 LGPL 版 FFmpeg**（参照原版 `scripts/build-ffmpeg.sh`：不开 GPL / non-free） |
| 测试片源 | — | Spike A 的片源是用 Homebrew ffmpeg（含 libx264 / libx265）**生成**的测试数据，不是链接进来的代码，也不入库（`.media/` 被忽略） |
| GPUI（`gpui`、`gpui_platform` 及其平台 crate） | Apache-2.0 | 保留 NOTICE 与版权声明；无 copyleft 义务 |
| cpal | Apache-2.0 | 同上 |
| FFmpeg 的 Rust 绑定 `ffmpeg-next 9.1.0`、`ffmpeg-sys-next 9.1.1` | WTFPL | 无署名义务；随发布物分发时列出即可 |
| 其余直接依赖：`image`（MIT OR Apache-2.0）、`anyhow`、`libc`、`smallvec`、`log`（均为 MIT OR Apache-2.0） | 宽松许可 | 发布前用 `cargo license` 一类的工具对全量依赖树再核一遍，生成第三方声明 |
| `editroom-project` 的直接依赖：`serde 1.0.230`、`serde_json 1.0.157`、`uuid 1.29.3`、`unicode-normalization 0.1.26`（`(MIT OR Apache-2.0) AND Unicode-3.0`；无 build script、纯 Rust；其 `tinyvec` 已在 lockfile 中） | 宽松许可 | 版本用 `=` 钉死（`crates/editroom-project/Cargo.toml`）；生态里使用最广的 JSON/UUID 基础库，持续维护；uuid 开 `v4`（拉入 `getrandom`，Apache-2.0/MIT） |
| 专利 | — | H.264 / H.265 / AAC 涉及专利池许可，属发布方责任，本文不构成法律意见 |

## 9. 风险与未验证

| # | 事项 | 影响 | 计划 |
| --- | --- | --- | --- |
| U1 | ~~真实上屏的同步与帧率没测到~~ **已补测（2026-12-19 解锁会话）**：Spike A `realtime` 四档 30.0 fps、`max` 1080p 60.0 / 4K 58.4–58.5 fps、`upload` 60.0 fps；Spike B `live` 60 Hz 逐拍 3600 帧，mean +4.02 ms（含 4.17 ms 设计 lead，当时为固定缺省；issue 22 后缺省为实测帧间隔中位数的一半，见 `spikes/b-audio-sync/README.md`）、p95 4.14 ms、drift −0.12 ms。见 §5「上屏（2026-12-19 解锁会话补测）」与 `docs/evidence/p2/wave3-onscreen/REPORT.md`。**仍未验证**：每个运行只有 1 次、机器非空载；显示管线固有延迟（`nextDrawable`/present + 一帧在屏停留）没有测；ProMotion 帧节奏没有测；锁屏轮次的离屏数字仍不能外推成上屏结论 | P1 的「丢帧率 / 同步误差 p95 ≤ 1 帧」已有上屏基线可用 | **2026-12-21 解锁复测**（`docs/evidence/p2/unlocked11/REPORT.md` §1–§2）：Spike B `live` 60 s 在 issue 22 的实测 lead 下拿到干净 60 Hz 轮（r5：3600 帧，lead 8.33 ms，mean +8.27、p95 8.31、drift +0.01 ms）与 30 Hz 轮（r3：1800 帧，lead 16.66 ms，mean +16.50、p95 16.62、drift +0.03 ms），另两轮 60 Hz 漏刷新（2671/2820 帧、单帧误差到 16.6 ms）；输出设备是内置 MacBook Air扬声器（latency 7.58 ms）；Spike A 软解 60 s 上屏 `realtime` 三个 P1 片源在 30 Hz 刷新回调 / 窗口非前台（`window_active_ratio` 0.03–0.18）下都是 30.0 fps、丢帧 0–1，CPU 41 / 123 / 143%——60 Hz 刷新下的软解上屏没有本轮数据；剩余项随 P1 的重复测量补齐（多轮出入、显示延迟、漏刷新原因）；解锁状态下直接跑两个 spike 的 `run_all.sh` 复现 |
| U2 | **音频输出延迟的绝对值没有物理验证**：7.58 ms 来自 CoreAudio 属性（2026-12-20 已在内置扬声器上用设备时钟 `live` 实测 mean +3.88 ms、drift +0.02 ms，latency 7.58 ms 取自 CoreAudio 属性，`docs/evidence/p2/wave4-avsync-builtin/`；仍未做物理校准、无耳听验证，且该轮刷新回调为 30 Hz、lead 固定 4.17 ms——issue 22 之前的固定缺省，现缺省为实测帧间隔中位数的一半），2026-12-21 解锁复测用的就是内置扬声器（默认输出本来就是它，未切换；latency 7.58 ms = 364 帧属性读数），30 Hz 与 60 Hz 的干净轮 lead 实测 16.66 / 8.33 ms、误差贴着 lead；仍是属性读数，无耳听/物理校准。换设备（蓝牙 150–300 ms）要重新读；Windows / Linux 上设备延迟和安全偏移目前按 0 计（§4.4）。Spike B 的同步误差对时钟模型的常量偏差不敏感，所以「p95 2 ms」说的是抖动，不是绝对对齐 | 音画常量偏移可能差一个缓冲（±5 ms） | P1：用虚拟音频设备或手机录像做一次端到端校准；补 WASAPI / ALSA 的延迟查询 |
| U3 | Windows / Linux 全部未验证（没有机器） | 硬解、字体、窗口行为都可能不同；Linux 需要的 `x11` / `wayland` 特性（`AGENTS.md` §11 第 7 条）只按 GPUI 源码核对过 | P1 结束前在两台机器上各跑一遍门禁与 Spike A |
| R1 | GPU 合成器（P2）是最大的移植风险：原版 478 行的 `AVVideoCompositing` + CoreImage 要换成自研管线 | P2 排期 | P1 期间先做 wgpu / Metal 的 LUT + 混合模式原型 spike |
| R2 | GPUI 0.3.0 仍是 pre-1.0，每个版本都可能破坏 API | 升级成本 | 版本钉死；升级当作独立任务，先跑 spike 与门禁 |
| R3 | Windows / Linux 的零拷贝显示路径需要 GPUI 暴露设备或图集接口 | 这两个平台可能长期停在 CPU 上传 | P2 评估「子窗口交换链」与「向 GPUI 提 PR」 |
| R4 | ~~时间线画布性能：GPUI 里画上千个片段没测过~~ **已测（2026-12-21，Spike C，§5）**：3 视频轨 + 3 音频轨、500 个片段、拖动播放头，live 上屏 `frame` p95 1.07–1.33 ms（60.0 fps，窗口活跃 100%），离屏 p95 0.20–0.28 ms、60 Hz 网格 1.44–1.92 ms，全部满足 p95 ≤ 20 ms；1000 个片段也测了（full 视图 3062 quad，p95 0.41 ms 离屏 / 1.37 ms 网格）。**未验证**：产品时间线（P1 实现后用同一口径复测；spike 是模拟画布、同一组 GPUI 原语）、CJK 文字、极端缩放、Windows/Linux | 交互流畅度 | P1 数字验收的「500 个片段 ≥ 50 fps」已有基线；P1 时间线落地后用 `spikes/c-timeline/` 同口径复测 |
| R5 | 跨平台字体与文本排版（标题、字幕）与原版 CoreText 不一致 | 导出像素对齐 | P1 末评估 `cosmic-text` / `swash` |
| R6 | 帧缓冲没有池化：spike 每帧新分配一块 BGRA（4K 33 MB），4K60 下约 2 GB/s 的分配器流量没有单独计量（评审 A-8） | P1 播放器的帧率与抖动 | P1 播放器的前置项：按分辨率分档的帧池，帧不再被引用时归还；量出分配器开销 |
| R7 | 硬解只在 macOS 的 VideoToolbox 上实测（§5）：D3D11VA / DXVA2 / VAAPI / NVDEC 没有机器；spike 未逐帧比对硬解与软解像素（产品 `editroom-media` 的测试有 PSNR ≥ 40 dB 比对）；`VTDecoderXPCService` 的 CPU 是系统共享服务的近似读数（实测 0.03–1.11%） | P1 多平台硬解 | 在 Windows / Linux 机器上跑硬解 spike 与 PSNR 比对（并入 U3）；P1 播放器切换后端时跑同一组测试 |
