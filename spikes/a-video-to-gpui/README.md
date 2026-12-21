# Spike A — FFmpeg 软件解码，逐帧渲染进 GPUI 窗口

## 问的问题

GPUI 吃不吃得下「FFmpeg 软件解码的视频，每一帧都作为一张图像画进窗口」？
1080p 与 4K、H.264 与 HEVC 各自的持续 FPS 和 CPU% 是多少；吃不下的话卡在哪一环，每帧的毫秒数怎么分布。

## 先说结论

- **单轨软解播放，到 4K60 为止都跟得上**。按播放节奏测（60 Hz 的模拟播放，见「测的是什么」）：
  1080p30 稳在 30.00 fps、进程 CPU 36–37%；4K30 稳在 30.00 fps、76–85%；
  4K60 稳在 60.00 fps、145–163%（一个核 = 100%，整机 1000%）。
  六次运行一共 4320 拍，「上一帧还没画完、下一拍就到了」0 次，定时器迟到 0 次；
  每次运行里画面相对时间线的最大滞后在 3.4–7.2 ms 之间（名义上限是一帧的时长）。
- **GPUI 的图像路径不是瓶颈**。不解码、只造帧往 GPUI 里塞（不限速）：1080p 每秒 255 帧，4K 每秒 96 帧；
  每帧 `paint_image`（建纹理 + CPU → GPU 拷贝）1080p 约 0.76 ms、4K 约 2.79 ms。
- **吃 CPU 的是软件解码和颜色转换，不是 GPUI**。4K60 每显示一帧，整个进程花掉 24.2–27.2 ms 的 CPU 时间，
  其中 UI 线程只占 4.0–4.2 ms（一拍 16.7 ms）；其余在解码线程和 libavcodec 的工作线程上。
- **不限速时的吞吐上限**（测量管线背靠背跑，含离屏读回）：1080p 约 153–158 fps，4K 约 56–57 fps。
- **这些是离屏数字，不是上屏数字**。测的时候会话锁着屏，GPUI 在窗口被遮挡时根本不给刷新回调，
  所以 GPUI 这一侧用的是离屏模式：同一套布局、绘制、上传代码，由定时器驱动，不等显示器的刷新。
  真实上屏的数字后来在**已解锁**会话里补测了（2026-12-19，见「解锁会话补测：上屏」）：
  `realtime` 四档都稳在 30.0 fps，`max` 1080p 60.0 fps、4K 58.4–58.5 fps，`upload` 60.0 fps；
  下面「结果」里的表是锁屏轮次的离屏表，原样保留，离屏数字仍不外推成上屏结论。

- **硬解（VideoToolbox）与 60 s 不循环片源（2026-12-21，issue 5 ③）**：所有 VideoToolbox 运行
  都是硬件帧（`hw_engaged=yes`、`sw_frames=0`）；播放与只解码的进程 CPU 比软解低一个量级
  （60 Hz 模拟播放 1080p30 9.2–15.2% vs 27.5–36.6%，4K30 34.4–41.3% vs 78.6–89.0%，
  4K60 54.5–56.8% vs 155.5–177.0%），4K 的 GPUI 全管线离屏吞吐反而更快（4K30 HEVC 69 vs 36 fps）；
  60 s 不循环播放（70 s 片源）窗口内丢帧率 0.000%，三个 P1 片源上屏 `realtime` 60 s 都是
  1800 / 1800 帧、0 丢帧。详见「硬解（VideoToolbox）与 60 s 不循环片源」一节。

## 怎么跑

前置：Rust 1.100.0（仓库已钉）、`brew install ffmpeg`、显示器唤醒且会话**未锁屏**（只有 `realtime` / `max` / `upload` 三个上屏模式需要）。

```bash
spikes/a-video-to-gpui/run_all.sh          # 构建 release、生成片源、跑完整矩阵、打印一张表
```

每个运行量 12 秒、预热 2 秒。锁屏时整轮约 5 分钟（上屏模式各等 5 秒后自行退出）；未锁屏时上屏模式各量 12 秒，再多约 2 分钟。
完整输出落在 `spikes/a-video-to-gpui/results/<时间戳>.log`。单独跑一个：

```bash
cargo build --release -p editroom-spike-a-video -j 8
spikes/a-video-to-gpui/gen_media.sh                       # 只在片源不存在时生成
BIN="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release/spike-a-video"        # target 目录在外盘
M=spikes/a-video-to-gpui/.media

"$BIN" --mode decode    --input "$M/h264-1080p30.mp4"     # 只解码 + 颜色转换，不开窗口
"$BIN" --mode offscreen --input "$M/hevc-4kp30.mp4"       # 解码 + GPUI 绘制与渲染，不限速
"$BIN" --mode offscreen --input "$M/hevc-4kp60.mp4" --pace-fps 60     # 模拟播放：60 Hz 网格
"$BIN" --mode offscreen --size 1920x1080                  # 不解码，只测 GPUI 的图像路径
"$BIN" --mode realtime  --input "$M/h264-1080p30.mp4"     # 上屏，按片源帧率播放（要未锁屏）
"$BIN" --mode max       --input "$M/h264-1080p30.mp4"     # 上屏，显示器能刷多快就多快
"$BIN" --mode upload    --size 3840x2160                  # 上屏，只测 GPUI（要未锁屏）
```

上屏模式在没有刷新回调时 5 秒内自行退出，退出码 2，不打印 `RESULT_ROW` 行。

硬解（VideoToolbox）对照与 60 s 不循环片源用另一个脚本（issue 5 ③）：

```bash
spikes/a-video-to-gpui/gen_media.sh --long --open-gop   # 额外生成 70 s 片源与 open-GOP seek 夹具（不入库）
spikes/a-video-to-gpui/run_hw.sh                         # 软解 vs VideoToolbox 完整矩阵 + 60 s 播放
```

`run_hw.sh` 默认短运行量 6 秒（预热 1 秒）、多路运行 4 秒（预热 1 秒）、长片源运行量 60 秒
（预热 2 秒）；`SPIKE_SKIP_SHORT=1` 跳过 10 s 片源的 decode/offscreen/60 Hz 部分，
`SPIKE_SKIP_LONG=1` 跳过 60 秒部分（连同上屏 realtime），`SPIKE_SKIP_LIVE=1` 只跳过上屏 realtime，
`SPIKE_SKIP_BUILD=1` 复用已构建的 release 二进制。完整报告与 `RESULT_ROW` / `RESULT_JSON`
落在 `spikes/a-video-to-gpui/results/spike-a-hw-<时间戳>.log`；`live`（上屏）运行被遮挡触发
看门狗（退出码 2）时会丢弃该次并重试（日志里记 `LIVE_ATTEMPT`）。

## 片源

`gen_media.sh` 用 ffmpeg 命令行生成六个 10 秒的 MP4：yuv420p、BT.709、GOP 2 秒。
画面上下各占一半：上半 `testsrc2`（移动的彩条、文字、棋盘格），下半 `mandelbrot`（细碎的分形细节，难压缩）。
片源不入库（`.media/` 被忽略），脚本发现文件存在就跳过；`SPIKE_MEDIA_SECONDS`、`SPIKE_MEDIA_FPS` 可以改时长和帧率。

| 文件 | 编码（都是 `-crf` 恒定质量：x264 18、x265 20） | fps | 帧数 | 码率 | 大小 |
| --- | --- | ---: | ---: | ---: | ---: |
| `h264-1080p30.mp4` | H.264 High，1920×1080，libx264 `-preset medium` | 30 | 300 | 13.2 Mbps | 16.4 MB |
| `hevc-1080p30.mp4` | HEVC Main，1920×1080，libx265 `-preset medium` | 30 | 300 | 11.7 Mbps | 14.7 MB |
| `h264-4kp30.mp4` | H.264 High，3840×2160，libx264 `-preset medium` | 30 | 300 | 44.0 Mbps | 55.0 MB |
| `hevc-4kp30.mp4` | HEVC Main，3840×2160，libx265 `-preset medium` | 30 | 300 | 40.5 Mbps | 50.7 MB |
| `h264-4kp60.mp4` | H.264 High，3840×2160，libx264 `-preset medium` | 60 | 600 | 72.7 Mbps | 90.9 MB |
| `hevc-4kp60.mp4` | HEVC Main，3840×2160，libx265 `-preset medium` | 60 | 600 | 68.0 Mbps | 85.0 MB |

生成片源要用带 `libx264` / `libx265` 的 ffmpeg（Homebrew 的就是），这两个编码器是 GPL 的；它们只用来**生成测试数据**，
不被链接、不随仓库分发。解码用的是本机 FFmpeg 的动态库（Homebrew 构建，它本身带了 GPL 组件；
许可上的后果写在 `docs/ARCHITECTURE.md` §8）。
表里的片源是用 x264 r3222 和 x265 4.2 生成的。恒定质量模式下码率随编码器版本变，换一台机器重新生成，码率和上面的数字都会变，
那时的 fps / CPU 也不能和本文直接比。

### 长片源（≥ 60 s，不循环）与 open-GOP seek 夹具（`--long --open-gop`）

`gen_media.sh --long` 生成 70 s 的同样四个 1080p30 / 4K30 片源（同一编码参数）；70 s 让
60 s 测量窗口 + 2 s 预热 + 启动余量走不到片尾，所以 60 s 播放不会循环。
`gen_media.sh --open-gop` 生成 10 s 的 HEVC open-GOP 夹具（`x265 open-gop=1:keyint=60`，
按包检查有 4 个带 leading pictures 的关键帧）。它们都不入库。

| 文件 | 编码 | fps | 帧数 | 码率 | 大小 |
| --- | --- | ---: | ---: | ---: | ---: |
| `h264-1080p30-70s.mp4` | H.264 High，libx264 `-preset medium -crf 18` | 30 | 2100 | 32.5 Mbps | 284.2 MB |
| `hevc-1080p30-70s.mp4` | HEVC Main，libx265 `-preset medium -crf 20` | 30 | 2100 | 29.5 Mbps | 258.0 MB |
| `h264-4kp30-70s.mp4` | H.264 High，libx264 `-preset medium -crf 18` | 30 | 2100 | 109.8 Mbps | 960.8 MB |
| `hevc-4kp30-70s.mp4` | HEVC Main，libx265 `-preset medium -crf 20` | 30 | 2100 | 102.2 Mbps | 894.4 MB |
| `hevc-1080p30-opengop.mp4` | HEVC Main，open-GOP，libx265 `-preset medium -crf 20` | 30 | 300 | 11.7 Mbps | 14.7 MB |

**码率注意**：同一 CRF 下 70 s 长片源的码率约是 10 s 片源的 2.5 倍（`mandelbrot`/`testsrc2`
的内容随时间变复杂）：1080p H.264 32.5 vs 13.2 Mbps、1080p HEVC 29.5 vs 11.7、
4K30 H.264 109.8 vs 44.0、4K30 HEVC 102.2 vs 40.5 Mbps。所以 60 s 播放比 §5 的 10 s 片源
负载更重（保守），这组数字不与 §5 的 10 s 数字直接并排比较。
生成历时（本机 M4，x264/x265 medium）：1080p H.264 51 s、1080p HEVC 146 s、
4K30 H.264 234 s、4K30 HEVC 497 s；4K60 长片源没有生成（P1 的 60 秒播放验收只要求
1080p30 H.264 与 4K30 H.264/HEVC；4K60 的吞吐用 10 s 片源量）。

## 测的是什么

```text
解码线程   demux → libavcodec（frame 线程，自动线程数）→ sws_scale（YUV420P → BGRA）→ pack ─┐
                                                                                      │ 有界队列（默认 4 帧，满了解码线程就等）
UI 线程    每帧一次 paint_image：GPUI 建一张专用 Metal 纹理并把 BGRA 从 CPU 拷过去 ←───────────┘ → 画一个矩形
```

每个阶段单独计时（单位 ms）：`decode` 是 `send_packet` + `receive_frame` 的总时间摊到每帧；
`sws_scale` 是颜色转换；`pack` 是按 stride 把 sws 的输出拷进一块紧凑缓冲（GPUI 要一整块）；
`paint_image` 是 GPUI 的上传；`gpui frame` 是从 `render` 到 `paint_image` 返回；
`render_to_image` 只在不限速的离屏模式里有，是 Metal 渲染加像素读回。

- **只解码（`decode`）**：媒体这一侧自己能跑多快，不开窗口。预热不计入。
- **不限速（`offscreen`）**：解码与 GPUI 全管线背靠背跑，每帧都渲染并读回，帧率是这条测量管线的上限。
- **模拟播放（`offscreen --pace-fps 60`）**：定时器每 16.67 ms 敲一拍，模拟 60 Hz 显示器的刷新。每一拍按时间戳挑「此刻该显示的帧」：
  30 fps 的片源每两拍换一帧，60 fps 的每拍换一帧，和真实播放器选帧的方式相同。解码线程被有界队列节流，队列满了就等，
  所以它只解码播放得上的那部分，CPU% 就是播放这个片源的代价。这是锁屏下最接近真实播放的测法，但它**不读回像素、不等显示器**（见文末）。
- **上屏（`realtime` / `max` / `upload`）**：由 GPUI 的刷新回调驱动，每个显示器刷新画一帧。锁屏轮次没有测到；
  2026-12-19 解锁会话补测的数字见「解锁会话补测：上屏」。

模拟播放的报告里有一行 `grid`，五个计数都是关于**拍子**的：`ticks` 测量窗口里的拍数；`repeats` 这一拍重画了上一帧
（30 fps 片源在 60 Hz 网格上必然有一半是这样，多出来的才是解码没跟上）；`skipped` 一拍里有两帧到期，较早的那帧没有画；
`overruns` 敲这一拍时上一帧还没画完；`late ticks` 定时器比计划晚了四分之一个周期以上，网格重新起算。
`skipped`、`overruns`、`late ticks` 数的是整个进程（含预热）。
这五个计数看不到「画面内容落后于时间线」：解码器要是稳定地晚几拍供帧，每一拍仍然有一帧到期，五个数都干净。
所以另有一行 `lateness_ms`：每个新帧画上去时，时间线时钟比它的 pts 超前多少毫秒。名义范围是从 −半拍（选帧的提前量）到 +一帧的时长：
60 fps 片源是 −8.3 到 +8.3 ms，30 fps 片源是 −8.3 到 +25 ms。

CPU% 的口径：测量窗口内整个进程的 CPU 时间 / 墙钟时间，一个核算 100%，最大值 1000%。`dec-thr%` 是调用 libavcodec 的那一个线程
（demux、sws、pack 都在它上面）。带窗口的模式里，它的口径是从启动到结束的整个生命周期（含预热）；只解码的模式里是测量窗口。
libavcodec 的工作线程不算在它里面、算在进程数字里。两者不能相减。

## 结果

机器：Apple M4（10 核），16 GB，macOS 27.2.1；Release 构建；FFmpeg 8.1（`libavcodec 62.28.100`）；Rust 1.100.0；
会话锁屏、显示器休眠（所以没有上屏行）。每个运行量 12 秒，预热 2 秒。这是 `run_all.sh` 打印出来的表，原样贴入：

```text
clip                   mode       pace        fps    cpu% dec-thr%  cpu/f ms     sws    pack   paint   frame  render
h264-1080p30           decode     -         992.8     726     93.9       7.3    0.36    0.54       -       -       -
h264-1080p30           offscreen  -         157.7     521     69.4      33.0    0.36    0.59    0.91    0.93    5.20
h264-1080p30           offscreen  60Hz       30.0      36      5.3      12.0    0.67    0.62    1.40    0.84       -
hevc-1080p30           decode     -         768.0     629     73.7       8.2    0.36    0.54       -       -       -
hevc-1080p30           offscreen  -         152.8     622     70.7      40.7    0.39    0.61    0.95    0.97    5.40
hevc-1080p30           offscreen  60Hz       30.0      37      4.8      12.2    0.60    0.60    1.27    0.78       -
h264-4kp30             decode     -         236.6     607     97.6      25.6    1.49    2.27       -       -       -
h264-4kp30             offscreen  -          56.8     659     96.9     116.1    1.61    2.47    4.82    4.83   12.44
h264-4kp30             offscreen  60Hz       30.0      76     12.4      25.3    1.43    2.24    3.97    3.14       -
hevc-4kp30             decode     -         218.3     718     92.5      32.9    1.55    2.33       -       -       -
hevc-4kp30             offscreen  -          56.5     774     92.8     136.9    1.63    2.62    4.96    4.98   12.55
hevc-4kp30             offscreen  60Hz       30.0      85     12.2      28.4    1.43    2.31    4.05    3.06       -
h264-4kp60             decode     -         236.4     577     98.6      24.4    1.61    2.26       -       -       -
h264-4kp60             offscreen  60Hz       60.0     145     23.3      24.2    1.43    2.31    4.13    4.16       -
hevc-4kp60             decode     -         221.7     697     96.3      31.4    1.62    2.35       -       -       -
hevc-4kp60             offscreen  60Hz       60.0     163     23.3      27.2    1.43    2.34    3.96    3.98       -
synthetic-1080p        offscreen  -         255.4      83      0.0       3.2    0.00    0.00    0.76    1.09    2.80
synthetic-4k           offscreen  -          95.7      85      0.0       8.9    0.00    0.00    2.79    4.00    6.44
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

表里的列：`pace` 是 `60Hz` 的行是模拟播放，`fps` 是每秒显示的不同帧数；其余行里 `fps` 是吞吐（每秒画完并渲染的帧数）。
`cpu%` 是整个进程；`dec-thr%` 见上；`cpu/f ms` 是每帧花掉的进程 CPU 时间（模拟播放按「每显示一帧」算）；
最后五列是各阶段的 p50 毫秒数（`render` 只在不限速的离屏模式里有）。
`exit 2` 的行是上屏模式在锁屏会话里跑不起来（窗口没有刷新回调），不是测量结果。

这一轮的完整输出（每个运行的整份报告、机器信息、`RESULT_JSON` 行）在 `docs/evidence/spike-a-run.log`。
`docs/evidence/earlier-runs/` 里是此前的五轮，用来看出入。

## 解锁会话补测：上屏（2026-12-19）

同一台机器（Mac16,12 · Apple M4 · 10 核 · 16 GB · macOS 27.2.1，Release 构建，FFmpeg 8.1，Rust 1.100.0），
会话**已解锁**（`ioreg … IOConsoleUsers` 在每轮前后都查过，`CGSSessionScreenIsLocked` 不存在），
`SPIKE_JOBS=2 SPIKE_RESULTS_DIR=… spikes/a-video-to-gpui/run_all.sh`（rc=0，28 个运行，无 `exit 2` 行）。
原始输出：`docs/evidence/p2/wave3-onscreen/logs/spike-a/spike-a-20261219-010924.log`（整份报告 + `RESULT_ROW` + `RESULT_JSON`）、
同目录 `run_all.out.txt`（汇总表）；环境与口径见 `docs/evidence/p2/wave3-onscreen/REPORT.md` §0、§2。
测量期间本路不编译，但机器不是空载（别的会话进程，load 3.36 / 5.24）；每个运行量 12 s、预热 2 s，每个上屏运行只跑了 1 次。
显示器 60 Hz（`refresh_hz=60.0`、`vsync_fps=60.0`），scale factor 2.0，10 个上屏运行全部 `window_active_ratio=1.0`、`timed_out=false`、`never_painted=false`。
1080p 画布 1920×1138 px，4K 画布 2940×1726 px（逻辑屏 1470×956 放不下 1:1 的 4K，GPU 缩放；上传的仍是完整帧）。

上屏行，原样取自这一轮的 `run_all.out.txt`（列的含义与上面锁屏表相同：`fps` 是每秒显示的不同帧数，`cpu%` 是整个进程）：

```text
clip                   mode       pace        fps    cpu% dec-thr%  cpu/f ms     sws    pack   paint   frame  render
h264-1080p30           realtime   -          30.0      28      3.9       9.2    0.40    0.63    1.19    0.84       -
h264-1080p30           max        -          60.0     199     30.3      33.2    0.43    0.75    1.29    1.34       -
hevc-1080p30           realtime   -          30.0      29      3.7       9.8    0.39    0.63    1.17    0.87       -
hevc-1080p30           max        -          60.0     247     31.4      41.1    0.53    0.77    1.36    1.41       -
h264-4kp30             realtime   -          30.0     100     16.2      33.3    1.74    3.02    5.44    3.76       -
h264-4kp30             max        -          58.4     545     92.8      93.3    3.91    4.89    8.60    8.67       -
hevc-4kp30             realtime   -          30.0     113     16.7      37.7    1.81    3.05    5.52    4.32       -
hevc-4kp30             max        -          58.5     636     90.4     108.8    3.69    4.80    8.12    8.18       -
synthetic-1080p        upload     -          60.0      25      0.0       4.1    0.00    0.00    2.03    3.11       -
synthetic-4k           upload     -          60.0      46      0.0       7.6    0.00    0.00    4.42    6.64       -
```

这张表里没有的列（取自同一轮日志的 `RESULT_JSON`）：

| 片源 | 模式 | shown | received | dropped | lateness p50 / p95 / max (ms) | 首帧 ms |
| --- | --- | ---: | ---: | ---: | --- | ---: |
| h264-1080p30 | realtime | 360 | 423 | 2 | 13.2 / 16.6 / 17.0 | 163.9 |
| h264-1080p30 | max | 720 | 3352 | 2514 | – | 146.9 |
| hevc-1080p30 | realtime | 360 | 423 | 2 | 12.7 / 12.8 / 16.7 | 143.0 |
| hevc-1080p30 | max | 720 | 3356 | 2517 | – | 138.1 |
| h264-4kp30 | realtime | 360 | 423 | 2 | 6.3 / 6.6 / 16.7 | 309.3 |
| h264-4kp30 | max | 701 | 1462 | 645 | – | 244.3 |
| hevc-4kp30 | realtime | 360 | 423 | 2 | 2.8 / 16.7 / 16.7 | 290.6 |
| hevc-4kp30 | max | 702 | 1507 | 688 | – | 170.9 |
| synthetic-1080p | upload | 720 | 0 | 0 | – | 188.2 |
| synthetic-4k | upload | 720 | 0 | 0 | – | 140.6 |

读数：

- **按片源帧率的真实上屏播放（`realtime`）四档都稳在 30.0 fps**（12 s 窗口内 `shown=360`、`dropped=2`；
  `received=423` 是 UI 侧收到总量，含 2 s 预热与收尾）。进程 CPU 1080p 约 28–29%（每显示一帧 9.2–9.8 ms），
  4K30 约 100–113%（每帧 33.3–37.7 ms）。`lateness_ms`（时间线时钟 − 新帧 pts，画上去那一刻）都在 30 fps 片源在 60 Hz 刷新上的名义范围（−8.3 … +25 ms）内。
- **`max`（能画多快画多快）**：1080p 做到 60.0 fps（720/720 拍）；4K 只到 58.4–58.5 fps（12 s 里 shown 701–702、dropped 645–688），
  进程 CPU 545–636%、每帧 93–109 ms —— 4K 在 `max` 负载下开始出现 present 槽迟到。
  这和锁屏轮次 `offscreen --pace-fps 60` 的 30.0 / 60.0 不同：那是模拟网格，不是 present。
- **`upload`（纯 GPUI 图像路径，不解码）**：1080p / 4K 都能跟上 60 Hz（720/720），每帧进程 CPU 4.1 / 7.6 ms。
- **口径**：这与上面锁屏表不是同一轮测量，不能混比。同一轮在解锁会话下也量了 `decode` / `offscreen` 行
  （`run_all.out.txt`），数值与锁屏表有出入（例如 1080p offscreen 140.5 vs 锁屏 157.7、4K30 offscreen 41.8 vs 56.8）；
  这里只把 10 个上屏行当作上屏结论，离屏行仍不外推成上屏结论。
- 数字由 `docs/evidence/p2/wave4-tools/check-spike-tables.py` 从日志逐项核对（表里每一格都对 `RESULT_ROW` / `RESULT_JSON`）。

## 硬解（VideoToolbox）与 60 s 不循环片源（2026-12-21，issue 5 ③）

### 问的问题

`docs/ARCHITECTURE.md` §6 的 P1 前置第三项：FFmpeg 的 VideoToolbox 硬件解码（H.264 / HEVC）
在这台 Apple M4 机器上真的 engaged 了吗（不是静默回退）？吞吐、每帧时间分布、进程与解码
线程 CPU、内存、seek、多路并发解码、丢帧率各是多少，和软解同口径比怎样？
第四项相关：验收片源换成 ≥ 60 s、不循环的，播 60 秒的丢帧与首末表现如何？

### 怎么跑（硬解矩阵）

```bash
spikes/a-video-to-gpui/gen_media.sh --long --open-gop   # 70 s 片源 + open-GOP 夹具（不入库）
spikes/a-video-to-gpui/run_hw.sh                         # 软解 vs VideoToolbox 完整矩阵 + 60 s 播放
```

`run_hw.sh` 用同一个 release 二进制、同一套报告格式跑五组（`SPIKE_SECONDS=6`、
`SPIKE_MULTI_SECONDS=4`、`SPIKE_LONG_SECONDS=60` 为默认值；有非看门狗失败（退出码 1/3 等）时脚本以非 0 退出，
只有 `realtime` 的退出码 2（看门狗/遮挡）会重试并保留 `exit 2` 行）：

1. 六个 10 s 片源（1080p30 / 4K30 / 4K60 × H.264 / HEVC）× 软解 / VideoToolbox 的 `decode`
   与 `offscreen`（不限速，每帧 `render_to_image`）；
2. 六个 10 s 片源的 60 Hz 模拟播放（`offscreen --pace-fps 60`）；
3. `seek`：四个 10 s 片源 + 显式 open-GOP HEVC 夹具，各 20 个打乱的目标（`--seeks 20`）；
4. `multi`：1080p30 H.264、4K30 H.264、4K30 HEVC，各 1 / 2 / 4 路并发解码（`--streams N`）；
5. 60 s 不循环播放：四个 70 s 片源 × 软解 / VideoToolbox 的 60 Hz 模拟播放
   （`--seconds 60 --warmup 2 --pace-fps 60`），以及三个 P1 验收片源的**上屏** `realtime`
   播放 60 s（硬件解码；只有解锁会话才跑）。

单独跑一个：

```bash
BIN="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release/spike-a-video"
M=spikes/a-video-to-gpui/.media

"$BIN" --mode decode --hwaccel videotoolbox --input "$M/h264-1080p30.mp4" --seconds 6 --warmup 1 --json
"$BIN" --mode offscreen --hwaccel videotoolbox --input "$M/hevc-4kp30.mp4" --seconds 6 --warmup 1
"$BIN" --mode offscreen --hwaccel videotoolbox --input "$M/hevc-4kp30.mp4" --pace-fps 60 --seconds 6 --warmup 1
"$BIN" --mode seek --hwaccel videotoolbox --input "$M/hevc-1080p30-opengop.mp4" --seeks 20
"$BIN" --mode multi --hwaccel videotoolbox --input "$M/hevc-4kp30.mp4" --streams 4 --seconds 4 --warmup 1
"$BIN" --mode offscreen --hwaccel videotoolbox --input "$M/hevc-4kp30-70s.mp4" --seconds 60 --warmup 2 --pace-fps 60
"$BIN" --mode realtime --hwaccel videotoolbox --input "$M/hevc-4kp30-70s.mp4" --seconds 60 --warmup 2
```

硬解怎么接的、结果怎么读：

- `--hwaccel videotoolbox`：与 `crates/editroom-media/src/hw.rs` 相同的 FFmpeg hwaccel 用法
  （`av_hwdevice_ctx_create(VIDEOTOOLBOX)` → `hw_device_ctx` + `get_format` 回调选
  `AV_PIX_FMT_VIDEOTOOLBOX` → `thread_count = 1`）；每帧解码后 `av_hwframe_transfer_data`
  回读成系统内存里的 NV12，再走原来的 `sws_scale` → `pack` → `paint_image`。回读单独计时为
  `readback` 阶段（报告 stage 表与 JSON 的 `readback_ms`）。
- **engaged 不是猜的**：逐帧按像素格式计数 `hw_frames` / `sw_frames`，报告的 `hw:` 行与
  `RESULT_JSON` 的 `hw_engaged`/`hw_frames`/`sw_frames`/`hw_error` 写明。`--hwaccel videotoolbox`
  若没有硬件帧（或设备上下文创建失败）就以退出码 3 结束、**不打印 `RESULT_ROW`**，不会把
  软解数字标成硬解。报告里的 `open-time hw format: no` 是常态：FFmpeg 的 VideoToolbox
  解码器在解第一帧时才调 `get_format`，以逐帧计数为准（下面所有硬解行都是 `hw_engaged=yes`、
  `sw_frames=0`）。
- **CPU 口径**：`进程 CPU%` 是整个 spike 进程（含 VideoToolbox 在进程内/驱动里的 CPU）在
  测量窗口内的 CPU 时间 / 墙钟，一核 = 100%；`解码线程%` 是调用 libavcodec 的那个线程。
  macOS 的 VideoToolbox 还会起系统 `VTDecoderXPCService` 进程解码，硬解运行多一行
  `xpc_cpu_pct`（同一窗口内所有 `VTDecoderXPCService` 进程 CPU 之和 / 墙钟，共享服务、近似）；
  实测 0.03–1.11%（非 multi 0.03–0.55%、multi 0.37–1.11%），可忽略，但如实列出
  （`RESULT_JSON` 的 `xpc_service_cpu_pct`）。
- **seek**：`到达` = 从调用 `avformat_seek_file`（回退到 ≤ 目标的关键帧）起，经
  `avcodec_flush_buffers`，解到第一个 pts ≥ 目标帧的时间；`仅 seek 调用` 只是 demux seek +
  flush；`未覆盖` 数「seek 后第一帧的 pts 已超过目标一个帧时长以上」的目标。这个模式量的是
  **裸 FFmpeg seek**，产品 `VideoDecoder::position_for_target` 回退一个 GOP 的逻辑见
  `docs/ARCHITECTURE.md` §4.1 与 issue 17（硬解路径在 `docs/evidence/p2/media-long10/` 已验证）。
- **multi**：N 个线程各开一个解码器同时解同一个片源；每路错误会出现在 `per_stream_errors`
  与报告的 `streams ok` 行；`解码线程 CPU% 和` 是各解码线程 CPU 之和（一核 = 100%）。
- **60 s 播放**的 `窗口内丢帧率` = `dropped_window` /（`shown` + `dropped_window`），只数测量
  窗口内被更新帧顶替、没画出来的帧；`dropped` 仍按整个进程生命周期（含预热）计。
- `峰值 RSS MiB`：`getrusage(RUSAGE_SELF).ru_maxrss`，整个进程生命周期峰值（不是窗口内）。
- **`seek` / `multi` 不启动管线的后台解码线程**：主程序在这两个模式下不 `Decoder::spawn`；
  报告与 `RESULT_JSON` 的 `background_decoders` 必须是 0（`spike5-tables.py` 逐条校验）。
  `--mode multi --streams N` 里恰好是 N 个解码器（每路一个线程），不是 N+1 个。
- `RESULT_ROW` 在 Phase 0 的 12 列后追加 4 列：`hwaccel|hw_engaged|readback|rss`。

### 结果

机器：Mac16,12 · Apple M4（10 核）· 16 GB · macOS 27.2.1 · Release 构建 · FFmpeg 8.1
（`libavcodec 62.28.100`）· Rust 1.100.0。测量分两轮（`docs/evidence/p2/spike5/logs/session.log`、
`docs/evidence/p2/spike5/REPORT.md` §0）：

- **解锁轮**（2026-12-21 16:34:29–16:52:18，修复 P1-1 之前的二进制）：
  `SPIKE_JOBS=4 SPIKE_SECONDS=6 SPIKE_MULTI_SECONDS=4 SPIKE_LONG_SECONDS=60 SPIKE_SKIP_BUILD=1 spikes/a-video-to-gpui/run_hw.sh`
  （rc=0）。`decode` / `offscreen` / 10 s 60 Hz 模拟播放 / 60 s 长片源模拟播放 / 上屏 `realtime`
  各只有一个管线解码器（P1-1 修复只去掉 `seek` / `multi` 多出来的后台解码器），数字不受影响；
  会话**已解锁**（`CGSSessionScreenIsLocked` 在开始与结束都不存在），显示器 60 Hz，`uptime`
  load 5.49 → 1.92；日志 `docs/evidence/p2/spike5/logs/spike-a-hw-unlocked.log`（从
  `results/spike-a-hw-20261221-163430.log` 逐字摘录、去掉已被取代的 seek/multi 段，47 个运行：
  12 decode + 32 offscreen（含 8 个 60 s 长片源）+ 3 realtime）。
- **seek / multi 修复后轮**（2026-12-21 17:17:15–17:19:12，修复后的二进制）：
  `SPIKE_SKIP_SHORT=1 SPIKE_SKIP_LONG=1` 只重测受 P1-1 影响的 `seek`（10 个运行）与 `multi`
  （18 个运行）——都是无窗口模式，**锁屏会话**（`CGSSessionScreenIsLocked=true`）不影响；
  `uptime` load 1.52 → 7.77；日志 `docs/evidence/p2/spike5/logs/spike-a-hw-seek-multi.log`
  （28 个运行；每个 `seek`/`multi` 的 `background_decoders` 都是 0）。为什么没在锁屏下重测
  60 s 离屏 paced：那需要 GPUI 窗口刷新，锁屏会话里系统会合并计时器（实测只有 16.6 fps、
  late ticks 158、lateness p95 7.4 s），不能作为测量；上屏 `realtime` 在锁屏下触发看门狗
  （exit 2、无数值）。这两组沿用解锁轮（同样只有一个管线解码器，不受 P1-1 影响）。

并发负载：测量期间本路不编译；机器**非空载**（别的应用进程：WindowServer、Edge、Lark 等），
每个运行 1 次。表格由 `docs/evidence/p2/spike5/spike5-tables.py` 从两份日志生成并逐格核对。

#### 10 s 片源：吞吐、每帧时间、CPU、内存（软解 vs VideoToolbox）

| 片源 | 后端 | 模式 | fps | 进程 CPU% | 解码线程% | 每帧 CPU ms | sws p50 | readback p50 | pack p50 | paint p50 | frame p50 | render p50 | 峰值 RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| h264-1080p30 | 软件 | decode | 822.5 | 705 | 93.6 | 8.6 | 0.49 | 0.00 | 0.56 | - | - | - | 161.9 |
| h264-1080p30 | 软件 | offscreen | 130.8 | 547 | 68.0 | 41.8 | 0.54 | 0.00 | 0.59 | 1.04 | 1.06 | 6.37 | 332.7 |
| h264-1080p30 | VideoToolbox | decode | 251.4 | 41 | 39.7 | 1.6 | 0.38 | 0.09 | 0.51 | - | - | - | 79.2 |
| h264-1080p30 | VideoToolbox | offscreen | 167.2 | 120 | 34.0 | 7.2 | 0.37 | 0.09 | 0.49 | 0.89 | 0.91 | 4.82 | 230.0 |
| hevc-1080p30 | 软件 | decode | 535.4 | 611 | 67.3 | 11.4 | 0.60 | 0.00 | 0.58 | - | - | - | 169.2 |
| hevc-1080p30 | 软件 | offscreen | 110.8 | 630 | 67.7 | 56.8 | 0.61 | 0.00 | 0.77 | 1.31 | 1.34 | 7.29 | 357.7 |
| hevc-1080p30 | VideoToolbox | decode | 237.4 | 51 | 49.3 | 2.1 | 0.56 | 0.16 | 1.05 | - | - | - | 87.1 |
| hevc-1080p30 | VideoToolbox | offscreen | 166.7 | 127 | 40.7 | 7.6 | 0.37 | 0.09 | 0.50 | 0.90 | 0.93 | 4.88 | 234.8 |
| h264-4kp30 | 软件 | decode | 145.5 | 576 | 97.0 | 39.6 | 2.82 | 0.00 | 3.51 | - | - | - | 478.3 |
| h264-4kp30 | 软件 | offscreen | 38.7 | 609 | 96.4 | 157.4 | 2.76 | 0.00 | 4.55 | 6.85 | 6.89 | 18.40 | 830.8 |
| h264-4kp30 | VideoToolbox | decode | 96.7 | 38 | 37.2 | 3.9 | 1.48 | 0.28 | 1.82 | - | - | - | 231.1 |
| h264-4kp30 | VideoToolbox | offscreen | 58.2 | 136 | 43.9 | 23.4 | 1.90 | 0.47 | 2.78 | 4.00 | 4.03 | 12.75 | 456.4 |
| hevc-4kp30 | 软件 | decode | 126.1 | 663 | 93.6 | 52.6 | 3.12 | 0.00 | 4.06 | - | - | - | 539.6 |
| hevc-4kp30 | 软件 | offscreen | 35.8 | 735 | 93.0 | 205.1 | 3.12 | 0.00 | 4.69 | 7.47 | 7.53 | 20.11 | 860.1 |
| hevc-4kp30 | VideoToolbox | decode | 100.9 | 51 | 50.6 | 5.1 | 1.48 | 0.56 | 3.04 | - | - | - | 257.4 |
| hevc-4kp30 | VideoToolbox | offscreen | 69.0 | 137 | 46.9 | 19.8 | 1.48 | 0.36 | 2.13 | 3.47 | 3.47 | 10.66 | 513.5 |
| h264-4kp60 | 软件 | decode | 148.7 | 569 | 98.7 | 38.3 | 3.11 | 0.00 | 3.56 | - | - | - | 457.8 |
| h264-4kp60 | 软件 | offscreen | 36.0 | 591 | 97.1 | 164.2 | 3.24 | 0.00 | 4.60 | 7.30 | 7.35 | 20.20 | 803.5 |
| h264-4kp60 | VideoToolbox | decode | 101.4 | 39 | 38.5 | 3.8 | 1.48 | 0.28 | 1.82 | - | - | - | 229.6 |
| h264-4kp60 | VideoToolbox | offscreen | 50.2 | 143 | 48.9 | 28.5 | 1.97 | 0.75 | 3.46 | 5.20 | 5.27 | 14.63 | 453.9 |
| hevc-4kp60 | 软件 | decode | 121.3 | 639 | 96.7 | 52.7 | 3.15 | 0.00 | 4.21 | - | - | - | 532.9 |
| hevc-4kp60 | 软件 | offscreen | 33.8 | 689 | 94.1 | 203.7 | 3.56 | 0.00 | 5.19 | 8.04 | 8.10 | 21.00 | 851.2 |
| hevc-4kp60 | VideoToolbox | decode | 99.6 | 52 | 51.0 | 5.2 | 1.57 | 0.48 | 2.94 | - | - | - | 253.9 |
| hevc-4kp60 | VideoToolbox | offscreen | 59.8 | 143 | 51.0 | 23.9 | 1.54 | 0.60 | 2.82 | 4.35 | 4.39 | 12.08 | 510.7 |

列：`decode` 是只解码 + 颜色转换（不开窗口）；`offscreen` 是解码 + GPUI 绘制 + 渲染读回
（不限速，测量循环上限）；`dec-thr%` 是调用 libavcodec 的线程；`readback` 是
`av_hwframe_transfer_data` 每帧 p50 ms；其余列含义同前面的表。这一轮的软解行与 §5 先前轮次
不是同一时间测的（机器负载不同），不跨轮对比；只在本轮内比软解与硬解。

#### 60 Hz 模拟播放（10 s 片源）

| 片源 | 后端 | fps | 进程 CPU% | 每帧 CPU ms | shown / received / dropped | 窗口内丢帧率 | 重叠 p50 / p95 / max ms | ticks / repeats / skipped / overruns / late | 峰值 RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| h264-1080p30 | 软件 | 30.0 | 36.6 | 12.2 | 180 / 212 / 1 | 0.00% | -6.0 / -5.6 / -5.3 | 360 / 180 / 1 / 0 / 1 | 283 |
| h264-1080p30 | VideoToolbox | 30.0 | 9.2 | 3.1 | 180 / 212 / 0 | 0.00% | 2.9 / 3.0 / 3.1 | 360 / 180 / 0 / 0 / 2 | 213 |
| hevc-1080p30 | 软件 | 30.0 | 27.5 | 9.2 | 180 / 212 / 0 | 0.00% | 2.1 / 2.6 / 2.8 | 360 / 180 / 0 / 0 / 1 | 295 |
| hevc-1080p30 | VideoToolbox | 30.0 | 15.2 | 5.1 | 180 / 212 / 0 | 0.00% | -3.6 / -3.4 / -3.1 | 360 / 180 / 0 / 0 / 1 | 216 |
| h264-4kp30 | 软件 | 30.0 | 78.6 | 26.2 | 180 / 212 / 0 | 0.00% | -7.3 / -7.1 / -7.0 | 360 / 180 / 0 / 0 / 2 | 796 |
| h264-4kp30 | VideoToolbox | 30.0 | 34.4 | 11.5 | 180 / 211 / 0 | 0.00% | -1.5 / -1.2 / -1.0 | 360 / 180 / 0 / 0 / 1 | 534 |
| hevc-4kp30 | 软件 | 30.0 | 89.0 | 29.7 | 180 / 212 / 0 | 0.00% | 6.7 / 6.9 / 7.0 | 360 / 180 / 0 / 0 / 2 | 860 |
| hevc-4kp30 | VideoToolbox | 30.0 | 41.3 | 13.8 | 180 / 212 / 0 | 0.00% | 3.4 / 3.8 / 4.0 | 360 / 180 / 0 / 0 / 2 | 558 |
| h264-4kp60 | 软件 | 60.0 | 155.5 | 25.9 | 360 / 422 / 2 | 0.00% | 5.5 / 6.3 / 6.5 | 360 / 0 / 2 / 0 / 1 | 794 |
| h264-4kp60 | VideoToolbox | 60.0 | 54.5 | 9.1 | 360 / 423 / 2 | 0.00% | -2.9 / -2.5 / -2.3 | 360 / 0 / 2 / 0 / 1 | 562 |
| hevc-4kp60 | 软件 | 60.0 | 177.0 | 29.5 | 360 / 422 / 2 | 0.00% | 4.8 / 4.9 / 5.2 | 360 / 0 / 2 / 0 / 1 | 859 |
| hevc-4kp60 | VideoToolbox | 60.0 | 56.8 | 9.5 | 360 / 423 / 2 | 0.00% | -4.6 / -4.2 / -4.0 | 360 / 0 / 2 / 0 / 1 | 563 |

`窗口内丢帧率` = `dropped_window` /（`shown` + `dropped_window`）；`shown / received / dropped`
与 `ticks / repeats / skipped / overruns / late` 是 spike 原有的计数（`dropped` 含预热）。
`重叠 p50 / p95 / max ms` 是时间线时钟 − 新帧 pts 的滞后；名义范围：30 fps 片源
−8.3…+25 ms，60 fps 片源 −8.3…+8.3 ms。

#### seek（20 个打乱目标，裸 FFmpeg seek）

| 片源 | 后端 | 目标数 | 到达 p50 / p95 / max ms | 仅 seek 调用 p50 ms | 每次解码帧数 | 失败 | 未覆盖 | 硬件 / 软件帧 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| h264-1080p30 | 软件 | 20 | 37.3 / 50.1 / 51.4 | 5.44 | 31.5 | 0 | 0 | 0 / 630 |
| h264-1080p30 | VideoToolbox | 20 | 126.3 / 219.7 / 227.4 | 0.06 | 31.5 | 0 | 0 | 630 / 0 |
| hevc-1080p30 | 软件 | 20 | 53.2 / 87.4 / 89.3 | 10.49 | 28.6 | 0 | 1 | 0 / 572 |
| hevc-1080p30 | VideoToolbox | 20 | 77.4 / 168.2 / 176.0 | 0.03 | 28.6 | 0 | 1 | 572 / 0 |
| h264-4kp30 | 软件 | 20 | 118.3 / 173.8 / 176.3 | 18.91 | 31.5 | 0 | 0 | 0 / 630 |
| h264-4kp30 | VideoToolbox | 20 | 314.2 / 464.3 / 465.6 | 0.07 | 31.5 | 0 | 0 | 630 / 0 |
| hevc-4kp30 | 软件 | 20 | 173.9 / 259.7 / 266.4 | 29.35 | 28.6 | 0 | 1 | 0 / 572 |
| hevc-4kp30 | VideoToolbox | 20 | 185.8 / 327.3 / 355.9 | 0.05 | 28.6 | 0 | 1 | 572 / 0 |
| hevc-1080p30-opengop | 软件 | 20 | 50.7 / 86.5 / 88.9 | 10.14 | 28.6 | 0 | 1 | 0 / 572 |
| hevc-1080p30-opengop | VideoToolbox | 20 | 91.7 / 184.8 / 186.7 | 0.04 | 28.6 | 0 | 1 | 572 / 0 |

#### 多路并发解码（1 / 2 / 4 路同时解）

| 片源 | 后端 | 路数 | 成功路数 | 合计 fps | 每路 fps | 进程 CPU% | 解码线程 CPU% 和 | 每帧解码 ms | 硬件 / 软件帧 | 峰值 RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| h264-1080p30 | 软件 | 1 | 1 | 1383.2 | 1383.2 | 859.9 | 7.0 | 0.6 | 0 / 5533 | 131 |
| h264-1080p30 | 软件 | 2 | 2 | 1444.2 | 702.0 / 742.2 | 962.2 | 8.9 | 1.3 | 0 / 5777 | 309 |
| h264-1080p30 | 软件 | 4 | 4 | 1423.5 | 345.2 / 356.8 / 372.2 / 349.2 | 976.2 | 9.8 | 2.7 | 0 / 5694 | 541 |
| h264-1080p30 | VideoToolbox | 1 | 1 | 262.2 | 262.2 | 14.1 | 9.9 | 3.7 | 1049 / 0 | 42 |
| h264-1080p30 | VideoToolbox | 2 | 2 | 631.5 | 315.5 / 316.0 | 28.1 | 19.8 | 3.1 | 2526 / 0 | 69 |
| h264-1080p30 | VideoToolbox | 4 | 4 | 1212.2 | 303.0 / 303.0 / 303.2 / 303.0 | 29.5 | 21.6 | 3.2 | 4849 / 0 | 92 |
| h264-4kp30 | 软件 | 1 | 1 | 404.0 | 404.0 | 920.6 | 4.9 | 2.3 | 0 / 1616 | 389 |
| h264-4kp30 | 软件 | 2 | 2 | 402.2 | 202.2 / 200.0 | 970.9 | 6.8 | 4.6 | 0 / 1609 | 806 |
| h264-4kp30 | 软件 | 4 | 4 | 390.8 | 95.2 / 101.2 / 94.2 / 100.0 | 977.8 | 5.6 | 9.7 | 0 / 1563 | 1431 |
| h264-4kp30 | VideoToolbox | 1 | 1 | 119.5 | 119.5 | 9.8 | 7.7 | 8.1 | 478 / 0 | 78 |
| h264-4kp30 | VideoToolbox | 2 | 2 | 249.0 | 124.5 / 124.5 | 20.3 | 16.2 | 7.7 | 996 / 0 | 137 |
| h264-4kp30 | VideoToolbox | 4 | 4 | 354.2 | 88.5 / 88.8 / 88.5 / 88.5 | 26.7 | 20.9 | 11.0 | 1417 / 0 | 195 |
| hevc-4kp30 | 软件 | 1 | 1 | 282.0 | 282.0 | 708.7 | 1.3 | 3.3 | 0 / 1128 | 444 |
| hevc-4kp30 | 软件 | 2 | 2 | 323.0 | 162.5 / 160.5 | 954.4 | 2.4 | 5.9 | 0 / 1292 | 911 |
| hevc-4kp30 | 软件 | 4 | 4 | 323.0 | 81.0 / 82.0 / 80.0 / 80.0 | 976.5 | 2.9 | 11.9 | 0 / 1292 | 1725 |
| hevc-4kp30 | VideoToolbox | 1 | 1 | 153.2 | 153.2 | 12.6 | 9.7 | 6.3 | 613 / 0 | 86 |
| hevc-4kp30 | VideoToolbox | 2 | 2 | 321.5 | 160.8 / 160.8 | 23.6 | 18.1 | 6.0 | 1286 / 0 | 148 |
| hevc-4kp30 | VideoToolbox | 4 | 4 | 355.8 | 89.0 / 88.8 / 89.0 / 89.0 | 26.6 | 20.5 | 11.1 | 1423 / 0 | 258 |

#### 60 s 不循环播放（70 s 片源）与上屏 realtime

| 片源 | 后端 | 模式 | 节奏 | 显示帧率 | 进程 CPU% | 每帧 CPU ms | shown / received / dropped | 窗口内丢帧率 | 重叠 p50 / p95 / max ms | 首帧 ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| h264-1080p30-70s | 软件 | offscreen | 60Hz | 30.0 | 42.7 | 14.2 | 1800 / 1862 / 1 | 0.00% | -6.1 / -5.7 / -5.4 | 144 |
| h264-1080p30-70s | VideoToolbox | offscreen | 60Hz | 30.0 | 23.3 | 7.8 | 1799 / 1862 / 0 | 0.00% | -0.2 / 5.6 / 5.7 | 147 |
| hevc-1080p30-70s | 软件 | offscreen | 60Hz | 30.0 | 47.1 | 15.7 | 1799 / 1862 / 0 | 0.00% | -1.4 / -0.9 / 8.7 | 113 |
| hevc-1080p30-70s | VideoToolbox | offscreen | 60Hz | 30.0 | 23.7 | 7.9 | 1799 / 1862 / 0 | 0.00% | -6.4 / 3.8 / 3.9 | 126 |
| h264-4kp30-70s | 软件 | offscreen | 60Hz | 30.0 | 125.6 | 41.9 | 1801 / 1862 / 1 | 0.00% | -0.4 / 1.2 / 6.1 | 173 |
| h264-4kp30-70s | VideoToolbox | offscreen | 60Hz | 30.0 | 37.9 | 12.6 | 1800 / 1862 / 0 | 0.00% | 2.2 / 2.3 / 2.5 | 157 |
| hevc-4kp30-70s | 软件 | offscreen | 60Hz | 30.0 | 143.9 | 48.0 | 1800 / 1862 / 1 | 0.00% | -8.1 / 8.6 / 8.8 | 163 |
| hevc-4kp30-70s | VideoToolbox | offscreen | 60Hz | 30.0 | 37.3 | 12.4 | 1800 / 1862 / 0 | 0.00% | -4.0 / -3.5 / 3.1 | 158 |
| h264-1080p30-70s | VideoToolbox | realtime | - | 30.0 | 22.3 | 7.4 | 1800 / 1862 / 0 | 0.00% | 11.6 / 11.7 / 12.2 | 147 |
| h264-4kp30-70s | VideoToolbox | realtime | - | 30.0 | 36.0 | 12.0 | 1800 / 1861 / 0 | 0.00% | 15.8 / 15.9 / 16.0 | 144 |
| hevc-4kp30-70s | VideoToolbox | realtime | - | 30.0 | 37.5 | 12.5 | 1800 / 1862 / 0 | 0.00% | 8.3 / 8.4 / 12.6 | 153 |

`offscreen 60Hz` 是 70 s 片源上模拟 60 Hz 网格播放 60 秒（预热 2 s）；`realtime` 是**真实上屏**
（解锁会话，显示器 60 Hz，按片源 30 fps 播放 60 秒），只跑 P1 验收点名的三个片源
（1080p30 H.264 与 4K30 H.264/HEVC）；1080p30 HEVC 只出现在上面的离屏 60 Hz 行，不重复上屏。`窗口内丢帧率` 与 `首帧 ms`
（进程启动到第一帧）如上。`显示帧率` 为测量窗口内不同帧数 / 窗口秒数；`重叠` 是时间线时钟 −
新帧 pts 的滞后。70 s 片源的码率约是 10 s 片源的 2.5 倍（见「片源」一节），这是比 §5 的
10 s 片源更重的负载。

### 读数（硬解与 60 s 播放）

- **硬件后端确实 engaged**：所有 VideoToolbox 运行 `hw_engaged=yes`、`sw_frames=0`（逐帧都是
  `AV_PIX_FMT_VIDEOTOOLBOX` 回读）；本轮没有一次静默回退，也没有触发退出码 3。
- **CPU 低一个量级，吞吐要分两种口径看**：
  - 10 s 片源只解码 + 颜色转换（`decode`）：硬解进程 CPU 38–52%（软解 569–705%）；
    单路吞吐软解更高（1080p H.264 822 vs 251 fps；4K30 HEVC 126 vs 101 fps）——软解靠
    frame 线程吃满 6–7 个核，硬解单路只有 1 个线程在等 VideoToolbox（解码线程 37–51%），
    多路时才把硬件管道喂满（见下）。
  - 解码 + sws + pack + `paint_image` + 读回的 `offscreen` 全管线：1080p 硬解 167 fps vs 软解
    111–131；4K30/4K60 硬解 50–69 fps vs 软解 34–39 fps；进程 CPU 硬解 120–143% vs 软解
    547–735%。4K 上软解把整机 CPU 吃满后吞吐塌下来，硬解反而更快。
  - `解码线程%` 的口径：硬解单线程（`thread_count=1`），等 VideoToolbox 的墙钟时间也在它的
    循环里；软解是调用 libavcodec 的主线程，libavcodec 的 frame 线程工作算在进程数字里。
  - `VTDecoderXPCService` 的 CPU 0.03–1.11%（39 个硬解运行：非 multi 0.03–0.55%，
    multi 0.37–1.11%；系统共享服务、近似读数），不是大头；进程 CPU 已经包含解码的 CPU。
- **60 Hz 模拟播放（10 s 片源）**：六组全部 30.0 / 60.0 fps、0 overrun、窗口内丢帧率 0.000%、
  重叠在名义范围内；CPU：1080p30 9.2–15.2%（软解 27.5–36.6%）、4K30 34.4–41.3%（78.6–89.0%）、
  4K60 54.5–56.8%（155.5–177.0%）；每显示一帧的进程 CPU 硬解 3.1–13.8 ms vs 软解 9.2–29.7 ms；
  峰值 RSS 硬解 213–563 MiB vs 软解 283–860 MiB（4K 省约 300 MiB）。
- **seek（裸 FFmpeg seek，20 目标）**：硬解 `seek_call` 0.03–0.07 ms vs 软解 5.4–29.4 ms
  （软解的 `avcodec_flush_buffers` 要等 frame 线程，代价随分辨率涨）；到目标帧的 `reach`
  硬解都更慢：1080p H.264 126 vs 37 ms p50、HEVC 1080p 77 vs 53、4K H.264 314 vs 118、
  HEVC 4K30 186 vs 174、open-GOP 夹具 92 vs 51 ms p50（硬解单线程解 29–32 帧，每帧等
  VideoToolbox 往返）。每次 seek 平均解 28.6–31.5 帧（2 s GOP 内落到目标）；10 组 200 个
  目标 0 失败；进程 CPU 硬解 9.1–13.5% vs 软解 464–816%；峰值 RSS 硬解 39–93 MiB vs
  软解 115–452 MiB。HEVC 片源（x265 默认 open-GOP）每片 1 个 `uncovered`（seek 落在 CRA 上、
  首帧 pts 已过目标），软硬解一致，是裸 FFmpeg seek 对 open-GOP 的落点特性；产品
  `VideoDecoder` 有回退一个 GOP 的逻辑（issue 17，media-long10 已有硬解验证）。
- **多路并发**：1/2/4 路全部成功，4 路也没有碰到 VideoToolbox 会话上限（每路都是硬件帧，
  报告 `streams ok N/N`；`background_decoders=0`，即恰好 N 个解码器）。硬解合计吞吐随路数
  上升：1080p H.264 262 → 632 → 1212 fps，4K H.264 120 → 249 → 354，4K HEVC 153 → 322 → 356；
  进程 CPU 只有 9.8–29.5%（解码线程之和 7.7–21.6%）；峰值 RSS 42–258 MiB。软解在 1 路就已
  吃满 CPU（709–921%）且多路几乎不涨：1080p H.264 1383 → 1444 → 1424 fps、4K H.264
  404 → 402 → 391、4K HEVC 282 → 323 → 323；4 路时 4K 峰值 RSS 1.40–1.68 GiB
  （硬解 0.19–0.25 GiB）。
- **60 s 不循环播放（70 s 片源）**：
  - `offscreen` 60 Hz 网格 8 个运行全部 30.0 fps（60 s 内显示 1799–1801 帧，名义 1800）、
    0 overrun、**窗口内丢帧率 0.000%**（`dropped_window=0`）；CPU 硬解 23.3–37.9% vs 软解
    42.7–143.9%；重叠在名义范围（max 最大 8.8 ms）；首帧 113–173 ms。
  - **上屏 `realtime` 60 s**（解锁会话，60 Hz 显示器，三个 P1 验收片源，硬解）：三个都是
    30.0 fps、`shown=1800`、`dropped=0`（窗口内丢帧率 0.000%，满足 P1 的 < 0.5%）、
    `window_active_ratio=1.0`；进程 CPU 22.3 / 36.0 / 37.5%（1080p H.264 / 4K30 H.264 /
    4K30 HEVC），每帧进程 CPU 7.4 / 12.0 / 12.5 ms；重叠 p50 11.6 / 15.8 / 8.3 ms、max
    12.2 / 16.0 / 12.6 ms（30 fps 片源在 60 Hz 刷新上的名义范围 −8.3…+25 ms）；首帧 144–153 ms。
  - 注意 70 s 片源码率约是 10 s 片源的 2.5 倍（见「片源」），所以 CPU 比 10 s 片源的播放高
    （1080p30 硬解 23.3% vs 9.2%；4K30 硬解 37.3–37.9% 与 10 s 片源的 34.4–41.3% 同量级）。
    不与 §5 的 10 s 数字并排比较。
- **内存**：`decode` 10 s 片源峰值 RSS 硬解 79–257 MiB vs 软解 162–540 MiB；`offscreen`
  1080p 硬解 230–235 MiB vs 软解 333–358 MiB，4K 硬解 454–514 MiB vs 软解 804–860 MiB；
  60 s 播放硬解 215–582 MiB vs 软解 320–923 MiB。


### 没测到的、要注意的（硬解与长片源）

- 只测了 macOS 的 VideoToolbox；D3D11VA / DXVA2 / VAAPI / NVDEC 没有机器。
- 硬解与软解的像素一致性不在这个 spike 里逐帧比对（产品 `editroom-media` 的测试有 PSNR ≥ 40 dB）；
  spike 只证明硬件帧确实回来了（`hw_frames` / `sw_frames`）。
- 机器非空载（WindowServer / Edge / Lark 等常驻），每个运行只做 1 次；数字不是空载基线，
  与 §5 的旧轮次不直接可比。
- `offscreen` 60 Hz 的丢帧率是模拟网格上「窗口内被顶替的帧」；上屏丢帧看 `realtime` 行的
  `shown / dropped`（本轮 3 个运行都是 1800 / 0）。`realtime` 的 `重叠` 是时间线时钟 − 新帧 pts，
  正值表示画面比时间线晚；不含显示管线固有延迟。
- 70 s 片源的码率是内容决定的（2.5× 10 s 片源），没有生成固定码率长片源；4K60 没有长片源。
- x265 默认 open-GOP：`hevc-1080p30.mp4` / `hevc-4kp30.mp4` 本身就是 open-GOP（`--open-gop`
  夹具只是显式化）；seek 的 `uncovered` 见上。
- 只测了 4 路并发（没触发上限，硬件实际能开多少路没探到边界）；10 s 片源的
  `decode`/`offscreen` 每个运行量 6 s（预热 1 s），`multi` 4 s（预热 1 s），长片源 60 s（预热 2 s）。
- 上屏（live）与 60 s 离屏 paced 依赖 GPUI 窗口刷新，**锁屏会话下会失效**：锁屏时 60 s 离屏
  paced 实测被系统合并计时器到 16.6 fps（late ticks 158、lateness p95 7.4 s），`realtime`
  触发看门狗（exit 2、无数值）。所以这两组只来自解锁轮（16:34–16:52）；修复后的 seek/multi
  轮是锁屏下跑的无窗口模式（不受影响）。`run_hw.sh` 对 `realtime` 的退出码 2 最多重试 5 次
  并记 `LIVE_ATTEMPT`，退出码 1/3 等真实失败不重试、直接记失败行并非 0 退出；解锁轮 3 个上屏
  运行都是一次成功（`LIVE_ATTEMPT … attempt=1`，无失败行）。音画同步与绝对对齐不在此 spike
  （issue 3 / §9 U2 仍未做）。

## 软解 60 s 上屏 `realtime`（2026-12-21，issue 5 ①/③ 补全）

spike5（上面「硬解（VideoToolbox）与 60 s 不循环片源」一节）的上屏 `realtime` 60 s 只跑了 VideoToolbox
三个 P1 验收片源；同一片源、同一口径的**软件解码**（`--hwaccel software`）60 s 上屏还没有。2026-12-21 的
解锁会话里用 spike5 同样的 70 s 不循环片源（`gen_media.sh --long`；本机生成 1080p H.264 40 s、4K30 H.264 232 s、
4K30 HEVC 413 s；sha256 见 `docs/evidence/p2/unlocked11/logs/spike-a-media.sha256`）补测：每个片源 1 次，
`--mode realtime --seconds 60 --warmup 2`：

```bash
BIN=.../release/spike-a-video
M=spikes/a-video-to-gpui/.media
"$BIN" --json --label h264-1080p30-70s --hwaccel software --mode realtime --input "$M/h264-1080p30-70s.mp4" --seconds 60 --warmup 2
"$BIN" --json --label h264-4kp30-70s   --hwaccel software --mode realtime --input "$M/h264-4kp30-70s.mp4"   --seconds 60 --warmup 2
"$BIN" --json --label hevc-4kp30-70s   --hwaccel software --mode realtime --input "$M/hevc-4kp30-70s.mp4"   --seconds 60 --warmup 2
```

会话**已解锁**（每轮前后 `CGSSessionScreenIsLocked` 不存在）；机器**非空载**，本路测量期间不编译（load：
1080p H.264 3.56 → 2.69、4K30 H.264 2.69 → 2.53、4K30 HEVC 2.53 → 3.42；
`docs/evidence/p2/unlocked11/logs/session.log`）。原始日志 `docs/evidence/p2/unlocked11/logs/spike-a-soft-live-*.log`；
表由 `docs/evidence/p2/wave4-tools/check-spike-tables.py` 对 `RESULT_JSON` 逐格核对。

**口径（与 spike5 硬解那组不同，不能直接并排）**：三次运行的窗口都是真窗口、由 GPUI 刷新回调驱动
（`timed_out=false`、`never_painted=false`），但**实测刷新回调只有约 30 Hz**（`vsync_fps` 30.4–33.0、
`interval` p50 33.33 ms），**不是 60 Hz**；`refresh_hz` 字段仍报显示器 60 Hz。窗口在这段时间里不是 key/前台
窗口（`window_active_ratio` 0.03–0.18，前台是别的应用）——窗口没有被遮挡（被遮挡时 GPUI 不给刷新回调、以退出码 2
结束），只是焦点不在它上面。spike5 硬解那 3 行是 60 Hz 且 `window_active_ratio=1.0`。（旁证：用 System Events 把
spike 窗口设为 frontmost 的短试里 `interval` p50 降到 16.67 ms（60 Hz）、`window_active_ratio` 升到 0.78–1.0，
但焦点被别的应用抢回；一次 60 s 试跑是混合的 40.9 回调/s、活跃 0.54，没有作为结果。试跑日志在
`docs/evidence/p2/unlocked11/logs/probes/`；没有改任何系统设置。）

| 片源 | 后端 | 模式 | 刷新回调 fps | interval p50 ms | refresh_hz | 窗口活跃 | 显示帧率 | 进程 CPU% | 每帧 CPU ms | shown / received / dropped | 窗口内丢帧率 | lateness p50 / p95 / max ms | 首帧 ms |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | --- | ---: |
| h264-1080p30-70s | 软件 | realtime | 32.98 | 33.33 | 60.0 | 0.18 | 29.983 | 41 | 13.6 | 1799 / 1862 / 1 | 0.056% | 0.8 / 1.0 / 1.2 | 122 |
| h264-4kp30-70s | 软件 | realtime | 30.38 | 33.33 | 60.0 | 0.03 | 30.000 | 123 | 41.1 | 1800 / 1862 / 0 | 0.000% | 31.5 / 31.6 / 31.7 | 156 |
| hevc-4kp30-70s | 软件 | realtime | 30.37 | 33.33 | 60.0 | 0.03 | 30.000 | 143 | 47.8 | 1800 / 1862 / 0 | 0.000% | 15.4 / 15.4 / 15.6 | 139 |

列：`刷新回调 fps` 是 `vsync_fps`（测量窗口内 paint 回调每秒次数，`interval` p50 33.33 ms ≈ 30 Hz）；
`refresh_hz` 是窗口报的显示器刷新率；`窗口活跃` 是 `window_active_ratio`（窗口是 key 窗口的帧占比）；
`显示帧率` 是每秒显示的不同帧数；`进程 CPU%` 是整个 spike 进程（一核 = 100%，整机 1000%）；
`每帧 CPU ms` = 窗口内进程 CPU 时间 / 显示帧数；`shown / received / dropped`、`窗口内丢帧率` 与 `lateness`
口径同上面硬解节（`lateness` = 时间线时钟 − 新帧 pts，在 30 Hz 刷新下名义上限约一帧 33 ms）；`首帧 ms` 是进程
启动到第一帧。

读数：

- **30 Hz 刷新下三个片源都稳在 30.0 fps**：1080p H.264 `shown 1799/1800`（窗口内丢 1 帧，0.056%）、
  4K30 H.264 与 4K30 HEVC 都是 `1800 / 1800`、0 丢帧；`received 1862` 含 2 s 预热与收尾。
- **CPU**（整进程、窗口内、一核 = 100%）：1080p30 H.264 41%（每帧 13.6 ms）、4K30 H.264 123%（41.1 ms）、
  4K30 HEVC 143%（47.8 ms）；峰值 RSS 286.8 / 810.1 / 896.6 MiB。这是 70 s 重片源（码率约 10 s 片源的 2.5 倍）
  上软解单轨上屏的代价，与 spike5「60 s 不循环播放」的软解离屏 60 Hz 模拟（42.7 / 125.6 / 143.9%、
  14.2 / 41.9 / 48.0 ms）同量级。
- **lateness**：1080p H.264 p50 0.8 / p95 1.0 / max 1.2 ms；4K30 H.264 p50 31.5 / p95 31.6 / max 31.7 ms；
  4K30 HEVC p50 15.4 / p95 15.4 / max 15.6 ms——三种相位，都在 30 Hz 一帧（33.3 ms）之内。lateness 是相对
  时间线时钟的显示滞后，不含显示管线固有延迟。
- **口径限制**：这组是 **30 Hz 刷新回调 + 窗口非前台**的解锁会话真窗口测量，**不是** spike5 硬解组的
  60 Hz / 活跃窗口口径；本次会话没有拿到干净的 60 Hz、窗口活跃的软解 60 s 轮（焦点被别的应用抢回，旁证见上）。
  所以它回答的是「30 Hz 刷新下软件解码 60 s 能否跟上」，**60 Hz 刷新下软解上屏的丢帧/CPU 没有本轮数据**
  （spike5 硬解组与 §5 的离屏数字都不能替代）。绝对对齐、显示管线固有延迟、耳听同样未测。

## 读数

**按播放节奏都跟上了**。四个 30 fps 片源在 12 秒里各显示了 360 个不同的帧，两次 4K60 是 720；
六次运行的拍数都是 720，repeats 在 30 fps 片源上是 360、在 4K60 上是 0：每两拍换一帧、每一拍换一帧，没有多也没有少。
片源只有 10 秒，从启动到测完的 14 秒里会循环一次，循环的接缝没有造成 overrun。
**画面没有落后于时间线**：`lateness_ms` 的 p50 在 4K60 是 5.0 ms、在 30 fps 片源上是 1.8–5.8 ms，
最大分别是 6.4–6.5 和 3.4–7.2 ms，都在名义范围（上限 8.3 ms 和 25 ms）之内。
skipped 每次运行都是 1。一个可能的来源是片源循环：时间线跳回 0，旧一遍还没显示的帧被新一遍的第一帧顶替；
它出在启动时还是接缝处，没有单独定位。

每一帧花在哪（模拟播放）：

| 阶段 | 1080p30 H.264 | 4K30 H.264 | 4K30 HEVC | 4K60 H.264 | 4K60 HEVC |
| --- | ---: | ---: | ---: | ---: | ---: |
| `sws_scale` YUV420P → BGRA（解码线程） | 0.67 | 1.43 | 1.43 | 1.43 | 1.43 |
| `pack` 按 stride 打包成紧凑缓冲（解码线程；4K 是一次 33 MB 的拷贝加一次 33 MB 的分配） | 0.62 | 2.24 | 2.31 | 2.31 | 2.34 |
| `paint_image` 建纹理 + CPU → GPU 拷贝（UI 线程） | 1.40 | 3.97 | 4.05 | 4.13 | 3.96 |
| UI 线程整帧（`render` 到 `paint_image` 返回） | 0.84 | 3.14 | 3.06 | 4.16 | 3.98 |
| 每显示一帧，整个进程的 CPU 时间 | 12.0 | 25.3 | 28.4 | 24.2 | 27.2 |
| 进程 CPU%（整机是 1000%） | 36 | 76 | 85 | 145 | 163 |
| 进程启动到第一帧画出来（ms） | 105 | 145 | 127 | 139 | 132 |

- **UI 线程很闲**：4K60 下每一拍 16.7 ms 里最多忙 4.0–4.2 ms（25%）。UI 线程的成本主要随分辨率变
  （1080p 约 0.8 ms，4K30 约 3.1 ms，4K60 约 4.0–4.2 ms）；4K60 比 4K30 高出的 1 ms
  和解码线程的负载翻倍同时出现，没有拆开量。
- **每帧的 CPU 成本随分辨率跳**：1080p 约 12.0–12.2 ms，4K 约 24.2–28.4 ms，
  和片源的帧率基本无关；所以播放的 CPU% ≈ 每帧成本 × 帧率：4K30 是 76–85%，4K60 是 145–163%。
- **模拟播放里颜色转换更慢**：1080p 的 `sws_scale` 在只解码跑满时是 0.36 ms，在模拟播放里是 0.60–0.67 ms。
  后一种情况下解码线程大部分时间在等队列，每一帧都是「歇了一下再干」；具体是时钟频率还是缓存的原因没有查。
- **和解码线程抢内存带宽**：只造帧时 4K 的 `paint_image` 是 2.79 ms，放进全管线涨到 4.0–4.1 ms
  （4K 每帧要写 33 MB 的 BGRA，再由 GPUI 拷一次）。
- **解码跑满时的每帧成本和按播放节奏跑时是同一量级**：只解码 H.264 4K 每帧 24.4–25.6 ms、HEVC 4K 每帧
  31.4–32.9 ms；模拟播放里分别是 24.2–25.3 和 27.2–28.4 ms。解码的代价由片源决定，
  跑多快只是把这个代价乘上帧率。

所以**软件路径做单轨的 4K60 播放是够的**。硬解和零拷贝要解决的不是「单轨放不动」，而是多轨叠加、调色时的余量，以及功耗
（MacBook Air 没有风扇；功耗没有测）。见 `docs/ARCHITECTURE.md` §4.3。

## 出入

同一档在不同轮之间的出入（都相对本轮，取各档里最大的一个）：

- **不限速的六行**跑了六轮：帧率最大出入 5.7%，CPU% 最大出入 4.8%。
- **只解码的四行**和**模拟播放**的现行口径各只有两轮可比（「预热不计入」和「按播放节奏测」都是评审之后才改的）：
  只解码的帧率出入 1.6%、CPU% 出入 2.0%；模拟播放的 CPU% 出入 1.3%。
- 这些轮次都是在锁屏状态下跑的。会话解锁之后离屏数字也会变，幅度没有数据。

## 如果 GPUI 吃不下：备选方案

这次没有遇到「GPUI 吃不下」的情况，但把路摸清楚了，留给 P1 / P2：

1. **macOS 零拷贝**：GPUI 自带 `surface(CVPixelBuffer)` / `Window::paint_surface`，用 `CVMetalTextureCache` 直接把 IOSurface 当纹理，
   省掉 `sws_scale`、打包、上传这三步（4K 每帧合计 8 ms 左右，外加两次 33 MB 的内存写入）。
   限制：它的着色器只接受 NV12 全范围 + BT.601，颜色不对，编辑器不能直接用。正路是用 GPUI 的 `NativeView` 在窗口里嵌自己的 Metal 视图，
   着色器自己写（`docs/ARCHITECTURE.md` §3.2）。
2. **Windows / Linux 零拷贝**：GPUI 的渲染后端是 D3D11 / wgpu，但没有公开设备或图集接口；备选是子窗口交换链，或给 GPUI 提补丁。
   这两个后端的源码 Phase 0 没有读过。
3. **退一步的优化**（仍走 CPU 上传）：让 `sws_scale` 直接写进 GPUI 持有的缓冲，省掉打包那一步（4K 每帧 2.3 ms 和一次 33 MB 的写入）；
   每帧新分配一块 BGRA 缓冲（spike 里就是这样，4K 每帧 33 MB）改成缓冲池。libavcodec 自己不能直接输出 BGRA。
   缓冲池在 P1 是播放器的前置项，不是备选（`docs/ARCHITECTURE.md` §4.3、§9 R6）。

## 没测到的、要注意的

- **上屏在锁屏轮次没测到**（`realtime` / `max` / `upload` 以退出码 2 结束，见 `docs/evidence/spike-a-run.log`）：
  锁屏会话里 GPUI 不给窗口刷新回调。离屏和真实上屏差三样：没有按显示器刷新对齐；没有 `nextDrawable` 和 present 的等待；
  模拟播放不读回像素，连 GPU 把这一帧画出来那一步也没有——**离屏数字不能外推成上屏结论**。
  2026-12-19 的解锁会话补测了上屏（「解锁会话补测：上屏」），但每个上屏运行只有 1 次、机器非空载，
  没有做重复轮次的出入统计，也没有测屏幕上真实显示延迟 / ProMotion 帧节奏。
- **模拟播放用的是软件定时器**，它自己会晚：这一轮拍间隔的 p95 是 18.2–18.3 ms、p99 是 18.5–18.6 ms（计划 16.67 ms）。
  真实的刷新由显示链路驱动，没有这种抖动。
- 4K 的画布是 2940×1726 而不是 3840×2160：这块屏的逻辑点只有 1470×956，放不下 1:1 的 4K 窗口，GPU 做了缩放。上传的仍是完整的 4K 帧。
- 机器上还有别的会话。测量期间本仓库没有编译任务，但不是空载：同一会话的代理进程自己就占着一个核的一到两成，其它后台进程另计；没有做任何隔离。
- 片源只有 10 秒并且循环，每个运行里接缝处要重新打开文件。P1 的验收要换 ≥ 60 秒、不循环的片源。
- spike 每帧新分配一块 BGRA 缓冲，没有池化；分配器的开销含在各阶段的耗时里，没有单独的口径。
- 硬解只测了 macOS 的 VideoToolbox（见上面「硬解（VideoToolbox）与 60 s 不循环片源」一节）；D3D11VA / VAAPI / NVDEC 没有机器，未测。
