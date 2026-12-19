# Wave 4 X — 导出引擎与 MCP 导出工具：流式音频（issue 9）、HEVC、quality、音频后台作业、HDR 可行性

> 分支 `team/export-parity4`（基于 `main 6b4c2c2`）；提交：`306063c`（audio 流式件）→ `a87b0ea`（export 流式渲染）→ `da50c90`（HEVC/quality/音频后台作业）→ `7d1267b`（测试与冒烟）→ `509cc1e`（10 s 解码窗口 + 证据）。
> 独立评审 ACCEPT WITH CHANGES 后的修复：`7d87ba6`（合入 main，含路线 D）→ `1d8e354`（P1-1 源网格对齐、P1-2 旧实现参考、P2-1/P2-2/P2-6）→ `d5c0e55`（P1-3 range、P2-3/P2-4/P2-6）→ `9b319f9`（API 快照）→ `53b95f3`（benchmark 标题）→ 其后为证据重跑提交。
> 本目录的原始输出全部由脚本直接写出：
> `raw.log`（1 h 长工程，`scripts/mcp-long-export.py`）、`quality.log`（档位与 HEVC，`quality_evidence.py`）、
> `quality-calibration.log`（VideoToolbox `-q:v` 标定）、`quality-*.png`（各档位 320×180 抽样帧）、
> `streaming-memory.log`（计数分配器测试）、`mcp-smoke.log`（冒烟）、`flake-hunt.log`（7 个测试二进制各 100 轮）、
> `tests.log`（5 个 crate 的测试结果与退出码）。复现命令见各节（其后仅有 `docs/evidence` 的小提交）。

## 1. 机器与口径

- 机器：macOS 27.2.1 arm64（Apple Silicon），10 CPU，16 GB；
  FFmpeg 8.1（`hevc_videotoolbox`、`h264_videotoolbox` 可用；**没有** `libopenh264` —— 本机 H.264 走 VideoToolbox）。
- 负载：1 h 实测期间 `load_average` 见 `raw.log` 首尾（同机其它成员并行构建 / 基准；本轮为 28.93 → 5.88）。
  因此**耗时是并发负载下的墙钟数字**；RSS 不受 CPU 争用影响。
- 长工程工具：`scripts/mcp-long-export.py` 起真实 `editroom-mcp --http <room> --port 0`，走 MCP Streamable HTTP
  调 `export`（`wait: true`），每 20 ms `ps -o rss= -p <server pid>` 采样**服务进程** RSS 取峰值。
  口径：`delta_rss_mib = peak_rss_mib − baseline_rss_mib`（baseline = initialize 后、导出前）；MiB = KiB/1024；
  **不含** ffmpeg 子进程的 RSS。
- 音频片源：8 kHz 单声道 PCM16 音调 WAV（解码/重采样到 48 kHz 立体声 f32 后 0.366 MiB/s；1 h 的混音本身 = 1.290 GiB；
  1 h 素材 57.6 MB）。视频片源：solid 轨 64×36 @ **1 fps**（3600 帧；时间线 3600 s，帧数按 30→1 缩小 30×，
  验证的是「1 h 时长上内存不随时长增长」，不是 1080p30 的耗时基准）。多轨用例 A2 对 A1 设 `duckUnder`（−12 dB）。
- 构建：worktree 自己的 target（`debug`，workspace 的 `opt-level = 1`）；`-j 2`。

## 2. 交付摘要

1. **issue 9 流式/分块音频混音**（`306063c`、`a87b0ea`）
   - `editroom-audio`：`LoudnessMeter`（流式 EBU R128 测量）、`AlignedLimiter`（流式 true-peak limiter + 延迟对齐）、
     `normalize_plan_with`（对可重放的混音做两遍归一化规划）、`StreamMixer` + `ClipPcmSource` + `StreamTrack`/`StreamClip`
     （分块混音；ducking 用增量 `ActivityTracker`，带 0.4 s 合并间隙前视 `DUCK_LOOKAHEAD_FRAMES`）。
     另修两处 `EqualizerFilter` 与分块一致性有关的边界问题（见 §2.1）。
   - `editroom-export`：`render_audio_to`（分块核心）/`render_audio_wav`（直接流式写 WAV）/`WavFileWriter`/`AudioSink`/`render_frames`；
     `render_audio` 保留同签名，但它是**把新流式渲染收集进一个 `Vec`**（不是旧的整段实现）。PCM 源按 10 s 窗口（50 ms 前后保护，起点对齐到源采样网格）解码；
     压缩源（AAC/MP3/FLAC）与 voice-isolation 片段仍整段解码（限制，见 §7）；中间混音内存上限 32 MiB，超出落临时文件（drop 即删）。
   - 调用方：`editroom-export/src/run.rs`、`editroom-editor/src/composed.rs`（合成导出）、`editroom-mcp` 的 `format: audio`
     全部改走 `render_audio_wav`；`editroom-app` 自己的导出路径（路线 U 的文件）未改（§7）。
   - 等价性证明（评审修复后）：`crates/editroom-export/tests/streaming_audio.rs` 在测试里保留 **Wave 4 之前的整段实现**
     `legacy_render_audio`（取自 `6b4c2c2`：全量解码 + `mix` + `normalize_plan`/`apply_normalization` + `measure`），与新 `render_audio_to` 逐位比较样本与报告：
     >10 s 44.1 kHz 非对齐起点（跨多个 10 s 窗口）、8 kHz 非对齐起点、speed 16（单块读 >10 s 源）、AAC、voice-isolation、目标响度 + limiter 轮、
     不可测/静音/空工程，全部逐位一致。`render_audio`（收集进 Vec）与 `render_audio_wav` 的 WAV 字节/报告也一致（另有 5 个测试）。
     两处 `EqualizerFilter` 修复改变了**相对于 Wave 4 之前 audio crate** 的结果（见 §2.1），因此 EQ 片段单独测试：链接修复后的 filter 时 legacy 整段与流式仍逐位一致，
     且第一个 clip 的 EQ 收尾之后第二个 clip 不再被滤波（`eq_clips_match_the_legacy_whole_buffer_render_and_stop_after_their_tail`）。
   - 内存实测（计数分配器，`streaming-memory.log`）：30 s×2 轨 live 峰值 **32.9 MiB**、120 s×2 轨 **47.8 MiB**、120 s×1 轨 **43.5 MiB**（120 s 混音 44 MiB 已溢出到临时文件，峰值 = 32 MiB 中间混音上限 + 两个 10 s 窗口 + 块缓冲，不随混音变大）；
     Wave 3 旧整段实现（保留每条 clip PCM + 轨道缓冲 + 归一化副本）300 s×2 的 RSS **+666.2 MiB**（`docs/evidence/p2/wave3-mcp-export/`）。
     1 h 实测（RSS 口径）见 §3。
2. **HEVC 导出**（`da50c90`）：合成导出（`export_composed_with` + `RateControl`）与 planner（`plan_with`）支持
   `ExportCodec::Hevc` → `hevc_videotoolbox`（`-q:v`、`yuv420p`、mp4/mov `-tag:v hvc1`、`-g` = 2 s）；
   无 `hevc_videotoolbox` 的 ffmpeg 明确报 `HEVC export is not available: ... has no hevc_videotoolbox encoder
   (HEVC export uses Apple's VideoToolbox hardware encoder; the GPL libx265/x265 encoders are never linked or run)`；
   WebM 拒绝 HEVC；GPL x265 永不被选。MCP `export` 的 `codec: hevc` 不再被拒。证据：§4（ffprobe `hevc`/`hvc1` +
   与 H.264 的像素一致性 SSIM 0.9977 / PSNR 50.1 dB / 帧 MAE 0.16–0.17 灰阶；单元测试 `hevc_export_writes_an_hvc1_hevc_mp4_consistent_with_h264`）。
3. **`quality` 生效**（`da50c90`）：原版 `ExportSettings.videoBitrate`（High 0.2 bpp / Web 0.085，HEVC ×0.62，
   fps 上限 60，下限 200 kbit/s）映射到编码器：libopenh264 `-b:v`/`-maxrate`/`-bufsize`；VideoToolbox 恒质量
   `-q:v`（High 65；Web H.264 45 / HEVC 50，按 720p30 标定到原版 0.085/0.2 = 42.5% 的档位比，`quality-calibration.log`）；
   AAC 256k/160k；WebM VP9 CRF 32/40；`-g` = 2 s。MCP `export` 的 `settings.not_applied` 不再列 quality。
   证据：§4 表（各档位视频/音频码率、体积、SSIM/PSNR、抽样 PNG）。
4. **MCP `format:"audio"` 后台作业**（`da50c90`）：`Editor::start_wav_export` 走同一套 `ExportJob`
   （流式写 `.part.wav`、原子改名、取消、进度、失败清理；目标检查与合成导出共用 `check_export_target`）。
   MCP `export` 的 audio 分支支持 `wait:false`（立即 `started`，`export_status` 轮询）、`timeout_seconds`（超时取消）、
   `export_status` 报告 `strategy: audio_mix` 与音频事实；`job.cancel()` 可取消。`scripts/mcp-smoke.py` 新增独立
   `check_audio_export_job` 用例（见 §6）。
5. **HDR 工程输出可行性**：结论与最小可行路径见 §5（未实现）。

### 2.1 与分块一致性一起修掉的两处 `EqualizerFilter` 边界问题（`306063c`）

- **EQ 关掉后的 50 ms 收尾**：原实现按「整段子切片」扣减 `fading`，最后一片会被整片过滤（系数已近平坦但仍有 ~1e-7 的残差）；
  流式按块切分时扣减点不同 → 位差。改为逐帧计数、收尾走完立即 snap 到平坦并 `passes=true`（播放器的小块路径本来就是这种行为）。
- **span 结束边界**：`process_spans` 的 span 查找用 `now < end`（无 ε），而下一子切片边界用 `b > now + 1e-9`；
  当 clip 起点/时长落在整帧上（0.1 s + 1.3 s = 1.4 s = 第 67200 帧）时，结束边界被当成「太近」跳过 → EQ 一直开到轨道缓冲末尾
  （越长越明显，且会污染同轨后面的 clip）。改为两侧同一 ε（`now < end − 1e-9`），边界按绝对帧网格 `ceil((next − at)·rate − 1e-9·rate)` 计算。
  回归测试：`eq::tests::chunked_filtering_equals_one_whole_buffer_across_the_ring_out_tail`（1/100/2400/2401/7777 帧分块与整段逐位一致，
  收尾之后样本不再被改动），`mixer::tests::streaming_mix_*`（多轨含 EQ/duck/speed/fade/limiter 与整段 `mix_frames` 逐位一致）。
  **这两处修复改变了相对于 Wave 4 之前（`6b4c2c2`）的旧整段结果**：旧 filter 在收尾后仍把近平坦系数（残差 ~1e-7 相对）的滤波跑到轨道缓冲末尾，
  且结束边界落在整帧上（如 0.1 s + 1.3 s = 1.4 s）时被当成仍在 span 内、EQ 一路开到轨道末尾（会把同轨后一个 clip 也滤了）。
  修复后 `mix_frames`（整段）与 `StreamMixer`（流式）都一致地采用正确行为；见 `streaming_audio.rs` 的 `eq_clips_...` 测试。

## 3. 1 h 长工程实测（`raw.log`）

7 个用例全部完成（`raw.log`，退出码 0）。

| 用例 | 时间线 / 选项 | 轨 | 基线 RSS MiB | 峰值 RSS MiB | 增量 MiB | 耗时（wait） | 产物 | ffprobe / ebur128 |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| `video-1h-3tracks` | 3600 s，3 条 solid 视频轨，64×36@1 fps | 3 video | 10.3 | 11.5 | **1.2** | 5.202 s | 0.25 MiB video | 3600.0 s; video:h264:64 |
| `audio-60s-1track` | 60 s 音调 × 1 轨（Wave 3 对照） | 1 audio | 10.2 | 54.6 | **44.3** | 1.855 s | 21.97 MiB WAV | 60.0 s; audio:pcm_f32le:2; ebur128 -12.9 LUFS / -12.2 dBFS |
| `audio-300s-1track` | 300 s × 1 轨（Wave 3 对照） | 1 audio | 10.3 | 64.8 | **54.5** | 8.462 s | 109.86 MiB WAV | 300.0 s; audio:pcm_f32le:2; ebur128 -12.9 LUFS / -12.2 dBFS |
| `audio-300s-2tracks` | 300 s × 2 轨（Wave 3 对照） | 2 audio | 10.3 | 73.0 | **62.7** | 3.426 s | 109.86 MiB WAV | 300.0 s; audio:pcm_f32le:2; ebur128 -6.9 LUFS / -6.2 dBFS |
| `audio-1h-1track` | 3600 s × 1 轨，−14 LUFS | 1 audio | 10.3 | 65.3 | **55.0** | 32.844 s | 1318.36 MiB WAV | 3600.0 s; audio:pcm_f32le:2; ebur128 -14.0 LUFS / -13.3 dBFS; report -14.0 LUFS / -13.316 dBTP |
| `audio-1h-2tracks` | 3600 s × 2 轨，−14 LUFS | 2 audio | 10.3 | 73.0 | **62.7** | 36.572 s | 1318.36 MiB WAV | 3600.0 s; audio:pcm_f32le:2; ebur128 -14.0 LUFS / -13.3 dBFS; report -14.0 LUFS / -13.316 dBTP |
| `video-audio-1h-multitrack` | 3600 s，2 solid 视频轨 64×36@1 fps + 2 音频轨（A2 duck 在 A1 下，−12 dB），−14 LUFS | 2 video + 2 audio | 10.2 | 74.0 | **63.8** | 187.256 s | 86.14 MiB mp4 (h264 + aac) | 3600.0 s; video:h264:64, audio:aac:2; ebur128 -14.0 LUFS / -12.6 dBFS; report -14.0 LUFS / -13.316 dBTP |

读数：

- **1 h 音频导出内存受控**：1 h × 2 轨 `delta_rss_mib` = **62.7 MiB**（峰值 73.0 MiB）；
  同样 2 轨的 300 s 用例增量 62.7 MiB（Wave 3 整段实现同一计划是 **+666.2 MiB**，线性外推 1 h 双轨 ≈ 7.9 GiB）。
  1 h 与 300 s 之比 1.0（时长 12×，内存几乎不变：增量是 32 MiB 中间混音上限 + 两个 10 s 解码窗口 + 块缓冲）；
  1 h × 1 轨峰值 65.3 MiB（增量 55.0 MiB）。输出 `audio-1h-2t.wav` = 1318.36 MiB，ffprobe 时长 3600.0 s，
  ebur128 独立实测 -14.0 LUFS / 真峰值 -13.3 dBFS（目标 −14 LUFS）。
- **1 h 多轨（视频 + 音频）合成导出**：`video-audio-1h-multitrack`（2 solid 视频轨 64×36@1 fps 3600 帧 + 2 音频轨 A2 duck 在 A1 下）峰值 74.0 MiB
  （增量 63.8 MiB），耗时 187.256 s（导出调用 152.947 s；并发负载下，其中 ffmpeg 把 1 h 音频编成 AAC 与 3600 帧视频占大头），
  产物 86.14 MiB mp4，ffprobe 时长 3600.0 s、流 video:h264:64, audio:aac:2，
  ebur128 -14.0 LUFS / 真峰值 -12.6 dBFS。音频阶段（`render_audio_wav`）流式写 1.38 GB WAV，不随 1 h 增长内存；
  视频帧逐帧管道（Wave 3 已证 1 h×3 视频轨 +1.2 MiB，本用例视频帧数相同）。
- **Wave 3 对照**见 `docs/evidence/p2/wave3-mcp-export/raw.log`（同一机器的旧实现）：60 s×1 轨 +83.7 MiB、300 s×1 轨 +391.3 MiB、300 s×2 轨 +666.2 MiB。
  本路同一 300 s×1/×2 用例增量 54.5 / 62.7 MiB，与时长无关。
- **耗时口径**：`raw.log` 首尾 `load_average` 28.93 → 5.88（同机其它成员并行构建），所以耗时是并发负载下的墙钟数字；RSS 不受 CPU 争用影响。
  `elapsed_s` 含采样停机等待，`export_elapsed_s` 是 MCP 调用内部的导出耗时。
- **溢出文件**：中间混音超过 32 MiB 后写入输出目录下的 `.editroom-mix-<pid>-<n>.f32`（1 h 立体声 1.29 GiB，跑完即删）；
  1 h 多轨用例的 1.38 GiB 临时 WAV 与溢出文件都落在 `/Volumes/DataExt/tmp/wave4-export/long`（外盘）。
- 计数分配器测试（`streaming-memory.log`，与上表口径不同：进程内 live 分配峰值而非 RSS）见 §6 表。

## 4. HEVC 与 quality 档位证据（`quality.log`、`quality-calibration.log`）

通过真实 `editroom-mcp --http new --port 0` 导出 `.media/clip-a.mp4`（1280×720@30，H.264 + AAC，6 s，`height: 720`，
`include_audio: true`），四组 codec × quality，复现：`python3 docs/evidence/p2/wave4-export/quality_evidence.py --bin <editroom-mcp> --clip .media/clip-a.mp4 --work /Volumes/DataExt/tmp/wave4-export/quality --png-dir docs/evidence/p2/wave4-export --log docs/evidence/p2/wave4-export/quality.log`
（日志头：load_average 15.73/12.52/10.83，同机其它成员并行构建中，码率/体积不受影响）。

| 档位 | 编码器 | 编码器参数要点 | 视频码率 kbit/s | 音频码率 kbit/s | 文件大小 | SSIM vs 源 | PSNR vs 源 dB | 抽样帧 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| h264-high | h264 (avc1) | `h264_videotoolbox -q:v 65 -g 60`, aac 256k | 209 | 264 | 362356 B | 0.9722 | 19.94 | `quality-h264-high.png` |
| h264-web | h264 (avc1) | `h264_videotoolbox -q:v 45 -g 60`, aac 160k | 158 | 161 | 246067 B | 0.9692 | 19.93 | `quality-h264-web.png` |
| hevc-high | hevc (hvc1) | `hevc_videotoolbox -q:v 65 -tag:v hvc1 -g 60`, aac 256k | 161 | 264 | 326410 B | 0.9717 | 19.94 | `quality-hevc-high.png` |
| hevc-web | hevc (hvc1) | `hevc_videotoolbox -q:v 50 -tag:v hvc1 -g 60`, aac 160k | 140 | 161 | 232660 B | 0.9680 | 19.94 | `quality-hevc-web.png` |

| 对比 | SSIM | PSNR dB | 帧灰度 MAE（t = 0 / 2 / 4 s，0–255） |
| --- | ---: | ---: | --- |
| h264-high vs hevc-high | 0.9977 | 50.12 | 0.162 / 0.17 / 0.164 |
| h264-web vs hevc-web | 0.9924 | 44.19 | 0.782 / 0.701 / 0.679 |
| h264-high vs h264-web | 0.9951 | 45.04 | 0.695 / 0.605 / 0.581 |
| hevc-high vs hevc-web | 0.9945 | 47.00 | 0.305 / 0.315 / 0.309 |
| h264-high vs hevc-web | 0.9938 | 45.94 | 0.322 / 0.342 / 0.329 |

要点：

- **quality 档位确实改变了码控**：四组 `settings.quality` 回显 high/web、`not_applied: []`；视频 `-q:v` 65 → 45（H.264）/ 50（HEVC），
  音频 256k → 160k（实测音频码率 264 → 161 kbit/s）。输出码率/体积随档位下降（H.264 视频 209 → 158 kbit/s、文件 362 → 246 KB；
  HEVC 161 → 140 kbit/s、326 → 233 KB）。这是合成测试片（testsrc 图案很好压），VideoToolbox 恒质量的码率随内容变化，
  所以 high 的绝对码率远低于原版 0.2 bpp 预算；档位比按 testsrc2 标定（`quality-calibration.log`：H.264 q65 4150 → q45 1760 kbit/s = 42.4%，
  HEVC q65 4157 → q50 1691 kbit/s = 40.7%，对应原版 0.085/0.2 = 42.5%）。
- **HEVC 输出**：`codec: hevc` 经 `hevc_videotoolbox`，ffprobe 读回 `codec=hevc`、`sample_entry=hvc1`、`pix_fmt=yuv420p`，1920×1080 以外尺寸正常。
- **HEVC 与 H.264 像素一致性**：同档位两两对比 SSIM 0.9977（high）/ 0.9924（web）、PSNR 50.1 / 44.2 dB、解码帧灰度平均绝对差 0.16–0.78（满量程 255）；
  跨档位对比均 ≥ 0.9938。单元测试 `export::tests::hevc_export_writes_an_hvc1_hevc_mp4_consistent_with_h264` 另外用
  `compare_exported_frame` 对直接合成帧断言（H.264 与 HEVC 各自的平均绝对差 < 12/255 且彼此相差 < 6）。
- 「vs 源」的 SSIM/PSNR（~0.97 / ~19.9 dB）主要反映合成导出的帧时间对齐（+0.1 ms nudge）与重采样，不是编码档位差异；档位间比较才衡量编码质量。
- 抽样帧：`quality-h264-high.png`、`quality-h264-web.png`、`quality-hevc-high.png`、`quality-hevc-web.png`（各 320×180，t = 2 s）。
- 单元测试 `export::tests::quality_tier_maps_to_each_encoders_rate_control` 核对 libopenh264 的码率预算（1280×720@30：high 5529k / web 2350k，
  `-maxrate` 同值、`-bufsize` 2×，tiny 输出 200k 下限，fps>60 封顶 60）、`-g`（2 s）、HEVC 的 `hvc1` 仅 mp4/mov、AAC 256k/160k。
  `crates/editroom-export/tests/codec_quality.rs` 走 `plan_with` 核对同一套映射并做一次完整 HEVC planner 导出（ffprobe hevc + aac），
  以及无 `hevc_videotoolbox` 时 planner 的报错文本与 HEVC+WebM 拒绝。

## 5. HDR 工程输出可行性（结论 + 最小可行路径，未实现）

**结论：当前不可行（`project.hdr == Some(true)` 在 `plan_with` 与合成导出都被拒绝："the composed export writes SDR Rec.709 only"），
而且不是一个"加个编码器选项"的小修——主体在合成器的位深与色彩空间。** 只把 8-bit SDR 合成结果套上 HLG 标签是假 HDR，应当继续拒绝。

阻碍与最小可行路径：

1. **位深与管线**：合成器全程 8-bit BGRA（`Frame` = `Vec<u8>`；混合/调色/特效/文字/字幕都在 8-bit sRGB/Rec.709 码值上做）。
   HEVC Main10 才能承载 HDR（原版：`AVVideoCodecType.hevc` + `kVTProfileLevel_HEVC_Main10_AutoLevel` + `420YpCbCr10BiPlanarVideoRange`，
   Rec.2020 primaries + HLG transfer）。最小路径：把内部帧提到 16-bit/float（或加一条 HDR 帧路径）→ 在场景线性光 + Rec.2020 基色上做
   混合与调色 → 经 HLG OETF（或 PQ 的 EOTF 逆）量化到 10-bit → 以 `p010le` 原始帧管道送 ffmpeg（`-f rawvideo -pix_fmt p010le`）。
   影响面：`editroom-render` 的 `frame.rs`、`blend.rs`、`compositor.rs`、`color.rs`、`effects.rs`、`captions.rs`/`text.rs`（8-bit 覆盖率要提升）、
   `export.rs`，以及源解码（10-bit 源）；`editroom-audio` 与导出调度不受影响。
2. **编码器与色彩标签**：本机实测（`/Volumes/DataExt/tmp/wave4-export/hdr/`）`hevc_videotoolbox -profile:v main10 -pix_fmt p010le`
   可编（ffprobe：`codec_name=hevc`、`profile=Main 10`、`pix_fmt=yuv420p10le`、`codec_tag_string=hvc1`）；
   `h264_videotoolbox` 没有 `high10` profile（实测报 `Unable to parse "profile" option value "high10"`），所以 HDR 输出只能是 mp4/mov + HEVC Main10。
   **注意 ffmpeg 8.1 下色彩标签不会随 `-color_primaries bt2020 -color_trc arib-std-b67` 写入**（ffprobe 读回 `color_transfer=unknown`、
   `color_primaries=unknown`，只有 `color_space=bt2020nc`；libx265 也只有经 `x265-params colorprim/transfer/colormatrix` 才带上）。
   实测 `-bsf:v hevc_metadata=colour_primaries=9:transfer_characteristics=18:matrix_coefficients=9` 能把 Rec.2020/HLG 写进码流并让 ffprobe 正确读出
   （`bt2020 / arib-std-b67 / bt2020nc`）——这是 VideoToolbox HEVC 做 HDR 标签的最小手段（PQ 用 `transfer_characteristics=16`）。
3. **源色彩与调色**：`editroom-render/src/source_color.rs` 现在把 HLG/PQ/Log 源 tone-map 到 SDR Rec.709（`probe_source_colors`）。
   HDR 输出路径必须保留源动态范围（10-bit 解码 → 线性 Rec.2020，不再 tone-map），调色（曝光/对比/饱和/LUT）在线性 HDR 上工作，
   或明确限制为「无调色/仅线性增益」的直通 MVP。
4. **验证**：ffprobe 核对 `pix_fmt=yuv420p10le`、`profile=Main 10`、`color_primaries=bt2020`、`color_transfer=arib-std-b67`（或 `smpte2084`）、
   `color_space=bt2020nc`、`codec_tag_string=hvc1`；用 ffmpeg 生成的已知 HLG 码值图抽样 10-bit Y 值；另需支持 HDR 的显示设备/播放器做目视确认（本机未验证）。

**建议的最小可行路径**（若立项）：「HDR 直通导出」——只支持 HLG 源、无创意调色（或仅线性增益）的时间线：10-bit 源解码 → 线性 Rec.2020 合成 →
HLG OETF → `p010le` 管道 → `hevc_videotoolbox -profile:v main10` + `hevc_metadata` bsf + `hvc1`，仅 mp4/mov，无 `hevc_videotoolbox` 的平台报不可用。
主体工作量在 `editroom-render` 的帧表示与混合/调色模块，跨 `render.cc` 多个文件（不在本路范围内，未做）。

## 6. 测试、门禁与证据

命令（均在 worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/export4`，cargo 一律 `-j 2`，worktree 自己的 target）：

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| 格式 | `cargo fmt --all -- --check` | exit 0（`fmt.log`） |
| clippy（改动的 5 个 crate） | `cargo clippy -p <audio\|export\|render\|editor\|mcp> --all-targets -j 2 -- -D warnings` | 5 个 crate 全部 exit 0，无警告（`clippy.log`） |
| 单元/集成测试 | `cargo test -p editroom-audio -j 2`；`-p editroom-export`；`-p editroom-render`；`-p editroom-editor`；`-p editroom-mcp` | 全部 exit 0（`tests.log`）：audio 61；export 20+9+2+7+27+8+1+1（lib / audio_export / codec_quality / export_run / plan / streaming_audio / streaming_audio_memory / doctest）；render 159+2+1；editor 34+17+5+1+10+37+1+8+19+1+9+1；mcp 70+1+9+4（lib / flow / http / stdio） |
| 冒烟 | `scripts/mcp-smoke.sh`（`mcp-smoke.log`） | **345 checks PASS**（合并 main 后基线 341 + 本路净增 4：audio 后台作业 / HEVC / quality） |
| 公开 API 快照 | `scripts/api-snapshot.sh`（已随本路再生成）→ `scripts/api-snapshot.sh --check` | 通过（新增流式 API、`RateControl`/`export_composed_with`、`select_encoder_for`/`select_audio_encoder` 新签名、`ExportOptions` 新字段；删去 `select_encoder`） |
| 重复台账 | `python3 scripts/dup-ledger.py --check` | `no unlisted duplicates, 1 ledger row(s) valid (1 pair(s) above 0.8)` |
| 流式内存测试 | `cargo test -p editroom-export --test streaming_audio_memory -- --nocapture` | `streaming-memory.log`：30 s×2 轨 live 峰值 32.9 MiB、120 s×2 轨 47.8 MiB、120 s×1 轨 43.5 MiB（增长 15.0 MiB = 中间混音涨到 32 MiB 上限；断言 < 128 MiB 与 < 64 MiB），1 passed |
| 流式等价 | `cargo test -p editroom-export --test streaming_audio` | 8 passed（含 `legacy_render_audio` 旧整段实现逐位对比、>10 s 44.1 kHz 非对齐起点、speed 16、AAC、voice-isolation、EQ） |
| flake 猎杀（改动过的测试二进制，≥100 轮） | `scripts/test-flake-hunt.sh --runs 100 --exe <bin>` | 全部 **100 轮 0 失败（verdict: stable，exit 0）**，`flake-hunt.log`（评审修复后重跑，00:38–00:49）：editor lib（34 tests）、audio lib（61）、export codec_quality（2）、export streaming_audio（8）、export streaming_audio_memory（1）、render lib（159）、mcp lib（70）；期间机器负载 7–31（同机其它成员构建），每轮耗时被抬高 |
| 1 h 实测 | `python3 scripts/mcp-long-export.py --bin <debug/editroom-mcp> --work /Volumes/DataExt/tmp/wave4-export/long --log docs/evidence/p2/wave4-export/raw.log --keep` | 7/7 用例完成，见 §3 / `raw.log` |
| 档位/HEVC 证据 | `python3 docs/evidence/p2/wave4-export/quality_evidence.py ...` | 4 组导出 + 5 组两两对比，见 §4 / `quality.log` |

写前检索（复用结论）：

- 码率预算：复用 `editroom_project::ExportSettings::video_bitrate`（`crates/editroom-project/src/export.rs:143`），未另写公式；
  `editroom-export/src/plan.rs` 的 planner 与 `editroom-render/src/export.rs` 都调它。
- 混音/响度/限幅：复用 `editroom-audio` 既有 `mixer`/`loudness`/`limiter` 的逐样本算术，抽出共享实现（`render_clip_range`、
  `LoudnessMeter`、`AlignedLimiter`、`normalize_plan_with`），没有写第二套 DSP；`mix_frames`/`measure`/`limit_aligned`/`normalize_plan`
  改为调用共享实现或保留为整段包装（重复台账 1 行未变）。
- WAV 头：`write_wav_f32` 与流式 `WavFileWriter` 共用 `write_wav_header`/`wav_data_bytes`（字节一致由测试断言）。
- 目标检查：合成导出与 WAV 导出共用 `Editor::check_export_target` / `reserve_export_slot`（`composed.rs`），没有复制第二份守卫。
- 解码：复用 `editroom_media::decode_audio_stereo`（窗口解码）与 `editroom_media::probe`（判断 PCM 源），未在 export crate 里重新接 FFmpeg。
- 编码器选择：`editroom-render/src/export.rs` 的 `allowed_encoders`/`video_encoder_args` 为唯一一份；planner（`editroom-export/src/plan.rs`）
  的参数表与之对齐（同一 bpp/`-q:v`/`-g`/AAC 档位常量），因为 planner 走 ffmpeg filter-graph 命令，无法调用 render 的私有函数——这是已知的近似实现，
  已登记重复台账不需要（Jaccard < 0.80），分工：render 管合成导出（管道帧），export 管 planner（filter graph 命令）。

## 7. 未验证 / 限制

- **压缩源与 voice-isolation 片段仍整段解码**：AAC/MP3/FLAC 的中段 seek 不是采样精确（AAC/MP3 在 seek 后重叠相加/对齐不同），
  voice-isolation 的 STFT 是整段过程。因此 `ClipSource` 对它们走 `DecodeKind::Whole`（与旧行为相同，内存随这些片段时长增长）。
  要彻底消除需 `editroom-media` 公开流式读取器（`AudioStream`/`ClipAudioReader` 现为 `pub(crate)`；本路不改 `editroom-media`）。
- **PCM 窗口解码的源网格对齐（评审 P1-1 修复）**：未压缩 PCM 源按 10 s 窗口解码；窗口起点 `w_from − pre` 对齐到
  `48000 / gcd(48000, R_src)` 帧的倍数（44.1 kHz → 160 帧，32 kHz → 3，22.05 kHz → 320，88.2 kHz → 80；48/96/8/16/24 kHz 的步长 ≤ 6 或天然对齐），
  前导因此比 50 ms 最多多 `step − 1` 帧（44.1 kHz 最多 159 帧 ≈ 3.3 ms）。对齐后 48k/44.1k/8k 的 >10 s 非对齐起点 clip 与整段解码逐位一致
  （`streaming_audio.rs` 的 legacy 对比测试）。不对齐（Wave 4 初版）时 44.1 kHz 源在窗口边界有亚采样相位跳变（每 10 s 一次台阶）。
- **音频导出的 range 规则（评审 P1-3 修复）**：`format: audio` 不带 `range_only` 时导出整条时间线（忽略工程 in/out，与视频导出和旧 MCP 行为一致）；
  带 `range_only: true` 时才导出 in/out 区间。由 `composed.rs` 与 `editroom-mcp` 的回归测试钉住。
- **app 的导出路径**（`crates/editroom-app/src/backend/export_composed.rs`，路线 U 的文件）未改：仍调用 `render_audio` + `write_wav_f32`，
  且固定 H.264/High；改成 `render_audio_wav` / `export_composed_with` + `RateControl` 是一处小改动（留在报告供 Leader/路线 U 决定）。
  注意 `render_audio` 现在是「流式渲染收集进 Vec」：会额外持有整份成品（1 h 立体声 1.29 GiB），且其溢出临时文件落在系统 temp 目录
  （本机是内盘 `/var/folders`）；导出文件的应用应改用 `render_audio_wav(..., Some(输出目录), ...)`。
- **溢出临时文件**：`MixStore` 的溢出文件写在 `scratch_dir`（MCP/合成导出/planner 都传输出目录）；`SpillFile` 先关文件再删（Windows 可删），
  进程被 SIGKILL/断电时会留下 `.editroom-mix-*.f32`（无启动清理，已知限制）。
- HEVC 只支持 `hevc_videotoolbox`（macOS/VideoToolbox）；Linux/无硬件编码器时明确报不可用（不链接 GPL x265）；HEVC + WebM 与
  「显式 encoder 与 codec 不一致」由 `select_encoder_for` 拒绝（评审 P2-3）。alpha 保留（`hevc_videotoolbox -pix_fmt ayuv`）在 Wave 3 B 已证明可行，
  但导出模型没有 alpha 选项（原版 `ExportSettings` 也没有），本路未加导出 alpha 开关。
- quality 的 VideoToolbox 档位用恒质量 `-q:v`：输出码率随内容变化（合成测试片 720p30 上 H.264 high/web 209/158 kbit/s、
  HEVC 161/140 kbit/s；`-q:v` 65→45/50 按 testsrc2 标定到原版 42.5% 档位比）；libopenh264 的码率预算（0.2/0.085 bpp）只在单元测试里核对参数，
  本机 ffmpeg 无 libopenh264 未见实际编码输出。档位映射（q:v、AAC 256k/160k、2 s 关键帧、VP9 crf 32/40、hvc1 仅 mp4/mov）现在是
  `editroom-export` 里的一份（planner 与合成导出共用，评审 P2-4）。
- 1 h 实测在并发负载（load 28.93 → 5.88）下测得，耗时只作参考；RSS 不受 CPU 争用影响。ffmpeg 子进程 RSS 未计入。
- 1 h 多轨视频用例是 64×36@1fps（3600 帧）+ 1 h AAC；不代表 1080p30 的编码耗时。
- HDR 工程输出未实现（§5）。
- MCP `export` 的 `timeout_seconds` 默认 240 s（视频与音频统一）：1 h 音频在 debug（opt-level 1）构建下导出耗时 36.572 s（`raw.log`），
  在 240 s 内；更长的工程或慢机器应显式给更大的 `timeout_seconds`（上限 600），否则会按设计超时取消且不留残余文件。
- 1 h 实测的 8 kHz 源是 48000 的整除率；44.1 kHz 的窗口边界由单元测试逐位验证（>10 s 非对齐起点），未单独重跑 1 h 的 44.1 kHz 实测。

## 8. 给 Leader 的回填建议

见 `FULL-PARITY-NOTES.md`（issue 9 状态、`docs/FULL-PARITY.md` §10 两行、HDR 行、app 路径与 `editroom-media` 流式读取器两个后续项）。
