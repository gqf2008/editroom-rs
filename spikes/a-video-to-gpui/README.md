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
- 硬解（VideoToolbox / D3D11VA / VAAPI）不在本 spike 范围内。
