# Issue 41 — media residuals: 30 min / 1 h compressed audio export, open-GOP HEVC on VideoToolbox, sequential-window eviction

分支 `team/media-long10`（基点 `main` `798c280`）。提交：

- `bc3f92a` `fix(editroom-export): keep the mixer's overlap tail when evicting sequential audio windows`（发现并修复的缺陷 + 两个单测）
- `fa5b930` `test(editroom-media): verify open-GOP HEVC seek on the VideoToolbox backend`
- `11c7943` `test(editroom-export): 30 min / 1 h compressed export evidence and legacy consistency`
- `c61a3b5` `fix(editroom-export): keep the shared legacy reference warning-free in every test binary`（`#[allow(dead_code)]` + 尺寸注释修正）
- `45c519c` `docs(evidence): issue 41 media residuals — 30 min/1 h export, VideoToolbox open-GOP, sequential eviction`
- `f0e0c3c` `fix(editroom-export): satisfy clippy lints in the new eviction tests`（`as_chunks::<4>()`、`enumerate()`）
- 本提交：门禁日志 `gates/` 与 REPORT §6 回填

原始输出：`memory.log`（30 min / 1 h 内存、旧实现逐位一致性、淘汰重开测量、红→绿单测）、`gates/`（10 条门禁日志 + `summary.txt`）、`open-gop-videotoolbox.log`。

## 0. 机器、会话与口径

- 机器：Apple M4（10 核）、16 GiB RAM（`hw.memsize 17179869184`）、macOS 27.2.1（26B131）、Darwin 27.2.0 arm64；rustc 1.100.0（`0ef1bc386`）、cargo 1.100.0、ffmpeg 8.1（Homebrew，带 libx265，硬件加速 `videotoolbox`）。
- 会话状态：**已解锁**（`ioreg -n Root -d1 -a` 的 `IOConsoleUsers`：`kCGSSessionOnConsoleKey=true`，无 `CGSSessionScreenIsLocked`）。本组测量都是 CPU 导出，不依赖上屏/display link。
- 并发负载：测量期间同机**有其它 worktree 的 cargo 构建/测试**（`caption-polish10` 的 `cargo check -p editroom-app`、`media-flake10` 的 `cargo test --workspace`）。`uptime` load average：15:20 为 2.51，15:21 为 5.09，15:23 为 7.66，15:29 为 7.93，15:31 为 9.66（各次运行前记录在 `memory.log`）。**耗时数字受 CPU 争用影响**，不作吞吐基准；**活字节峰值、分配计数、进程最大 RSS 是各自进程的指标**（其它进程的 CPU 份额不改变它们）。
- 构建产物全部落外盘 `CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/media-long10-6779e4db`。
- fixture：ffmpeg CLI 生成的 44.1 kHz 立体声 AAC 128 kbps（`anoisesrc` 粉噪 a=0.15 + 330 Hz 正弦，`amix normalize=0`，`pan c0=c0|c1=0.8*c0`）；30 min 文件 28 MB、1 h 文件 56 MB（缓存在外盘 target 目录的 `editroom-export-tests/long-aac-fixtures/`，跨运行复用；`gen_aac` 先编码到私有临时名再 rename，避免并发测试互相截断）。

## 1. 30 min / 1 h 压缩源音频导出内存证据

### 口径

- 被测路径：`editroom-export` 的流式导出 `render_audio_wav`（压缩源走 `SequentialStream`/`ClipAudioReader` 顺序解码，`StreamMixer` 逐 1 s chunk 混音，`MixStore` 32 MiB 后溢出到输出目录 scratch，−14 LUFS 响度归一化；2 轨，track 2 duck under track 1 −12 dB；同 path8 的 `plan_for`）。每轨 clip 覆盖整个时长。
- **活字节峰值**（`peak_mib`）：`streaming_audio_memory.rs` 测试进程装计数全局分配器；`measure()` 在调用 `render_audio_wav` 前把 `PEAK` 重置为当前 `LIVE`，所以它是一次 render 新增的活字节峰值（`LIVE` 含测试进程内该 render 期间全部分配，包括 32 MiB `MixStore` 内存段、chunk 缓冲、reader/window）。与时长无关才算有界。
- **进程最大 RSS**：`/usr/bin/time -l` 的 `maximum resident set size`，口径是整个测试进程生命周期（含生成 AAC fixture 的 ffmpeg 子进程等待与测试框架；子进程自身实测 RSS 16.6 MB，低于测试进程峰值；不是 render-only 窗口）。`peak memory footprint` 是 macOS 的 phys_footprint 峰值，同列供参考。
- **render 耗时**（`millis`）：`render_audio_wav` 调用的墙钟时间（不含 fixture 生成与测试框架；受上面并发负载影响）。
- **输出大小 / 帧数**：写出 float WAV 的文件字节数 / `report.frames`（48 kHz 立体声帧）。数据完整性与 WAV data chunk 字节数核对（`assert_long_output`）。
- **响度 / true-peak**：`AudioRenderReport.after`（归一化后按 BS.1770 量测的 LUFS 与 true peak dBTP），目标 −14 LUFS、ceiling −1.5 dBTP。

### 结果

| 时长 | 活字节峰值 | 分配次数 | render 耗时 | 输出 WAV | 帧数 | 响度（after） | true peak | 进程最大 RSS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 10 min（既有 600 s，path8） | 36.3 MiB | 684,900 | 4,628 ms | 219.73 MiB | 28,800,000 | −14.0 LUFS | −6.51 dBTP | 57,769,984 B（55.1 MiB） |
| **30 min（新）** | **36.3 MiB** | 2,054,617 | 34,848 ms | 659.18 MiB | 86,400,000 | −14.0 LUFS | −6.03 dBTP | **66,568,192 B（63.5 MiB）** |
| **1 h（新）** | **36.3 MiB** | 4,109,175 | 62,124 ms | 1318.36 MiB | 172,800,000 | −14.0 LUFS | −6.03 dBTP | **76,660,736 B（73.1 MiB）** |

（10 min 行来自 `docs/evidence/p2/media-export-path8/memory.log`，同一 fixture/plan；`peak memory footprint`：30 min 56,525,328 B，1 h 66,634,256 B。）

观察：

- 活字节峰值 10 min / 30 min / 1 h 都是 **36.3 MiB**，与时长无关；分配次数严格随时长线性（600 s 684,900 → 1800 s 2,054,617 → 3600 s 4,109,175，约 1,141 次/秒，即常数 per chunk；没有随长度增长的状态）。
- 进程最大 RSS 随时长小幅上升：55.1 → 63.5 → 73.1 MiB（+18 MiB / +50 min）。它包含整个测试进程与分配器驻留，**不是** render 活字节；没有超过 32 MiB `MixStore` 上限的量级，也没有线性外推风险（1 h 的活字节与 10 min 相同）。未细分这部分 RSS 增量来自哪块驻留（分配器碎片/测试框架），列为未验证项。
- 输出完整：30 min data chunk = 86,400,000 × 2 × 4 B（659.18 MiB），1 h = 172,800,000 × 2 × 4 B（1318.36 MiB）；WAV 回读 0.5 s / 中段 / 末段 1 s 窗口的峰值 |sample| 0.3896–0.4235（非静音、无截断）；归一化后响度 −14.0 LUFS（目标 −14）、true peak −6.03 dBTP（低于 −1.5 dBTP ceiling，未触发 limiter；30 min/1 h 数值相同来自同一循环素材）。
- `report.frames` 与输出字节数、`assert_long_output` 在测试里断言；活字节峰值 < 64 MiB 由测试断言。

### 与旧整段实现的一致性（`long_compressed_export_matches_the_legacy_whole_buffer_render`）

对照物是 `tests/common/mod.rs::legacy_render_audio`（Wave 4 之前的整段实现，原样保留为参考；为共享给两个测试二进制，从 `streaming_audio.rs` 移到 `tests/common`，无第二份拷贝）。

- **30 min：全量逐位一致**。raw plan（无响度目标、无 ducking，2 轨同源，样本只由 clip 决定）streaming 写出的 WAV 与 `legacy_render_audio` 的全部 86,400,000 帧逐样本比较（`to_bits`）：0 差异（`MEM_CONSISTENCY {"case":"30min","scope":"full","frames":86400000,"bit_exact":true}`）。
- **1 h：抽样（整段旧实现不可行）**。1 h 整段 `legacy_render_audio` 需要约 7 GiB（每轨 1.38 GB 整段解码 PCM + track buffers + master，且归一化再复制），本机 16 GiB 且有并发负载，不作整段对比。改为两项逐位检查：
  1. **前缀 0..120 s**：1 h streaming 输出的前 120 s 与「125 s 的 legacy plan」的前 120 s 逐位一致（`MEM_CONSISTENCY {"case":"60min","scope":"prefix","seconds":120,"range":[0,120],"legacy_plan_seconds":125,"bit_exact":true}`）。口径说明：对照的 legacy plan 取 125 s 而不是 120 s，因为 44.1 kHz→48 kHz 的 resampler 对恰好 120 s 的独立 span 会在末尾少 17 帧再由 `resize` 补零（120 s 短 plan 对比长输出前 120 s 只差 34 个样本 = 17 帧，`MEM_CONSISTENCY_SHORT_PLAN {"differing_samples":34,"total_samples":11520000}`），把 span 边界放到 120 s 之后即可避免这个非一致项；前缀 0..120 s 两者都从源 0 连续解码，逐位相同。
  2. **3480..3600 s 尾段源片段**：同一 120 s 源片段（`source_start=3480`）在 streaming 与 legacy 两侧各自 seek 解码，逐位一致（`MEM_CONSISTENCY {"case":"60min","scope":"slice","seconds":120,"range":[3480,3600],"bit_exact":true}`）。
  - 另作信息性检查：把 1 h 连续解码输出的尾段与从 3480 s seek 的计划比较，11,519,963 / 11,520,000 样本不同（`MEM_CONSISTENCY_TAIL`）。**这不是不一致**：AAC 中段 seek 会重启解码器重叠状态/重采样相位，连续解码（整段 plan 也是从 0 连续解码）与 seek plan 本来就不逐位相等；所以 1 h 的尾段验证以「同口径 streaming vs legacy 的 3480..3600 s slice」+ 30 min 全量逐位一致为准。这是 1 h 抽样口径的说明，不是跳过检查。
- 一致性测试进程最大 RSS 3,219,914,752 B（约 3.0 GiB，来自 30 min 整段 legacy 参考，不是流式导出路径；流式导出的 RSS 见上表）。

### 复现命令

```bash
cd /Volumes/DataExt/GitHub/editroom-rs/.worktrees/media-long10
export CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/media-long10-6779e4db
cargo test -p editroom-export --test streaming_audio_memory -j 3 --no-run
BIN=<上面输出的 streaming_audio_memory 可执行文件>
/usr/bin/time -l "$BIN" --ignored --exact thirty_minute_compressed_two_track_export_stays_bounded --nocapture
/usr/bin/time -l "$BIN" --ignored --exact one_hour_compressed_two_track_export_stays_bounded --nocapture
/usr/bin/time -l "$BIN" --ignored --exact long_compressed_export_matches_the_legacy_whole_buffer_render --nocapture
```

（两个时长测试与一致性测试都 `#[ignore]`，不进默认套件；默认套件 `audio_export_peak_memory_is_bounded_and_does_not_grow_with_duration` 仍通过。）

**内存/耗时是否超出预期、是否有低成本改进**：活字节常数级、分配常数/秒、RSS 73 MiB < 预期（无问题）；耗时受并发负载但 1 h 约 62 s，可接受。未改导出生产逻辑（除 §3 的淘汰修复）。

## 2. open-GOP HEVC 在 VideoToolbox 后端的验证

写前检索：`crates/editroom-media/src/video.rs` 的 seek 回退在 `VideoDecoder::seek` → `position_for_target`（`video.rs:257`、`:299`），用 `first_packet_dts` 探测落点首帧 pts > 目标时回退一个 GOP；硬件路径（`crates/editroom-media/src/hw.rs` 的 `HwDeviceGuard::videotoolbox` + `attach_hw_context`）与软件路径共用同一 `VideoDecoder`/`position_for_target`；既有测试 `decode.rs:288`（软件 open-GOP）与 `decode.rs:163`（VideoToolbox H.264/HEVC 一般 seek）；夹具 `tests/common/mod.rs:598::open_gop_hevc_clip()`（复用，不新增夹具）。

新增 `crates/editroom-media/tests/decode.rs:412::open_gop_hevc_seek_before_a_cra_returns_the_covering_frame_on_videotoolbox`（复用软件测试的同一夹具与四个 CRA 前目标）：

- 用软件顺序解码建立每个 pts 的参考帧；用 `VideoBackend::VideoToolbox` 打开同一 open-GOP HEVC 夹具，先解一帧确认后端真的 engaged（`backend() == VideoBackend::VideoToolbox`）；若 open 失败或回退软件，打印原因后 return（不伪造通过；软件测试仍覆盖 seek 逻辑）。
- 对每个目标断言：`frame_at(target)` 返回覆盖帧（pts 等于软件参考）且像素与软件解码一致（PSNR ≥ 35 dB 或逐位相同）；`seek(target)` 后首帧是前一个关键帧（≠ CRA）、顺序解到覆盖帧并一致；`frame_at(CRA)` 仍解出 CRA。
- 本机结果（Apple M4、ffmpeg 8.1，`open-gop-videotoolbox.log`）：**VideoToolbox 硬件后端成功 engaged**，4 个目标全部与软件覆盖帧一致——测试打印 `min PSNR 99.0 dB`（99.0 是该测试对「逐位相同 / psnr() 返回 None」的哨兵值，即像素一致；断言下限 35 dB 未触发）。**没有发现硬件路径缺陷，无需修 `video.rs`**。
- 结论：open-GOP 的 CRA 前目标回退在 VideoToolbox 硬件解码上与软件行为一致（pts、回退关键帧、像素）。未验证：其它系统版本/非 Apple Silicon 的 VideoToolbox 对 open-GOP HEVC 的输出行为（依赖系统 HEVC 解码器）；非 HEVC open-GOP 码流。

## 3. 顺序流向后越窗 / 被 LRU 淘汰后重开的性能

写前检索：`crates/editroom-export/src/audio.rs` 的 `SequentialStream`（`:864`，含 `restart()` `:901`、`read()`）、`ClipDecoders::evict`（`:1223`，48 MiB `MAX_CACHED_PCM_BYTES` LRU）、`ClipDecoders::read`（每次读前 `touch` 并 `evict`）；`editroom-audio/src/mixer.rs::StreamMixer::ensure_raw`（`:892` 起）每次为 clip 读 `[lo, hi)`，`hi = ceil((piece_last - start)*speed) + 1` → 相邻 1 s chunk 的读取重叠 1 个源帧（分数速度的片边界最多 2 帧）。候选复用的测量 harness：`tests/streaming_audio_memory.rs::measure`/`overlapping_plan`（复用，未新写测量框架）。

**发现（明显 bug）**：`ClipDecoders::evict` 淘汰一个 sequential 流的窗口时把 cache 整个清空并设 `cache_start = produced`；下一次 forward 读从 `produced - 1`（或 `produced - 2`）开始，`from < cache_start` 被 `SequentialStream::read` 判成向后越窗 → `restart()`：丢掉 producer、下一次从片段第 0 帧重开、`discard_until(from)` 逐块解码并丢弃到读位置。于是内存预算压力下（活跃顺序流超过约 65–131 个，每流 1 s chunk 的 window 计 384,008 B，且 `Vec` capacity 在第二个 chunk 翻倍到约 768 KiB 才在本读末尾 drain）每 1 s chunk 都会让被淘汰的流从头重解码一次：每个流 O(片段时长²) 的重解码（voice-isolation 流还会每次重跑前两趟分析）。这也解释了既有 400 重叠 2 s AAC 测试（`audio-2s-aac-400clips-open`）为什么在 400 个 2 s 片段上耗时 1.37 s 而分配 61 万次。

**修复**（`bc3f92a`）：`SEQUENTIAL_OVERLAP_FRAMES = 2`（`audio.rs:207`）；`SequentialStream::evict_cache`（`:921`）淘汰时只保留尾部 2 帧并设 `cache_start = produced - kept`；`ClipDecoders::evict` 对只持有尾部（≤2 帧）的流不再选为淘汰对象（否则 budget 循环不前进）；真正早于尾部的向后读仍走 `restart()`（精确但慢，文档化的防御路径）。`read()` 一次重叠 1–2 帧成为 cache hit，producer 保持解码状态；内存仍受 48 MiB 预算约束（尾巴每流仅 16 B）。

**测量**（`sequential_window_eviction_restart_cost_is_measured`，忽略测试；120 vs 140 个重叠 20 s AAC 片段，单轨，raw plan，总 20 s）：

| 运行 | 120 clips（120 × 384,008 B = 43.9 MiB window）耗时 / 分配 / 活字节峰值 | 140 clips（51.3 MiB，超预算淘汰）耗时 / 分配 / 活字节峰值 | evicting/no-evict 每 clip 比 |
| --- | --- | --- | --- |
| **修复前**（临时回退 evict_cache；load 2.51） | 18,431 ms / 11,767,448 / 65.0 MiB | 25,493 ms / 15,159,499 / 65.4 MiB | 1.19 |
| 修复后（load 5.01） | 4,315 ms / 1,367,608 / 60.3 MiB | 5,275 ms / 1,596,011 / 60.7 MiB | 1.05 |
| 修复后（load 9.66，见 `memory.log`） | 7,783 ms / 1,367,608 / 60.3 MiB | 8,220 ms / 1,596,011 / 60.7 MiB | 0.91 |

- 分配次数是确定性的（两次修复后运行完全相同），修复后减少 **8.6× / 9.5×**（11.77M→1.37M、15.16M→1.60M），即消除了被淘汰流的重复解码；墙钟时间从 18.4 s / 25.5 s 降到 4.3–7.8 s / 5.3–8.2 s（不同运行 load 不同，按 load 5 的那次约 4.3× / 4.8×）。修复前 120 clips 也触发了淘汰（`Vec` capacity 记账翻倍使计账窗口约 768 KiB/流，120 流 ≈ 92 MiB > 48 MiB），所以两行都受益。
- 活字节峰值修复前后都是 ~60–65 MiB（48 MiB cache budget + 140 个 reader 状态 + 混音/chunk 缓冲；400 个 2 s 窗口不淘汰约 150 MiB，见既有默认测试），修复未增加内存（尾巴 16 B/流可忽略）。
- 回归测试（默认套件）：`evicting_a_sequential_window_keeps_the_forward_overlap_without_a_restart`（1 帧与 2 帧重叠在 `evict_cache()` 后逐位一致且 `restarts == 0`；早于尾部的向后读仍 `restarts == 1` 且逐位一致）与 `clip_decoders_evict_sequential_windows_without_restarting_forward_reads`（140 个压缩片段的真实 48 MiB 预算路径：确实发生淘汰、下一 chunk 的 1 帧重叠读 `restarts == 0`）。两者在修复前的失败输出见 `memory.log` §5（`cache` 长度 0≠2；clip 0 restarted 1≠0）。
- 结论与口径：forward 缺陷已修复并锁定，内存有界；剩余的重开只发生在真正的向后越窗（防御路径，非 mixer 正常流），代价为从片段头解码到目标位置（voice-isolation 还需重跑两趟分析）——保留为防御路径，未再优化（正常导出不会触发）。单次重开代价随位置线性（位置 s 约 s 秒片源解码），未单独跑固定位置的点测，以 20 s 片段的淘汰测量与分配计数为准。

## 4. SIGKILL 残留临时文件（可选，评估后不做生产改动）

写前检索到的本工具命名临时文件（均为隐藏 dotfile，正常/错误/取消路径由 `Drop`/`TempFiles` 删除，测试断言无残留）：

- `crates/editroom-export/src/audio.rs:1358`：`.editroom-mix-<pid>-<n>.f32`（`MixStore` spill；输出目录或系统临时目录）
- `crates/editroom-app/src/backend/export_composed.rs:279`（`:349`–`:352`、`:541`）：`.{stem}.{video|audio|final}.<pid>-<nanos>.<ext>`（输出目录）
- `crates/editroom-export/src/run.rs:367` / `:393`：`.editroom-side-<pid>-<n>-audio.wav`、`.editroom-tmp-<pid>-<n>-<name>`（输出目录）
- `crates/editroom-render/src/reverse.rs:472` / `:405`：`.editroom-reverse-<pid>-<counter>.bgra`、`.editroom-spill-probe-<pid>-<counter>`（target 目录）

评估结论：**不新增启动/下次导出清理逻辑**，维持文档化已知限制（path8 REPORT §5）。理由：

1. Owner 删除类规则要求确定、保守；输出目录是用户选择的普通目录，同目录可能有**另一个并发导出进程**的活临时文件（命名同样含 pid，而标准库没有跨平台的 pid 存活检查；只凭文件名无法安全判定陈旧）。
2. `.{stem}.*` 模式依赖用户输出文件名，可能与用户自己的隐藏文件同名，没有强标识可证明归属本工具。
3. 残留只是隐藏文件占用磁盘，不影响正确性/安全性；为「清理」引入误删风险不划算（误删另一导出正在写的临时文件会损坏其导出，误删用户文件不可逆）。
4. 可选的未来安全方案（未实现，交 Leader/Owner 决策）：只清 `*.editroom-*` 且带输出目录内 manifest 或 mtime 超过 N 天的文件，并在删除前做锁/命名空间校验。当前按保守分支记录现状。

## 5. 复用结论（写前检索）

- 内存/一致性测量复用 `crates/editroom-export/tests/streaming_audio_memory.rs::measure`/`write_tone_wav` 与 `gen_aac`（`streaming_audio_memory.rs:249`、`:296`），未新建测量框架；`overlapping_plan` 从首个测试的嵌套函数提到模块级供淘汰测量复用。
- 旧整段参考复用 `streaming_audio.rs` 的 `legacy_render_audio` 原样实现，移到 `tests/common/mod.rs:151` 供两个测试二进制共享（只此一份，未复制；`streaming_audio.rs` 改为 `common::legacy_render_audio`）。
- open-GOP 夹具与软件参考复用 `crates/editroom-media/tests/common/mod.rs:598::open_gop_hevc_clip()` 与 `decode.rs:288` 的测试结构；VideoToolbox 打开/回退逻辑复用现有 `VideoDecoder::open(hw.rs)`，未新增解码路径或夹具。
- 淘汰修复复用既有 `SequentialStream`/`ClipDecoders::evict` 结构与 `SEQUENTIAL_OVERLAP_FRAMES` 常量，未新增缓存层；`ClipDecoders::evict` 的 has-cache 判据改为 `cache frames > SEQUENTIAL_OVERLAP_FRAMES`（防止对只剩尾巴的流反复淘汰不前进）。
- WAV 回读辅助（`float_wav_data`/`read_wav_frames`/`wav_second_peak`/`assert_long_output`）只加在 `streaming_audio_memory.rs`，没有与其它测试的 WAV 写手重复（`common` 无 WAV 读手）。
- `docs/DUPLICATES.tsv` 未新增近似实现（`scripts/dup-ledger.py --check` 绿）。

## 6. 门禁

最终代码 HEAD `f0e0c3c`（干净树，`uncommitted files: 0`），
`CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/media-long10/gates scripts/gates.sh`（实际先写到外盘 target 再复制到 `gates/`），
10/10 全 0（日志在 `docs/evidence/p2/media-long10/gates/`，`summary.txt` + 各 `*.log`）：

```text
gates @ 2026-12-21 15:56:40 +0800 · HEAD f0e0c3c · uncommitted files: 0 · rustc 1.100.0 (0ef1bc386 2026-11-09) · cargo 1.100.0
CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/media-long10-6779e4db
build            exit=0    4s  cargo build --workspace -j 3
test             exit=0  107s  cargo test --workspace -j 3
clippy           exit=0    1s  cargo clippy --workspace --all-targets -j 3 -- -D warnings
fmt              exit=0    2s  cargo fmt --all -- --check
build-evidence   exit=0    4s  cargo build -p editroom-app --features evidence -j 3
clippy-evidence  exit=0    3s  cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings
api-snapshot     exit=0    0s  scripts/api-snapshot.sh --check
dup-ledger       exit=0    2s  python3 scripts/dup-ledger.py --check
dup-selftest     exit=0    0s  python3 scripts/dup-ledger.py --selftest
smoke            exit=0    9s  scripts/smoke.sh
summary: build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0
GATES GREEN
```

- 测试汇总（`gates/test.log` 的 `test result:` 行）：**1426 passed / 0 failed / 10 ignored**（较 Wave 9 main 的 1423/0/6 多 3 个新默认测试与 4 个新 `#[ignore]` 证据测试：`ten_minute…` 既有 + 30 min、1 h、一致性、淘汰测量）。
- 过程记录（诚实留痕）：第一次全量门禁（HEAD `11c7943`，冷 target，build 727 s / test 340 s）clippy 101——`legacy_render_audio` 在部分测试二进制 dead_code（修 `c61a3b5`）；第二次（HEAD `45c519c`）clippy 101——新测试里 `chunks_exact(4)` 与 needless range loop（修 `f0e0c3c`）；第三次即上表全绿。冷 build 727 s 主要是本 worktree 独立外盘 target 首次编译 GPUI 依赖，加上同机其它 cargo 负载。
- `scripts/smoke.sh` 使用临时 `.media` 符号链接指向主 worktree 的 `.media`（未入库），跑完已删除。
- 未改公共 API：`scripts/api-snapshot.sh --check` 绿（未重新生成快照）；`docs/DUPLICATES.tsv` 无需新登记。

## 7. 未验证 / 风险

- 1 h 只做了抽样一致性（前缀 0..120 s + 3480..3600 s slice）+ 30 min 全量逐位一致；1 h 整段 legacy 对比因约 7 GiB 未跑（口径见 §1）。1 h 输出中间段的「连续性」通过总帧数、WAV 数据长度、响度/true-peak、首/中/尾非静音窗口与流式路径常数分配间接覆盖，未做逐样本全量外部校验。
- 1 h 进程最大 RSS 比 10 min 高 18 MiB（73.1 vs 55.1 MiB），未细分分配器/测试框架的驻留成分；活字节峰值同值 36.3 MiB。
- 耗时测量在并发 cargo 构建下取得（load 2.5–9.7），只能说明量级，不是吞吐基准；若要干净数字请在空闲机器上重跑。
- VideoToolbox open-GOP 只在 Apple M4 + macOS 27.2.1 + ffmpeg 8.1 上验证；其它系统版本/Intel Mac 的 HEVC 硬件解码器行为未验证；非 HEVC 的 open-GOP 码流未验证。
- 顺序流真正的向后越窗（非 mixer 正常流）仍会从头重开（精确、慢；voice-isolation 重跑两趟分析）；未测这种防御路径的单点耗时，只测了 LRU 淘汰触发的 forward 重叠（已修复）。
- SIGKILL/断电残留临时文件维持已知限制，未做清理（§4）。
- app 导出测试仅 1 s 源（issue 41 原残余项）不在本轮范围，未改。
- 2 轨之外的多轨（>2）30 min/1 h 未单跑；既有默认测试覆盖 30/120 s 的 1/2 轨与 400 重叠片段。
