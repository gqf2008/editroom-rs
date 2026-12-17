# ARCHITECTURE — editroom-rs

> 状态：Phase 0（2026-12-17）。本文写的是**已经验证的事实**与**据此做的设计决定**；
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

节目监视器（program monitor）有三种显示路径，按平台与场景选：

| 路径 | 机制 | 拷贝次数 | 用途 |
| --- | --- | --- | --- |
| **A. CPU 上传（全平台）** | 解码 → `sws_scale` 转 BGRA → `RenderImage` → `paint_image` | YUV→BGRA 一次 + CPU→GPU 一次 | 缩略图、胶片条、**软解回退**、Linux/Windows 的默认路径 |
| **B. 原生 Metal 视图（macOS 首选）** | `NativeView` 里放自有的 `CAMetalLayer`/`MTKView`；VideoToolbox 解出 `CVPixelBuffer` → IOSurface 直接当纹理（`CVMetalTextureCache`）→ 自有着色器做 YUV→RGB、色彩空间、HDR 色调映射、LUT | **0 次**（统一内存） | 节目监视器、全屏播放；叠加物（安全框、变换手柄、字幕）由 GPUI 画在上面 |
| **C. GPUI `surface` 原语** | `paint_surface`，零拷贝 | 0 次 | 只适合「NV12 全范围 + BT.601」的素材；编辑器需要正确的 BT.709/2020、limited range、HDR，**不作为产品路径**。可作为向上游提 PR 的起点 |

Windows / Linux 的零拷贝（D3D11 解码纹理与 GPUI 的 D3D11 设备共享、VAAPI 的 dmabuf 导入 wgpu）需要 GPUI 暴露设备或图集接口，目前没有公开 API；
P1 先用路径 A，P2 评估「子窗口交换链」与「给 GPUI 提补丁」两个办法（§9 R3）。

### 3.3 UI 结构（P1 的落地方式，尚未实现）

- 一个根视图 `Workspace`：左侧媒体库（`LibraryView`）、中间监视器（路径 B 的洞 + GPUI 叠加）、右侧检查器、底部时间线。
- 时间线画布是一个自绘元素（`canvas` + `paint_quad` / `paint_path`），对应原版 2 510 行的 `TimelineCanvas.swift`；
  片段很多时用视口裁剪（只画可见行与可见时间窗）。P1 验收里有「500 片段下拖动播放头 ≥ 50 fps」这一条。
- 编辑状态放在 `Entity<Project>` 与一个命令栈里；视图只读模型、通过 `Action` 发命令（对应原版 `EditorModel` 的 `mutate / commitLive / undo`）。
- 键盘：GPUI `KeyBinding` + `Action`，可编辑快捷键存进工程设置（对应 `App/Shortcuts.swift`）。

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
/// 解码输出的一帧。像素要么在平台 GPU 表面上，要么在系统内存里。
pub enum FrameStorage {
    /// macOS CVPixelBuffer(IOSurface) / Windows ID3D11Texture2D(NV12) / Linux VASurface 或 dmabuf。
    Platform(PlatformSurface),          // 不透明、Send + Sync、引用计数
    /// 系统内存里的 YUV（软解，或硬解回读）。
    System(PooledYuvFrame),             // 帧池里的一格，避免每帧分配
}

pub trait VideoDecoder: Send {
    fn open(&mut self, stream: &VideoStreamInfo, prefs: &DecodePrefs) -> Result<(), DecodeError>;
    fn send_packet(&mut self, packet: &[u8]) -> Result<(), DecodeError>;
    /// Ok(NeedInput) | Ok(Frame) | Ok(Eof)；分辨率 / 参数集变化返回 Err(Reconfigure)。
    fn receive_frame(&mut self, slot: &mut FrameSlot) -> Result<FrameStatus, DecodeError>;
    fn flush(&mut self) -> Result<(), DecodeError>;
}

pub enum Backend { VideoToolbox, D3D11Va, Dxva2, Vaapi, NvidiaCuvid, Software }

/// 启动时探测一次：每个后端对「编码格式 × profile × 位深 × 分辨率」的支持度。
pub struct DecoderRegistry { /* 按 (codec, profile, bit_depth) 给出有序的后端列表，最后一定是 Software */ }
```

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
  好处是 seek / 容器 / extrada 全部复用同一套 FFmpeg 代码。**P1 先走 FFmpeg 的 VideoToolbox 后端，不行再上 VT 直连。**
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

Phase 0 实测的是路径 A 的代价（§5）：1080p 每帧 CPU 侧约 1.8 ms、4K 约 6–9 ms（`sws + pack + paint_image`，Release，M4）。
结论与计划：

1. **P1 用路径 A 就能跑 1080p30 与 4K30 的软解播放**（Spike A：4K 在 30 fps 定时网格上 29.6–29.7 fps，360 次刷新里 4–5 次没有新帧可画，没有一帧超时），
   但 4K60 或多轨叠加不够，必须上路径 B。
2. **macOS 路径 B**：`NativeView` + 自有 Metal 管线。VideoToolbox 输出的 `CVPixelBuffer` 通过 `CVMetalTextureCache` 零拷贝变纹理；
   合成、调色、LUT、色调映射都在这条管线里做（也就是原版 `TimelineCompositor` 的活）。
3. **消除 `pack` 这一次拷贝**：让 sws 直接写进 GPUI 持有的缓冲（用 `av_buffer_create` 把 `Vec<u8>` 包成 `AVBufferRef`），可省 1080p 0.55 ms / 4K 2.4 ms。
4. **缩略图 / 胶片条** 永远走路径 A，但降到小尺寸（原版刮擦帧是 480 px JPEG）。

### 4.4 cpal 音频与音画同步（Spike B 已验证）

- 输出：`cpal = 0.18.2`（CoreAudio / WASAPI / ALSA）。本机默认输出 48 kHz / 2 声道 / F32，请求 256 帧一个回调。
- **音频回调里不能等锁、不能分配内存**：回调只做两次原子写（帧数、时刻），统计走 `try_lock`，拿不到就跳过（Spike B 的 `Clock`）。
- **声音是主时钟**：输出回调记录「这一刻」和「已交给设备的帧数」，画面在任何线程都能问「时刻 X 听到的是时间线第几秒」：

  ```text
  submitted(X) = 上次回调后的帧数 + (X − 上次回调时刻) × 采样率
  heard(X)     = submitted(X) − 缓冲帧数 − 设备延迟 − 安全偏移      （后三项来自 CoreAudio 属性，单位：帧）
  ```

  回调之间按名义采样率外推，每次回调重新锚定，所以设备时钟快慢一点也不会让音画漂移。
- 延迟三项必须用 **输出作用域** 读（`kAudioDevicePropertyLatency`、`kAudioDevicePropertySafetyOffset` 用 Global 作用域会报 `'who?'`），
  默认输出设备的选择器是 `'dOut'`（不是 `'dout'`）。本机：256 + 60 + 48 = 364 帧 = 7.58 ms。
- 实测（60 s，定时模式）：同步误差均值 −0.1 ms，|误差| p95 约 2 ms，无漂移；音频回调间隔的抖动 p95 约 0.01 ms（见 Spike B README）。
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
FFmpeg 8.1（`libavcodec 62.28.100`），Rust 1.100.0。**会话处于锁屏状态**：GPUI 的窗口刷新回调在锁屏时不触发，
所以下面的 GPUI 数字都是「离屏模式」——同一套 GPUI 布局、绘制、`paint_image` 上传和 Metal 渲染代码，
只是由定时器或紧凑循环驱动，并用 `Window::render_to_image` 读回，不等显示器刷新。真实上屏（按刷新对齐）的数字见 §9 U1。

片源：10 秒，30 fps，yuv420p BT.709，上半 `testsrc2`、下半 `mandelbrot`，GOP 60。
完整命令、原始输出和复现方法见 `spikes/a-video-to-gpui/README.md` 与 `spikes/b-audio-sync/README.md`；
一轮完整运行的输出在 `docs/evidence/spike-a-run.log`、`docs/evidence/spike-b-run.log`。

| 片源 | 只解码（fps / 进程 CPU%） | GPUI 全管线离屏、不限速（fps / CPU%） | GPUI 全管线离屏、30 fps 网格（fps / CPU%） |
| --- | ---: | ---: | ---: |
| H.264 1080p（13.2 Mbps） | 1016 / 736% | 155 / 533% | 30.0 / 118% |
| HEVC 1080p（11.7 Mbps） | 774 / 636% | 149 / 637% | 30.0 / 113% |
| H.264 4K（44.0 Mbps） | 235 / 615% | 55 / 671% | 29.6 / 332% |
| HEVC 4K（40.5 Mbps） | 212 / 728% | 53 / 784% | 29.6 / 407% |
| 只有 GPUI（合成帧 1080p，不解码） | — | 248 / 83% | — |
| 只有 GPUI（合成帧 4K，不解码） | — | 94 / 85% | — |

CPU% 以一个核为 100%，整机是 1000%。「30 fps 网格」= 定时器每 33.3 ms 出一帧，是锁屏下最接近真实播放的测法。
同一个矩阵跑了四轮（后三轮的输出在 `docs/evidence/earlier-runs/`）：同一档的帧率出入不超过 4%，CPU% 不超过 6%。

每帧耗时（p50，ms，Release）的量级，足够做设计判断：

| 阶段 | 1080p | 4K |
| --- | ---: | ---: |
| `sws_scale` YUV420P → BGRA（解码线程） | 0.4–0.5 | 1.4–1.8 |
| `pack`（按 stride 打包成紧凑缓冲，解码线程） | 0.55–0.6 | 2.3–2.6 |
| `paint_image`（GPUI：建专用纹理 + CPU → GPU 拷贝，UI 线程） | 0.9–1.1（合成帧 0.78） | 4.4–5.0（合成帧 2.9） |
| GPUI 整帧（render → paint 结束，UI 线程） | 0.9–1.1 | 4.5–5.0 |
| `render_to_image`（GPU 渲染 + 读回，只有离屏测量才有） | 5.2–6.2 | 12.3–13.1 |

读法：4K30 时 UI 线程每 33.3 ms 里只忙约 5 ms，余量很大；吃 CPU 的是解码（约 5–7 个核）和颜色转换。
也就是说**软件路径的 4K30 播放可行，4K60 与多轨叠加不可行**，那需要硬解（省掉解码的核）和零拷贝显示（省掉 sws / pack / 上传）。

音画同步（Spike B，60 秒，定时模式，WAV / AAC-MP4 / AAC-ADTS 三组）：播放头时刻与「帧完成那一刻听到的时刻」之差
均值 -0.2 ms，|误差| 中位数 0.5–0.6 ms、p95 2.1–2.2 ms、p99 3.0–3.1 ms；
首末十分之一窗口的均值差 ≤ 0.05 ms（无漂移）；音频回调间隔的抖动 p95 0.01 ms、最大 0.06 ms。
这是管线自己的精度，不含显示管线，细节与口径见 Spike B 的 README。

## 6. 分期路线图与可度量验收标准

每期的「完成」都要求：行为达成 + 四门禁全绿 + 证据入库 + 未验证项写明（`AGENTS.md` §10）。
性能类指标统一在 Release 构建、同一台基准机器、**未锁屏**会话下测，命令写进对应 spike 或 `scripts/`。

| 期 | 范围 | 可度量验收标准 |
| --- | --- | --- |
| **P0（本期）** | 脚手架、章程、参照映射、架构文档、性能 spike、独立评审 | `scripts/gates.sh` 四项退出码 0；`editroom-app` 开窗并渲染出非空白帧（证据图入库）；Spike A/B 有可复现的数字；四类独立评审各有结论 |
| **P1** | 导入 / 播放 / 时间线 / 裁剪 / 导出 | **导入**：MP4、MOV、MKV、WebM、MXF 各至少 1 个样本可打开；10 秒 4K 片探测 < 200 ms；首屏缩略图 < 500 ms。**播放**：1080p30 H.264 与 4K30 H.264/HEVC（硬解）各播 60 秒，丢帧率 < 0.5%；音频为主时钟，60 秒同步误差 \|e\| p95 ≤ 1 帧（60 Hz 下 16.7 ms），首末 5 秒均值差 ≤ 5 ms。**时间线**：≥ 3 视频轨 + 3 音频轨；500 个片段时拖动播放头 ≥ 50 fps（帧时间 p95 ≤ 20 ms）。**裁剪**：分割、波纹删除、闭合间隙、分离音频；撤销 ≥ 50 步，每步 < 16 ms。**导出**：1080p30 H.264 导出 ≥ 2× 实时（硬件编码）；`ffprobe` 可读；−14 LUFS 目标实测 ±1 LU，真峰值 ≤ −1 dBTP；工程文件与原版 JSON 互读（3 个样本工程） |
| **P2** | 调色 / 转场 / 变速 / 叠加 | **合成器**：3 层 4K 叠加 + LUT + 变换实时播放 ≥ 30 fps 无丢帧；10 种混合模式对 CPU 参考实现 PSNR ≥ 40 dB。**调色**：曝光 / 对比 / 白平衡 / 饱和度、`.cube` LUT、内置 looks，与原版同参数输出 ΔE2000 平均 ≤ 2（50 帧样本）。**转场**：叠化、黑场、划像，边界帧误差 ≤ 1 帧。**变速**：0.1×–8× + 速度曲线，音调保持（变速 2× 时基频误差 < 1%）。**叠加**：ProRes 4444 与 HEVC alpha 正确合成（alpha 渐变误差 ≤ 2/255）。**倒放**：10 秒 4K 片倒放准备 < 2 秒 |
| **P3** | 音频 + 内容搜索 | **音频**：多轨混音、独奏 / 静音、电平表（与离线测量误差 ≤ 0.5 dB）、波形；3 段 EQ + 低切（幅频响应与设计值误差 ≤ 0.5 dB）；响度拉平（片段间 LUFS 极差 < 1 LU）。**搜索**：场景标签在 50 个人工标注样本上准确率 ≥ 80%；转写在 1 分钟中英文样本上 WER ≤ 15%；后台索引速度 ≥ 5× 实时。**Voice Isolation**：仅 macOS 可用时提供，其它平台在 UI 中标明不可用 |
| **P4** | Magic / MCP | **本地规划器**：20 条固定提示词的测试集，生成的计划与期望一致 ≥ 18 条；每条 < 200 ms。**MCP**：约 50 个工具；`initialize` / `tools/list` / `tools/call` 协议测试全过；只绑 `127.0.0.1` 且校验 `Host` / `Origin`；非导出类工具调用 < 50 ms；每次代理编辑是独立的一步撤销。**外部 AI**：做成默认关闭的可选插件，不内置任何付费服务调用 |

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
| GPUI | Apache-2.0 | 保留 NOTICE；无 copyleft 义务 |
| cpal | Apache-2.0 | 同上 |
| 专利 | — | H.264 / H.265 / AAC 涉及专利池许可，属发布方责任，本文不构成法律意见 |

## 9. 风险与未验证

| # | 事项 | 影响 | 计划 |
| --- | --- | --- | --- |
| U1 | **真实上屏的同步与帧率没测到**：验证时会话锁屏，GPUI 不给刷新回调，`screencapture` 也失败。vsync 对齐的播放、显示管线延迟、ProMotion 下的帧节奏都只有设计没有数据 | P1 的「丢帧率 / 同步误差 p95 ≤ 1 帧」验收必须在解锁会话里补测 | P1 第一周：解锁状态下跑 `--mode realtime/max/upload` 与 `--mode live` |
| U2 | **音频输出延迟的绝对值没有物理验证**：7.58 ms 来自 CoreAudio 属性，换设备（蓝牙 150–300 ms）要重新读；「听到」的时刻没有用录音回路验证 | 音画常量偏移可能差一个缓冲（±5 ms） | P1：用虚拟音频设备或手机录像做一次端到端校准 |
| U3 | Windows / Linux 全部未验证（没有机器） | 硬解、字体、窗口行为都可能不同 | P1 结束前在两台机器上各跑一遍门禁与 Spike A |
| R1 | GPU 合成器（P2）是最大的移植风险：原版 478 行的 `AVVideoCompositing` + CoreImage 要换成自研管线 | P2 排期 | P1 期间先做 wgpu / Metal 的 LUT + 混合模式原型 spike |
| R2 | GPUI 0.3.0 仍是 pre-1.0，每个版本都可能破坏 API | 升级成本 | 版本钉死；升级当作独立任务，先跑 spike 与门禁 |
| R3 | Windows / Linux 的零拷贝显示路径需要 GPUI 暴露设备或图集接口 | 这两个平台可能长期停在 CPU 上传 | P2 评估「子窗口交换链」与「向 GPUI 提 PR」 |
| R4 | 时间线画布性能：GPUI 里画上千个片段没测过 | 交互流畅度 | P1 第一个 spike |
| R5 | 跨平台字体与文本排版（标题、字幕）与原版 CoreText 不一致 | 导出像素对齐 | P1 末评估 `cosmic-text` / `swash` |
