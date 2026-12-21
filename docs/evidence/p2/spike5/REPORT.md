# Issue 5 — P1 前置 ③ 硬解 spike（VideoToolbox）、④ 时间线画布 spike、≥ 60 s 不循环片源

分支 `team/spike5`（基点 `main` `12714c0`）。范围：只改 `spikes/`（`a-video-to-gpui` 的硬解 / seek /
多路 / 长片源模式与新增的 `spikes/c-timeline`）、生成脚本、workspace `Cargo.toml` 加
`spikes/c-timeline` 成员、文档与证据；未改产品 crates 的生产行为。issue 5 的第 ② 项（音频延迟
物理校准，issue 3）需要物理设备 / 人工，本分支**不做**，留在 issue。

原始证据（本目录）：
- `logs/spike-a-hw-unlocked.log` — 解锁轮（16:34–16:52）`run_hw.sh` 输出里 decode / offscreen /
  60 Hz 10 s / 60 s 长片源 / 上屏 realtime 的逐字摘录（47 个运行；这些模式各只有一个管线
  解码器，不受 P1-1 修复影响；其 seek/multi 段已被取代、未收录）；
- `logs/spike-a-hw-seek-multi.log` — 修复后轮（17:17–17:19，锁屏会话，`SPIKE_SKIP_SHORT=1
  SPIKE_SKIP_LONG=1`）的 `run_hw.sh` 整份输出（28 个运行：seek 10 + multi 18；每个 run 的
  `background_decoders` 都是 0）；
- `logs/spike-c-timeline.log` — `spikes/c-timeline/run_all.sh` 整份输出；
- `logs/session.log` — 各测量轮（时间线画布、解锁硬解轮、被丢弃的锁屏全量轮、锁屏 seek/multi 轮）
  开始 / 结束时的 `uptime` 与 `CGSSessionScreenIsLocked`；
- `spike5-tables.py` — 从这些日志生成 README 里的 7 张表并逐格核对；同时校验日志本身
  （16/14 列、模式列合法、拒绝格式不对的失败行、seek/multi 的 `background_decoders == 0`）；
- `gates/` — 最终门禁日志（见 §7）。

## 0. 机器、会话与口径

- 机器：Mac16,12 · Apple M4（10 逻辑核：4 性能 + 6 能效）· 16 GiB RAM（`hw.memsize 17179869184`）·
  macOS 27.2.1（26B131）· Darwin 27.2.0 arm64；Rust 1.100.0（`rust-toolchain.toml`）；FFmpeg 8.1
  （Homebrew，`libavcodec 62.28.100`，硬件加速 `videotoolbox`）；Release 构建；
  `CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/spike5-cac8591c`。
- 会话（`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -` 的
  `CGSSessionScreenIsLocked`，见 `logs/session.log`）：
  - 时间线画布轮（16:31:13–16:33:17）与解锁硬解轮（16:34:29–16:52:18）：**已解锁**，显示器
    60 Hz；`live`（上屏）运行 `refresh_hz=60.0`、`window_active_ratio=1.0`。
  - 修复后 seek/multi 轮（17:17:15–17:19:12）：**锁屏**（`CGSSessionScreenIsLocked=true`）；
    只跑无窗口的 seek/multi（锁屏不影响）。锁屏下 60 s 离屏 paced 会被系统合并计时器（实测
    16.6 fps、late ticks 158、lateness p95 7.4 s）、上屏 realtime 触发看门狗（exit 2、无数值），
    所以这两组没有在锁屏下重测，沿用解锁轮（它们只有一个管线解码器，P1-1 修复不影响其数字）。
- 并发负载：测量期间本路不编译；机器**非空载**（别的应用常驻：`ps` 快照里 WindowServer ~34%、
  Microsoft Edge 各进程合计 ~35%、Lark ~5% 等），`uptime` load average：
  - 时间线画布轮：2.20（16:31:13）→ 2.58（16:33:17）；
  - 解锁硬解轮：5.49（16:34:29）→ 1.92（16:52:18）；
  - 锁屏 seek/multi 修复后轮：1.52（17:17:15）→ 7.77（17:19:12）。
  数字不是空载基线；每个运行只做 1 次（`live` 被遮挡触发看门狗（只对退出码 2）时丢弃重试，
  日志里记 `LIVE_ATTEMPT`）。
- 口径（AGENTS.md §11）：每个百分数都写明测量窗口还是整个生命周期、进程还是线程；
  离屏数字不外推成上屏结论；量播放代价时解码跟着播放节奏（有界队列节流）。
  - Spike A 的 `进程 CPU%` / `解码线程%`：测量窗口（窗口模式：第一帧到最后一帧；只解码：
    预热后窗口）内 CPU 时间 / 墙钟，一核 = 100%；`峰值 RSS` 是整个进程生命周期（`getrusage`）。
    硬解另列 `VTDecoderXPCService` CPU%（同一窗口内系统上所有该服务进程 CPU 之和 / 墙钟，近似；
    39 个硬解运行实测 0.03–1.11%，非 multi 0.03–0.55%、multi 0.37–1.11%，可忽略）。
  - `丢弃率`（`drop_rate_pct`）= 测量窗口内被更新帧顶替没画出的帧 /（已显示 + 这些帧），
    与 spike 原有的 `dropped`（整个进程生命周期，含预热）分开。
  - Spike C 的 `frame` = render 开始到画布 paint 回调返回（GPUI 布局 + 场景构建 + 文字 shaping +
    提交绘制）；`render_to_image` = GPU 渲染 + 像素读回（只在离屏不限速模式，是测量开销）；
    验收预算用 `frame` p95 ≤ 20 ms 且 fps ≥ 50。

## 1. 写前检索与复用结论

| 候选实现 | 位置 | 复用结论 |
| --- | --- | --- |
| Spike A 的解码线程（demux → sws → pack → 有界队列）、GPUI 视图（offscreen / live / paced 驱动、看门狗）、报告格式（`RESULT_ROW` / `RESULT_JSON`） | `spikes/a-video-to-gpui/src/decoder.rs`（decode_loop/decode_pass/emit_frame/convert）、`src/view.rs`、`src/report.rs`、`src/main.rs`、`src/stats.rs`、`src/sysinfo.rs`、`run_all.sh`、`gen_media.sh` | **复用并扩展**：硬解走同一条解码线程与 GPUI 管线；新 `--hwaccel`、`--mode seek|multi`、`--seeks`、`--streams` 与 `run_hw.sh`；`RESULT_ROW` 在原 12 列后追加 4 列（旧日志/README 表仍逐字不变，`check-spike-tables.py --check` 保持绿） |
| `editroom-media` 的 VideoToolbox 接入（`av_hwdevice_ctx_create` → `get_format` 选 `AV_PIX_FMT_VIDEOTOOLBOX` → `thread_count=1` → `av_hwframe_transfer_data` 回读） | `crates/editroom-media/src/hw.rs:35`（`HwDeviceGuard::videotoolbox`）、`:80`（`pick_videotoolbox_format`）、`:109`（`attach_hw_context`）、`:131`（`hwaccel_engaged`）、`:138`（`is_hw_frame`）、`:144`（`hw_frame_to_software`）；`video.rs:109`（`open`）、`:225`（`backend`）、`:235`（`fallback_reason`）、`:559`（逐帧回读与回退判定） | **复用模式、不复用代码**：这些函数是 `pub(crate)`，且 spike 要量裸 FFmpeg 管线（自己的 `decode_s` / `sws` / `pack` 计时与 `RESULT_ROW`），所以在 spike 的 `decoder.rs` 里按同一 FFmpeg 调用序列实现约 70 行（并加逐帧 `hw_frames`/`sw_frames` 计数与 `readback` 计时）；未改 `editroom-media` 的公开 API（`api-snapshot --check` 不变）。`editroom-media` 的 open-GOP + VideoToolbox 测试（`tests/decode.rs:412`，media-long10）作为 seek 行为的旁证 |
| Spike B 的帧间隔 / 采样 / 报告做法 | `spikes/b-audio-sync/src/{stats,report,args,view}.rs`、`run_all.sh` | 只参考写法；不共用（spike 之间刻意独立，`docs/DUPLICATES.tsv` 记录了 a/b 的 stats 一份重复） |
| 时间线画布的 GPUI 原语（`paint_quad` / `quad`、`text_system().shape_text`、`paint_path`） | `crates/editroom-app/src/timeline/lanes.rs:163`（`paint_lanes`）、`:245`/`:492`（`widgets::paint_text`）、`crates/editroom-app/src/widgets.rs:20`（`paint_text`）、`:44`（`shape_text`） | **复用原语写法、不依赖产品 crate**：新 spike `spikes/c-timeline` 是独立 crate（不依赖 `editroom-app`，不改 UI 代码），用同一种 canvas + quad + shaped text 的画法；`Cargo.toml` 照 `spikes/a-video-to-gpui/Cargo.toml` 的 feature 写法（`font-kit`；Linux 下 `x11` + `wayland`） |
| 片源生成 | `spikes/a-video-to-gpui/gen_media.sh`；`scripts/gen-test-media.sh`（产品 demo/测试片源，`.media`） | **复用并扩展 `gen_media.sh`**：加 `--long[=SECONDS]`（70 s 的四个 1080p30/4K30 片源）与 `--open-gop`（显式 open-GOP HEVC 夹具）；默认六个 10 s 片源不变；`scripts/gen-test-media.sh` 未动（它的片源给产品测试用，切片短、内容带时间戳，不代表长片源负载） |
| 表格核对脚本 | `docs/evidence/p2/wave4-tools/check-spike-tables.py`（旧的两 spike 表逐格核对） | 旧脚本不动（仍绿）；新的硬解/长片源/时间线表由 `docs/evidence/p2/spike5/spike5-tables.py` 生成并逐格核对 |
| 新依赖 | `Cargo.toml` workspace 依赖（gpui 0.3.0、gpui_platform 0.3.0、image 0.25.10、libc、anyhow） | **无新外部依赖**：`spikes/c-timeline` 只用 workspace 已有并已在 `Cargo.lock` 的依赖（`Cargo.lock` 只多一个新 workspace 成员条目） |

## 2. 硬解 spike（VideoToolbox，issue 5 ③）

实现（`spikes/a-video-to-gpui`）：
- `--hwaccel software|videotoolbox`（默认 software）。VideoToolbox 路径与 `editroom-media/src/hw.rs`
  相同的调用序列（见 §1）；每帧 `av_hwframe_transfer_data` 回读单独计 `readback`。
- **engaged 校验**：逐帧按像素格式数 `hw_frames` / `sw_frames`（报告 `hw:` 行、`RESULT_JSON`
  `hw_engaged`/`hw_frames`/`sw_frames`/`hw_error`/`hw_engaged_at_open`/`hw_verdict`/`hw_failed`）；
  `HwVerdict` 把 `Fallback`（硬解请求但解出的全是软件帧）与 `SetupFailed`（设备上下文失败）
  归为退出码 3（不打印 `RESULT_ROW`），`NoFrames`（什么都没解出来，例如所有 seek 失败）**不**
  误判为硬解回退（`report.rs` 的 `hw_verdict` 单测覆盖）。本轮所有 VideoToolbox 运行都是
  `hw_engaged=yes`、`sw_frames=0`（没有静默回退）；`hw_engaged_at_open` 是 false（FFmpeg 的
  VideoToolbox 解码器在第一帧才调 `get_format`，以逐帧计数为准；multi 的该字段来自各 worker
  的 open 标记 OR）。
- **seek / multi 不启动管线后台解码器**：`main.rs` 在 `Decoder::spawn` 之前先处理 `Seek|Multi`，
  并有 `spawns_pipeline_decoder(mode)` 单测；`decoder.rs` 用 `LIVE_DECODER_THREADS` 计数，
  seek/multi 的报告与 JSON 记 `background_decoders`（必须 0，`spike5-tables.py` 逐条校验）。
- `--mode seek --seeks N`：N 个目标均匀铺在 `[0.25, duration-0.25]`，固定种子 LCG 打乱
  （可复现、前后跳）；`reach_ms` = `avformat_seek_file`（回退到 ≤ 目标的关键帧）+
  `avcodec_flush_buffers` + 解到第一个 pts ≥ 目标的帧；另记 `seek_call_ms`（不含解码）、
  `frames_per_seek_mean`、`failures`、`uncovered`（seek 后第一帧 pts 已超过目标一个帧时长以上）。
- `--mode multi --streams N`：N 个线程各开自己的文件句柄与解码器，`Barrier` 同步起跑，
  预热后量 `--seconds`；记每路帧数 / 错误、合计与每路 fps、进程 CPU、各解码线程 CPU 之和、
  峰值 RSS。
- 内存：`peak_rss_mib`（`getrusage(RUSAGE_SELF).ru_maxrss`，整个进程生命周期）。
- 丢帧率：给 Spike A 加窗口内计数 `dropped_window` 与 `drop_rate_pct`（`dropped` 仍含预热，
  旧口径不变）。
- `xpc_cpu_pct`：`proc_listpids` + `proc_pidpath` + `proc_pidinfo(PROC_PIDTASKINFO)` 求所有
  `VTDecoderXPCService` 进程 CPU 时间之和的窗口差（硬解才采样，500 ms 限频）。

结果摘要（完整表见 `spikes/a-video-to-gpui/README.md`「硬解（VideoToolbox）与 60 s 不循环片源」；
下面每一格都取自两份日志，`spike5-tables.py --check` 核对）：

- **engaged**：共 75 个运行（解锁轮 47 + 修复后 seek/multi 轮 28），其中 39 个是 VideoToolbox
  运行（其余 36 个是软解；软解行 `hwaccel=software`、`hw_engaged` 列 `-`），全部 `hw_engaged=yes`、
  `sw_frames=0`；`xpc_service_cpu_pct` 0.03–1.11%（非 multi 0.03–0.55%、multi 0.37–1.11%）。
- **10 s 片源 decode / offscreen**（解锁轮，完整 24 行）：decode 硬解 CPU 38–52% vs 软解
  569–705%；offscreen 4K 硬解 50–69 fps vs 软解 34–39 fps（CPU 120–143% vs 547–735%）。
- **10 s 片源 60 Hz 模拟播放**（解锁轮）：30.0 / 60.0 fps、0 overrun、窗口内丢帧率 0.000%；
  CPU 硬解 9.2–56.8% vs 软解 27.5–177.0%；RSS 硬解 213–563 vs 软解 283–860 MiB。
- **seek**（修复后轮，10 个运行）：硬解 seek_call 0.03–0.07 ms vs 软解 5.4–29.4 ms；reach p50
  硬解更慢（1080p H.264 126 vs 37 ms、HEVC 1080p 77 vs 53、4K H.264 314 vs 118、HEVC 4K30
  186 vs 174、open-GOP 夹具 92 vs 51）；进程 CPU 硬解 9.1–13.5% vs 软解 464–816%；RSS 硬解
  39–93 vs 软解 115–452 MiB；10 组 200 目标 0 失败；HEVC 每片 `uncovered=1`（软硬一致）；
  `background_decoders=0`。
- **multi**（修复后轮，18 个运行，恰好 1/2/4 个解码器）：1/2/4 路全成功；硬解 1080p H.264
  262→632→1212 fps、4K H.264 120→249→354、4K HEVC 153→322→356（进程 CPU 9.8–29.5%，
  RSS 42–258 MiB）；软解 1080p H.264 1383→1444→1424、4K H.264 404→402→391、4K HEVC
  282→323→323（CPU 709–976%）；4 路时 4K RSS 软解 1.40–1.68 GiB vs 硬解 0.19–0.25 GiB。

关键观察：
- **硬件 engaged、CPU 低一个量级**：10 s 片源只解码 + 颜色转换，VideoToolbox 进程 CPU 38–52%
  （软解 576–705%）；60 Hz 模拟播放的 CPU 也约为软解的一半到三分之一（1080p30 9–15% vs 27–37%；
  4K30 34–41% vs 79–89%；4K60 55–57% vs 156–177%）。XPC 服务 CPU 只有 0.03–1.11%。
- **单路吞吐（只解码 + 颜色转换）软解更快，但帧到 GPUI 的离屏全管线硬解在 4K 上更快**：
  单路 `decode` 软解 1080p H.264 822 fps vs 硬解 251 fps（软解多线程吃满 705% CPU；硬解延迟受限，
  见多路一节）——但在 `offscreen`（解码 + sws + pack + `paint_image` + 读回）4K30 H.264 软解
  38.7 fps vs 硬解 58.2 fps、4K30 HEVC 35.8 vs 69.0、4K60 H.264 36.0 vs 50.2、4K60 HEVC 33.8 vs 59.8：
  软解在 4K 上把 CPU 吃满（609–735%）后吞吐塌下来，硬解只要 120–143%。
- **多路并发**（修复 P1-1 后重测；此前的 multi 实际是 N+1 个解码器，数字已作废）：恰好 N 个
  解码器；1/2/4 路都成功（4 路也没触发 VideoToolbox 会话上限）；硬解合计吞吐随路数上升
  （1080p H.264 262 → 632 → 1212 fps；4K H.264 120 → 249 → 354；4K HEVC 153 → 322 → 356），
  进程 CPU 仅 9.8–29.5%，RSS 42–258 MiB；软解 1 路就吃满 CPU（709–921%）且多路几乎不涨，
  4K 4 路峰值 RSS 1.40–1.68 GiB vs 硬解 0.19–0.25 GiB。
- **seek**（修复 P1-1 后重测；此前 CPU/reach 混入了后台解码线程）：硬解 `seek_call`
  0.03–0.07 ms vs 软解 5.4–29.4 ms（软件 frame-thread flush 代价）；到目标帧 `reach` 硬解更慢
  （1080p H.264 126 vs 37 ms、HEVC 1080p 77 vs 53、4K H.264 314 vs 118、HEVC 4K30 186 vs 174、
  open-GOP 夹具 92 vs 51 ms p50）。每次解 ~29–32 帧（2 s GOP 的平均）；10 组 200 个目标 0 失败。
  HEVC 片源（x265 默认 open-GOP）各 1 个目标 `uncovered`，软硬解一致（裸 FFmpeg seek 的 CRA
  落点特性；产品解码器有回退逻辑）。
- **60 s 不循环播放**：`offscreen` 60 Hz 网格 8 个运行全部 30.0 fps、0 overrun、窗口内丢帧率 0.000%（`dropped_window=0`，
显示 1799–1801 帧 / 60 s）；CPU 硬解 23.3–37.9% vs 软解 42.7–143.9%。上屏 `realtime` 60 s
（解锁会话、60 Hz、硬解）三个 P1 片源全部 30.0 fps、`shown=1800 / dropped=0`、丢帧率 0.000%、
`window_active_ratio=1.0`，CPU 22.3 / 36.0 / 37.5%，首帧 144–153 ms。
- **内存**：只解码 10 s 片源峰值 RSS 硬解 79–257 MiB vs 软解 162–540 MiB；`offscreen` 4K 硬解
  454–514 MiB vs 软解 804–860 MiB；seek 39–93 vs 115–452 MiB；multi 42–258 vs 131–1725 MiB。

## 3. 时间线画布 spike（R4，issue 5 ④）

新增独立 crate `spikes/c-timeline`（`editroom-spike-c-timeline`，bin `spike-c-timeline`）：
GPUI 窗口 + canvas 画布，确定性模型 3 视频轨 + 3 音频轨、`--clips`（默认 500）个片段
（单轨 83–84 个、不重叠，整条 344.1 s）、8 标记、16 字幕块；每帧画标尺（刻度 + 时间文字 +
网格线）、轨背景与轨名、片段圆角矩形 + 头部条 + 标签、视频 filmstrip 示意格、音频波形示意柱
（1–24 根/片段）、字幕行、标记、播放头（竖线 + 手柄 + 时间气泡）；每帧把播放头沿时间线推进
（5 s 扫一遍往返），normal 视图的 60 s 视口跟着滚动、视口外片段被剔除。`--view full` 把整条
时间线缩进视口。原语与产品 `crates/editroom-app/src/timeline/lanes.rs` 相同（`paint_quad`/`quad` +
`text_system().shape_text`），但它是独立测量程序，不改产品 UI。

运行：`SPIKE_JOBS=4 SPIKE_SECONDS=8 spikes/c-timeline/run_all.sh`（rc=0；12 个运行：6 个离屏
不限速、3 个离屏 60 Hz 网格、3 个 live 上屏）。会话**已解锁**（`CGSSessionScreenIsLocked` 不存在，
16:31:13 → 16:33:17），live 3 个运行 `refresh_hz=60.0`、`window_active_ratio=1.0`，每轮 480 帧 /
8.00 s、帧间隔 p95 16.68–16.69 ms。日志 `logs/spike-c-timeline.log`（3 行 `LIVE_ATTEMPT … attempt=1`，
都是一次成功）。

结果摘要（完整两张表见 `spikes/c-timeline/README.md`，由 `spike5-tables.py --check` 逐格核对）：

| 配置（500 片段，3+3 轨） | 模式 | 帧率 | frame p50 / p95 / max ms | render_to_image p95 ms | 进程 CPU% | 预算 p95 ≤ 20 ms |
| --- | --- | ---: | --- | ---: | ---: | --- |
| normal（60 s 视口；一帧 93 片段 / 626 quad / 56 文字） | 离屏不限速（含读回） | 416.2 | 0.12 / 0.20 / 0.42 | 3.41 | 75 | PASS |
| full（整条 344 s；一帧 500 片段 / 1598 quad / 21 文字） | 离屏不限速（含读回） | 355.1 | 0.24 / 0.28 / 0.53 | 2.95 | 77 | PASS |
| normal | 离屏 60 Hz 网格 | 60.0 | 0.83 / 1.44 / 2.51 | – | 12 | PASS |
| full | 离屏 60 Hz 网格 | 60.0 | 1.15 / 1.92 / 2.86 | – | 13 | PASS |
| normal | **live 上屏**（60 Hz 刷新回调） | 60.0 | 0.62 / 1.07 / 1.62 | – | 11 | **PASS** |
| full | **live 上屏** | 60.0 | 0.77 / 1.33 / 2.08 | – | 13 | **PASS** |

1000 片段（余量参考）：离屏 normal/full p95 0.14 / 0.41 ms；60 Hz 网格 normal p95 1.37 ms；
live normal p95 0.98 ms、60.0 fps。full 视图 1000 片段一帧 3062 quad。
**§6 验收「500 个片段时拖动播放头 ≥ 50 fps（帧时间 p95 ≤ 20 ms）」满足**，上屏与离屏都远低于预算。
口径提醒：离屏没有刷新对齐 / present，离屏数字不外推上屏；上屏结论只看 `live` 三行（每行 1 次，
机器非空载）。未覆盖：产品真实时间线（P1 落地后同口径复测）、CJK 文字、极端缩放、Windows/Linux。

## 4. ≥ 60 s 不循环片源（issue 5）

- `spikes/a-video-to-gpui/gen_media.sh --long`（默认 70 s，`SPIKE_LONG_SECONDS` 可改）：在原来的
  10 s 片源之外生成 4 个 70 s 片源 `h264-1080p30-70s.mp4`、`hevc-1080p30-70s.mp4`、
  `h264-4kp30-70s.mp4`、`hevc-4kp30-70s.mp4`（同源 / 同编码参数：testsrc2 + mandelbrot，
  CRF 18/20，GOP 2 s，2100 帧）。70 s 让 60 s 测量窗口 + 2 s 预热 + 启动余量不到片尾，所以
  60 s 播放里不会循环。片源不入库（`.media/`）。
- 码率注意：同一 CRF 下 70 s 片源的码率约是 10 s 片源的 2.5 倍（1080p H.264 32.5 vs 13.2 Mbps、
  1080p HEVC 29.5 vs 11.7、4K30 H.264 109.8 vs 44.0、4K30 HEVC 102.2 vs 40.5）——`mandelbrot` /
  `testsrc2` 的内容随时间变复杂；所以 60 s 播放的负载比 §5 的 10 s 循环片源重（保守），
  不与 §5 的 10 s 数字直接并排比较；只在本轮里软解 vs 硬解同片段比。生成耗时 51 s / 146 s /
  234 s / 497 s（4K30 HEVC 最慢）；4K60 长片源未生成（P1 的 60 s 验收只要求 1080p30 H.264 与
  4K30 H.264/HEVC，4K60 吞吐用 10 s 片源量）。
- `gen_media.sh --open-gop` 生成显式 open-GOP 夹具 `hevc-1080p30-opengop.mp4`
  （`x265 open-gop=1:keyint=60`；按包检查 5 个关键帧里 4 个后面跟着 pts 更小的 leading pictures）。
  事实上 x265 默认就是 open-GOP，`hevc-1080p30.mp4` / `hevc-4kp30.mp4` 也有同样的 leading
  pictures（按包检查 4/4），所以 seek 表里两类 HEVC 片源都有 `uncovered=1`。
- 上屏 `realtime` 只跑 P1 验收点名的三个片源（1080p30 H.264 与 4K30 H.264/HEVC）；
  1080p30 HEVC 只出现在离屏 60 Hz 行，不重复上屏。
- 60 s 播放结果（完整表见 README「60 s 不循环播放」）：offscreen 60 Hz 网格 8 个运行（4 片源 ×
  软/硬）全部 30.0 fps、0 overrun、`dropped_window=0`（丢帧率 0.000%）、显示 1799–1801 帧 /
  60 s；CPU 硬解 23.3–37.9% vs 软解 42.7–143.9%；每帧 CPU 硬解 7.8–12.6 ms vs 软解 14.2–48.0 ms；
  峰值 RSS 硬解 239–582 vs 软解 320–923 MiB；首帧 113–173 ms；重叠在名义范围内（max ≤ 8.8 ms）。
  上屏 `realtime`（3 个 P1 片源，硬解）：30.0 fps、`shown=1800`、`dropped=0`、丢帧率 0.000%、
  窗口活跃 100%、CPU 22.3 / 36.0 / 37.5%、重叠 p50 11.6 / 15.8 / 8.3 ms、首帧 144–153 ms。

## 5. 文档与证据

- `spikes/a-video-to-gpui/README.md`：新增「硬解（VideoToolbox）与 60 s 不循环片源」一节
  （怎么跑、片源、5 张表、读数、没测到的）；「怎么跑」「片源」补 `run_hw.sh` / `--long --open-gop`；
  「没测到的」把「硬解不在范围」改为「只测了 macOS VideoToolbox」。
- `spikes/c-timeline/README.md`（新）：问题、结论、怎么跑、画什么、测什么、两张结果表、读数、
  没测到的。
- `docs/ARCHITECTURE.md`：§5 新增「硬解（VideoToolbox）与 60 s 不循环片源」「时间线画布（Spike C）」
  小节；§6 前置进度（①④③完成、② U2 未做）；§9 R4 更新为已测、R7 新增（其它平台硬解 / 未逐帧
  比对像素 / XPC CPU 近似）。
- `docs/issues/README.md` 第 5 行：更新为 ③④与长片源已完成、② 延迟校准（issue 3）留待办。
- 证据：本目录（`REPORT.md`、`logs/spike-a-hw-unlocked.log`、`logs/spike-a-hw-seek-multi.log`、
  `logs/spike-c-timeline.log`、`logs/session.log`、`spike5-tables.py`、`gates/`）。
- 复用结论与登记：`docs/DUPLICATES.tsv` 未新增条目（`scripts/dup-ledger.py --check` 绿；新 spike
  的 `sysinfo.rs` / `report.rs` / `view.rs` 与 Spike A 的对应文件行集合相似度 < 0.8）。

## 6. 未验证项与剩余风险

- issue 5 的第 ② 项（音频输出延迟物理校准，issue 3 / §9 U2）**未做**：需要虚拟音频设备或人工
  录像，本分支不涉及；P1 的绝对音画对齐口径仍待该项。
- 硬解只测了 macOS VideoToolbox；D3D11VA / DXVA2 / VAAPI / NVDEC 没有机器。spike 没有逐帧比对
  硬解与软解像素（产品 `editroom-media` 的测试有 PSNR ≥ 40 dB 比对）。
- 测量时机器非空载（WindowServer / Edge / Lark 等常驻；三轮 load 2.2–2.6 / 5.49–1.92 /
  1.52–7.77），每个运行 1 次，没有多轮出入统计；硬解与软解的数字只在本轮内可比，不能与 §5 的
  旧轮次直接比。
- **锁屏会话不能用 GPUI 窗口量长时间播放**：修复后轮在锁屏会话里；无窗口的 seek/multi 不受
  影响，但 60 s 离屏 paced 实测被系统合并计时器到 16.6 fps（late ticks 158、lateness p95 7.4 s），
  上屏 `realtime` 5 次尝试都触发看门狗（exit 2、无数值）。因此 60 s 长片源与上屏 `realtime`
  两组只来自解锁轮（16:34–16:52；那两种模式各只有一个管线解码器，P1-1 修复不影响其数字），
  seek/multi 来自修复后轮。锁屏轮丢弃的 60 s 数据没有进入任何表。
- 上屏（live）测量在共享的解锁桌面里会被别的窗口遮挡：早先两轮矩阵里个别 live 运行触发看门狗
  （exit 2、无数字）被丢弃重跑；`run_all.sh` / `run_hw.sh` **只对退出码 2** 重试（最多 5 次，
  日志记 `LIVE_ATTEMPT`）；退出码 1/3 等真实失败立即记格式正确的失败行、不重试、脚本非 0 退出。
  入库的解锁轮 3 个上屏运行都是一次成功（`LIVE_ATTEMPT … attempt=1`，无失败行）。
- Spike C 的画布是合成模型（同样的 GPUI 原语、近似元素集合），不是产品时间线；产品的拖拽命中
  测试、选中高亮、转场、增益线、缩略图位图等未纳入。P1 时间线实现后用 `spikes/c-timeline/`
  同口径复测。CJK / 长文本排版、极端缩放（片段占满视口）、> 1000 片段未测。
- 硬解的 60 s 播放只测了 `offscreen --pace-fps 60`（模拟网格）与三个 P1 片源的 `live realtime`
  （上屏，30 fps）；离屏的丢帧率是「窗口内被顶替的帧」，不等于上屏 present 丢帧（上屏用
  `realtime` 的 shown/dropped）。
- `VTDecoderXPCService` CPU 是系统共享服务的近似读数（按进程路径匹配、窗口前后采样；39 个硬解
  运行 0.03–1.11%，非 multi 0.03–0.55%、multi 0.37–1.11%）。
- 修复 P1-1 之前测的 seek/multi（CPU、RSS、reach、xpc、per-stream fps）已被修复后轮取代；
  解锁轮日志已去掉 seek/multi 段，避免误用。
- 70 s 片源码率比 10 s 高约 2.5 倍（内容原因）；没有重新生成固定码率的长片源。

## 7. 门禁与复现

在**干净提交树**（`team/spike5` HEAD `8ec3d0a`，`git status` 未提交文件 0；`.media` 临时符号链接
不计）上运行 `LOG_DIR=docs/evidence/p2/spike5/gates CARGO_JOBS=3 scripts/gates.sh`，全部退出码 0；
`gates/summary.txt` 首行记录 `HEAD 8ec3d0a · uncommitted files: 0`，末行 `GATES GREEN`：

| 门禁 | 命令（`scripts/gates.sh` 逐条运行） | 退出码 | 日志 |
| --- | --- | ---: | --- |
| 构建 | `cargo build --workspace -j 3` | 0 | `gates/build.log` |
| 测试 | `cargo test --workspace -j 3` | 0（78 个测试二进制 / doctest，1443 passed / 0 failed；含 `editroom-spike-a-video` 15 个、`editroom-spike-c-timeline` 9 个单测） | `gates/test.log` |
| clippy | `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| 格式 | `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| evidence 构建 | `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| evidence clippy | `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| API 快照 | `scripts/api-snapshot.sh --check` | 0 | `gates/api-snapshot.log` |
| 重复台账 | `python3 scripts/dup-ledger.py --check` | 0 | `gates/dup-ledger.log` |
| 重复台账自测 | `python3 scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log` |
| 冒烟 | `scripts/smoke.sh`（临时 `.media` 符号链接到主工作区；`SMOKE OK: window rendered a non-blank frame`；跑完删除） | 0 | `gates/smoke.log` |

另在干净树上运行并保存输出：

- `python3 docs/evidence/p2/spike5/spike5-tables.py --check` → 0，`spike5 tables: all 7 tables match the logs`
  （`gates/check-spike5-tables.log`）；
- `python3 docs/evidence/p2/wave4-tools/check-spike-tables.py --check` → 0，`spike tables: all rows match the logs`
  （`gates/check-spike-tables.log`）。

提交顺序：`35aa3b0`（代码/脚本修复）→ `8ec3d0a`（重测后的证据与文档，干净树）→ 本门禁日志与 §7
更新（`gates/summary.txt` 记录的是被门禁的提交 `8ec3d0a`）。

复现：

```bash
cd /Volumes/DataExt/GitHub/editroom-rs/.worktrees/spike5
# 70 s 片源 + open-GOP 夹具（首次约 15.5 分钟；已有 .media 缓存则跳过）
spikes/a-video-to-gpui/gen_media.sh --long --open-gop
# 时间线画布（解锁会话才跑 live；约 2 分钟）
SPIKE_JOBS=4 SPIKE_SECONDS=8 spikes/c-timeline/run_all.sh
# 硬解矩阵。解锁会话里一次 run_hw.sh 就有全部 75 个运行（约 18 分钟）：
#   SPIKE_JOBS=4 SPIKE_SECONDS=6 SPIKE_MULTI_SECONDS=4 SPIKE_LONG_SECONDS=60 \
#     spikes/a-video-to-gpui/run_hw.sh
# 入库的证据拆成两份日志：解锁轮的 47 个单解码器模式运行（从 results 日志逐字摘录，去掉
# seek/multi 段）写入 logs/spike-a-hw-unlocked.log；再用修复后的二进制（任意会话，锁屏也行）
# 跑 seek/multi 28 个运行写入 logs/spike-a-hw-seek-multi.log：
SPIKE_JOBS=4 SPIKE_SKIP_SHORT=1 SPIKE_SKIP_LONG=1 spikes/a-video-to-gpui/run_hw.sh
python3 docs/evidence/p2/spike5/spike5-tables.py --check
```

新增测试：`editroom-spike-a-video` 15 个：`args::tests::*`（3：硬解/无窗口模式解析、非法参数、
模式属性）、`modes::tests::*`（2：seek 目标可复现/覆盖范围）、`main::tests::only_streaming_modes_spawn_the_pipeline_decoder`
（1，P1-1 回归：seek/multi 不启动管线解码器）、`report::hw_verdict_tests::*`（2：Fallback/
SetupFailed 与 NoFrames 分类、只有前两者算硬解失败），以及原有 `decoder::tests::*`（1）与
`stats::tests::*`（4）等；`editroom-spike-c-timeline` 9 个（model 3、report 2、args 3、view 1）。

## 8. 审阅修订（2026-12-21，ACCEPT WITH CHANGES 响应）

- **P1-1（已修并重测）**：`main.rs` 原来在 `Seek|Multi` 分支之前就 `Decoder::spawn` 了管线解码器
  （`Sink::Discard`、无背压），导致 seek 期间有额外解码线程、multi 实际是 N+1 个解码器。修复：
  把 `Seek|Multi` 分支移到管线解码器之前，并加 `spawns_pipeline_decoder(mode)` 守卫与单测；
  `decoder.rs` 加 `LIVE_DECODER_THREADS` 计数，seek/multi 报告与 JSON 记 `background_decoders`
  （必须 0，`spike5-tables.py` 校验）。seek（10）与 multi（18）已用修复后二进制在锁屏轮重测
  （锁屏不影响无窗口模式），数字见 §2/README 表。
- **P2-2（已修）**：`run_hw.sh` 的 `run`/`run_live` 在 `shift 2` 后取模式用了 `$1`（得到
  `--mode`），现改为 `$2`；失败行改成正确列位（16 列：`label|mode|-|exit N|-…`；c-timeline
  14 列：`label|mode|-|-|-|exit N|-…`）；重试只针对 live 的退出码 2，退出码 1/3 立即记失败行并让
  脚本非 0 退出；`spike5-tables.py` 拒绝列数不对、模式列非法、格式不对/不允许的失败行。
- **P2-3（已改）**：XPC CPU 范围从两份日志重算为 0.03–1.11%（非 multi 0.03–0.55%、multi
  0.37–1.11%）；README / ARCHITECTURE / REPORT / R7 全部同步。
- **P2-4（已改）**：multi RSS 按修复后日志重算并与所有文档一致：4 路 4K 软解 1430.8–1724.6 MiB
  ÷ 1024 = 1.40–1.68 GiB vs 硬解 194.9–258.3 MiB ÷ 1024 = 0.19–0.25 GiB（GiB 统一按 /1024 换算）；
  全部 multi 42–258 MiB（硬解）vs 131–1725 MiB（软解）。
- **P2-5（已修）**：`MultiTotals` 记录各 worker 的 open-time 标记（OR），`Report::hw_engaged_at_open`
  的 multi 分支改读它（不再读 `decode` 的默认值）；README 说明 open-time 为 false 是 VideoToolbox
  在第一帧才 `get_format` 的正常现象，以逐帧计数为准。
- **P2-6（已处理）**：修复后提交到干净树，再在干净树（未提交文件 0）上跑
  `LOG_DIR=docs/evidence/p2/spike5/gates CARGO_JOBS=3 scripts/gates.sh`，`gates/summary.txt` 记录
  HEAD 与未提交计数；`gates/check-spike5-tables.log` 记录 `spike5-tables.py --check` 输出（见 §7）。
- **P2-7（已修）**：`run_hw.sh` 删除未用的 `p1` 数组；README / REPORT 说明上屏 realtime 只跑
  §6 点名的三个片源（1080p30 H.264、4K30 H.264/HEVC），1080p30 HEVC 只在离屏 60 Hz 行。
- **P2-8（已修）**：`docs/ARCHITECTURE.md` §9 的 R7 移到 R6 之后（R4→R5→R6→R7）。
- **P2-9（已改）**：`spikes/c-timeline` 的 `--size` 说明改为像素口径（按假定 2× 除后开窗：
  1440×820 → 720×462 pt；画布实测 720×439 pt = 1440×878 px），README 同步；删除对 paced60
  活跃比率的错误括注。
- **P2-10（已修）**：`decoder.rs::readback_hw_frame` 复制 `pts` / `best_effort_timestamp` /
  `duration`（与 `editroom-media/src/hw.rs` 一致）。
- **P2-11（已修）**：`report.rs` 新增 `HwVerdict`（`Engaged` / `Fallback` / `SetupFailed` /
  `NoFrames`）与单测：只有 `Fallback`/`SetupFailed` 触发退出码 3；`NoFrames`（例如 seek 全部
  失败、没解出任何帧）不再被误判为硬解回退。JSON 新增 `hw_verdict` / `hw_failed`。
- **P3（已改）**：REPORT §2 写明「75 个运行中 39 个是 VideoToolbox 运行（其余 36 个软解）」。
- 复现命令见 §7；两轮日志的拆分与原因见 §0 / §6。

