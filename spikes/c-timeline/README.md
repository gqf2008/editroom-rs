# Spike C — GPUI 时间线画布：500 个片段拖动播放头的帧时间

## 问的问题

`docs/ARCHITECTURE.md` §6 的 P1 验收要求「≥ 3 视频轨 + 3 音频轨；500 个片段时拖动播放头
≥ 50 fps（帧时间 p95 ≤ 20 ms）」，而 §9 R4 一直写着「GPUI 里画上千个片段没测过」。
这个 spike 用真实的 GPUI 窗口与画布回答：一个 3 视频轨 + 3 音频轨、500 个片段、
带标尺 / 片段矩形 / 文字 / 波形示意 / 字幕行 / 标记 / 播放头拖动的画布，一帧要多久？
p95 是多少？离屏与上屏（真实窗口刷新回调驱动）各是多少？

## 先说结论

- **500 个片段、3 + 3 轨下，拖动播放头时帧时间 p95 远低于 20 ms，预算通过**：
  - 上屏（`live`，60 Hz 刷新回调驱动，窗口活跃 100%）：`frame` p95 **1.07 ms**（normal 视图）/
    **1.33 ms**（full 视图），都是 60.0 fps（8 s 量 480 帧，帧间隔 p95 16.69 ms）。
  - 离屏模拟 60 Hz（`offscreen --pace-fps 60`）：`frame` p95 **1.44 / 1.92 ms**，60.0 fps，
    0 overrun。
  - 离屏不限速（每帧还做 `render_to_image` 读回）：`frame` p95 0.20 / 0.28 ms；
    把 GPU 渲染 + 像素读回算进去的 `frame+render` p95 也只有 3.55 / 3.22 ms（帧率 416 / 355）。
- **一帧里真的画了这么多东西**：normal 视图（60 s 视口跟着播放头）一帧约 93 个可见片段、
  626 个 quad、56 条文字；full 视图（整条 344 s 时间线缩进视口）一帧 500 个片段、
  1598 个 quad（500 个片段矩形 + 头部条 + 波形柱/filmstrip 格）、21 条文字。
  1000 个片段也测了：full 视图 3062 个 quad，p95 仍只有 0.41 ms（离屏）/ 1.37 ms（60 Hz 网格）。
- **余量很大**：离屏读回（`render_to_image`，真实播放没有）p95 每帧 2.37–3.41 ms 是这片测量
  循环里最大的一块；画布本身（布局 + 场景构建 + 文字 shaping）的 p95 是 0.14–1.92 ms。
- **口径**：`live` 是真实上屏（解锁会话，60 Hz）；离屏（不管 paced 与否）没有按显示器刷新对齐、
  没有 `nextDrawable` 等待与 present，**离屏数字不能外推成上屏结论**。这轮两者都测了，结论一致。

## 怎么跑

前置：Rust 1.100.0（仓库已钉）；`live` 模式需要**未锁屏**会话和没被别的窗口盖住的窗口。

```bash
spikes/c-timeline/run_all.sh        # 构建 release、跑完整矩阵、打印一张表
```

默认每个运行量 8 秒、预热 2 秒；完整输出落在 `spikes/c-timeline/results/spike-c-<时间戳>.log`。
单独跑一个：

```bash
cargo build --release -p editroom-spike-c-timeline -j 8
BIN="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release/spike-c-timeline"

"$BIN" --mode offscreen --clips 500 --view normal --seconds 8 --warmup 2 --json
"$BIN" --mode offscreen --clips 500 --view full   --seconds 8 --warmup 2 --json
"$BIN" --mode offscreen --clips 500 --view normal --pace-fps 60 --seconds 8 --warmup 2 --json
"$BIN" --mode live      --clips 500 --view normal --seconds 8 --warmup 2 --json
"$BIN" --mode offscreen --clips 500 --view normal --seconds 2 --warmup 1 --png frame.png
```

- `--view normal`（默认）：视口宽 `--visible-seconds`（默认 60 s）跟着播放头滚动，视口外的
  片段被剔除；`--view full`：整条时间线缩进视口（所有片段都可见）。
- `--pace-fps 60` 只用于 `offscreen`：定时器每 16.67 ms 敲一拍，每拍画一帧、**不读回像素**
  （像真实播放那样只画）；不加时帧背靠背跑，每帧还做 `render_to_image`（GPU 渲染 + 读回）。
- `--mode live` 由 GPUI 的显示刷新回调驱动（`request_animation_frame`）。窗口被遮挡时
  GPUI 暂停刷新回调，5 秒没有画就会触发看门狗，以退出码 2 结束、不打印 `RESULT_ROW`；
  `run_all.sh` 对 live 运行最多重试 5 次并在日志里记下每次 `LIVE_ATTEMPT`。

## 画的是什么（被测内容）

- **模型**（`src/model.rs`，确定性）：3 视频轨（V1–V3）+ 3 音频轨（A1–A3），共 `--clips` 个
  片段（默认 500，每轨 83–84 个，单轨内不重叠），片段时长 1.5–6.0 s、间隔 0–0.4 s，
  整条约 344 s；8 个标记、16 条字幕块。
- **每帧内容**（`src/view.rs`，canvas + `paint_quad` / `quad` + `text_system().shape_text`，
  与产品时间线画布 `crates/editroom-app/src/timeline/lanes.rs` 用的是同一组 GPUI 原语；
  本 spike 是独立 crate，不依赖产品 crate）：
  - 时间线标尺：按缩放选刻度（相邻刻度 ≥ 80 px），刻度线 + 时间文字 + 贯穿轨道的网格线；
  - 6 条轨道背景、分隔线与左侧轨名（V1–V3、A1–A3）；
  - 片段：圆角矩形 + 边框 + 头部条 + 标签文字（宽 ≥ 46 pt 时）；视频片段画 filmstrip
    示意格（每片段 1–6 格，随宽度），音频片段画波形示意柱（每片段 1–24 根，由 clip id
    决定的确定性幅度）；
  - 字幕行：字幕块 + 文字（宽 ≥ 44 pt 时）；
  - 标记：竖线 + 旗 + 标签文字；播放头：竖线 + 手柄 + 时间气泡。
- **拖动播放头**：每一帧把播放头沿时间线推进（5 秒扫一遍，往返）；normal 视图的滚动窗口
  跟着播放头走，所以每帧的可见片段集合都在变，剔除与坐标换算每次都真的做了。
- 明细表里的「绘制（片段 / quad / 文字）」是最后一帧实际调用 `paint_quad` 与 `paint_label`
  的次数，用来证明画布真的画了这么多东西（而不是空转）。

## 测的是什么

- `frame`（画布帧时间）：`render` 开始到 canvas 绘制回调返回的墙钟毫秒——GPUI 布局 +
  画布场景构建 + 文字 shaping + 提交绘制。**与 §6 验收「帧时间 p95 ≤ 20 ms」比较的就是这一列。**
- `render_to_image`（只在离屏不限速模式）：GPU 渲染 + 像素读回；读回是测量手段，真实播放没有。
- `frame+render`：离屏测量循环里一帧的总代价（把读回也当成本，是保守上限）。
- `interval`：相邻两帧开始的间隔（paced 网格每拍 16.67 ms；unpaced 是循环周期；live 是刷新间隔）。
- `进程 CPU%`：整个进程、测量窗口（第一帧到最后一帧）内 CPU 时间 / 墙钟，一核 = 100%，
  10 核整机 = 1000%；`每帧 CPU ms` = 进程 CPU 时间 / 帧数。进程 CPU 在离屏模式包含
  `render_to_image` 的读回，在 live 模式包含 GPUI 自己的渲染与文字 shaping。
- `峰值 RSS MiB`：`getrusage(RUSAGE_SELF).ru_maxrss`，整个进程生命周期的峰值（不是窗口内）。
- `fps`：测量窗口内帧数 / 窗口秒数（paced 60 Hz 与 live 是 60.0；离屏不限速是循环吞吐）。
- `预算`：`frame` p95 ≤ 20 ms **且** fps ≥ 50（§6 的同一句话）；PASS/FAIL 由程序算。
- 口径注意：**离屏没有 `nextDrawable` 等待与 present，也没有按显示器刷新对齐；
  离屏数字不能外推成上屏结论。** 上屏结论只看 `live` 行。live 的 `frame` 是
  `render` 开始到画完的时间，不含屏幕真实显示延迟（一帧在屏停留与 present 的固有延迟没有测）。

## 结果

机器：Mac16,12 · Apple M4（10 核）· 16 GB · macOS 27.2.1 · Release 构建 · Rust 1.100.0。
`--size 1440×820` 是**像素口径**（按假定 2× 缩放换算）：窗口打开为 720×462 pt（内容区 + 标题/状态栏）；实测画布 720×439 pt = 1440×878 px（scale factor 2）。

会话状态：**已解锁**（`ioreg … IOConsoleUsers` 的 `CGSSessionScreenIsLocked` 在整轮开始
16:31:13 与结束 16:33:17 都不存在）；`live` 三个运行 `refresh_hz=60.0`、
`window_active_ratio=1.0`、每轮 480 帧 / 8.00 s、帧间隔 p95 16.68–16.69 ms。
命令：`SPIKE_JOBS=4 SPIKE_SECONDS=8 spikes/c-timeline/run_all.sh`（rc=0）。
原始日志：`docs/evidence/p2/spike5/logs/spike-c-timeline.log`（整份报告 + `RESULT_ROW` +
`RESULT_JSON`，含 3 个 `LIVE_ATTEMPT label=… attempt=1` 行）；会话记录
`docs/evidence/p2/spike5/logs/session.log`。
并发负载：测量期间本路不编译；机器**非空载**（别的应用进程：WindowServer、Edge、Lark 等），
`uptime` load average 2.20（开始）→ 2.58（结束），数字不是空载基线。
每个运行 1 次。表格由 `docs/evidence/p2/spike5/spike5-tables.py` 从日志生成并核对
（`--check` 逐格对比 README 与日志）。

`run_all.sh` 打印的 `RESULT_ROW` 表（逐格取自日志）：

| 运行 | 模式 | 片段数 | 视图 | 节奏 | fps | frame p50 | frame p95 | frame p99 | frame max | render p95 | 进程 CPU% | 每帧 CPU ms | 峰值 RSS MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| offscreen-normal-100 | offscreen | 100 | normal | - | 450.5 | 0.11 | 0.14 | 0.20 | 0.40 | 2.46 | 78 | 1.7 | 139.1 |
| offscreen-full-100 | offscreen | 100 | full | - | 426.6 | 0.11 | 0.14 | 0.20 | 0.41 | 2.71 | 75 | 1.8 | 137.3 |
| offscreen-normal-500 | offscreen | 500 | normal | - | 416.2 | 0.12 | 0.20 | 0.27 | 0.42 | 3.41 | 75 | 1.8 | 138.7 |
| offscreen-full-500 | offscreen | 500 | full | - | 355.1 | 0.24 | 0.28 | 0.37 | 0.53 | 2.95 | 77 | 2.2 | 132.4 |
| offscreen-normal-1000 | offscreen | 1000 | normal | - | 457.0 | 0.11 | 0.14 | 0.20 | 0.45 | 2.37 | 79 | 1.7 | 140.0 |
| offscreen-full-1000 | offscreen | 1000 | full | - | 326.5 | 0.36 | 0.41 | 0.48 | 0.68 | 3.15 | 76 | 2.3 | 131.0 |
| paced60-normal-500 | offscreen | 500 | normal | 60Hz | 60.0 | 0.83 | 1.44 | 2.21 | 2.51 | - | 12 | 2.0 | 101.4 |
| paced60-full-500 | offscreen | 500 | full | 60Hz | 60.0 | 1.15 | 1.92 | 2.60 | 2.86 | - | 13 | 2.2 | 102.9 |
| paced60-normal-1000 | offscreen | 1000 | normal | 60Hz | 60.0 | 0.83 | 1.37 | 1.81 | 2.35 | - | 12 | 1.9 | 101.6 |
| live-normal-500 | live | 500 | normal | - | 60.0 | 0.62 | 1.07 | 1.49 | 1.62 | - | 11 | 1.8 | 96.3 |
| live-full-500 | live | 500 | full | - | 60.0 | 0.77 | 1.33 | 2.04 | 2.08 | - | 13 | 2.1 | 97.9 |
| live-normal-1000 | live | 1000 | normal | - | 60.0 | 0.17 | 0.98 | 1.31 | 1.61 | - | 6 | 1.0 | 96.6 |

明细（同一轮日志的 `RESULT_JSON`：实际画了多少、帧数、间隔、预算、窗口）：

| 运行 | 绘制（片段 / quad / 文字） | 帧数 | 间隔 p50 / p95 ms | frame p95 ms | 预算（p95 ≤ 20 ms） | canvas px | 窗口活跃 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| offscreen-normal-100 | 93 / 649 / 59 | 3604 | 2.16 / 2.59 | 0.14 | PASS | 1440×878 | 0% |
| offscreen-full-100 | 100 / 620 / 45 | 3413 | 2.30 / 2.84 | 0.14 | PASS | 1440×878 | 0% |
| offscreen-normal-500 | 93 / 626 / 56 | 3330 | 2.20 / 3.55 | 0.20 | PASS | 1440×878 | 0% |
| offscreen-full-500 | 500 / 1598 / 21 | 2841 | 2.74 / 3.22 | 0.28 | PASS | 1440×878 | 0% |
| offscreen-normal-1000 | 93 / 625 / 55 | 3656 | 2.19 / 2.52 | 0.14 | PASS | 1440×878 | 0% |
| offscreen-full-1000 | 1000 / 3062 / 21 | 2612 | 2.96 / 3.54 | 0.41 | PASS | 1440×878 | 0% |
| paced60-normal-500 | 93 / 626 / 56 | 480 | 16.67 / 16.71 | 1.44 | PASS | 1440×878 | 100% |
| paced60-full-500 | 500 / 1598 / 21 | 480 | 16.66 / 17.43 | 1.92 | PASS | 1440×878 | 100% |
| paced60-normal-1000 | 93 / 625 / 55 | 480 | 16.66 / 17.42 | 1.37 | PASS | 1440×878 | 100% |
| live-normal-500 | 93 / 626 / 56 | 480 | 16.67 / 16.69 | 1.07 | PASS | 1440×878 | 100% |
| live-full-500 | 500 / 1598 / 21 | 480 | 16.67 / 16.69 | 1.33 | PASS | 1440×878 | 100% |
| live-normal-1000 | 93 / 625 / 55 | 480 | 16.67 / 16.68 | 0.98 | PASS | 1440×878 | 100% |

（`paced60-*` 的「窗口活跃 100%」是离屏运行时 `window.is_window_active()` 的读数（本轮窗口
在前台）；离屏的帧时间不依赖它，它也不计入预算。）

## 读数

- **验收口径的答案**：500 个片段、3 视频 + 3 音频轨时，上屏（live）帧时间 p95 = 1.07 ms
  （normal）/ 1.33 ms（full），离屏 60 Hz 网格 1.44 / 1.92 ms，都 ≤ 20 ms；
  live 60.0 fps（480 帧 / 8 s，帧间隔 p95 16.69 ms）。验收条件「≥ 50 fps（帧时间 p95 ≤ 20 ms）」
  **满足，且余量约为预算的 15–20 倍**。
- **画布本体很便宜**：一帧里最重的是 GPU 渲染 + 读回（`render_to_image` p95 2.4–3.4 ms，只在
  离屏测量里做）；GPUI 的布局 + 画布绘制 + 文字 shaping 只有 0.1–2.5 ms
  （帧时间 p95：unpaced 0.14–0.41 ms，60 Hz 网格或 live 0.98–1.92 ms）。
  live 比 paced60 略低（1.07 vs 1.44 ms），因为两者不是同一轮测量、live 的帧间隔由显示链路驱动，
  且 paced60 的帧还要包含定时器回调与一拍的额外调度；不把这两个数相减。
- **片段数从 100 到 1000**：normal 视图可见片段数只取决于视口（60 s 里 ~93 个），所以
  离屏 p95 在 100 / 500 / 1000 分别是 0.14 / 0.20 / 0.14 ms，live 只有 500 与 1000 两档
  （1.07 / 0.98 ms），基本与总片段数无关；
  full 视图把全部片段缩进视口，100 → 500 → 1000 时 quad 数 620 → 1598 → 3062，
  帧时间 p95 0.14 → 0.28 → 0.41 ms（60 Hz 网格的 500 normal / 500 full / 1000 normal 是
  1.44 / 1.92 / 1.37 ms，受测量噪声影响，都在 2 ms 以内）。
- **CPU**：live 下整个 spike 进程每帧 1.0–2.3 ms CPU（1000 片段 normal 1.0 ms，500 片段
  full 2.1 ms），占一个核的 6–13%；离屏不限速时帧率 ~330–460 fps，CPU ~75–79%
  （每帧 1.7–2.3 ms，大头是 `render_to_image` 的读回）。
- **内存**：峰值 RSS 96–140 MiB（整个进程生命周期，含 GPUI/Metal 初始化；与片段数无关的
  部分占大头，full 1000 片段反而更低是因为帧数少分配少，不据此下结论）。
- **离屏 vs 上屏**：两者都远低于预算，结论一致；但离屏没有按刷新对齐与 present，
  上屏的真实显示延迟没有测（见下）。上屏结论取自 `live` 行的 3 个运行。

## 没测到的、要注意的

- **上屏的测量环境不是空载**：整机还有别的应用（WindowServer、Edge、Lark 等）在跑，
  load average 2.2–2.6；每个 live 运行只做了 1 次，没有多次出入统计。
  更早的两轮矩阵里有个别 live 运行因窗口被别的窗口遮挡、刷新回调暂停而触发看门狗
  （退出码 2、无数值），被丢弃后重跑（`run_all.sh` 的 `LIVE_ATTEMPT` 机制；入库这轮的
  3 个 live 运行都是一次成功，日志里有 3 行 `LIVE_ATTEMPT … attempt=1`）。
- **live 的帧时间不含显示管线的固有延迟**：`frame` 量到 paint 回调返回为止；`nextDrawable`
  等待、present 与「一帧在屏幕上停留一个刷新周期」没有测（与 Spike A / B 的限制相同）。
- **离屏数字不能外推成上屏结论**：离屏没有显示刷新对齐、没有 present 等待。
  这里上屏与离屏正好都远低于预算，但这是两次测得的结论，不是互相推出的。
- **只测了合成模型，不是产品时间线**：画布用的是与产品相同的 GPUI 原语与近似的元素集合
  （标尺、圆角片段、filmstrip、波形柱、文字、字幕、标记、播放头），但没有产品的完整功能
  （拖拽命中测试、选中高亮、转场、增益线、缩略图位图等），也没有 `editroom-app` 的其它面板。
  `editroom-app` 一侧的真实时间线帧时间仍要在 P1 实现后复测。
- **缩放**：只测了 normal（60 s 视口）与 full（全程）两档，没有测极端放大（一个片段占满
  整个视口、每片段 24 根波形柱）和很长的项目（> 1000 片段）。
- **文字**：画布每帧用 `shape_text` 现排文字（与产品画布同一做法），标签数 21–59 条；
  没有测 CJK / 长字符串 / 字体缺字 fallback 的排版成本。
- **Linux / Windows**：没有机器；GPUI 的 D3D11 / wgpu 渲染后端未验证
  （`Cargo.toml` 已按 §11 第 7 条在 Linux 打开 `x11` / `wayland`）。
- 1000 片段（超出验收要求的 500）只作为余量参考，不构成新的验收口径。
