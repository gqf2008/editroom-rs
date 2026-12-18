# P2 音频工作流（audio-parity）交付报告

分支 `team/audio-parity`（基于 `main` d55b3ff）。范围：新 crate
`crates/editroom-audio/**`、`crates/editroom-export/**`、
`crates/editroom-media/src/{audio.rs,lib.rs}`（`decode_audio_stereo` 与导出）、
根 `Cargo.toml` 成员/依赖追加、本证据目录与 `docs/api/PUBLIC-API.md` 快照。

原版参照（只读）：`/Volumes/DataExt/GitHub/Editroom` 的
`Engine/EqualizerFilter.swift`、`EqualizedMix.swift`、`Loudness.swift`、
`Limiter.swift`、`Meters.swift`、`AudioEnhancer.swift`、`AudioScrubber.swift`、
`Model/Equalizer.swift`、`Magic/MediaAnalyzer.swift`（节拍）、
`Engine/Exporter.swift`（响度目标 / reframe / 容器）。

## 1. 交付物与代码位置

### 1.1 `editroom-audio`（纯 Rust、`#![forbid(unsafe_code)]`）

唯一外部依赖：`rustfft = "=6.4.1"`（MIT，固定精确版本；用于节拍 STFT 与
人声增强 STFT；替代方案自写 FFT 属重复造轮子，故按任务约束先用 rustfft）。
全部 DSP 在 48 kHz 立体声（`SAMPLE_RATE`/`CHANNELS`）上工作，响度模块接受
mono/stereo 48 kHz。

| 能力 | 位置 | 说明 |
| --- | --- | --- |
| 双二阶 EQ、预设、参数逐样本平滑 | `crates/editroom-audio/src/eq.rs:25` (`Equalizer`), `:38` (`EqPreset`), `:189-241` (`Biquad` RBJ bell/shelf/high_pass/low_pass), `:294` (`EqualizerFilter`), `:360` (`set`), `:386` (`process`), `:441` (`process_spans`) | 3 段（150 Hz 低架、1 kHz bell、5 kHz 高架，Q 0.7）+ 80 Hz 低切（Q 0.71）；预设 Clearer Voice(−2,1.5,2.5,低切)、Background Music(1,−4,1.5)、Phone Call(−12,4,−12,低切)、Fuller(3,−1,−3)、Crisper(−1,1,4) 逐项对照 `Model/Equalizer.swift`；系数按 ~3 ms 时间常数逐样本逼近（对应原版 `vDSP_biquadm_SetTargetsDouble`），关闭后 50 ms 消尾（`fading`） |
| 增益、淡入淡出曲线 | `crates/editroom-audio/src/fade.rs:11` (`FadeCurve`), `:35` (`apply`), `:99` (`fade_gain`) | linear / easeIn `x³` / easeOut `1−(1−x)³` / smooth `x²(3−2x)` / equalPower `sin(xπ/2)`；曲线键名与原版 JSON 一致；`fade_gain` 复刻 `Clip.fadeGain(at:)` |
| 电平表 | `crates/editroom-audio/src/meter.rs:53` (`MeterState`), `:102` (`advance_with`), `:37` (`differs`), `:140` (`rms_db`) | RMS/峰值、回落（播放 4 dB/帧、空闲 0.9 dB/帧）、峰值保持 0.5 s 后按 2 / 0.45 dB/帧回落、触顶 ≥ −0.1 dBFS，对照 `Meters.swift` |
| 真峰值 + 限幅器 | `crates/editroom-audio/src/limiter.rs:50` (`TruePeakDetector`), `:137` (`PeakLimiter`), `:264` (`limit_aligned`), `:99` (`true_peak_db_interleaved`) | 4× 过采样检测（3 组 16 抽头 Hann 窗 sinc，¼/½/¾ 样点间）；240 帧（5 ms）前瞻、窗口最小值 + 滑动平均、80 ms 释放、248 帧延迟、`limit_aligned` 补偿延迟，逐式移植 `Limiter.swift` |
| EBU R128 / BS.1770 + 归一化 | `crates/editroom-audio/src/loudness.rs:102` (`measure`), `:228` (`normalize_plan`), `:268` (`apply_normalization`) | 48 kHz K-weighting（原版系数）、100 ms 步进 → 400 ms 块 75% 重叠、−70 LUFS 绝对门 + −10 LU 相对门、integrated LUFS、momentary/short-term 曲线、true peak dBTP；两遍归一化（+40 dB 上限、至多 4 轮限幅补偿、有 EQ 时强制限幅），复刻 `Exporter.swift` |
| 节拍检测 + cut-to-beat | `crates/editroom-audio/src/beat.rs:52` (`detect_beats`), `:323-431` (`nearest_beat` / `snap_to_beat` / `beats_in_range` / `split_span_at_beats` / `cut_clip_at_beats` / `beat_grid`) | 移植 `MediaAnalyzer.beats`：1024 点 Hann/512 hop 谱通量（全带 + <150 Hz 低音）、局部均值去趋势、70–180 BPM 自相关（0.1 BPM 步进、120 BPM 高斯加权）、相位搜索、逐拍追踪（±8%）、直线网格拟合（残差 <0.03 s）或三点平滑、小节相位、拍能量；输出 `MusicAnalysis` 与纯函数切拍/吸附 |
| Voice Isolation 替代（**降噪替代，非 Apple Voice Isolation**） | `crates/editroom-audio/src/enhance.rs:381` (`enhance_stems`), `:413` (`mix_voice_isolation`), `:59` (`EnhancedStems::mix`), `:72` (`voice_isolation_mix`) | 中置声道 STFT 谱减降噪（最安静 32 帧噪声剖面、1.6× 过减、增益下限 0.08、频域+时域平滑）、100 Hz–9 kHz 人声带通、润色（原版 studio-voice EQ 形状 + 3:1 压缩/2× 下行扩展 + −1 dBTP 限幅）；输出 `voice` / `polished` / `rest`（原音 − voice），`voice_isolation_mix(amount)` 形状照 `VoiceIsolation.mix` |
| 音频刮擦 | `crates/editroom-audio/src/scrub.rs:17` (`ScrubBuffer`), `:49` (`burst`), `:82` (`ScrubPlayer`) | 32 kHz、80 ms 片段、96 帧渐入、160 帧渐出、`peak(time)`，同原版回调算术 |
| 多轨混音器 | `crates/editroom-audio/src/mixer.rs:124` (`mix`), `:134` (`mix_frames`), `:287` (`activity_spans`), `:335` (`duck_gain`) | 48 kHz 立体声；轨道/片段 gain、曲线淡入淡出、每片段 EQ span、mute/solo、duck-under（0.05 s 活动步进、0.03 阈值、0.35 s 合并间隙、0.15 s attack / 0.5 s release，照 `AudioLevels`）、speed≠1 线性插值重采样（tape，变调；导出 notes 注明）、主增益与主限幅 |

参考数值与测试说明另见 `crates/editroom-audio/README.md`；每个模块带
`#[cfg(test)]` 数值单测（49 个，本报告 §2 列出实测）。

### 1.2 `editroom-media` 解码复用

- `crates/editroom-media/src/audio.rs:88` `decode_audio_stereo`：在现有
  `decode_audio`（FFmpeg 解码 + swresample 重采样）之上把任意声道布局转为
  48 kHz 立体声 f32（mono 居中到双声道），并由 `lib.rs` 公开导出；导出与混音
  不重造解码器。
- `crates/editroom-media/src/audio.rs` 末尾 `stereo_tests` 覆盖声道适配与
  24 kHz mono WAV → 48 kHz stereo 解码（含重采样）。

### 1.3 `editroom-export` 导出集成

- `crates/editroom-export/src/options.rs:60` `Reframe`、`:78`
  `render_size`、`:103` `crops`、`:118` `canvas_and_offset`（逐式对应原版
  `ExportSettings.renderSize` 与 `CompositionBuilder.build` 的 reframe
  画布/窗口数学）；`:163` `Container`（Mp4/Mov/Mkv/Webm）；`:203`
  `ExportOptions`。
- `crates/editroom-export/src/plan.rs:774` `plan_with(project, ffmpeg,
  &ExportOptions)`：复用既有视频输入/拼接图，追加 reframe 的
  `scale=canvas,crop=rw:rh:ox:oy`，音频改由 DSP 渲染计划
  （`build_audio_plan`，`:837`）和 `export` 运行时填充的 WAV 占位符；
  `:998` `reencode_mix` 生成命令。容器路径：mp4/MOV/MKV 用
  h264_videotoolbox（回退 libx264）+ AAC 192k；WebM 用 libvpx-vp9（回退
  libvpx）+ libopus（回退 opus/libvorbis），缺编码器时明确 `Unsupported`。
- `crates/editroom-export/src/audio.rs:156` `render_audio`：逐片段
  `editroom_media::decode_audio_stereo` → 可选 `mix_voice_isolation` →
  `editroom_audio::mix` → `normalize_plan`/`apply_normalization`（或 EQ 时
  仅强制限幅）→ 报告（`AudioRenderReport`）；`:297` `write_wav_f32` 写
  32-bit float WAV。
- `crates/editroom-export/src/run.rs:75` `export`：`plan.audio` 存在时先渲染
  音频到目标目录旁隐藏 WAV（`SideGuard` 在所有退出路径清理；取消/失败不留
  文件），用 WAV 路径替换 `@@EDITROOM_AUDIO_WAV@@` 占位符，再启动 ffmpeg；
  `ExportReport` 新增 `audio: Option<AudioRenderReport>`。
- **API 兼容**：`plan()`、`export()` 签名与输出未变，`plan()` 仍走原过滤图
  /stream-copy 路径（`ExportPlan.audio = None`）。新增：`plan_with`、
  `ExportOptions`/`Reframe`/`Shape`/`Container`、`AudioRenderPlan`/
  `AudioClipPlan`/`AudioTrackPlan`/`AudioRenderReport`、`render_audio`、
  `write_wav_f32`；`ExportPlan` 新增 `audio` 字段、`ExportReport` 新增
  `audio` 字段、`ExportError` 新增 `Audio(String)` 变体（工作区内无外部结构
  字面量构造，全部编译通过）。
- **ffmpeg 命令形状**（`plan_with` 产物，`export` 执行前把 `@@EDITROOM_AUDIO_WAV@@`
  换成渲染出的 48 kHz 立体声 float WAV 路径）：视频片段逐个 `-ss/-t -i <file>`
  （间隙用 `-f lavfi -i color=...`），`-filter_complex` 内每段做
  `fps,scale=W:H:force_original_aspect_ratio=decrease,pad=W:H,...,format=yuv420p`
  → 拼接 `concat=n=N:v=1:a=0[vout]` → `scale=canvas:crop=rw:rh:ox:oy[vfinal]`
  （或仅 resize），随后 `-i <rendered.wav>`、`-map [vfinal] -map A:a`、
  `-c:v h264_videotoolbox|libx264`（WebM 为 `libvpx-vp9|libvpx`）、
  `-c:a aac -b:a 192k`（WebM 为 `libopus|opus|libvorbis|vorbis -b:a 128k`）、
  mp4/MOV 加 `-movflags +faststart`。音频不是在 ffmpeg 里用 `volume/afade/equalizer`
  滤镜混的，而是由 Rust DSP 两遍测量后以原始 PCM（float WAV）喂入。
- 变速策略：混音器对 `speed != 1` 做线性插值重采样（tape，音高随速度变化），
  离原版 `.spectral`/`.timeDomain` 保音高有差异；导出计划 notes 明确写出
  `"audio speed != 1 is resampled by linear interpolation (tape: pitch follows
  speed; the original preserves pitch)"`。

## 2. DSP 实测数字

来源：`cargo run -p editroom-audio --example dsp_report`，原始输出见
`docs/evidence/p2/audio/dsp-numbers.json`（`scripts/p2-audio-evidence.sh`
重新生成）。

| 项目 | 实测 | 判据/说明 |
| --- | ---: | --- |
| 1 kHz 正弦 −23 dBFS（双声道） | **−22.993 LUFS**；sample peak −23.000 dBFS；true peak −23.000 dBTP | EBU Tech 3341 参考向量 −23.0 ± 0.1 LUFS；momentary 27 块、short-term 1 块 |
| 单声道 1 kHz −23 dBFS | ≈ −26.0 LUFS | 单测 `one_khz_minus_23_dbfs_reads_about_minus_23_lufs`（−26.0 ± 0.15） |
| EQ bell +6 dB @1 kHz（正弦实测） | **+6.000 dB** | 判据 ±0.5 dB |
| EQ Phone Call 预设 @1 kHz（正弦实测） | **+3.954 dB** | 预设 mid +4 dB，±0.7 dB |
| 80 Hz 低切 @30 Hz（正弦实测） | **−17.114 dB** | 低切生效（< −15 dB） |
| 频响（设计值） | 低架 150 Hz = +3.0 dB、30 Hz = +5.98 dB；高架 5 kHz = +3.0 dB、12 kHz = +5.90 dB；bell 1 kHz = +6.0 dB；低切 20 Hz < −20 dB | 单测 `band_response_matches_the_rbj_design_within_half_a_db`（±0.5 dB）；注：RBJ shelf 的转角频率是半增益点 |
| 限幅器 −1 dBTP | 输入 true peak **+3.528 dBTP** → 输出 **−1.000 dBTP**（sample peak −2.892 dBFS），48000 → 48000 帧 | 判据输出 ≤ ceiling + 0.15 dB；`limiter_never_exceeds_the_ceiling` 同时断言 sample peak ≤ ceiling、quiet 信号不改（差 < 2e-4）、延迟 248 帧且 impulse 对齐回原帧 |
| 真峰值插值 | 12 kHz 45° 正弦 sample peak −6.03 dBFS、true peak −6.02 dBTP（振幅 0.5） | 比 sample peak 高约 3 dB（`true_peak_finds_inter_sample_peaks`） |
| 归一化（−30 dBFS 1 kHz → −14 LUFS） | gain **+15.993 dB**，无限幅，后测 **−14.000 LUFS**、true peak −14.007 dBTP | ±0.1 LU |
| 归一化（高峰值比混音，带限幅） | 迭代后 −14.0 ± 0.3 LUFS，true peak ≤ −1.5 + 0.15 dBTP；`force_limit` 恒启用限幅 | 单测 `normalization_reaches_the_target_with_and_without_limiting` |
| 节拍检测 120 BPM 合成轨 | **119.357 BPM**，23 拍，首拍 0.5638 s，平均间隔 0.50269 s，bar_phase 1 | 单测 `detects_120_bpm_clicks_and_their_times`：\|BPM−120\| < 1、间隔误差 < 5 ms、每拍误差 < 0.16 s（60 ms swell + 46 ms 分析窗导致的固定相位滞后）；90 BPM 轨单测通过（±1.5 BPM）；短于 6 s / 静音 / 无 onset 返回 None |
| 淡入淡出曲线 @0.5 | linear 0.5、easeIn 0.125、easeOut 0.875、smooth 0.5、equalPower 0.7071 | `fade.rs` 单测 |
| 混音 duck（−12 dB，A1 0.4 s 突发） | A2 突发内 0.1256（期望 0.5×10^(−12/20)=0.1256）、释放中 0.6256、释放后 0.5；活动 span 数 1 | `mixer.rs` 单测 `ducking_lowers_the_music_while_a1_speaks` |
| 混音 speed=2（440 Hz → 880 Hz） | 0.4 s 内正过零点 352 ± 6；0.5 s 后静音 | `mixer.rs` 单测 |
| 人声增强（合成 1 kHz/2 kHz 人声突发 + 噪声底） | 静音段噪声衰减 > 10 dB；人声段保留 > −4 dB；`rest = original − voice` 误差 < 1e-5；polished true peak ≤ −1 dBTP；50 Hz 嗡声衰减 > 12 dB | `enhance.rs` 单测（明确标注为降噪替代，非 Apple Voice Isolation） |
| 刮擦（80 ms 片段） | 2560 帧发声、第 96 帧满增益、尾帧 1/160、随后静音；流式与一次性 3000 帧结果完全一致 | `scrub.rs` 单测 |

## 3. 导出端到端证据

### 3.1 主证据：−14 LUFS + 竖屏 9:16 mp4

命令（可复现）：`CARGO_JOBS=2 scripts/p2-audio-evidence.sh`

素材：`.media/demo/sintel-snow.mp4`（854×480，9 s，含音轨 → V1/A1，A1 片段带
Clearer Voice EQ）+ `.media/music.m4a`（A2，gain −6 dB，1.5 s easeIn 淡入，
duck under A1 −6 dB）。项目 854×480，`--lufs -14 --shape vertical --height 480`。

结果（`export.json`）：`before_lufs = -15.2658`，`before_true_peak_dbtp =
+4.6413`（EQ/混合后峰值远超 0 dBFS），决定启用限幅：`gain_db = 2.0272`、
`limit_db = -1.5`；DSP 归一化后 `after_lufs = -14.0111 LUFS`、
`after_true_peak_dbtp = -1.4999 dBTP`；`frames = 432000`（9 s × 48 kHz）；
`strategy = Reencode { video_encoder: "h264_videotoolbox" }`，导出耗时
1.21 s（debug 构建；负载不同的一轮为 1.86 s）。

`ffprobe.txt`（完整 JSON 见 `ffprobe.json`）：

```
stream|index=0|codec_name=h264|codec_type=video|width=480|height=854|r_frame_rate=30/1
stream|index=1|codec_name=aac|codec_type=audio|sample_rate=48000|channels=2|r_frame_rate=0/0
format|format_name=mov,mp4,m4a,3gp,3g2,mj2|duration=9.000000
```

`ebur128.txt`（ffmpeg `-filter_complex ebur128=peak=true`，完整日志
`ebur128-full.log`）：

```
Integrated loudness:
  I:         -14.1 LUFS
Loudness range:
  LRA:         1.8 LU
True peak:
  Peak:       -1.0 dBFS
```

核对：ffmpeg 实测 integrated **−14.1 LUFS**，距目标 −14 LUFS **0.1 LU**
（要求 ±1 LU）；文件 true peak **−1.0 dBFS**（DSP 端以 −1.5 dBTP 为上限，
给 AAC 编码器留 0.5 dB 过冲，与原版 `Exporter.ceiling` 的取舍一致，文件满足
≤ −1 dBTP 目标边界）；输出画面 **480×854**（9:16 竖屏），h264 + aac 48 kHz
立体声，时长 9.0 s。证据 mp4 为 `loudness_vertical.mp4`（约 678 KB）。

### 3.2 端到端测试（`crates/editroom-export/tests/audio_export.rs`，5 个全过）

1. `loudness_target_and_vertical_reframe_export_hits_minus_14_lufs`：真实
   ffmpeg 导出 3 s 素材（320×240 → 240×426 竖屏），断言 `plan.audio` 的
   LUFS 目标/轨道增益/淡入曲线、滤镜图中的 `scale=568:426` 与
   `crop=240:426:164:0`、ffprobe 画面 240×426、DSP 后测 −14 ±0.2 LUFS、
   ffmpeg ebur128 实测 −14 ±1 LUFS、无 `.editroom-side-*` 残留。
2. `square_and_left_anchored_reframe_crops_are_planned`：1:1（
   `scale=320:240,crop=240:240:40:0`）、9:16 左锚点
   `crop=240:426:0:0`、自定义 2:1（`crop=400:200:0:50`）。
3. `audio_mix_plan_carries_eq_duck_curves_and_speed`：EQ JSON
   （on/cutRumble/bass/mid/treble 解析与钳位）、fadeInCurve/easeIn +
   fadeOutCurve/smooth、轨道/片段 gain、duckUnder/duckDB、speed≠1 与
   voiceIsolation 进入计划并在 notes 说明；`include_audio=false` 不产生音频
   计划/`-c:a`。
4. `mute_solo_and_duck_change_the_exported_loudness`：真实导出 3 个 mp4，
   比较 DSP 测得的混音前响度：仅静音 A2 使响度下降约 3 LU（两等幅正弦之和
   −3.0 LU，实测在 −3.6…−2.4）；独奏 A2 与静音 A2 相差 <0.2 LU；A2 在 A1
   下压 −12 dB 使响度下降 −3.4…−2.0 LU（理论 −2.74 LU）。
5. `mov_mkv_and_webm_containers_export_with_the_right_codecs`：MOV
   （mov, h264/aac）、MKV（matroska, h264/aac）、WebM（webm, vp9/opus）各
   导出并 ffprobe 断言编码/尺寸/时长（1.5 s ±0.12 s）；机器缺编码器时打印
   skip 原因（本机全部真实跑通）。

### 3.3 单元/集成测试

- `cargo test -p editroom-audio`：**49 passed**（`eq` 7、`fade` 5、
  `meter` 4、`limiter` 5、`loudness` 6、`beat` 6、`enhance` 5、
  `scrub` 3、`mixer` 8、lib doc 0）。
- `cargo test -p editroom-export`：**16 unit + 5 `audio_export` +
  7 `export_run` + 25 `plan` + 1 doctest** 全过（原有 `plan`/`export_run`
  未回归）。
- `cargo test -p editroom-media --lib`：34 passed（含 2 个 `stereo_tests`）。
- 门禁退出码见 §4。

## 4. 门禁

`CARGO_JOBS=2 LOG_DIR=docs/evidence/p2/audio/gates scripts/gates.sh` 在
HEAD `4106798`（干净提交树，仅未跟踪的 `.media` 软链）上运行结果：

| gate | exit | 耗时 | 命令 |
| --- | ---: | ---: | --- |
| build | 0 | 1s（首轮冷构建 1404s） | `cargo build --workspace -j 2` |
| test | 0 | 31s（首轮 117s） | `cargo test --workspace -j 2` |
| clippy | 0 | 2s（首轮 215s） | `cargo clippy --workspace --all-targets -j 2 -- -D warnings` |
| fmt | 0 | 1s | `cargo fmt --all -- --check` |
| build-evidence | 0 | 1s | `cargo build -p editroom-app --features evidence -j 2` |
| clippy-evidence | 0 | 1s | `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` |
| api-snapshot | 0 | 0s | `scripts/api-snapshot.sh --check` |
| dup-ledger | 0 | 0s | `python3 scripts/dup-ledger.py --check` |
| dup-selftest | 0 | 0s | `python3 scripts/dup-ledger.py --selftest` |
| smoke | 0 | 12s | `scripts/smoke.sh` |

`summary: build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0
api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0` / `GATES GREEN`。
逐条日志与 `summary.txt` 在 `docs/evidence/p2/audio/gates/`。

首轮门禁在 `5c7ed07` 上 clippy 报 1 个 example 警告
（`dsp_report.rs:42` `&frames - RATE`），已修复（`frames - RATE`）并在
`4106798` 上全绿；未放宽任何门禁或断言。

## 5. 未验证项 / 已知差异 / 剩余风险

1. **仅本机 macOS（Apple Silicon, macOS 27.2, FFmpeg 8.1 Homebrew）验证**；
   Linux/Windows 未运行（无机器）——`editroom-audio` 为纯 Rust 跨平台代码，
   但未经这两平台编译/运行。
2. **变速保音高未实现**：混音器对 `speed != 1` 用线性插值重采样（音高随速度
   变化，tape 模式），原版用 `.spectral`/`.timeDomain` 保音高；已在导出
   notes 与本文档注明，未接入 ffmpeg `atempo` 或 WSOLA。
3. **Voice Isolation 是跨平台降噪替代，不是 Apple `AUSoundIsolation`**：
   中置声道谱减 + 润色；仅在合成人声+噪声上验证噪声衰减与保留率，未在真实
   人声/多说话人录音上与 Apple 原版做听感或指标对比。
4. **节拍检测仅在合成 120/90 BPM 轨上验证**（BPM、间隔、拍点相位）；没有
   真实歌曲语料；纯稳态单音会因无 onset 返回 None（比原版更保守），节拍
   时间相对原 onset 存在固定相位滞后（合成轨约 0.1–0.36 s，取决于起音形状）。
5. **响度只支持 48 kHz**（与原版混音/测量口径一致）；其它采样率应先重采样。
6. **reframe 仅验证尺寸、滤镜图与裁剪数学**，未做导出帧像素与 Compositor
   预览逐像素比对（视频合成器属 video-render 工作流）。
7. **AAC 编码后续 true peak 过冲**：DSP 端 −1.5 dBTP 上限在编码后实测
   −1.0 dBFS（擦线满足 −1 dBTP）；更高码率/不同编码器可能略有差异。
8. **App/播放器接线未改**：`editroom-app`/`editroom-editor` 仍调用
   `plan()`/`export()`（旧路径），新的混音器/EQ/电平表/刮擦 DSP 已作为库
   提供并有测试，但 UI 检查器与播放器侧的接线属 Wave 2 `ui-parity`，本分支
   未修改其他 crate 源码。
9. **WebM/MKV 容器依赖本机 ffmpeg 编码器**（libvpx-vp9/libopus）；不具备时
   `plan_with` 返回 `Unsupported` 说明缺少的编码器，不静默降级。
10. 新增依赖仅 `rustfft = "=6.4.1"`（MIT；传递依赖 num-complex、num-integer、
    num-traits、primal-check、strength_reduce、transpose、autocfg 均为宽松
    许可，已入 `Cargo.lock`）；`editroom-export` 新增依赖 `editroom-audio`
    与 `editroom-media`（后者使导出测试/库动态链接系统 LGPL FFmpeg 解码库，
    与播放器同一许可边界；命令行 ffmpeg 仍是独立进程）。
