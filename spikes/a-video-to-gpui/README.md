# Spike A — FFmpeg 软件解码，逐帧渲染进 GPUI 窗口

## 问的问题

GPUI 吃不吃得下「FFmpeg 软件解码的视频，每一帧都作为一张图像画进窗口」？
1080p 与 4K、H.264 与 HEVC 各自的持续 FPS 和 CPU% 是多少；吃不下的话卡在哪一环，每帧的毫秒数怎么分布。

## 先说结论

- **吃得下 30 fps**：四个片源在 30 fps 的定时网格上都达到了 29.6–30.0 fps（Release、M4、软解）。
  代价是 4K 要占掉整机 32–41% 的 CPU（10 核里的 3.3–4.1 个核），1080p 只要 11–12%。
- **GPUI 的图像路径不是瓶颈**。不解码、只造帧往 GPUI 里塞时，1080p 每秒约 250 帧、4K 每秒约 94 帧（不限速），
  每帧 `paint_image`（建纹理 + CPU → GPU 拷贝）1080p 约 0.8 ms、4K 约 2.8 ms。
- **4K 的成本在软件解码和颜色转换**：只解码就只有约 210–235 fps，要吃掉 6–7 个核；
  另外每帧还有 `sws_scale`（1.4–1.8 ms）、打包（2.3–2.6 ms）、上传（4.4–5.0 ms）。
- **这些是离屏数字，不是上屏数字**。测的时候会话锁着屏，GPUI 在窗口被遮挡时根本不给刷新回调，
  所以 GPUI 这一侧用的是「离屏模式」：同一套布局、绘制、上传、Metal 渲染代码，由定时器驱动，再读回像素。
  真实上屏（按显示器刷新对齐）的数字**没有测到**，见文末。

## 怎么跑

前置：Rust 1.100.0（仓库已钉）、`brew install ffmpeg`、显示器唤醒且会话**未锁屏**（只有 `realtime` / `max` / `upload` 三个上屏模式需要）。

```bash
spikes/a-video-to-gpui/run_all.sh          # 构建 release、生成片源、跑完整矩阵、打印一张表
```

默认每个运行量 12 秒、预热 2 秒。整轮约 5 分钟（未锁屏时多约 2 分钟）。完整输出落在 `spikes/a-video-to-gpui/results/<时间戳>.log`。
单独跑一个：

```bash
cargo build --release -p editroom-spike-a-video -j 8
spikes/a-video-to-gpui/gen_media.sh                       # 只在片源不存在时生成
BIN="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release/spike-a-video"        # target 目录在外盘
M=spikes/a-video-to-gpui/.media

"$BIN" --mode decode    --input "$M/h264-1080p30.mp4"     # 只解码 + 颜色转换，不开窗口
"$BIN" --mode offscreen --input "$M/hevc-4kp30.mp4"       # 解码 + GPUI 绘制与渲染，不限速
"$BIN" --mode offscreen --input "$M/hevc-4kp30.mp4" --pace-fps 30     # 同上，30 fps 定时网格
"$BIN" --mode offscreen --size 1920x1080                  # 不解码，只测 GPUI 的图像路径
"$BIN" --mode realtime  --input "$M/h264-1080p30.mp4"     # 上屏，按片源帧率播放（要未锁屏）
"$BIN" --mode max       --input "$M/h264-1080p30.mp4"     # 上屏，显示器能刷多快就多快
"$BIN" --mode upload    --size 3840x2160                  # 上屏，只测 GPUI（要未锁屏）
```

上屏模式在没有刷新回调时 5 秒内自行退出，退出码 2，不打印 `RESULT_ROW` 行。

## 片源

`gen_media.sh` 用 ffmpeg 命令行生成四个 10 秒的 MP4，都是 30 fps、yuv420p、BT.709、GOP 60（2 秒）、300 帧。
画面上下各占一半：上半 `testsrc2`（移动的彩条、文字、棋盘格），下半 `mandelbrot`（细碎的分形细节，难压缩）。
片源不入库（`.media/` 被忽略），脚本发现文件存在就跳过。

| 文件 | 编码 | 码率 | 大小 |
| --- | --- | ---: | ---: |
| `h264-1080p30.mp4` | H.264 High，1920×1080，libx264 `-preset medium -crf 18` | 13.2 Mbps | 16.4 MB |
| `hevc-1080p30.mp4` | HEVC Main，1920×1080，libx265 `-preset medium -crf 20` | 11.7 Mbps | 14.7 MB |
| `h264-4kp30.mp4` | H.264 High，3840×2160，libx264 `-preset medium -crf 18` | 44.0 Mbps | 55.0 MB |
| `hevc-4kp30.mp4` | HEVC Main，3840×2160，libx265 `-preset medium -crf 20` | 40.5 Mbps | 50.7 MB |

生成片源要用带 `libx264` / `libx265` 的 ffmpeg（Homebrew 的就是），这两个编码器是 GPL 的；它们只用来**生成测试数据**，
不被链接、不随仓库分发。解码用的是本机 FFmpeg 的动态库（Homebrew 构建，它本身带了 GPL 组件；
许可上的后果写在 `docs/ARCHITECTURE.md` §8）。

## 测的是什么

```text
解码线程   demux → libavcodec（frame 线程，自动线程数）→ sws_scale（YUV420P → BGRA）→ pack
                                                             │  有界队列（默认 4 帧，满了就等）
UI 线程    每帧一次 paint_image：GPUI 建一张专用 Metal 纹理并把 BGRA 从 CPU 拷过去 → 画一个矩形
```

每个阶段单独计时（单位 ms）：`decode` 是 `send_packet` + `receive_frame` 的总时间摊到每帧；
`sws_scale` 是颜色转换；`pack` 是按 stride 把 sws 的输出拷进一块紧凑缓冲（GPUI 要一整块）；
`paint_image` 是 GPUI 的上传；`gpui frame` 是从 `render` 到 `paint_image` 返回；`render_to_image` 只在离屏模式里有，是 Metal 渲染加像素读回。

- **只解码（`decode`）**：媒体这一侧自己能跑多快，CPU% 是整个进程的。
- **不限速（`offscreen`）**：解码与 GPUI 全管线背靠背跑，帧率就是管线的上限。
- **30 fps 网格（`offscreen --pace-fps 30`）**：定时器每 33.3 ms 敲一次，敲一次出一帧，模拟显示器刷新驱动的播放；
  `missed` 是「上一帧还没做完、下一次敲钟就到了」的次数。这是锁屏下最接近真实播放的测法。
- **上屏（`realtime` / `max` / `upload`）**：由 GPUI 的刷新回调驱动，每个显示器刷新画一帧。**本次没有测到。**

CPU% 的口径：整个进程的 CPU 时间 / 墙钟时间，一个核算 100%，所以最大值是 1000%。`dec-thr%` 是调用 libavcodec 的那一个线程
（demux、sws、pack 都在它上面），libavcodec 的工作线程算在剩下的部分里。

## 结果

机器：Apple M4（10 核），16 GB，macOS 27.2.1；Release 构建；FFmpeg 8.1（`libavcodec 62.28.100`）；Rust 1.100.0；
会话锁屏、显示器休眠（所以没有上屏行）。每个运行量 12 秒，预热 2 秒。这是 `run_all.sh` 打印出来的表，原样贴入：

```text
clip                   mode       pace        fps    cpu% dec-thr%  cpu/f ms     sws    pack   paint   frame  render
h264-1080p30           decode     -        1015.5     736     92.4       7.2    0.36    0.54       -       -       -
h264-1080p30           offscreen  -         154.9     533     69.1      34.4    0.37    0.59    0.92    0.93    5.24
h264-1080p30           offscreen  30fps      30.0     118     14.2      39.5    0.50    0.56    1.08    1.14    6.20
hevc-1080p30           decode     -         773.8     636     71.8       8.2    0.36    0.54       -       -       -
hevc-1080p30           offscreen  -         148.9     637     69.6      42.8    0.40    0.61    0.96    0.98    5.48
hevc-1080p30           offscreen  30fps      30.0     113     12.8      37.7    0.42    0.56    1.01    1.07    5.47
h264-4kp30             decode     -         235.4     615     96.2      26.1    1.55    2.27       -       -       -
h264-4kp30             offscreen  -          55.2     671     95.8     121.4    1.70    2.52    4.92    4.92   12.57
h264-4kp30             offscreen  30fps      29.6     332     49.2     112.3    1.43    2.29    4.44    4.48   12.28
hevc-4kp30             decode     -         211.9     728     90.5      34.3    1.70    2.32       -       -       -
hevc-4kp30             offscreen  -          53.3     784     90.5     147.0    1.81    2.60    5.03    5.03   13.14
hevc-4kp30             offscreen  30fps      29.6     407     50.7     137.7    1.60    2.26    4.64    4.69   12.77
synthetic-1080p        offscreen  -         247.5      83      0.0       3.3    0.00    0.00    0.78    1.12    2.85
synthetic-4k           offscreen  -          94.1      85      0.0       9.0    0.00    0.00    2.85    4.06    6.55
h264-1080p30           realtime   -        exit 2       -        -         -       -       -       -       -
h264-1080p30           max        -        exit 2       -        -         -       -       -       -       -
hevc-1080p30           realtime   -        exit 2       -        -         -       -       -       -       -
hevc-1080p30           max        -        exit 2       -        -         -       -       -       -       -
h264-4kp30             realtime   -        exit 2       -        -         -       -       -       -       -
h264-4kp30             max        -        exit 2       -        -         -       -       -       -       -
hevc-4kp30             realtime   -        exit 2       -        -         -       -       -       -       -
hevc-4kp30             max        -        exit 2       -        -         -       -       -       -       -
synthetic-1080p        upload     -        exit 2       -        -         -       -       -       -       -
synthetic-4k           upload     -        exit 2       -        -         -       -       -       -       -
```

表里的列：`fps` 见上面各模式；`cpu%` 是整个进程；`dec-thr%` 是调用 libavcodec 的那一个线程；
`cpu/f ms` 是每显示一帧花掉的进程 CPU 时间；最后六列是各阶段的 p50 毫秒数（`render_to_image` 只在离屏模式里有）。
`exit 2` 的行是上屏模式在锁屏会话里跑不起来（窗口没有刷新回调），不是测量结果。

这一轮的完整输出（每个运行的整份报告、机器信息、`RESULT_JSON` 行）在 `docs/evidence/spike-a-run.log`。
`docs/evidence/earlier-runs/` 里是同一测量路径之前的三轮（两轮只有输出表、一轮带完整报告），用来看出入：
同一档的帧率在这几轮之间的出入不超过 4%，CPU% 不超过 6%。

## 读数

**30 fps 网格上的四个片源都跟上了**（360、360、355、355 / 360 帧；
`missed` 一共 0——没有一帧是「上一帧还没做完、下一次敲钟就到了」）。
4K 少的那几帧是敲钟时队列里没有新解出来的帧（片源只有 10 秒，循环到头要重新打开文件；这一点是推断，没有单独量）。
代价差别很大：1080p 占整机的 12%，4K 占 41%（进程 CPU 118% 与 407%，一个核 = 100%）。

**GPUI 这一侧很轻**。只造帧不解码时，1080p 每帧上传 0.78 ms、4K 每帧 2.85 ms，UI 线程每帧 1.1 ms / 4.1 ms。
放进全管线以后，`paint_image` 涨到 0.9–1.1 ms / 4.5–5.0 ms：多出来的部分是和解码线程抢内存带宽
（4K 每帧要写 33 MB 的 BGRA，再由 GPUI 拷一次）。

**4K 的成本在解码和颜色转换**：

| 4K HEVC，30 fps 网格 | 数值 |
| --- | --- |
| 解码（libavcodec 工作线程） | 约 357% CPU，摊在多个核上 |
| `sws_scale` YUV420P → BGRA | p50 1.60 ms（解码线程） |
| 打包成紧凑缓冲 | p50 2.26 ms（解码线程，一次 33 MB 的 memcpy） |
| `paint_image` 上传 | p50 4.64 ms（UI 线程，再一次 33 MB 的拷贝） |
| UI 线程每帧忙 | p50 4.69 ms，占 33.3 ms 周期的 14% |
| 每帧花掉的进程 CPU 时间 | 138 ms（1080p H.264 是 39 ms） |
| 首帧 | 进程启动到第一帧画出来 137 ms（1080p 是 106 ms） |

所以**软解路径做 4K30 播放是够的**（UI 线程余量很大，CPU 有余量）。**4K60 不该走这条路**：解码单看是 212–235 fps，
但那是用 6–7 个核换来的；按每帧成本推算，60 fps 光解码就要 7–8 个核（推算，没有实测），再加上多轨叠加、调色就没有余量了。
4K60 和多轨必须上硬解和零拷贝。

## 如果 GPUI 吃不下：备选方案

这次没有遇到「GPUI 吃不下」的情况，但把路摸清楚了，留给 P1 / P2：

1. **macOS 零拷贝**：GPUI 自带 `surface(CVPixelBuffer)` / `Window::paint_surface`，用 `CVMetalTextureCache` 直接把 IOSurface 当纹理，
   省掉 `sws_scale`、打包、上传这三步（合计 4K 每帧约 8.5 ms 和 66 MB 的内存写入）。
   限制：它的着色器只接受 NV12 全范围 + BT.601，颜色不对，编辑器不能直接用。正路是用 GPUI 的 `NativeView` 在窗口里嵌自己的 Metal 视图，
   着色器自己写（`docs/ARCHITECTURE.md` §3.2）。
2. **Windows / Linux 零拷贝**：GPUI 的渲染后端是 D3D11 / wgpu，但没有公开设备或图集接口；备选是子窗口交换链，或给 GPUI 提补丁。
3. **退一步的优化**（仍走 CPU 上传）：让 `sws_scale` 直接写进 GPUI 持有的缓冲，省掉打包那一步（4K 每帧 2.3 ms 和 33 MB 的写入）；
   每帧新分配一块 BGRA 缓冲（spike 里就是这样，4K 每帧 33 MB）改成缓冲池。libavcodec 自己不能直接输出 BGRA。

## 没测到的、要注意的

- **上屏没测到**。锁屏会话里 GPUI 不给窗口刷新回调（`realtime` / `max` / `upload` 在测量窗口内一次回调都没有，见 `docs/evidence/spike-a-run.log`），
  这三个模式以退出码 2 结束。
  离屏模式和真实上屏差三样：没有按显示器刷新对齐、没有 `nextDrawable` / present 的等待、`render_to_image` 多一次读回（所以表里的 `render` 列
  不能当成真实上屏的渲染耗时，真实上屏只会更短）。
  未锁屏时直接跑 `run_all.sh` 就能得到上屏数字。
- 4K 的画布是 2940×1726 而不是 3840×2160：这块屏的逻辑点只有 1470×956，放不下 1:1 的 4K 窗口，GPU 做了缩放。上传的仍是完整的 4K 帧。
- 机器上还有别的会话。测量期间本仓库没有编译任务，但不是空载：同一会话的代理进程自己就占着一个核的 10–15%，其它后台进程另计；没有做任何隔离。
- 只测了 30 fps 的片源。`SPIKE_MEDIA_FPS=60 spikes/a-video-to-gpui/gen_media.sh` 会另外生成 60 fps 的片源（文件名以 `p60` 结尾），
  用上面「单独跑一个」的命令去跑；`run_all.sh` 的矩阵写死的是这四个 30 fps 片源。
- 硬解（VideoToolbox / D3D11VA / VAAPI）不在本 spike 范围内。
