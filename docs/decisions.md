# 决策记录（editroom-rs）

> 重大决策留痕：背景、选项、结论、理由。按时间倒序。Owner 的硬约束优先于这里的任何一条。

## D-012 · 2026-12-17 · Spike B 的提示音默认很轻

- **背景**：Spike B 通过默认输出设备播放每秒一次的 1 kHz 提示音，量的是时钟对齐，与音量无关。
- **结论**：默认 `--gain 0.02`（约 −34 dBFS），需要人耳验证时用 `--gain 0.25`。
- **理由**：验证在无人值守、锁屏的会话里进行，大声的提示音会打扰在场的人。
- **事故**：开发中有一个版本在定时模式下跑完测量后没有退出（没有人调用收尾），进程挂着继续播放了约 10 分钟的轻提示音后被发现并终止；
  同步误差数字不受影响。已修复（定时循环结束时收尾并退出），并加了「5 秒没有新帧就结束」的看门狗。

## D-011 · 2026-12-17 · GPUI 的 `test-support` 只用于测量，不进产品构建

- **背景**：锁屏时窗口没有刷新回调，spike 需要 `Window::render_to_image` 自己离屏渲染，这个 API 在 GPUI 的 `test-support` 特性后面。
- **选项**：(a) 把测量代码放进产品 crate；(b) 只在 spike 与 `editroom-app` 的 `evidence` 特性里打开 `test-support`。
- **结论**：(b)。`cargo build --workspace` 会统一依赖特性，所以产品二进制要用 `cargo build -p editroom-app --release` 构建。
- **理由**：产品路径不依赖测试钩子；同时避免为同一份 GPUI 维护两套版本。

## D-010 · 2026-12-17 · spike 作为工作区成员

- **结论**：`spikes/a-video-to-gpui`、`spikes/b-audio-sync` 是 workspace 成员，和产品 crate 共用 `Cargo.lock` 与门禁。
- **理由**：锁同一个 FFmpeg / GPUI 版本，`clippy -D warnings` 和 `fmt` 对 spike 同样生效，评审读到的就是被门禁检查过的代码。
- **代价**：工作区级构建会统一依赖特性（见 D-011）。

## D-009 · 2026-12-17 · 硬解先走 FFmpeg 自带的平台后端

- **背景**：aerodesk 在 macOS 上直接调 VideoToolbox（`videotoolbox` crate），Windows / Linux 走 FFmpeg 的 hwaccel。
- **选项**：(a) 各平台都用 FFmpeg 的后端（`h264_videotoolbox`、`h264_d3d11va`/`dxva2`、`h264_vaapi`）；(b) 照 aerodesk，macOS 直连 VT。
- **结论**：P1 先做 (a)；VT 直连作为备选。
- **理由**：编辑器需要 seek、容器 extradata、多路解码，(a) 全部复用同一套 FFmpeg 代码；(b) 只在实时流上被验证过，没有 seek。
  aerodesk 记录的坑（参数集没变就不重建会话、剔除非 VCL NAL、硬解时 `thread_count = 1`、stride 对齐、EAGAIN 的符号）在 (a) 下同样适用或由 FFmpeg 内部处理，逐条写进了 `ARCHITECTURE.md` §4.2。

## D-008 · 2026-12-17 · 不启用 Jev 决策模型

- **结论**：章程 §6 的 `<DECISION_MODEL>` 留空；需要授权的事项直接向 Owner 提出。
- **理由**：Owner 的硬约束「不调用付费 AI 服务」。

## D-007 · 2026-12-17 · 导出默认走 ffmpeg 独立进程

- **选项**：(a) 进程内用 libavcodec 编码；(b) 起 `ffmpeg` 子进程，管道送原始帧。
- **结论**：(b) 为默认，(a) 作为只在链接自家 LGPL 构建时才启用的快路径。
- **理由**：与原版「FFmpeg 作为独立程序」的许可思路一致；进程边界让用户自带的任何 ffmpeg 构建都不会与 MIT 代码链接。
  代价是管道带宽（4K BGRA 约 1 GB/s），所以送 NV12 而不是 BGRA。

## D-006 · 2026-12-17 · 视频显示面的三条路径

- **结论**：P1 全平台用 CPU 上传路径（`paint_image`）；macOS 的节目监视器换成「`NativeView` + 自有 Metal 管线」；
  GPUI 自带的 `surface` 零拷贝原语不作为产品路径。
- **理由**：实测 CPU 上传路径在 Release 下足够 1080p30 / 4K30 的软解播放；GPUI 的 `surface` 着色器写死 NV12 全范围 + BT.601，
  颜色不对，编辑器不能用它。细节见 `ARCHITECTURE.md` §3.2。

## D-005 · 2026-12-17 · 音频输出用 cpal，声音为主时钟

- **结论**：`cpal = 0.18.2`；播放时钟由音频输出回调锚定，画面向声音对齐。
- **理由**：原版也是声音驱动画面；实测 60 秒内同步误差无漂移（Spike B）。

## D-004 · 2026-12-17 · FFmpeg 绑定与功能裁剪

- **结论**：`ffmpeg-next = 9.1.0`，只开 `codec`、`format`、`software-scaling`、`software-resampling`；不链接 `avfilter`、`avdevice`。
  软件编码回退不用 `libx264` / `libx265`（GPL）。
- **理由**：只用 LGPL 的库；减少链接面。`avfilter` 以后需要时再开（它本身也是 LGPL，但要一起评估构建选项）。

## D-003 · 2026-12-17 · 锁屏下的性能验证用离屏模式，真实上屏列为未验证

- **背景**：验证时会话锁屏（`CGSSessionScreenIsLocked = true`，自 19:05:28），GPUI 在窗口被遮挡时暂停刷新回调，
  `screencapture` 报 `could not create image from window`。
- **选项**：(a) 等人解锁；(b) 用定时器驱动同一套绘制 + 渲染代码，读回像素，测出「不限速吞吐」与「30 fps 网格上的达成率」；(c) 用推断的数字冒充上屏结果。
- **结论**：(b)，并把 (a) 需要跑的命令原样留在 `run_all.sh` 里（`realtime` / `max` / `upload` / `live` 模式），在所有文档里把真实上屏标为未验证。
- **理由**：不阻塞交付，也不造假。(c) 不考虑。

## D-002 · 2026-12-17 · GPUI 必须启用 `font-kit`

- **背景**：离屏渲染出来的窗口没有任何文字；GPUI 只打了一条 WARN。
- **结论**：`gpui_platform = { version = "=0.3.0", features = ["font-kit"] }` 作为工作区依赖。
- **理由**：没有它 macOS 上不加载系统字体。这条写进了 `AGENTS.md` 的构建前提。

## D-001 · 2026-12-17 · GPUI 用 crates.io 的 0.3.0，钉 Rust 1.100.0，不退回 git 依赖

- **背景**：首次构建连吃两个错误：
  1. stable 1.99.1：`error[E0658]: use of unstable library feature trim_prefix_suffix`（`gpui-macros-0.3.0`）。
  2. `error: cannot execute tool 'metal' due to missing Metal Toolchain; use: xcodebuild -downloadComponent MetalToolchain`（`gpui_platform_apple` 的 build script）。
- **选项**：(a) 修环境后继续用 crates.io；(b) 改用 Zed 仓库里 gpui 的 git 依赖（锁 rev）。
- **结论**：(a)。`rust-toolchain.toml` 钉 1.100.0（本机已装；`str::trim_prefix(char)` 在 1.100 稳定）；
  Metal 工具链其实已经作为系统组件安装，只是 cryptex 没挂载，`xcodebuild -showComponent MetalToolchain` 触发挂载后即可编译，**没有下载任何东西**。
- **理由**：(b) 解决不了这两个问题（同样的宏、同样的 build script），还会引入对 Zed 仓库某个 rev 的长期依赖。
- **遗留**：上一个代理留下的骨架里把依赖写成了 `gpui-platform`（实际包名 `gpui_platform`），`cargo fetch` 都过不了；已改正。
