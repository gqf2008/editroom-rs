# Issue 17 + Issue 21 — open-GOP HEVC seek and the streaming audio export path

分支 `team/media-export-path8`（基点 `main` `677bfb9`）。改动：

- issue 17：`editroom-media` 的 `VideoDecoder::seek`/`frame_at` 对 open-GOP HEVC 在 CRA 前目标返回 CRA（目标之后的帧）。
- issue 21：app 合成导出改走 `render_audio_wav` + 输出目录 scratch；`editroom-media` 公开流式 `AudioStream`/`ClipAudioReader`；`editroom-export` 对压缩源与 voice-isolation 片段按窗口流式解码/处理。

## 1. Issue 17 — open-GOP HEVC seek

### 根因

FFmpeg 的 backward seek 按 **dts** 找关键帧。open-GOP HEVC 的 CRA 在播放顺序里位于其 leading（RASL）图片之后，
但解码顺序里在它们之前：CRA 的 dts 可以 ≤ 目标而 pts > 目标（夹具里 CRA pts=2.0 s、dts=1.8 s，leading 图片
pts=1.866–1.967 s）。随机访问后 leading 图片不可解码，于是落到 CRA 的 seek 第一个输出帧就是 pts=2.0 的 CRA 本身：
`frame_at(1.95 s)` 返回 `2s`，而不是覆盖 1.95 s 的 `1.933333 s` 帧。

### 修复（`crates/editroom-media/src/video.rs`）

- `seek` → `position_for_target`：demuxer seek 后先探测首个解码帧（放进 `ready` 队列不再丢）；若它的 pts 在目标之后，
  用该关键帧包的 dts（`first_packet_dts`，`receive_next` 记录）回退到 `dts − 1 tick`（按 dts 就是前一个关键帧），
  重新定位后继续解码。最多回退 4 个 GOP。
- 回退后的首帧 pts ≤ 目标即接受；若没有更早的关键帧（回退后首帧不提前）、没有包时间戳、或 demuxer 拒绝 seek：
  保留已解出的最早可解帧 —— 文档化的回退行为（写进 `VideoDecoder::seek` 的 doc）。
- `frame_at` 在 seek 后从更早的关键帧顺序解码到目标，返回覆盖目标的帧（与顺序解码像素逐位一致）。

### 夹具与红→绿

`crates/editroom-media/tests/common/mod.rs` 新增 `open_gop_hevc_clip()`：ffmpeg CLI 的 `libx265`（**只生成测试数据**，
产品链接不含 x265）以 `open-gop=1:keyint=60:min-keyint=60:scenecut=0:bframes=4` 生成 4 s 160×120 30 fps 的 mp4；
生成后用 ffprobe 包时间戳校验它**确实**是 open-GOP（某个关键帧之后解码顺序里有更早 pts 的 leading 图片），
否则打印原因并跳过（不依赖某版 ffmpeg/x265 的默认 GOP 行为）。

测试 `crates/editroom-media/tests/decode.rs::open_gop_hevc_seek_before_a_cra_returns_the_covering_frame`：
对 0.5 s / 1.0 s / CRA−0.15 s / CRA−0.05 s（1.95 s，落在 dts 与 pts 之间）四个目标断言
`frame_at` 的 pts 与像素哈希等于顺序解码中覆盖目标的帧、`seek` 从上一个关键帧恢复并顺序解到该帧。

修复前（`git stash` 只回退 `video.rs`）的失败输出：

```text
thread 'open_gop_hevc_seek_before_a_cra_returns_the_covering_frame' panicked at crates/editroom-media/tests/decode.rs:
assertion `left == right` failed: frame_at(1.95s) returned pts 2s, expected 1.933333333s (CRA is 2s)
  left: 2s
 right: 1.933333333s
test result: FAILED. 0 passed; 1 failed
```

修复后：`test open_gop_hevc_seek_before_a_cra_returns_the_covering_frame ... ok`，
`cargo test -p editroom-media --test decode -j 3` 11 passed（含原有 H.264/HEVC/VideoToolbox/旋转/10-bit 测试）。

## 2. Issue 21 — streaming audio export

### 改动

- **app 合成导出**（`crates/editroom-app/src/backend/export_composed.rs`）：`render_audio` + `write_wav_f32`
  → `render_audio_wav(&plan, cancel, &temp_audio, output.parent(), …)`：直接流式写临时 float WAV，
  中间混音（`MixStore`）超过 32 MiB 时的 scratch 落**输出目录**（`scratch_dir = output.parent()`），
  临时 WAV 由 `TempFiles` 在成功/失败/取消时删除；取消并入原有进度。
- **`editroom-media` 公开流式 API**（`crates/editroom-media/src/audio.rs`）：
  - `pub struct AudioStream`（`open`/`seek`/`next_chunk`/`channels`/`source_rate`）与 `pub struct AudioChunk`；
  - `pub struct ClipAudioReader`（`open(path, source_start, source_span, sample_rate)`、`frames()`、`next_chunk(max_frames)`、
    `is_finished()`）：从片段起点顺序解码，按片段的起始对齐/补齐到恰好 `frames()` 帧的 48 kHz 立体声，结果与原
    `decode_audio_stereo` + 对齐/裁剪逐位一致；内存是一块解码块 + 未取走的样本，与片段长度无关。
  - 原有的窗口读取器（播放引擎用）改名 `WindowAudioReader`（仍 `pub(crate)`）。
- **`editroom-export`**（`src/audio.rs`）：`DecodeKind::Whole` 删除；无 voice-isolation 的 PCM 源仍按 10 s 窗口
  seek 解码（不变）；**压缩源**（AAC/MP3/FLAC/探测失败）与 **voice-isolation 片段**改走 `SequentialStream`
  （`Producer::Compressed` 用 `ClipAudioReader`，`Producer::Isolated` 跑三趟流式语音隔离）；缓存窗口最多一个
  10 s 窗口跟随请求前进；向后越窗的请求防御性重开（mixer 正常只单调前进、重叠 ≤2 帧）。
- **`editroom-audio`**（`src/enhance.rs`）：新增可重读源的流式 voice isolation：
  `NoiseProfiler → NoiseProfile`（第一趟：最安静 32 帧的 STFT 噪声画像）、`VoiceLevelAnalyzer → VoiceLevel`
  （第二趟：噪声掩码后的 STFT 人声 + polish EQ 链，累计电平与“全静音/非有限”判定）、
  `VoiceIsolationMixer`（第三趟：人声 → EQ → 动态 + −1 dBTP limiter → `voice*0 + polished + (original−voice)*bg` 混音）。
  每趟处理同样的数值与顺序，结果与整段 `mix_voice_isolation` **逐位一致**；内部缓冲是滚动 STFT 窗（~N 样本）、
  limiter 延迟（248 帧）与一小段 pending，与片段长度无关。
- SIGKILL 残留仍是已知限制（issue 原文）；正常/错误/取消路径：临时 WAV（`TempFiles`）与混音 spill（`SpillFile::drop`）
  都被删除，新增 `mix_store_spills_to_the_given_scratch_dir_and_removes_the_file` 断言 spill 落在给定目录且 drop 后消失。

### 一致性与回归测试

- `crates/editroom-audio/src/enhance.rs::tests::streaming_voice_isolation_matches_the_whole_clip_mix`：2 s 噪声+语音、
  12.5 s 长片段、响度突变的 5 s 片段（动态/扩展分支）、静音；分块 1 / 4096 / 65536 / 整段，amount 0/60/70/80/100，
  与 `mix_voice_isolation` 逐位比较。
- `crates/editroom-media/src/audio.rs::stream_reader_tests::clip_audio_reader_matches_the_whole_clip_decode_for_pcm_and_compressed`：
  PCM 44.1 kHz / 48 kHz / 8 kHz 与 AAC / MP3 / FLAC（44.1 kHz 与 48 kHz），5 组 (start, span)（含越界尾部）、
  分块 1 / 4096 / 7777 / 10^6，与整段 `decode_audio_stereo`+对齐逐位一致。
- `crates/editroom-media/tests/audio.rs::public_streaming_audio_api_reads_a_clip_in_order`：公开 API 集成测试。
- `crates/editroom-export/tests/streaming_audio.rs`：
  - 既有 8 个测试全绿（44.1 kHz 非对齐、8 kHz、speed 16、AAC、voice-isolation、响度+limiter 轮、EQ、取消/scratch）；
  - 新增 `streaming_render_matches_the_legacy_render_for_long_compressed_and_voice_clips`：
    12 s+ 的 AAC / MP3 / FLAC（44.1 kHz，离网格起点 0.3 s，gain/fade）与 12.2 s voice-isolation 片段（+ 短尾段），
    与测试里的旧整段实现 `legacy_render_audio` 逐位一致（样本、报告）。
- `crates/editroom-app/src/backend/export_composed.rs::tests::composed_export_streams_the_audio_mix_beside_the_output_and_cleans_up`：
  真 ffmpeg 生成 1 s 320×240 + AAC 源，走 `start()` 合成导出 mp4（loudness −14），断言 `summary.audio`、输出存在、
  输出目录无临时/scratch 残留（无 ffmpeg 时打印原因跳过）。

### 内存证据

`crates/editroom-export/tests/streaming_audio_memory.rs`（计数全局分配器的活字节峰值；`/usr/bin/time -l` 直接跑测试
二进制得到进程最大 RSS）：

| 用例 | 活字节峰值 | 说明 |
| --- | --- | --- |
| 120 s 8 kHz PCM × 2 轨（既有） | 46.8 MiB | 10 s 窗口，32 MiB store 溢出 |
| 120 s AAC 44.1 kHz × 2 轨（新） | 36.3 MiB | 压缩源流式读取器，不再整段解码 |
| 60 s voice-isolation × 1 轨（新） | 30.7 MiB | 三趟流式处理，片段不进内存 |
| 600 s (10 min) AAC 44.1 kHz × 2 轨（`--ignored` 证据测试） | 36.3 MiB 活字节；进程最大 RSS **55,901,056 B ≈ 55.2 MiB** | 输出 WAV 219.73 MiB，28.8M 帧，−14.0 LUFS 归一 |

原始输出（`memory.log`，直接运行测试二进制 + `/usr/bin/time -l`）：

```text
MEM_JSON {"case":"audio-120s-aac-2tracks","seconds":120,"tracks":2,"peak_mib":36.3,"millis":2487,"allocs":137007,"output_mib":43.95,"frames":5760000,"normalized":true,"after_lufs":Some(-14.0),"peak_dbtp":Some(-6.82)}
MEM_JSON {"case":"audio-60s-voice-1track","seconds":60,"tracks":1,"peak_mib":30.7,"millis":3102,"allocs":175422,"output_mib":21.97,"frames":2880000,"normalized":true,"after_lufs":Some(-14.0),"peak_dbtp":Some(-6.89)}
MEM_JSON {"case":"audio-600s-aac-2tracks","seconds":600,"tracks":2,"peak_mib":36.3,"millis":14857,"allocs":684898,"output_mib":219.73,"frames":28800000,"normalized":true,"after_lufs":Some(-14.0),"peak_dbtp":Some(-6.51)}
       38.73 real        27.13 user         1.95 sys
            57901056  maximum resident set size
```

（与 Wave 4 X 的 1 h PCM 数据一致：`docs/evidence/p2/wave4-export/REPORT.md` §3 的 300 s×2 轨增量 62.7 MiB /
10 s 窗口；本表的压缩源与 voice-isolation 也保持常数级。）

## 3. 复用结论（写前检索）

- 压缩源/voice-isolation 不再整段解码：复用了既有 `editroom-media::AudioStream`（原 `pub(crate)`）的解码/重采样与
  `keep_within`/`convert_channels` 逻辑（`crates/editroom-media/src/audio.rs:326`、`:139`），没有另写一套解码器；
  `ClipAudioReader` 是它的顺序对齐包装。播放引擎的窗口读取器保留为 `WindowAudioReader`。
- voice isolation 复用 `crates/editroom-audio/src/enhance.rs` 的常量与算法（STFT/N/HOP、`noise_profile` 的 reservoir、
  `isolate_voice` 的掩码平滑、`polish` 的 EQ 链/动态、`AlignedLimiter`——后者本来就是 `limit_aligned` 的逐位流式形式，
  `crates/editroom-audio/src/limiter.rs:279`），只是按趟拆成流式状态机；没有新建 DSP 模块或重复实现。
- 混音与归一化复用 `editroom_audio::StreamMixer`/`LoudnessMeter`/`normalize_plan_with`（未改）。
- 导出仍用 `render_audio_wav` / `render_audio_wav_pcm24`（`crates/editroom-export/src/audio.rs:1641`）：
  app 的 video 路径从 `render_audio`+`write_wav_f32` 换成 `render_audio_wav`，WAV 路径原本就传 `output.parent()`。
- 视频 seek 修复没有新增解码路径：仍用 `receive_next`/`seek_micros`（即原 `Input::seek`），只多了首帧探测与一次
  早一个 GOP 的 seek；原版 `PlaybackEngine.swift` 用 AVPlayer 的 exact seek（`toleranceBefore/After: .zero`），
  FFmpeg 侧没有对应开关，所以用上述探测 + 回退实现。

## 4. 门禁与命令（worktree 根目录）

`CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/media-export-path8/gates scripts/gates.sh`（干净树 HEAD `338ff54`，
10 条门禁全 0）：

```text
gates @ 2026-12-21 12:20:57 +0800 · HEAD 338ff54 · uncommitted files: 0 · rustc 1.100.0 (0ef1bc386 2026-11-09) · cargo 1.100.0
build            exit=0    0s  cargo build --workspace -j 3
test             exit=0  128s  cargo test --workspace -j 3
clippy           exit=0    9s  cargo clippy --workspace --all-targets -j 3 -- -D warnings
fmt              exit=0    1s  cargo fmt --all -- --check
build-evidence   exit=0    0s  cargo build -p editroom-app --features evidence -j 3
clippy-evidence  exit=0    1s  cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings
api-snapshot     exit=0    0s  scripts/api-snapshot.sh --check
dup-ledger       exit=0    1s  python3 scripts/dup-ledger.py --check
dup-selftest     exit=0    0s  python3 scripts/dup-ledger.py --selftest
smoke            exit=0    8s  scripts/smoke.sh
summary: build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0
GATES GREEN
```

完整输出见 `gates/`（`summary.txt` + 各 `*.log`；`test.log` 118 KiB）。其中相关结果：
`streaming_audio.rs` 9 passed；`streaming_audio_memory.rs` 1 passed（`--ignored` 的 10 min 证据测试不在默认套件）；
`streaming_reader.rs` 1 passed；`editroom-media` lib 40 passed、`decode.rs` 11 passed（含 open-GOP 新测试）、
`audio.rs` 15 passed、`player.rs` 7 passed；`editroom-audio` lib 含 `streaming_voice_isolation_matches_the_whole_clip_mix`；
`editroom-app` 含 `composed_export_streams_the_audio_mix_beside_the_output_and_cleans_up` 与
`wav_export_writes_48k_24bit_stereo_pcm_for_the_range`。

过程记录（第一次门禁运行 `test` 失败）：新加的 `editroom-media` 单元测试把整段参考缓冲（>1 MiB）带进了与
`pool::tests` 相同的 lib 测试二进制，触发 `steady_playback_allocates_no_frame_buffers` 的全局 ≥1 MiB 分配计数
（6 次）——已把该测试移到独立集成测试二进制 `crates/editroom-media/tests/streaming_reader.rs`（提交 `d7d1007`），
第二次运行的 `clippy` 因 doc 注释以 `+` 开头被判 markdown 列表（提交 `338ff54`）后修正，第三次 `GATES GREEN`。

## 5. 未验证 / 风险

- SIGKILL（或断电）仍可能留下输出目录的 `.editroom-mix-*.f32` / `.editroom-audio.wav` 临时文件（issue 已有的已知项；
  没有启动时清旧 scratch 的开关）。
- 10 min 压缩源多轨只测了 2 轨 AAC 44.1 kHz（进程 RSS 55.2 MiB）；30 min / 1 h 压缩源未单独跑（PCM 1 h 既有数据在
  `docs/evidence/p2/wave4-export/`）。
- open-GOP 夹具测试用 `VideoBackend::Software`；VideoToolbox 硬件路径共用同一 `seek` 探测逻辑，但未专门在 open-GOP
  HEVC 上实测硬件解码（VideoToolbox 对 open-GOP 的帧输出行为依赖系统版本）。
- 压缩源流式读取器对向后越窗的请求会重开并从头快进（voice-isolation 会重跑前两趟）：mixer 正常单调前进不会触发，
  仅作防御，未专门测性能。
- `ComposedExport` 的 app 测试只用 1 s 源验证路径与清理；大工程 e2e（`scripts/e2e-*.sh` 的导出段）未在本分支重跑。
