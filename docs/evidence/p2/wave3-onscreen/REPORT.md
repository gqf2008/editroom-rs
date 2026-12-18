# Wave 3 — 真上屏测量（FULL-PARITY §9 / issue 10）

分支 `team/onscreen4`（worktree `.worktrees/onscreen4`，基于 `main 96f7dfd`）。
范围：解锁会话里的真实 editor 窗口上屏截图、真上屏 present 帧率（Spike A `realtime` / `max` / `upload`）、
可听设备时钟下音画同步（Spike B `live`）、脚本小修与文档回填。没有新增任何行为开关，没有改 `editroom-settings`，
没有改系统设置（未动 `defaults` / `pmset` / 默认音频输出设备）。

> 口径提醒（AGENTS.md §11）：离屏数字不能外推成上屏结论。本目录的 present / sync 数字全部来自**已解锁**会话的
> 上屏模式；`docs/evidence/p2/e2e/playback.*`（`scripts/playback-metrics.sh`）仍是 `silent:true`、系统墙钟主时钟口径
> （播放器不开窗、无 present），不能与本目录的 live 行直接比较。

## 0. 机器、会话与权限

原始记录：`logs/env.log`、`logs/session.log`、`logs/build.log`。

- 机器：Mac16,12 · macOS 27.2.1 (26B131) · Apple M4 · 10 逻辑核 · 16 GB RAM。
- 显示：`system_profiler` 报 2560×1664；逻辑点 1470×956 @2x（整屏截图 2940×1912 px；editor 窗口 1470×923 pt → 2940×1846 px）。
  Spike A 的 live 行里 `refresh_hz=60.0`、`vsync_fps=60.0`、`scale_factor=2.0`、`window_active_ratio=1.0`；
  1080p 画布 1920×1138 px，4K 画布 2940×1726 px（逻辑屏放不下 1:1 的 4K，GPU 缩放）。
- 工具链 / 库：rustc / cargo 1.100.0；FFmpeg CLI 8.1；libavcodec 62.28.100 / libavformat 62.12.100 / libavutil 60.26.100。
- 锁屏状态（`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -`）：全程 **unlocked**
  （`CGSSessionScreenIsLocked` 键不存在）。开始前、每次测量前后各查一次，见 `logs/session.log`。
- 防锁屏：`caffeinate -d -i -u -t 7200` 后台运行（PID 28592，01:00 启动，结束时 kill，见 §5）；未改 `defaults` / `pmset`。
- Screen Recording 权限：可用。整屏 `screencapture -x` → 2940×1912 PNG 691,123 B（YAVG 221、YMIN 19，含真实窗口内容）；
  窗口 `screencapture -x -o -l <windowid>` → 2940×1846 PNG（6 张，见 §1）。
  **更正上一轮（`wave3-platform/REPORT.md` §3）的判断**：19:09 那次的 1000×1000 / 21,435 B「占位图」其实是
  GPUI 自带的 500×500 pt 辅助窗口（2x → 1000×1000 px）的真截图，不是权限占位图；`01_editor_paused` 的 15,164 B 是
  1470×33 pt 辅助窗口（2x → 2940×66 px）。根因见 §1.1。
- 并发负载：测量期间本路不编译（先构建好）；机器上仍有别的会话的进程（非空载：Spike A 开始/结束时 load 3.36 / 5.24，
  Spike B 见 §3；当时有 VoxSeat `desk-ui` 等进程）。数字不是空载基线。

## 1. 真实 editor 窗口上屏截图（`scripts/onscreen-capture.sh`）

### 1.1 脚本两处缺陷与修复

首次在解锁会话实跑（01:00:16，原始日志 `logs/onscreen-capture-attempt1.log`）失败：01/02/02b 抓到的
15,164 B（2940×66）和 21,435 B（1000×1000）不是权限占位图，而是 editroom-app 名下 5 个 layer-0 辅助窗口里的两个
（4 个 1470×33 横向条 + 1 个 500×500 方块，`kCGWindowIsOnscreen` 缺省 = false；真正的主窗口是 1470×923 且 onscreen=1）；
03/04/05 因为 `window_info` 只取窗口列表里第一个 layer-0 窗口（永远是非 onscreen 的辅助窗口），
`wait_window` 40 次后脚本驱动的 app 已退出，报 `FAIL: no window`。

改 `scripts/onscreen-capture.sh`：

1. `window_info` 枚举该 pid 全部 layer-0 窗口，**优先 onscreen、再取面积最大**的一个（选中真实 editor 主窗口）。
2. 04 magic 提示词 `add a marker at 0:02 Intro` 必败：`--marker 2:Intro` 建工程时已在 2 s 放过 `Intro` 标记，
   `LocalRules` 再在 2 s 放一个被 `addMarker` 拒绝（`project edit failed: a marker already sits within half a frame of
   2.000000s`）。改为 `add a marker at 0:05 Intro` → 面板展示计划 `[1] Add marker "Intro" at 5s`（预览，不应用）。

### 1.2 结果（入库轮次：2026-12-19 01:07:28，HEAD 96f7dfd）

命令（`EDITROOM_APP` 指向先构建好的 evidence 二进制；`CARGO_JOBS=2`）：

```bash
EDITROOM_APP=/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/debug/editroom-app \
CARGO_JOBS=2 scripts/onscreen-capture.sh docs/evidence/p2/wave3-onscreen/shots
# 退出码 0；ONSCREEN-CAPTURE OK: 6 shots
```

注：设置了 `EDITROOM_APP` 时脚本不构建、也不使用 `CARGO_TARGET_DIR`（未设置 `EDITROOM_APP` 时脚本才用
`scripts/lib/target-dir.sh` 算出的 worktree target `onscreen4-6f2376fc` 做 evidence 构建）。本次 app 二进制是提前在
worktree 里用共享 target 构建的：`CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94
cargo build -p editroom-app --features evidence -j 2` rc=0（`logs/build.log`，二进制时间 00:53）。
工程由 app 自己的 CLI 从 `.media` 真实素材创建并保存（不是 `--demo` 壳）：`shots/real-media.room`
（4 个媒体引用：`clip-a.mp4`、`clip-b.mp4`、`clip-c.mov`、`music.m4a`；标记 `2:Intro`）。
`shots/capture.log` 记录每张图的窗口 id、onscreen、bounds、PNG 大小；`logs/shots-verify.log` 记录 `sips` 尺寸、
字节数、sha256 前缀与 `ffmpeg signalstats`。6 张都做了 JPEG 缩小图自查（未入库；原图全分辨率入库）。

| 文件（`shots/`） | 状态 | 窗口 id / bounds (pt) | PNG 尺寸 / 字节 | YAVG | 画面 |
| --- | --- | --- | --- | ---: | --- |
| `01_editor_paused.png` | paused @ 2.00 s | 66403 · 1470×923+0+33 | 2940×1846 / 550,984 | 65.11 | 真实 editor：媒体库、预览（clip-a testsrc 帧）、时间线、标记 Intro |
| `02_playing.png` | `--play` 播放中 | 66412 · 1472×925+-1+32 | 2940×1846 / 560,944 | 65.09 | 播放中（暂停图标、播放头 6.40 s = 时间码 00:00:06:12，按 30 fps 记 6 + 12/30 s；解码统计行） |
| `02b_playing_later.png` | 1 s 后 | 同上 | 2940×1846 / 564,242 | 64.74 | 播放中，帧与播放头前进（7.57 s = 时间码 00:00:07:17，按 30 fps 记 7 + 17/30 s） |
| `03_export_panel.png` | `command export` | 66421 · 1470×923+0+33 | 2940×1846 / 580,715 | 58.90 | Export 面板（路径、Format/Resolution/Quality/Loudness、Start/Close） |
| `04_magic_panel.png` | `prompt …` | 66430 · 1470×923+0+33 | 2940×1846 / 630,449 | 49.66 | Magic 面板：prompt、provider 行、计划 `[1] Add marker "Intro" at 5s` |
| `05_graded.png` | select+grade+look | 66439 · 1470×923+0+33 | 2940×1846 / 583,362 | 66.82 | Inspector 选中 clip-a：Look=Golden hour、Exposure +0.80、预览已调色 |

每张 YMAX=235 / YMIN=16（非空白、非全黑、非占位图）。原始日志与脚本文件：`shots/capture.log`、`shots/*.app.log`、
`shots/*.txt`、`shots/real-media.room`、`shots/build-project.out`。

注（尺寸口径）：`CGWindow` bounds 报的是 1472×925 pt（部分轮次 1470×923 pt），比 `screencapture -o`（不含窗口阴影）
截到的内容 1470×923 pt @2x → 2940×1846 px 大约大 1 pt（= 2 px），属于窗口边界含阴影/标题栏取整的差异。

**过程说明（如实记录）**：修复后第二次运行（01:05，同命令同二进制）6 张都拿到，但 01 与 03 的画面状态与命令行不符
（01 显示 0:41:08 且预览黑；03 显示 0:16:18 且没有 Export 面板），02 字节也与后一轮不同；同命令 01:07 重跑得到与命令行
一致的画面（01 字节数与手工同参抓图 550,984 B 相同；04/05 两轮字节相同）。01:05 那轮的原因未定位，其 01/03 两张异常
PNG 已入库到 `logs/abnormal-run3/` 供复核：`01_editor_paused.png` 381,255 B sha256
`b5d15a5609ae767691f2bbba383f6aeded4ed914e497685d9e258eff473d0403`、`03_export_panel.png` 380,544 B sha256
`f7710464ffe395f56bd64c6032383d16660a87af52bad5b8cd7111f96812edd6`（均 2940×1846，YAVG 36.60 / 36.59；
校验与 01:05 轮 capture.log 原文在 `logs/abnormal-run3/verify.log`）；三轮 capture.log 原文都在 `shots/capture.log`
（另有 `logs/onscreen-capture-attempt1.log`）。入库到 `shots/` 的是 01:07 这一轮。

## 2. 真上屏 present 帧率（Spike A，解锁会话）

命令：

```bash
SPIKE_JOBS=2 SPIKE_RESULTS_DIR=docs/evidence/p2/wave3-onscreen/logs/spike-a spikes/a-video-to-gpui/run_all.sh
# rc=0；28 个运行（decode/offscreen/paced + realtime/max/upload），无 exit 2 行
```

原始输出：`logs/spike-a/spike-a-20261219-010924.log`（每个运行的完整报告 + `RESULT_ROW` + `RESULT_JSON`）、
`logs/spike-a/run_all.out.txt`（`run_all.sh` 打印的汇总表）。会话：开始/结束都 **unlocked**（`logs/session.log`）；
10 个 live 运行全部 `window_active_ratio=1.0`、`refresh_hz=60.0`、`vsync_fps=60.0`、`timed_out=false`、`never_painted=false`。
每个运行量 12 s、预热 2 s。Release 构建（`cargo build --release -p editroom-spike-a-video -j 2`）。

### 2.1 上屏行（本次的目标数字）

| 片源 / 合成 | 模式 | display_fps | vsync_fps | shown | received | dropped | decoded_fps | cpu% (进程) | dec-thr% | cpu/f ms | paint p50 | frame p50 | 首帧 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| h264-1080p30 | realtime | 30.0 | 60.0 | 360 | 423 | 2 | 30.24 | 27.5 | 3.9 | 9.2 | 1.19 | 0.84 | 163.9 |
| hevc-1080p30 | realtime | 30.0 | 60.0 | 360 | 423 | 2 | 30.21 | 29.5 | 3.7 | 9.8 | 1.17 | 0.88 | 143.0 |
| h264-4kp30 | realtime | 30.0 | 60.0 | 360 | 423 | 2 | 30.07 | 99.9 | 16.2 | 33.3 | 5.44 | 3.76 | 309.3 |
| hevc-4kp30 | realtime | 30.0 | 60.0 | 360 | 423 | 2 | 30.08 | 113.2 | 16.7 | 37.7 | 5.52 | 4.32 | 290.6 |
| h264-1080p30 | max | 60.0 | 60.0 | 720 | 3352 | 2514 | 237.38 | 199.2 | 30.3 | 33.2 | 1.29 | 1.34 | 146.9 |
| hevc-1080p30 | max | 60.0 | 60.0 | 720 | 3356 | 2517 | 237.58 | 246.8 | 31.4 | 41.1 | 1.36 | 1.41 | 138.1 |
| h264-4kp30 | max | **58.4** | 60.0 | 701 | 1462 | 645 | 103.14 | 544.9 | 92.8 | 93.3 | 8.60 | 8.67 | 244.3 |
| hevc-4kp30 | max | **58.5** | 60.0 | 702 | 1507 | 688 | 106.39 | 636.3 | 90.4 | 108.8 | 8.12 | 8.18 | 170.9 |
| synthetic-1080p | upload | 60.0 | 60.0 | 720 | 0 | 0 | 0.0 | 24.8 | 0.0 | 4.1 | 2.03 | 3.11 | 188.2 |
| synthetic-4k | upload | 60.0 | 60.0 | 720 | 0 | 0 | 0.0 | 45.9 | 0.0 | 7.6 | 4.42 | 6.64 | 140.6 |

读法：

- **按片源帧率的真实上屏播放（realtime）四档都稳在 30.0 fps**（12 s 测量窗口内 `shown=360`、`dropped=2`；
  `received=423` 是 UI 侧收到总量，含 2 s 预热与收尾）。CPU 是进程级（整机 1000%）：1080p 约 28–30%（每显示一帧进程 CPU 9.2–9.8 ms），
  4K30 约 100–113%（每帧 33.3–37.7 ms），其中解码线程整个生命周期占 16.2–16.7%。
- **显示器刷新是 60 Hz**（`refresh_hz=60.0`）；`max`（能画多快画多快）1080p 做到 60.0 fps，
  4K 只到 58.4–58.5 fps（12 s 丢了 645–688 帧里的多数，shown 701/702/720），CPU 545–636%、每帧进程 CPU 93–109 ms ——
  4K 在 max 负载下开始出现 present 槽迟到。这和 `offscreen --pace-fps 60`（锁屏时）的 30.0/60.0 不同：那是模拟网格，不是 present。
- **upload（纯 GPUI 图像路径，不解码）**：1080p / 4K 都能跟上 60 Hz（720/720），每帧进程 CPU 4.1 / 7.6 ms。
- realtime 的 `lateness_ms`（时间线时钟 − 新帧 pts，画上去那一刻）：h264-1080p p50 13.2 / p95 16.64 / max 16.98 ms；
  hevc-1080p 12.7 / 12.81 / 16.68；h264-4kp30 6.32 / 6.58 / 16.69；hevc-4kp30 2.84 / 16.66 / 16.73
  （30 fps 片源在 60 Hz 刷新上的名义范围 −8.3 … +25 ms，全部在内）。
- 口径：cpu% = 测量窗口内整个进程的 CPU 时间 / 墙钟（一核 = 100%，整机 1000%）；dec-thr% = 调用 libavcodec 的那个线程
  整个生命周期（含预热）；cpu/f ms = 进程 CPU / 显示帧数；paint / frame p50 单位 ms（paint = `paint_image` 建纹理+上传，
  frame = 从 `render` 到 `paint_image` 返回）；first frame = 进程启动到第一帧画出来。
  `dropped`（max）= 解码出来但被后来帧顶替、没上屏的帧；realtime 的 `dropped=2`。
- 与 Spike A README 的锁屏表的关系：锁屏表里的 `realtime`/`max`/`upload` 全是 `exit 2`；本表是同一台机器的解锁会话实测。
  同一轮的 `decode` / `offscreen` 行也在解锁会话下量了（见 `run_all.out.txt`），数值与 README 的锁屏表有出入
  （如 1080p offscreen 140.5 vs 锁屏 157.7、4K30 offscreen 41.8 vs 56.8、1080p paced CPU 37 vs 36）——
  解锁会话的 offscreen 数字不能和锁屏表混比，这里只把 live 行当上屏结论。

## 3. 可听设备时钟下音画同步（Spike B，解锁会话）

命令：

```bash
SPIKE_JOBS=2 SPIKE_RESULTS_DIR=docs/evidence/p2/wave3-onscreen/logs/spike-b spikes/b-audio-sync/run_all.sh
# rc=0；4 个运行：beeps-wav/m4a/adts timer + beeps-wav live，每个量 60.0 s、预热 3 s
```

原始输出：`logs/spike-b/spike-b-20261219-011632.log`（完整报告 + `RESULT_ROW` + `RESULT_JSON`）、
`logs/spike-b/run_all.out.txt`（汇总表）、`logs/spike-b/spike-b-timer-frame.png`（timer 模式存的一帧）。
会话：开始/结束都 **unlocked**（`logs/session.log`：start load 4.10，end load 2.84）；`caffeinate` 同 §0。
音量：默认 `--gain 0.02`（提示音很轻）；没有长时间大声播放。

### 3.1 默认输出设备（实测）

- `kAudioHardwarePropertyDefaultOutputDevice`（CoreAudio，`dOut`）= id 105 **「ToDesk Virtual Audio」**
  （`logs/env.log`），不是内置扬声器。
- cpal 实际打开的设备（Spike B 报告）：`ToDesk Virtual Audio · 48000 Hz · 2 ch · F32 · 256 frames per callback
  (asked 256) · device I/O buffer 256 frames`；`latency_ms 5.33 = buffer 256 + device 0 + safety 0 frames`。
- `system_profiler SPAudioDataType` 同时列出内置的「MacBook Air扬声器」（48000 Hz 2ch，默认系统输出）与
  ToDesk Virtual Audio / vdev-audio A/B（虚拟设备）；`osascript -e 'get volume settings'` 读得 `output muted:true`。
  **没有改系统默认输出设备或音量**（任务禁止改系统设置）。因此本节量的是该虚拟 CoreAudio 输出设备的时钟与延迟属性，
  不是内置可听扬声器的路径；也没有耳听验证。重跑到内置扬声器的方法见 §4。

### 3.2 live 行（真上屏、刷新回调驱动）

| input | mode | frames | mean | |e| p50 | p95 | p99 | max | drift | latency ms | cb | interval p50 / p95 / p99 / max ms | offset |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| beeps-wav | timer | 3584 | −0.25 | 0.96 | 4.21 | 6.30 | 18.33 | −0.20 | 5.33 | 256 | 16.74 / 18.88 / 24.68 / 37.48 | – |
| beeps-m4a | timer | 3600 | −0.14 | 0.85 | 2.60 | 4.44 | 10.09 | +0.17 | 5.33 | 256 | 16.76 / 18.47 / 20.15 / 25.62 | 0.00 |
| beeps-adts | timer | 3599 | −0.09 | 1.27 | 2.66 | 3.79 | 11.52 | +0.00 | 5.33 | 256 | 16.68 / 20.91 / 22.86 / 29.18 | −21.38 |
| **beeps-wav** | **live** | **3600** | **+4.02** | **4.02** | **4.14** | **4.14** | **9.39** | **−0.12** | **5.33** | **256** | **16.67 / 16.85 / 17.00 / 43.76** | – |

live 行要点（`beeps-wav`，60.00 s，3600 帧 = 60 Hz 刷新每一拍一帧，11833 次音频回调）：

- **误差的定义**：同步误差 = 播放头显示的时间线时刻 − 该帧画出来那一刻 `heard(X)` 算出的「正在听到的时间」。
  `heard(X)` 由 cpal 输出回调计数驱动（`submitted(X) − (buffer + device latency + safety offset)`），每次回调按设备
  实际消费的帧数重锚定。live 模式画播放头时取 `heard(绘制时刻 + lead)`，默认 `--lead-ms` = 1000/240 = **4.17 ms**
  （源码注释：按 120 Hz 刷新取「一帧在屏幕上停留时间的中点」；本机实际是 60 Hz 屏，一帧在屏 16.67 ms）。
- 因此 **mean +4.02 ms 基本就是那 4.17 ms 的故意提前量**（比 lead 小 0.15 ms）：`|e|` p50 4.02、p95 4.14、p99 4.14、
  max 9.39 ms（一次比 lead 高约 5.2 ms 的离群），60 s 内 drift **−0.12 ms**。把它理解成「播放头比 `heard(now)` 领先 4 ms」
  即可；真实屏幕上看到的时刻还要再加显示管线的固有延迟（`nextDrawable`/present + 屏幕停留）；
- 音频侧很稳：11833 次回调间隔 jitter p95 0.02 ms / p99 0.04 ms / max 0.18 ms；刷新间隔 p50 16.67 ms、
  p95 16.85 ms、p99 17.00 ms（max 43.76 ms 一次长停，对应 max 误差离群）。
- timer 行是离屏 `render_to_image` 口径（锁屏下也能跑），本轮的数值与 README 锁屏表不同（p50 0.85–1.27 vs 0.49–0.66；
  render p50 4.50–9.10 vs 6.38–6.80）：一是在虚拟输出设备（latency 5.33 ms）而不是内置扬声器（锁屏轮 7.58 ms），
  二是解锁会话；两表不混比。ADTS 的 −21.38 ms 起点偏移与 README 一致。

### 3.3 与 `scripts/playback-metrics.sh` 的口径差异

`scripts/playback-metrics.sh`（`docs/evidence/p2/e2e/playback.{log,json}`）用 `player_bench` 的 `silent: true`：
不开窗、无 present、音频设备收到全零采样、主时钟是系统墙钟（不是输出设备时钟）；其中 underrun 计数是真实管线，
但帧率/迟到不是上屏数字。本节的 Spike B `live` 是**刷新回调驱动的真上屏** + cpal 输出设备时钟，两者不可混比。

## 4. 未验证项与阻塞

- **内置可听扬声器上的 live 同步**：未测。测量时系统默认输出是 ToDesk Virtual Audio（§3.1），`output muted:true`；
  任务禁止改系统设置（未切默认输出设备、未取消静音）。rerun（用户把 macOS 声音 → 输出切到「MacBook Air扬声器」后）：
  ```bash
  SPIKE_JOBS=2 SPIKE_RESULTS_DIR=docs/evidence/p2/wave3-onscreen/logs/spike-b spikes/b-audio-sync/run_all.sh
  # 或单跑 live：<target>/release/spike-b-audio --mode live \
  #   --input spikes/b-audio-sync/.media/beeps-48000.wav --seconds 60
  ```
  预期那时 `latency_ms` 回到 7.58（buffer 256 + device 60 + safety 48 frames，见 Spike B README）。
- **绝对音画对齐（ARCHITECTURE §9 U2 / issue 3）**：未做物理校准。`heard(X)` 的「听到」时刻是 CoreAudio 属性 +
  缓冲假设算出来的（虚拟设备报 device/safety = 0 frames）；没有用带已知延迟的虚拟环回或手机慢动作录像去量
  「实际听到」与模型的差（验收口径 ≤ 2 ms）。阻塞原因：测量会话的默认输出是虚拟设备且不能改系统设置；
  无手机录像/已知延迟的环回链路。live 误差对时钟模型的常量偏差不敏感（只量抖动）。
- **显示管线固有延迟 / 60 Hz 下的 lead**：live 的 4.17 ms lead 是代码按 120 Hz 假设写死的默认值，本机 60 Hz 屏
  一帧在屏 16.67 ms，若目标是「一帧在屏的中点」应为 8.33 ms；本报告只照实记录 `live_lead_ms=4.167`，
  未测屏幕上真实看到的那一帧延迟。
- **数值稳定性**：Spike A/B 每个 live 运行只跑 1 次 12 s / 60 s，且机器非空载（其他会话进程，load 2.8–5.7）；
  没有做重复轮次的出入统计。
- **截图 01:05 轮次异常**：见 §1.2 的过程说明；两张异常 PNG 与 sha256/signalstats 在 `logs/abnormal-run3/`（原因未定位，
  触发条件未知；跟踪见 `docs/issues/README.md` issue 12；入库轮次 01:07 已验证）。
- **未跑全量门禁（`scripts/gates.sh`）**：本分支没有改 Rust 代码（只改 `scripts/onscreen-capture.sh` 与
  `docs/` 文档/证据），在 worktree 做了脚本语法、索引门禁与 fmt 检查（见提交说明）；合并前仍应由 Leader 在 main 上跑全量门禁。

## 5. 环境清理

- `caffeinate -d -i -u -t 7200`（PID 28592）已在结束时 kill；`pgrep -fl editroom-app`、`pgrep -fl 'spike-'` 为空。
- `/Volumes/DataExt/tmp/wave3-heavy.lock` 已释放（构建用时取锁、`rmdir` 释放，见 `logs/build.log` 与重建记录）。
- 测试素材在 `.media/`、`spikes/a-video-to-gpui/.media/`、`spikes/b-audio-sync/.media/`（均 git-ignored，未入库）。
- 未入库的临时物：`/Volumes/DataExt/tmp/onscreen4-*`（构建/运行输出、JPEG 缩略图、手工诊断抓图）——只用于自查。
