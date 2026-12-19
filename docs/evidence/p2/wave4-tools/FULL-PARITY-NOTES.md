# Wave 4 路线 D 给 Leader 的回填建议（issues 1 / 2 / 5 / 6 / 14）

> 本文件只是建议，`docs/issues/README.md`、`docs/FULL-PARITY.md`、`docs/REVIEW-P3.md` 由 Leader 回填。
> 每条给出：建议状态 + 依据（文件/命令/证据）。

## issue 1 — 解锁会话补测 Spike A `realtime` / `max` / `upload` 与 Spike B `live`

**建议状态**：已完成（补测部分；物理校准仍归 issue 3，默认输出设备不是内置扬声器这一条已记进 issue 10）。

依据：
- 2026-12-19 解锁会话（`CGSSessionScreenIsLocked` 不存在，前后各查一次）跑完 `spikes/a-video-to-gpui/run_all.sh`
  与 `spikes/b-audio-sync/run_all.sh`，退出码 0，28 + 4 个运行，无 `exit 2` 行：
  `docs/evidence/p2/wave3-onscreen/REPORT.md` §2–§3、原始日志 `docs/evidence/p2/wave3-onscreen/logs/spike-a/`、`…/logs/spike-b/`。
- 数字已写进 `spikes/a-video-to-gpui/README.md`「解锁会话补测：上屏（2026-12-19）」（锁屏表原样保留）、
  `spikes/b-audio-sync/README.md`「解锁会话补测：live（2026-12-19）」、`docs/ARCHITECTURE.md` §5「上屏（2026-12-19 解锁会话补测）」与 §9 U1。
- README 表里每一格由 `docs/evidence/p2/wave4-tools/check-spike-tables.py` 对日志逐项核对（退出码 0）。
- 验收原文「表里没有 `exit 2` 行；数字写进两个 README 和 §5」满足；仍不全的是：每个上屏运行只跑 1 次、机器非空载、
  默认输出是 ToDesk Virtual Audio（不是内置扬声器）、显示管线固有延迟未测 —— 这些在 README/§9 的「未验证」里写明。

## issue 2 — 用 `screencapture` 补一张真实的 `editroom-app` 窗口截图

**建议状态**：已完成（验收 (a) 已满足，2026-12-19 解锁会话，`team/onscreen4`）。

依据：`docs/evidence/p2/wave3-onscreen/shots/` 有 6 张 `screencapture -x -o -l <windowid>` 产出的 2940×1846 PNG
（`01_editor_paused.png` … `05_graded.png`，YMAX 235 / YMIN 16，非空白），`shots/capture.log` 记录窗口 id / bounds / 字节数，
`docs/evidence/p2/wave3-onscreen/REPORT.md` §1.2 有逐张核对。本路线只回填文档（§5/§9），没有新增截图。

## issue 5 — P1 开工前四项前置

**建议状态**：部分完成 —— ① 上屏补测已完成（issue 1）；② 延迟校准（issue 3）、③ 硬解 spike、④ 时间线画布 spike、
以及「片源换成 ≥ 60 s 不循环的」仍待办。

依据：本路线只做了 ① 的文档回填（`docs/ARCHITECTURE.md` §5/§9、两个 spike README）。②–④ 不在路线 D 的文件清单内。

## issue 6 — P1 播放器：帧缓冲池化；流中途色域变化时重建 swscale

**建议状态**：已完成（`team/tools-parity4`）。核实结论与依据：

1. **帧缓冲池化**：`crates/editroom-media/src/pool.rs` 的 `FramePool` 已存在，引擎按分辨率分档 `take`/`put`。
   但稳定播放时**仍有每帧的整帧分配**，找到两处并修掉（都在 `crates/editroom-media/src/`）：
   - `engine.rs::VideoCursor::retire_buffer` 对 `Arc::clone(frame)` 做 `Arc::try_unwrap`：计数至少为 2，永远失败，
     放映过的帧的缓冲从不回池 → 每帧 `pool.take` 都新分配一块 BGRA（720p 3.5 MiB，4K 33 MiB）。改为按值接管 `Arc` 再 `try_unwrap`。
   - `video.rs::VideoDecoder::next_frame_into` 每帧 `converted.clone()` 深拷贝一整帧存进 `shown` 缓存
     （播放路径上每帧多一次整帧分配 + 拷贝）。`shown` 改存 `Arc<BgraFrame>`、与播放器共享同一分配。
   - seek 跳过帧与 `rebuild()` 的回收（独立评审 P2-1）：`shown` 持有刚解出的帧时，跳过分支的 `try_unwrap` 永远失败；
     修法为跳过前 `forget_shown()`、`rebuild()` 先丢解码器再 `flush_queue()`；单测 `seeking_past_a_long_gop_recycles_the_skipped_frames`
     实测修前 109 次 ≥1 MiB 分配、修后 4 次（阈值 ≤ 8）。
   - 证据：`pool.rs` 单测 `steady_playback_allocates_no_frame_buffers`（计数分配器；预热 1.5 s 后 1 s 稳定播放内
     `>= 1 MiB` 的分配必须为 0，且预热期计数 ≥ 1、窗口内显示 ≥ 25 帧）。修前红灯、修后绿灯的数字见本目录 `REPORT.md`。
2. **流中途色域 / 尺寸变化时重建 swscale**：**已存在**。`video.rs::convert` 用 `ScalerKey { format, width, height, space,
   full_range, out_width, out_height }`（帧的 `color_space()`/`color_range()` 缺失时回退到流级描述），键变化即重建
   `scaling::Context` 并重设 `sws_setColorspaceDetails`。原先缺的是测试：新增 `a_mid_stream_colour_change_rebuilds_the_scaler`
   （ffmpeg stream-copy concat：第一秒 BT.709、第二秒 `smpte170m`，同一纯红，两段都须解出源红）与
   `a_mid_stream_size_change_rebuilds_the_scaler`（64×64 → 96×64），并用 `#[cfg(test)]` 的重建计数断言确实重建了一次。

未做 / 余项（写进交付报告）：暂停拖动（`decode_exact_frame` → `frame_at`）仍是每次 seek 一次整帧分配（不是稳定播放）；
每帧还有一个 `Arc::new` 的小分配；`FramePool` 的 `max_per_bucket = 4` 按「队列 + 槽 + UI + 已放映」的在途数决定，
不在本 issue 验收内。

## issue 14 — flake 修复的剩余项

**建议状态**：部分完成 —— 脚本的三项已修（`team/tools-parity4`）；评审 P2-8 的「`probe_addresses` 做成可注入」不在本路线任务内，仍待办（低优先）。

已修（本路线）：
- `scripts/test-flake-hunt.sh`：`--runs` 必须是 ≥ 1 的整数（`--runs 0` 及非数字退出 2）；每轮有看门狗
  （`--timeout SECONDS`，默认 600；超时 `kill -TERM` → 5 s 后 `kill -KILL`，记 `FAILED exit=timeout`、计入 `failed_runs`、退出码 1）。
- `scripts/lib/target-dir.sh` 顶部写明约定：必须在 `cd "$repo"` 之后 source（按当前目录的 `git rev-parse --show-toplevel` 选 target）；
  仓库里 16 个先 source 后 `cd` 的脚本改为先 `cd` 再 source（`analysis-format-matrix`、`analysis-real-bench`、`analysis-stress`、
  `e2e-p2`、`e2e-wave3`、`gates`、`magic-evidence`、`mcp-smoke`、`p1-evidence`、`p2-audio-evidence`、`p2-integration-evidence`、
  `package-macos`、`playback-metrics`、`smoke`、`test-flake-hunt`、`ui-align`；另三个 `capture-window`、`onscreen-capture`、
  `package-linux` 本来就是先 `cd`）。从仓库根调用的行为不变；从别的工作区 / 仓库外调用时现在解析到脚本自己的仓库。
- 依据：`docs/evidence/p2/wave4-tools/REPORT.md`（脚本负向用例与退出码）。
