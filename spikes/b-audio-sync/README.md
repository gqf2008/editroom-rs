# Spike B — cpal 播放 + GPUI 播放头：60 秒音画同步误差

## 问的问题

声音用 cpal 从默认输出设备播出来，GPUI 窗口里的播放头跟着声音走。走一分钟，跟得准不准？
误差是多少毫秒，会不会越走越偏？WAV 和 AAC 两种来源有没有差别？

## 先说结论

- **每一帧相对音频时钟的误差**：均值 −0.23 至 −0.22 ms；|误差| 的中位数 0.49–0.66 ms，95 分位 1.97–2.15 ms，99 分位 2.76–3.24 ms。
  最大值在 WAV 那一组是 13.75 ms（定时器的一次迟到，见「读数」），两组 AAC 是 4.09–4.25 ms。
- **这个数字量的是什么，要先说清**。误差 = 播放头显示的时刻 − 「这一帧完成那一刻正在听到的时刻」，两边出自同一个音频时钟。
  这个时钟每次回调都按设备实际消费的帧数重新锚定，设备时钟的常量偏差和快慢在相减时相互抵消。
  所以它量的是**每一帧相对时钟的抖动**，量不到「画面和声音绝对对不对齐」。「首末十分之一窗口的均值只差 0.01–0.05 ms」也是同一个道理：
  那是时钟模型自洽的结果，不是对音画同步的独立验证。绝对对齐只能靠物理校准来回答（`docs/ARCHITECTURE.md` §9 U2）。
- **音频回调很稳**：每组 11 834 到 11 837 次回调，间隔与「帧数 / 采样率」的偏差 95 分位 0.01 ms、最大 0.04–0.07 ms。
  抖动主要来自画面这一侧，不在音频这一侧。
- **AAC 的解码起点**：MP4 容器里的 AAC 与源 WAV 逐采样对齐（偏移 0.00 ms，FFmpeg 按 edit list 裁掉了编码器预填充）；
  ADTS 裸流（`.aac`）的解码比源 WAV **早 21.4 ms 开始**——开头多出 1024 个采样（21.3 ms），
  P1 必须显式裁掉，否则这类素材的声音会比画面晚这么多。
- **这是管线的同步精度，不是上屏的同步精度**。测的时候会话锁着屏，播放头由定时器驱动、离屏渲染；
  真实上屏还要叠加显示管线的延迟和「一帧在屏幕上停一个刷新周期」的量化（60 Hz 下最多 16.7 ms）。
  真实上屏的 `live` 后来在**已解锁**会话里补测了（2026-12-19，见「解锁会话补测：live」）：
  60 Hz 刷新逐拍出帧 3600 帧，mean +4.02 ms —— 其中 4.17 ms 是故意画出来的 `--lead-ms` 提前量 —— |误差| p95 4.14 ms、drift −0.12 ms。

## 怎么跑

前置：Rust 1.100.0（仓库已钉）、`brew install ffmpeg`、有默认输出设备、会话**未锁屏**（只有 `live` 模式需要）。
会从扬声器播放很轻的提示音（默认幅度 0.02）；要听清楚加 `--gain 0.25`。

```bash
spikes/b-audio-sync/run_all.sh           # 构建 release、生成测试音频、跑全部、打印一张表
```

每组量 60 秒、预热 3 秒，整轮约 3.3 分钟。完整输出落在 `spikes/b-audio-sync/results/<时间戳>.log`。
单独跑一个：

```bash
cargo build --release -p editroom-spike-b-audio -j 8
spikes/b-audio-sync/gen_media.sh
BIN="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release/spike-b-audio"
M=spikes/b-audio-sync/.media

"$BIN" --mode timer --input "$M/beeps-48000.wav" --seconds 60
"$BIN" --mode timer --input "$M/beeps-48000.m4a" --reference "$M/beeps-48000.wav" --seconds 60
"$BIN" --mode timer --input "$M/beeps-48000.wav" --seconds 60 --png frame.png      # 顺手存一帧
"$BIN" --mode live  --input "$M/beeps-48000.wav" --seconds 60                    # 上屏，要未锁屏
```

`live` 模式在没有刷新回调时 5 秒内自行退出，退出码 2，不打印 `RESULT_ROW` 行。
2026-12-19 解锁会话补测的 `live` 行见「解锁会话补测：live」。

## 测试信号

`gen_media.sh` 用 ffmpeg 命令行生成 65 秒立体声 48 kHz：每整秒的开始处一个 1 kHz、40 ms 长、5 ms 边缘的短音，其余是静音。
第 k 秒的短音从第 `k × 48000` 个采样开始，一个采样都不差，所以信号本身就是时间标记。
窗口里画一把一秒钟长的尺子（10 格，每格 100 ms，最左边 4% 是短音区间），播放头按时间线时间在尺子上走，每过一秒回到起点——
回到起点的那一刻就是听到短音的那一刻，所以也能用眼睛和耳朵核对。

测试音频（不入库）：WAV 是 `pcm_s16le` 参考（12.5 MB）；`.m4a` 是它经 `aac -b:a 192k` 编码的 MP4（138 KB）；
`.aac` 是同一编码的 ADTS 裸流（147 KB）。编码器是 FFmpeg 8.1 自带的 `aac`。
用 `ffprobe` 核对夹具时要注意：ADTS 没有头可读，`ffprobe` 报的时长（43.1 s）是按码率估的，解码出来实际是 65.02 s（含 1024 个采样的预填充）。

## 时钟：声音是主时钟

cpal 的输出回调每来一次，记下「此刻」和「已经交给设备的帧数」（两次原子写；回调里不等锁、不分配内存）。
任何线程在任何时刻都可以问「时刻 X 听到的是时间线第几秒」：

```text
submitted(X) = 上次回调之后的帧数 + (X − 上次回调的时刻) × 采样率
heard(X)     = (submitted(X) − 缓冲帧数 − 设备延迟 − 安全偏移) / 采样率
```

回调之间按名义采样率外推，每次回调重新锚定，所以设备时钟快一点慢一点也不会让画面和声音漂开。

后三项是 CoreAudio 报告的输出延迟，本机是 256 + 60 + 48 = 364 帧 = 7.58 ms。
**这三项只有 macOS 读得到**：Windows / Linux 上后两项目前按 0 计，画面会整体比声音早一个设备延迟（`docs/ARCHITECTURE.md` §4.4）。
读的时候必须用输出作用域，默认输出设备的选择器是 `'dOut'`。

定时模式下，播放头显示的时刻取 `heard(这一帧完成的时刻)`：完成时刻事先不知道，用最近几帧渲染时间的滑动平均去预测。
`live` 模式下取 `heard(绘制时刻 + 提前量)`：`--lead-ms` 给定时用给定值；缺省按**运行时实测的帧间隔**推导——
最近 31 帧间隔的中位数的一半（一帧在屏幕上停留时间的中点），样本不足 5 帧时先用 4.167 ms 兜底（issue 22）。
用来抵消显示管线的一部分延迟。

**同步误差 = 播放头显示的时间线时刻 − 该帧完成那一刻实际听到的时刻**（毫秒）。正数表示画面比声音早，负数表示晚。

## 测的是什么、没测什么

- **量到了**：音频时钟模型的稳定性（回调间隔的抖动）、用渲染时间的滑动平均去预测「这一帧什么时候完成」的误差、一分钟内这个误差有没有变。
- **没量到**：
  - 绝对对齐。「听到」的时刻是算出来的（设备属性），没有用录音回路或高速摄像做物理验证；常量部分可能差一个缓冲（±5 ms）。
    上面的误差指标按构造对这种常量偏差不敏感。
  - 显示器的刷新量化和显示管线的固有延迟。定时模式的定时器抖动是 60 Hz 刷新对齐的一个粗糙替身，两者不等价。
  - `live` 模式（由刷新回调驱动）这次一帧都没跑起来，它的代码只经过编译和锁屏下的失败路径。
- 音频回调的抖动统计在 UI 线程正好在读的时候会被跳过（`try_lock`），所以样本数可能略少于回调数。

## 结果

机器：Apple M4（10 核），16 GB，macOS 27.2.1；Release 构建；FFmpeg 8.1；Rust 1.100.0；默认输出设备「MacBook Air扬声器」，
48000 Hz、2 声道、F32，每次回调 256 帧。会话锁屏（所以没有 `live` 行）。每组量 60.0 秒，预热 3 秒。
这是 `run_all.sh` 打印出来的表，原样贴入：

```text
input        mode   frames     mean     p50     p95     p99     max    drift  latency    cb    draw  render interval   offset
beeps-wav    timer    3599    -0.22    0.50    1.97    2.76   13.75     0.05     7.58   256    0.19    6.71    16.66        -
beeps-m4a    timer    3600    -0.22    0.49    2.15    3.24    4.25     0.01     7.58   256    0.19    6.80    16.65     0.00
beeps-adts   timer    3600    -0.23    0.66    2.01    2.95    4.09    -0.03     7.58   256    0.19    6.38    16.67   -21.38
beeps-wav    live        -   exit 2       -       -       -       -        -        -     -
```

表里的列：`frames` 是测量窗口里产出的帧数；`mean` 是带符号的平均误差（正 = 画面比声音早）；
`p50 / p95 / p99 / max` 是 |误差| 的分位数；`drift` 是窗口最后十分之一的平均误差减去最初十分之一的平均误差；
`latency` 是从设备读出的输出延迟；`cb` 是每次音频回调的帧数；`draw / render / interval` 是 p50 毫秒
（这三列的样本包含预热，误差统计不包含）；
`offset` 是 `--reference` 给出时量到的解码起点偏移（毫秒，负数表示解码比源文件早开始）。
`exit 2` 的行是 `live` 模式在锁屏会话里跑不起来，不是测量结果。
issue 22 起 `RESULT_ROW` 末尾多一列 `lead`：`live` 模式本次实际使用的提前量（ms），`timer` 模式为 `-`；上面三张带 `interval` 列的历史表是加列之前的 15 列输出（数字原样保留）。

这一轮的完整输出在 `docs/evidence/spike-b-run.log`；它存下的一帧在 `docs/evidence/spike-b-timer-frame.png`。

## 解锁会话补测：live（2026-12-19）

同一台机器（Mac16,12 · Apple M4 · 10 核 · 16 GB · macOS 27.2.1，Release 构建，FFmpeg 8.1，Rust 1.100.0），
会话**已解锁**（`ioreg … IOConsoleUsers` 在开始与结束时都查过），
`SPIKE_JOBS=2 SPIKE_RESULTS_DIR=… spikes/b-audio-sync/run_all.sh`（rc=0；4 个运行：三个 `timer` + 一个 `live`，每组 60.0 s、预热 3 s）。
原始输出：`docs/evidence/p2/wave3-onscreen/logs/spike-b/spike-b-20261219-011632.log`、同目录 `run_all.out.txt`；
环境与口径见 `docs/evidence/p2/wave3-onscreen/REPORT.md` §0、§3。测量期间本路不编译，机器非空载（start load 4.10，end load 2.84），`live` 只跑了 1 次。
**默认输出设备不是内置扬声器**：`kAudioHardwarePropertyDefaultOutputDevice` = 「ToDesk Virtual Audio」，
cpal 实际打开 48000 Hz · 2 ch · F32 · 256 帧回调，`latency_ms 5.33`（buffer 256 + device 0 + safety 0 帧），`output muted:true`；
没有改系统默认输出设备或音量，也没有耳听验证。

`live` 行，原样取自这一轮的 `run_all.out.txt`（列的含义与上面锁屏表相同）：

```text
input        mode   frames     mean     p50     p95     p99     max    drift  latency    cb    draw  render interval   offset
beeps-wav    live     3600    +4.02    4.02    4.14    4.14    9.39    -0.12     5.33   256       -       -    16.67        -
```

读数：

- **这一行由 GPUI 的刷新回调驱动、真上屏**（60 Hz，`interval` p50 16.67 ms、p95 16.85、p99 17.00、max 43.76；
  60.00 s 里 3600 帧 = 每拍一帧，11833 次音频回调）。
- **误差的定义与 `timer` 相同**（播放头时刻 − 该帧画出来那一刻 `heard(X)`），但 `live` 画的是 `heard(绘制时刻 + lead)`：
  `--lead-ms` 默认 1000/240 = **4.17 ms**（预期 120 Hz 屏一帧停留时间的中点；本机实际 60 Hz）。这是该轮时的固定缺省；
  issue 22 后缺省改为按实测刷新间隔推导（见「live lead 的推导」），这行历史数字不变。
  所以 **mean +4.02 ms 基本就是那 4.17 ms 的故意提前量**（比 lead 小 0.15 ms）；|误差| p50 4.02、p95 4.14、p99 4.14、max 9.39 ms，
  60 s 内 drift −0.12 ms。把它理解成「播放头比 `heard(now)` 领先 4 ms 整」即可；屏幕上真实看到的时刻还要再加显示管线的固有延迟
  （`nextDrawable`/present + 一帧在屏的停留），这一项没有测。
- 音频侧仍然很稳：11833 次回调间隔的 jitter p95 0.02 ms、p99 0.04 ms、max 0.18 ms（取自同一轮 `RESULT_JSON`）。
- 同一轮的三个 `timer` 行在 `run_all.out.txt` 里（`latency_ms` 5.33、p50 0.85–1.27 等）：那是虚拟输出设备而不是内置扬声器（锁屏轮 7.58 ms latency），
  且是解锁会话，**与上面锁屏表不混比**；这里只把 `live` 行当作上屏结论。
- 数字由 `docs/evidence/p2/wave4-tools/check-spike-tables.py` 从日志逐项核对（每一格都对 `RESULT_ROW` / `RESULT_JSON`）。

## 内置扬声器补测（2026-12-20，Owner 批准临时切换默认输出）

同一台机器，会话未锁屏，load 2.04 → 1.48；测量后随即查看电源为 AC、`lowpowermode 0`（`docs/evidence/p2/wave4-avsync-builtin/power-state-after.txt`）。按 Owner「要」的授权，临时把
`kAudioHardwarePropertyDefaultOutputDevice` 从 ToDesk Virtual Audio 切到内置「MacBook Air扬声器」（设备 113，48000 Hz 2 ch），
beep 音量临时设 30%，跑一次 `--mode live --seconds 60`，随后把所有设置还原（复读与测量前一致）。
原始记录：`docs/evidence/p2/wave4-avsync-builtin/`（`session.log`、`spike-b-live-builtin.log`、`REPORT.md`）。

```text
input        mode   frames     mean     p50     p95     p99     max    drift  latency    cb    draw  render interval   offset
beeps-wav    live     1800    +3.88    3.91    4.06    4.09    4.11     0.02     7.58   256       -       -    33.32        -
```

- 表里的 `input` 列是片源名 `beeps-wav`；该轮日志的 run 标签是 `beeps-wav-builtin-live`（`RESULT_ROW` 首列 = 片源名 + 固定后缀 `-builtin-live`，脚本按这个后缀精确匹配），其余各格与 `RESULT_ROW` 逐字一致（`drift` 的 `+0.02` 已改为与 `RESULT_ROW` 相同的 `0.02`）。
- 设备延迟 364 帧 = 7.583 ms（buffer 256 + device 60 + safety 48；CoreAudio 属性读数），11847 次回调、jitter p95 0.02 ms、max 0.119 ms，drift +0.016 ms。
- **刷新率本轮是 30 Hz**（1800 帧/60 s，`interval` p50 33.32 ms），不是 12-19 的 60 Hz；`--lead-ms` 缺省当时仍是写死的 4.167 ms
  （按 120 Hz 中点），所以 mean +3.88 ms ≈ lead − 0.29；30 Hz 的中点应是 16.7 ms，本轮不是帧中点对齐。原因未查，见 issue 22。
- 没有耳听验证；绝对物理校准（issue 3 / §9 U2）仍未做。新表由 `check-spike-tables.py` 对照 `spike-b-live-builtin.log` 的 `RESULT_ROW` / `RESULT_JSON` 逐格核对（此前由独立评审人工核对；issue 23 已把本节纳入脚本）。

## live lead 的推导（issue 22，2026-12-21）

`live` 模式的播放头画在 `heard(绘制时刻 + lead)` 上。旧实现把缺省 lead 写死为 4.167 ms（120 Hz 一帧的中点），
2026-12-20 内置扬声器那轮刷新回调是 30 Hz（interval 33.32 ms）时帧中点是 16.7 ms，mean +3.88 ms 不是中点对齐。
现在不改历史数字，只改测量程序：

- `spikes/b-audio-sync/src/lead.rs`：`--lead-ms` 给定时始终用给定值（`live_lead_source = "flag"`）；
  否则用 `live` 帧间隔（相邻两帧完成时刻之差）最近 31 帧的中位数的一半作为 lead（`"measured"`），
  至少 5 帧样本才替换；样本不足时用 4.167 ms 兜底（`"default"`）。60 Hz → 8.33 ms，30 Hz → 16.67 ms；
  中位数抗偶发迟到帧与 ±抖动。测量窗口内每一帧实际用的 lead 及其来源（flag/measured/default）都被记下；报告里的
  `live_lead_ms` 取测量窗口内每帧所用 lead 的中位数，`live_lead_source` 取该中位数所在帧的来源（不会再出现 lead 是兜底值、
  来源却是末尾估计器状态的不一致；测量窗口内没有帧时才回退到估计器当前值）。
- 报告新增一行 `live:    lead … ms (measured|flag|default) · measured refresh … ms (… Hz)`；
  `RESULT_JSON` 新增 `live_lead_source`（`"flag"`/`"measured"`/`"default"`/`null`）、`refresh_ms`、`refresh_hz`
  （`live` 模式下取 `interval_ms` 的 p50，即**整个运行（含预热）**的帧间隔中位数与刷新率，只要有至少一个帧间隔样本就有值；
  `timer` 模式下为 `null`），原有 `live_lead_ms` 改为实际使用的 lead；
  `RESULT_ROW` 末尾追加第 16 列 `lead`（`timer` 为 `-`），既有的 `interval` 列在 `live` 模式下就是实测刷新间隔（ms p50）。
  `run_all.sh` 的表头与说明同步；`docs/evidence/p2/wave4-tools/check-spike-tables.py` 仍按历史 15 列日志核对未改动的历史表。
- 单测（`cargo test -p editroom-spike-b-audio`）：60/30/120 Hz 常量间隔、抖动与迟到帧下的中位数、
  少于 5 帧时兜底并随后切到实测、`--lead-ms` 覆盖、刷新率变化后滚动窗口跟随、非有限/非正间隔忽略。
- 本轮没有在解锁会话里重测 `live`（不把可能锁屏的会话当上屏证据），所以不新增 60/30 Hz 的实测数字；
  30 Hz 刷新状态的原因仍待查。次日解锁会话的复测见上面「解锁会话复测（2026-12-21，issue 22 残余）」。
  下次解锁会话直接跑
  `spike-b-audio --json --mode live --input … --seconds 60`，在 `RESULT_JSON` 的 `live_lead_ms` / `live_lead_source` /
  `refresh_ms` / `refresh_hz` 和 `RESULT_ROW` 的 `lead` 列即可看到推导结果；需要固定提前量时仍传 `--lead-ms`。
- 证据：`docs/evidence/p2/misc9/`（单测日志、`check-spike-tables.py --check` 输出、门禁摘要）。

## 解锁会话复测（2026-12-21，issue 22 残余）

同一台机器（Mac16,12 · Apple M4 · 10 核 · 16 GB · macOS 27.2.1，Release 构建，FFmpeg 8.1，Rust 1.100.0），
会话**已解锁**（`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json` 在每轮前后都查过，
`CGSSessionScreenIsLocked` 不存在；`docs/evidence/p2/unlocked11/logs/session.log`）。用 issue 22 之后
（缺省 lead 按实测帧间隔中位数的一半推导）的二进制跑 5 次
`spike-b-audio --json --label beeps-wav-live-u11-rN --mode live --input spikes/b-audio-sync/.media/beeps-48000.wav --seconds 60 --warmup 5`，
原始日志 `docs/evidence/p2/unlocked11/logs/spike-b-live-r1.log` … `-r5.log`（每个都含完整报告、`RESULT_ROW`、`RESULT_JSON`）。

- **输出设备是内置「MacBook Air扬声器」**（设备 113，48000 Hz · 2 ch；`latency_ms 7.58` = buffer 256 +
  device 60 + safety 48 帧；`docs/evidence/p2/unlocked11/logs/audio-device-start.txt`）——本会话的默认输出
  本来就是它，测量**没有改任何系统设置或默认输出设备**。它不是 ToDesk Virtual Audio（12-19 那轮的设备）。
- 机器**非空载**（另一个会话常驻），本路测量期间不编译；每轮前后的 load（1 分钟平均值）见 `session.log`：
  r2 6.30 → 4.58、r3 4.58 → 3.20、r4 3.17 → 2.48、r5 2.48 → 2.69。
- **r1 不是结果行**：它被看门狗按期限结束（报告里 `measured 0.00 s · 50 frames`、`WATCHDOG`，退出码 2，无
  `RESULT_ROW`）——启动后的刷新回调没在期限内稳定下来；`check-spike-tables.py` 校验该日志确实没有结果行。
  下面四行（r2–r5）都是 60.0 s 测量窗口。

| 轮次 | 标签 | 刷新率 Hz | interval p50 ms | lead ms（来源） | frames | mean | p50 | p95 | p99 | max | drift | latency | callbacks |
| --- | --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| r2 | beeps-wav-live-u11-r2 | 59.91 | 16.69 | 8.34 (measured) | 2671 | +10.99 | 8.27 | 16.60 | 16.62 | 16.64 | 8.36 | 7.58 | 12211 |
| r3 | beeps-wav-live-u11-r3 | 30.00 | 33.33 | 16.66 (measured) | 1800 | +16.50 | 16.53 | 16.62 | 16.64 | 16.65 | 0.03 | 7.58 | 12210 |
| r4 | beeps-wav-live-u11-r4 | 59.97 | 16.68 | 8.33 (measured) | 2820 | +10.51 | 8.30 | 16.62 | 16.63 | 16.65 | 8.36 | 7.58 | 12212 |
| r5 | beeps-wav-live-u11-r5 | 60.00 | 16.67 | 8.33 (measured) | 3600 | +8.27 | 8.29 | 8.31 | 8.32 | 8.32 | 0.01 | 7.58 | 12207 |

列同上面 `run_all.sh` 的表（`mean` 带符号，`p50/p95/p99/max` 是 |误差| 分位，`drift` = 末十分之一均值 −
初十分之一均值，单位 ms；`interval` 是 `live` 帧间隔的 p50；`lead` 是测量窗口内逐帧所用 lead 的中位数，
来源都是 `measured`）；`刷新率 Hz`、`interval p50` 与 `lead`（括号内是来源）取自 `RESULT_JSON` 的 `refresh_hz` /
`interval_ms.p50` / `live_lead_ms` / `live_lead_source`（r3 的 `live_lead_ms` = 16.665 → 显示 16.66，`RESULT_ROW`
末列是 16.67），其余格与 `RESULT_ROW` 逐字一致。每格由 `docs/evidence/p2/wave4-tools/check-spike-tables.py`
对照日志核对。

读数：

- **r5 是干净的 60 Hz 轮**：60.00 s 里 3600 帧（每拍一帧；`interval` p50 16.67、p95 16.79、p99 16.88、max 42.07 ms），
  lead 自动取到 **8.33 ms**（`measured`，= 16.67/2），mean **+8.27 ms**（lead − 0.06）、|e| p50 8.29 / p95 8.31 /
  p99 8.32 / max 8.32、drift **+0.01 ms**。也就是说：issue 22 之后的缺省 lead 在 60 Hz 上把误差贴到了帧中点，
  比 12-19 那轮固定 4.17 ms（mean +4.02）的含义更直接——误差里不再混一个写死的提前量。
- **r3 是干净的 30 Hz 轮**：1800 帧（`interval` p50 33.33、p95 33.53、p99 33.74、max 45.95 ms），lead 自动取到
  16.66 ms（`measured`，= 33.33/2），mean **+16.50 ms**（lead − 0.17）、|e| p50 16.53 / p95 16.62 / max 16.65、
  drift +0.03 ms。这是第一次在 60 s 上屏测量里拿到 issue 22 的 30 Hz 分支（12-20 内置扬声器那轮 30 Hz 时 lead
  还是固定 4.17 ms，mean +3.88）：**lead 跟随实测刷新率，30 Hz 下误差贴着 16.7 ms 的帧中点**。
  30 Hz 出现的外部原因仍未查（issue 22 残余 / issue 43）；本会话的 5 次运行里 r2/r3/r4/r5 分别观察到 60/30/60/60 Hz，
  同一台机器同一会话内两种刷新状态都出现了。
- **r2 / r4 是 60 Hz 但有漏刷新**：窗口内只出了 2671 / 2820 帧（名义 3600），`interval` p95/p99 都约 33.4–33.5 ms——
  约五分之一到四分之一的拍被跳过（两拍才来一帧；r2 25.8%、r4 21.7%）。误差因此呈双峰：p50 8.3（正常帧）而 p95/p99/max 16.6（漏拍后补上的帧），
  首末十分之一的均值差被漏拍分布拉成 8.36 ms（**不是时钟漂移**；r5 的 drift 是 0.01 ms）。lead 仍取到 8.33/8.34 ms
  （中位数对双周期不敏感）。这两行说明：**刷新回调被跳过时，单帧误差可到一帧（16.7 ms）**；r5 的 p95 8.3 ms 只代表
  不丢拍的状态。漏拍的原因没有定位（同时有另一个会话的进程，load 2.5–6.3）。
- 音频侧照旧稳定：每轮 12 207–12 212 次回调，回调间隔 jitter p95 0.016–0.020 ms、max 0.071–0.089 ms
  （r2 0.078、r3 0.089、r4 0.072、r5 0.071）。
- 这四行**不覆盖**物理校准（issue 3 / §9 U2 仍未做）和显示管线固有延迟（`nextDrawable`/present + 一帧在屏停留）；
  「听到」仍是 CoreAudio 属性算出来的值（本次 364 帧 = 7.583 ms），没有耳听验证。

## 读数

- **误差的形状**：定时器每 16.67 ms 敲一次，播放头按「预计这一帧完成的时刻」取音频时间，实际完成时刻与预计的差就是误差。
  一半以上的误差在 0.49–0.66 ms 以内，95% 在 1.97–2.15 ms 以内，尾部到 3 ms 多。尾部与两种起伏同量级：一帧的渲染时间（p50 6.38–6.80 ms、p99 8.28–8.45 ms）和定时器的迟到
  （帧间隔 p95 18.71–18.90 ms、p99 19.64–20.00 ms）；哪一种贡献多少没有拆开量。
  WAV 那一组的最大值 13.75 ms 对应定时器的一次迟到（帧间隔的最大值 39.59 ms，那一拍晚了 22.9 ms）。
- **音频回调极稳**：每组 11 834 到 11 837 次回调，间隔与「帧数 / 采样率」的偏差 95 分位 0.01 ms、最大 0.04–0.07 ms。
- **三组输入的同步误差没有差别**：误差量的是播放头和「正在播放的音频」的关系，与解码起点偏移无关；
  起点偏移是另一件事（`offset` 列），它决定时间线时间和声音内容是否对得上。
- **AAC 的起点**：MP4 容器里写了编码器延迟，FFmpeg 解码时按 edit list 裁掉，输出与源 WAV 逐采样对齐（0.00 ms）。
  ADTS 裸流没有这个信息，解码输出开头多出 1024 个采样（21.4 ms）。如果 P1 不处理，AAC 裸流的素材会让声音比画面晚 21.4 ms。

## 出入

同一组输入在五轮之间的出入（都各量 60 秒，都在锁屏状态下）：

- |误差| 的 95 分位：WAV 1.97–2.17 ms，AAC-MP4 2.07–2.24 ms，AAC-ADTS 1.98–2.09 ms；三组五轮的 99 分位都在 2.76–3.33 ms。
- 均值都在 −0.23 至 −0.21 ms。最大值每轮都由定时器的迟到决定，出入大：WAV 10.4–16.6 ms，两组 AAC 3.9–5.2 ms。
- 解码起点偏移五轮一致：MP4 是 0.00 ms，ADTS 是 −21.38 ms。

## 没测到的、要注意的

- **上屏在锁屏轮次没测到**（`live` 以退出码 2 结束）：锁屏时窗口没有刷新回调。上屏比定时模式多三样：
  显示器刷新的量化（一帧在屏幕上停 16.7 ms，60 Hz）、显示管线的固有延迟、以及 `nextDrawable` 的等待。
  2026-12-19 的解锁会话补测了 `live`（「解锁会话补测：live」），但测量用的是默认输出设备「ToDesk Virtual Audio」而不是内置可听扬声器，
  每个运行只有 1 次，没有测显示管线的固有延迟，也没有做绝对对齐的物理校准。
- **「听到」的时刻是算出来的**。它依赖 CoreAudio 报告的设备延迟和安全偏移（本机 60 + 48 帧），以及「回调交出去的缓冲要过一个缓冲周期才播到」这个假设；
  没有用录音回路或高速摄像做物理验证，所以可能有一个常量偏差（量级是一个缓冲，5 ms 左右）。换设备（蓝牙耳机 150–300 ms）必须重新读延迟；
  换平台目前读不到后两项。
- 画布离屏渲染并读回（`render_to_image`）是测量手段，真实播放没有这一步；所以这里的帧周期不能直接当成播放时的 UI 负载。
- 定时模式用的是 GPUI 后台执行器的定时器，这一轮的帧间隔 p50 是 16.66 ms、p95 是 18.71–18.90 ms、p99 是 19.64–20.00 ms，
  说明定时器本身时不时就会晚 2–3 ms。
- 为了不打扰人，提示音幅度只有 0.02；同步误差与音量无关，但这也意味着这次没有用人耳验证过。
- 机器上还有别的会话，测量期间不是空载（同一会话的代理进程约占一个核的一到两成）；定时器的迟到可能与此有关，没有做隔离验证。
