# P2 音频工作流（audio-parity）交付报告

分支 `team/audio-parity`（基于 `main` d55b3ff）。范围：新 crate
`crates/editroom-audio/**`、`crates/editroom-export/**`、
`crates/editroom-media/src/{audio.rs,lib.rs}`（`decode_audio_stereo` 与导出）、
根 `Cargo.toml` 成员/依赖追加、本证据目录与 `docs/api/PUBLIC-API.md` 快照。

原版参照（只读）：`/Volumes/DataExt/GitHub/Editroom` 的
`Engine/EqualizerFilter.swift`、`EqualizedMix.swift`、`Loudness.swift`、
`Limiter.swift`、`Meters.swift`、`AudioEnhancer.swift`、`AudioScrubber.swift`、
`Model/Equalizer.swift`、`Magic/MediaAnalyzer.swift`（节拍）、
`Engine/Exporter.swift`（响度目标 / reframe / 容器）、
`Engine/CompositionBuilder.swift`（duck 目标可听性、reframe 画布数学）、
`Engine/TimelineCompositor.swift`（视频图层 opacity/fade 口径）。

## 1. 交付物与代码位置

### 1.1 `editroom-audio`（纯 Rust、`#![forbid(unsafe_code)]`）

唯一外部依赖：`rustfft = "=6.4.1"`（MIT，固定精确版本；用于节拍 STFT 与
人声增强 STFT；替代方案自写 FFT 属重复造轮子，故按任务约束先用 rustfft）。
全部 DSP 在 48 kHz 立体声（`SAMPLE_RATE`/`CHANNELS`）上工作，响度模块接受
mono/stereo 48 kHz。

| 能力 | 位置 | 说明 |
| --- | --- | --- |
| 双二阶 EQ、预设、参数逐样本平滑 | `crates/editroom-audio/src/eq.rs:25` (`Equalizer`), `:38` (`EqPreset`), `:189-241` (`Biquad` RBJ bell/shelf/high_pass/low_pass), `:294` (`EqualizerFilter`), `:360` (`set`), `:386` (`process`), `:441` (`process_spans`) | 3 段（150 Hz 低架、1 kHz bell、5 kHz 高架，Q 0.7）+ 80 Hz 低切（Q 0.71）；预设 Clearer Voice(−2,1.5,2.5,低切)、Background Music(1,−4,1.5)、Phone Call(−12,4,−12,低切)、Fuller(3,−1,−3)、Crisper(−1,1,4) 逐项对照 `Model/Equalizer.swift`；系数按 ~3 ms 时间常数逐样本逼近（对应原版 `vDSP_biquadm_SetTargetsDouble`），关闭后 50 ms 消尾（`fading`） |
| 增益、淡入淡出曲线 | `crates/editroom-audio/src/fade.rs:11` (`FadeCurve`), `:35` (`apply`), `:104` (`fade_gain`), `:51` (`key`) / `:65` (`from_key`) | 工程 JSON 曲线 linear / easeIn `x³` / easeOut `1−(1−x)³` / smooth `x²(3−2x)` 与原版键名一致；**`EqualPower` 仅作音频 API 曲线，`key()` 返回 `None`、`from_key()` 不识别，不会写进工程 JSON**；`fade_gain` 复刻 `Clip.fadeGain(at:)` |
| 电平表 | `crates/editroom-audio/src/meter.rs:53` (`MeterState`), `:102` (`advance_with`), `:37` (`differs`), `:140` (`rms_db`) | RMS/峰值、回落（播放 4 dB/帧、空闲 0.9 dB/帧）、峰值保持 0.5 s 后按 2 / 0.45 dB/帧回落、触顶 ≥ −0.1 dBFS，对照 `Meters.swift`；读数不封顶 0 dBFS（>0 dBFS 信号读出正值，与原版 `db()` 一致） |
| 真峰值 + 限幅器 | `crates/editroom-audio/src/limiter.rs:50` (`TruePeakDetector`), `:137` (`PeakLimiter`), `:264` (`limit_aligned`), `:99` (`true_peak_db_interleaved`) | 4× 过采样检测（3 组 16 抽头 Hann 窗 sinc，¼/½/¾ 样点间）；240 帧（5 ms）前瞻、窗口最小值 + 滑动平均、80 ms 释放、248 帧延迟、`limit_aligned` 补偿延迟（含 N<248 帧短缓冲从 flush 尾部对齐），逐式移植 `Limiter.swift` |
| EBU R128 / BS.1770 + 归一化 | `crates/editroom-audio/src/loudness.rs:102` (`measure`), `:228` (`normalize_plan`), `:268` (`apply_normalization`) | 48 kHz K-weighting（原版系数）、100 ms 步进 → 400 ms 块 75% 重叠、−70 LUFS 绝对门 + −10 LU 相对门、integrated LUFS、momentary/short-term 曲线、true peak dBTP；两遍归一化（+40 dB 上限、至多 4 轮限幅补偿、有 EQ 时强制限幅），复刻 `Exporter.swift` |
| 节拍检测 + cut-to-beat | `crates/editroom-audio/src/beat.rs:52` (`detect_beats`), `:323-431` (`nearest_beat` / `snap_to_beat` / `beats_in_range` / `split_span_at_beats` / `cut_clip_at_beats` / `beat_grid`) | 移植 `MediaAnalyzer.beats`：1024 点 Hann/512 hop 谱通量（全带 + <150 Hz 低音）、局部均值去趋势、70–180 BPM 自相关（0.1 BPM 步进、120 BPM 高斯加权）、相位搜索、逐拍追踪（±8%）、直线网格拟合（残差 <0.03 s）或三点平滑、小节相位、拍能量；输出 `MusicAnalysis` 与纯函数切拍/吸附 |
| Voice Isolation 替代（**降噪替代，非 Apple Voice Isolation**） | `crates/editroom-audio/src/enhance.rs:389` (`enhance_stems`), `:421` (`mix_voice_isolation`), `:62` (`EnhancedStems::mix`), `:77` (`voice_isolation_mix`) | 中置声道 STFT 谱减降噪（最安静 32 帧噪声剖面、1.6× 过减、增益下限 0.08、频域+时域平滑）、100 Hz–9 kHz 人声带通、润色（**近似固定 5 段 EQ 链**，对照原版 `AudioEnhancer.equalizer` 形状 + 3:1 压缩 / 2× 下行扩展 + −1 dBTP 限幅）；下行扩展在 level < 整体 RMS−24 dB 时按 `(level − expand_db)×0.5` 实际衰减；输出 `voice` / `polished` / `rest`（原音 − voice），`voice_isolation_mix(amount)` 形状照 `VoiceIsolation.mix` |
| 音频刮擦 | `crates/editroom-audio/src/scrub.rs:17` (`ScrubBuffer`), `:49` (`burst`), `:82` (`ScrubPlayer`), `:32` (`peak`) | 32 kHz、80 ms 片段、96 帧渐入、160 帧渐出、`peak(time)`，同原版回调算术；负/NaN/Inf/极大时间与负 seconds 均安全钳位不 panic |
| 多轨混音器 | `crates/editroom-audio/src/mixer.rs:124` (`mix`), `:134` (`mix_frames`), `:327` (`activity_spans`), `:375` (`duck_gain`) | 48 kHz 立体声；轨道/片段 gain、曲线淡入淡出、每片段 EQ span、mute/solo、duck-under（0.05 s 活动步进、0.03 阈值、0.35 s 合并间隙、0.15 s attack / 0.5 s release，照 `AudioLevels`；**参考轨 muted/soloed 时跳过 duck，音乐回到满电平**，对照 `CompositionBuilder.swift:276-279`）、speed≠1 线性插值重采样（tape，变调；导出 notes 注明；不再声称导出会做保音高处理）、主增益与主限幅；只为可听轨与 duck 参考轨分配/渲染缓冲，轨道缓冲 `take` 后复用而非克隆 |

参考数值与测试说明另见 `crates/editroom-audio/README.md`；每个模块带
`#[cfg(test)]` 数值单测（52 个，本报告 §2 列出实测）。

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
- `crates/editroom-export/src/plan.rs:822` `plan_with(project, ffmpeg,
  &ExportOptions)`：复用既有视频输入/拼接图，追加 reframe 的
  `scale=canvas,crop=rw:rh:ox:oy`，音频改由 DSP 渲染计划
  （`build_audio_plan`，`:897`）和 `export` 运行时填充的 WAV 占位符；
  `:1086` `reencode_mix` 生成命令。
  - 可听性：`build_audio_plan` 先算 audible；muted / 被 solo 压掉的轨道
    片段不进入计划、不解码，`any_eq`/`any_duck`/`any_speed`/`any_voice`
    只统计可听轨（每个工程轨仍保留一个空 `AudioTrackPlan` 以保持
    duck-under 索引稳定；参考轨不可听时 `duck_under=None` 并写 notes）。
  - 视频：段边界按全局帧号 `round((t−range.0)*fps)` 取整（`frame_at`），
    不再逐段四舍五入累计漂移；画面 fade 按 `Clip.fadeGain(at:)` 口径锚定
    `clip.start` / `clip.end`（`setpts=PTS+seg.start/TB` → `fade=t=in:st=
    clip.start:d=fade_in` / `fade=t=out:st=clip.end−fade_out:d=fade_out` →
    `trim` → `setpts=PTS-STARTPTS`）；ffmpeg `fade` 无曲线选项，非线性的
    画面 fade 曲线按线性 opacity 处理并在 notes 写明（音频 fade 曲线完整
    生效）。
  - 校验：`loudness_lufs` 须有限且在 −70…0；`true_peak_db` 须有限且 ≤ 0
    dBTP；`render_audio` 只接受 `sample_rate == 48000` 且 `channels == 2`。
  - 编码器：mp4/MOV/MKV 用 h264_videotoolbox（回退 BSD 许可的
    **libopenh264**，`-b:v` 按 0.2 bpp 计算；**GPL libx264 不再自动选中**，
    仅有 libx264 时明确 `Unsupported`）+ AAC 192k；WebM 用 libvpx-vp9（回退
    libvpx）+ libopus（回退 opus/libvorbis），缺编码器时明确 `Unsupported`。
  - 纯音频时间线：没有视频片段时生成整段黑场视频（`color=c=black`）+
    DSP 音频，plan notes 写明；**WAV 容器未提供**（见 §5 限制）。
- `crates/editroom-export/src/audio.rs:160` `render_audio`：校验 48 kHz
  立体声 → 逐片段 `editroom_media::decode_audio_stereo` → 可选
  `mix_voice_isolation` → `editroom_audio::mix` → 有目标时
  `normalize_plan`/`apply_normalization`（混音过短/过静音无法测量时不失败，
  照原版 Exporter 保持 0 dB 增益继续导出，报告 `normalized=false`；有 EQ 时
  仍强制限幅）→ `AudioRenderReport`（含 `normalized`）；`:328` `write_wav_f32`
  写 32-bit float WAV，并拒绝超过 4 GiB 的 RIFF 尺寸（防 u32 溢出截断）。
- `crates/editroom-export/src/run.rs:75` `export`：`plan.audio` 存在时先渲染
  音频到目标目录旁隐藏 WAV（`SideGuard` 在所有退出路径清理；失败/取消不留
  文件），用 WAV 路径替换 `@@EDITROOM_AUDIO_WAV@@` 占位符，再启动 ffmpeg；
  Unix 上 `rename` 原子覆盖目标，Windows 上 `std::fs::rename` 遇已存在目标
  会失败，故加了 `AlreadyExists → remove+rename` 回退（非原子、未在 Windows
  实机验证，代码注释写明，正式 Windows 实现应使用 `ReplaceFileW`）；
  `ExportReport` 新增 `audio: Option<AudioRenderReport>`。
- **API 兼容**：`plan()`、`export()` 签名与输出未变，`plan()` 仍走原过滤图
  /stream-copy 路径（`ExportPlan.audio = None`）。新增：`plan_with`、
  `ExportOptions`/`Reframe`/`Shape`/`Container`、`AudioRenderPlan`/
  `AudioClipPlan`/`AudioTrackPlan`/`AudioRenderReport`、`render_audio`、
  `write_wav_f32`；`ExportPlan` 新增 `audio` 字段、`ExportReport` 新增
  `audio` 字段、`ExportError` 新增 `Audio(String)` 变体（工作区内无外部结构
  字面量构造，全部编译通过）。
- **ffmpeg 命令形状**（`plan_with` 产物，`export` 执行前把
  `@@EDITROOM_AUDIO_WAV@@` 换成渲染出的 48 kHz 立体声 float WAV 路径）：
  视频片段逐个 `-ss/-t -i <file>`（间隙用 `-f lavfi -i color=...`），
  `-filter_complex` 内每段做 `fps,scale=W:H:...,pad=W:H,...`（有 fade 时先
  `setpts` 到时间线时间）→ `concat=n=N:v=1:a=0[vout]` →
  `scale=canvas:crop=rw:rh:ox:oy[vfinal]`（或仅 resize），随后
  `-i <rendered.wav>`、`-map [vfinal] -map A:a`、
  `-c:v h264_videotoolbox|libopenh264`（WebM 为 `libvpx-vp9|libvpx`）、
  `-c:a aac -b:a 192k`（WebM 为 `libopus|opus|libvorbis|vorbis -b:a 128k`）、
  mp4/MOV 加 `-movflags +faststart`。音频不是在 ffmpeg 里用
  `volume/afade/equalizer` 滤镜混的，而是由 Rust DSP 两遍测量后以原始 PCM
  （float WAV）喂入。
- 变速策略：混音器对 `speed != 1` 做线性插值重采样（tape，音高随速度变化），
  离原版 `.spectral`/`.timeDomain` 保音高有差异；导出计划 notes 明确写出
  `"audio speed != 1 is resampled by linear interpolation (tape: pitch follows
  speed; the original preserves pitch)"`。

### 1.4 独立评审（ACCEPT WITH CHANGES）处置

评审结论：0 P0、3 P1、若干 P2。逐条处置：

| 级别 | 问题 | 修复 | 回归测试 |
| --- | --- | --- | --- |
| P1-1 | 下行扩展器空操作 `(expand_db − level).min(0)*−0.5` | `enhance.rs` 改为 `if level_db < expand_db { (level_db − expand_db) * 0.5 }` | `enhance::tests::quiet_passages_are_attenuated_by_the_expander`（安静尾段相对响段衰减 > 2.5 dB） |
| P1-2 | `limit_aligned` 对 N<248 帧输出错误/静音 | `limiter.rs:264` N≥latency 用 `processed[latency..] + flush[..latency]`，N<latency 用 `flush[(latency−N)..latency]` | `limiter::tests::short_buffers_below_the_latency_keep_their_samples_and_length`（1/100/247/248 帧 + 空缓冲） |
| P1-3 | ducking 不看参考轨是否可听 | `mixer.rs:134` 先算 audible，参考轨不可听时跳过 duck；导出计划对不可听参考轨 `duck_under=None` | `mixer::tests::a_muted_or_unsoloed_duck_target_lets_the_music_back_up`；导出侧 `audio_mix_plan_carries_eq_duck_curves_and_speed` 的 muted 断言 |
| P2 | `any_eq/duck/speed/voice` 统计不可听轨；muted/solo 轨仍解码 | `build_audio_plan` 只遍历可听轨片段，不可听轨跳过且不解码、notes 记录 | `audio_mix_plan_carries_eq_duck_curves_and_speed`（muted A1 的 EQ/voice 不再触发 notes/force_limit，`clips` 为空） |
| P2 | `AudioRenderPlan.sample_rate` 未校验 | `render_audio` 只接受 48 kHz / 2 声道，否则 `Unsupported` | `audio::tests::render_audio_rejects_non_48k_stereo_plans` |
| P2 | 过短/过静音时 `loudness_lufs` 直接报错 | 照原版 Exporter 跳过归一化继续导出，`normalized=false`；有 EQ 仍强制限幅 | `audio_export::loudness_target_on_a_silent_mix_continues_unnormalised` |
| P2 | 视频 fade 未按 clip.start/end 的 fadeGain 口径 | `reencode_mix` 按 clip 时间轴锚定 `fade t=in/out`（PTS 平移后再复位）；视频 fade 曲线线性近似并在 notes 注明 | `audio_export::video_frames_use_global_rounding_and_clip_relative_fades` |
| P2 | 视频 `frames()` 逐段四舍五入累计漂移 | `plan.rs` 的 `reencode`/`reencode_mix` 用全局 `round((t−range.0)·fps)` 边界求差 | `audio_export::video_frames_use_global_rounding_and_clip_relative_fades`（0.55 s×3 @30 fps → 17+16+17=50 帧） |
| P2 | 软件回退自动选 GPL `libx264` | 改为 `libopenh264`（`-b:v` 按 0.2 bpp）且缺则明确 `Unsupported`；`plan()` 与 `plan_with()` 都改 | `plan::without_videotoolbox_the_plan_falls_back_to_libopenh264`、`plan::gpl_libx264_alone_is_not_an_acceptable_h264_fallback` |
| P2 | `options.true_peak_db` 未校验 | `plan_with` 拒绝非有限或 >0 dBTP（`Unsupported`） | `audio_mix_plan_carries_eq_duck_curves_and_speed`（0.5 / NaN / Inf） |
| P2 | 纯音频时间线 | 支持（黑场画布 + 音频，notes 说明）；WAV 容器未提供并写入 §5 | `audio_export::pure_audio_timeline_exports_as_black_video_plus_audio` |
| P2 | `write_wav_f32` 4 GiB 溢出 | 用 u64 检查 `data > u32::MAX − 48` 报 `InvalidInput` | 代码检查（无法在单测分配 4 GiB） |
| P2 | 长工程内存 | mixer 只给可听轨/duck 参考轨分配缓冲并 `take` 复用不克隆；长工程内存口径写入 §5/README | `mixer::tests::a_muted_or_unsoloed_duck_target_lets_the_music_back_up` + 现有 mixer 测试 |
| P2 | Windows rename 覆盖 | 代码注释说明；Windows 加 `AlreadyExists → remove+rename` 回退（非原子、未实机验证） | 无（见 §5 未验证） |
| P2 | 取消/失败路径临时文件清理 | `SideGuard` 覆盖所有退出；补充失败（WAV 已写、ffmpeg 失败）与预取消测试 | `audio_export::failure_and_cancel_leave_no_side_wav_or_output` |
| P2 | meter 不允许正值 | `reading_db.max(FLOOR_DB)` 去上限，>0 dBFS 读出正值（原版行为） | `meter::tests::clip_light_lights_at_full_scale_and_clears_when_idle`（0.2 保留） |
| P2 | scrub 极大/负时间可 panic | `peak`/`burst`/`play` 对 NaN/Inf/负/极大值钳位与边界检查 | `scrub::tests::peak_reads_a_short_stretch`（NaN/±Inf/±1e300/负 seconds） |
| P2 | `beat.rs` 伪断言 `|| true` | 删除 | `beat::tests::refuses_short_soundless_and_beatless_inputs` |
| P2 | mixer 注释误称导出做保音高 | 注释改为 tape 重采样、不保音高，导出 notes 说明 | 文档/注释 |
| P2 | `FadeCurve::EqualPower` 可能写入工程 JSON | `key() -> Option`（EqualPower 为 `None`）、`from_key` 不接受 `equalPower` | `fade::tests::keys_round_trip_and_unknown_is_none` |
| P2 | 门禁 summary `uncommitted=1` 与「干净树」矛盾 | 先提交全部改动、`git status --porcelain` 留档为空，再在干净树重跑门禁（summary 记录 `uncommitted files: 0`） | §4 + `git-status-before-gates.txt` |
| P2 | REPORT sample peak 数字错（−6.03） | 更正为 **−9.03 dBFS**（0.5×0.7071） | §2 表 |
| P2 | 真峰值验收口径 | 如实写「紧贴 −1 dBTP 边界，AAC 编码过冲至 −1.0 dBFS」 | §3.1 |
| P2 | studio-voice 措辞 | 改为「近似固定 5 段 EQ 链（不做自适应亮度衰减）」 | §1.1/README |
| P2 | 缺复用结论 | 新增 §6「复用结论」 | §6 |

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
| 限幅器 −1 dBTP | 输入 true peak **+3.528 dBTP** → 输出 **−1.000 dBTP**（sample peak −2.892 dBFS），48000 → 48000 帧 | 判据输出 ≤ ceiling + 0.15 dB；`limiter_never_exceeds_the_ceiling` 同时断言 sample peak ≤ ceiling、quiet 信号不改（差 < 2e-4）、延迟 248 帧且 impulse 对齐回原帧；`short_buffers_below_the_latency_keep_their_samples_and_length` 覆盖 1/100/247/248 帧 |
| 真峰值插值 | 12 kHz 45° 正弦 sample peak **−9.03 dBFS**（0.5×0.7071≈0.3536）、true peak −6.02 dBTP（振幅 0.5） | 比 sample peak 高约 3 dB（`true_peak_finds_inter_sample_peaks`） |
| 归一化（−30 dBFS 1 kHz → −14 LUFS） | gain **+15.993 dB**，无限幅，后测 **−14.000 LUFS**、true peak −14.007 dBTP | ±0.1 LU |
| 归一化（高峰值比混音，带限幅） | 迭代后 −14.0 ± 0.3 LUFS，true peak ≤ −1.5 + 0.15 dBTP；`force_limit` 恒启用限幅 | 单测 `normalization_reaches_the_target_with_and_without_limiting` |
| 节拍检测 120 BPM 合成轨 | **119.357 BPM**，23 拍，首拍 0.5638 s，平均间隔 0.50269 s，bar_phase 1 | 单测 `detects_120_bpm_clicks_and_their_times`：\|BPM−120\| < 1、间隔误差 < 5 ms、每拍误差 < 0.16 s（60 ms swell + 46 ms 分析窗导致的固定相位滞后）；90 BPM 轨单测通过（±1.5 BPM）；短于 6 s / 静音 / 无 onset 返回 None |
| 淡入淡出曲线 @0.5 | linear 0.5、easeIn 0.125、easeOut 0.875、smooth 0.5、equalPower 0.7071 | `fade.rs` 单测；equalPower 不可从工程 JSON 读入/写出 |
| 混音 duck（−12 dB，A1 0.4 s 突发） | A2 突发内 0.1256（期望 0.5×10^(−12/20)=0.1256）、释放中 0.6256、释放后 0.5；活动 span 数 1；A1 muted 或被 solo 压掉时 A2 保持满电平 0.5 | `mixer.rs` 单测 `ducking_lowers_the_music_while_a1_speaks`、`a_muted_or_unsoloed_duck_target_lets_the_music_back_up` |
| 混音 speed=2（440 Hz → 880 Hz） | 0.4 s 内正过零点 352 ± 6；0.5 s 后静音 | `mixer.rs` 单测 |
| 人声增强（合成 1 kHz/2 kHz 人声突发 + 噪声底） | 静音段噪声衰减 > 10 dB；人声段保留 > −4 dB；`rest = original − voice` 误差 < 1e-5；polished true peak ≤ −1 dBTP；50 Hz 嗡声衰减 > 12 dB；安静尾段相对响段被下行扩展器衰减 > 2.5 dB | `enhance.rs` 单测（明确标注为降噪替代，非 Apple Voice Isolation） |
| 刮擦（80 ms 片段） | 2560 帧发声、第 96 帧满增益、尾帧 1/160、随后静音；流式与一次性 3000 帧结果完全一致；NaN/±Inf/±1e300/负时间不 panic | `scrub.rs` 单测 |

## 3. 导出端到端证据

### 3.1 主证据：−14 LUFS + 竖屏 9:16 mp4

命令（可复现）：`CARGO_JOBS=2 scripts/p2-audio-evidence.sh`

素材：`.media/demo/sintel-snow.mp4`（854×480，9 s，含音轨 → V1/A1，A1 片段带
Clearer Voice EQ）+ `.media/music.m4a`（A2，gain −6 dB，1.5 s easeIn 淡入，
duck under A1 −6 dB）。项目 854×480，`--lufs -14 --shape vertical --height 480`。

结果（`export.json`）：`before_lufs = -15.2658`，`before_true_peak_dbtp =
+4.6413`（EQ/混合后峰值远超 0 dBFS），决定启用限幅：`gain_db = 2.0272`、
`limit_db = -1.5`、`normalized = true`；DSP 归一化后
`after_lufs = -14.0111 LUFS`、`after_true_peak_dbtp = -1.4999 dBTP`；
`frames = 432000`（9 s × 48 kHz）；`strategy = Reencode { video_encoder:
"h264_videotoolbox" }`，导出耗时 1.26 s（debug 构建）。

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
（要求 ±1 LU）；文件 true peak **−1.0 dBFS**，即**紧贴 −1 dBTP 边界**：DSP
端以 −1.5 dBTP 为上限（与原版 `Exporter.ceiling` 的取舍一致），AAC 编码器
过冲 0.5 dB 后落到 −1.0 dBFS；验收按「≤ −1 dBTP（边界，编码后 AAC 过冲至
−1.0 dBFS）」如实记录。输出画面 **480×854**（9:16 竖屏），h264 + aac
48 kHz 立体声，时长 9.0 s。证据 mp4 为 `loudness_vertical.mp4`（约 678 KB）。

### 3.2 端到端测试（`crates/editroom-export/tests/audio_export.rs`，9 个全过）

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
   计划/`-c:a`；`true_peak_db` 非法（0.5/NaN/Inf/1e9）报 `Unsupported`；
   muted 轨片段跳过、不解码，其 EQ/voiceIsolation 不再触发 notes 或限幅。
4. `mute_solo_and_duck_change_the_exported_loudness`：真实导出 3 个 mp4，
   比较 DSP 测得的混音前响度：仅静音 A2 使响度下降约 3 LU（两等幅正弦之和
   −3.0 LU，实测在 −3.6…−2.4）；独奏 A2 与静音 A2 相差 <0.2 LU；A2 在 A1
   下压 −12 dB 使响度下降 −3.4…−2.0 LU（理论 −2.74 LU）。
5. `mov_mkv_and_webm_containers_export_with_the_right_codecs`：MOV
   （mov, h264/aac）、MKV（matroska, h264/aac）、WebM（webm, vp9/opus）各
   导出并 ffprobe 断言编码/尺寸/时长（1.5 s ±0.12 s）；机器缺编码器时打印
   skip 原因（本机全部真实跑通）。
6. `loudness_target_on_a_silent_mix_continues_unnormalised`：纯静音音轨 +
   −14 LUFS 目标：导出成功、`normalized=false`、`gain_db=0`、`after=None`，
   无残留文件。
7. `pure_audio_timeline_exports_as_black_video_plus_audio`：纯音频时间线
   导出为 320×240 黑场 h264 + aac，notes 与滤镜图含黑场说明。
8. `video_frames_use_global_rounding_and_clip_relative_fades`：1.65 s /
   3×0.55 s 片段帧数 17+16+17=50（而非 17×3=51），fade 锚定 clip.start/end
   （`setpts=PTS+0.55/TB,fade=t=in:st=0.55:d=0.2` 等）。
9. `failure_and_cancel_leave_no_side_wav_or_output`：WAV 已写后 ffmpeg
   失败、以及预取消路径都不留 `.editroom-side-*` 与输出文件。

### 3.3 单元/集成测试

- `cargo test -p editroom-audio`：**52 passed**（`eq` 7、`fade` 5、
  `meter` 4、`limiter` 6、`loudness` 6、`beat` 6、`enhance` 6、
  `scrub` 3、`mixer` 9、lib doc 0）。
- `cargo test -p editroom-export`：**17 unit + 9 `audio_export` +
  7 `export_run` + 26 `plan` + 1 doctest** 全过（原有 `plan`/`export_run`
  未回归；`plan` 新增 libopenh264 回退与拒绝 libx264 两个用例）。
- `cargo test -p editroom-media --lib`：34 passed（含 2 个 `stereo_tests`）。
- 门禁退出码见 §4。

## 4. 门禁

干净树（HEAD `602bfad`；`git status --porcelain` 为空，留档见
`docs/evidence/p2/audio/git-status-before-gates.txt`）上运行
`CARGO_JOBS=2 LOG_DIR=docs/evidence/p2/audio/gates scripts/gates.sh`：

| gate | exit | 耗时 | 命令 |
| --- | ---: | ---: | --- |
| build | 0 | 46s | `cargo build --workspace -j 2` |
| test | 0 | 80s | `cargo test --workspace -j 2` |
| clippy | 0 | 1s | `cargo clippy --workspace --all-targets -j 2 -- -D warnings` |
| fmt | 0 | 1s | `cargo fmt --all -- --check` |
| build-evidence | 0 | 33s | `cargo build -p editroom-app --features evidence -j 2` |
| clippy-evidence | 0 | 4s | `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` |
| api-snapshot | 0 | 0s | `scripts/api-snapshot.sh --check` |
| dup-ledger | 0 | 0s | `python3 scripts/dup-ledger.py --check` |
| dup-selftest | 0 | 0s | `python3 scripts/dup-ledger.py --selftest` |
| smoke | 0 | 13s | `scripts/smoke.sh` |

summary 开头：`gates @ 2026-12-18 14:44:07 +0800 · HEAD 602bfad ·
uncommitted files: 0`；结尾：`summary: build=0 test=0 clippy=0 fmt=0
build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0
dup-selftest=0 smoke=0` / `GATES GREEN`。逐条日志与 `summary.txt` 在
`docs/evidence/p2/audio/gates/`（本次门禁运行会重写这些日志，随后与本节
一并提交；最终 HEAD 仅比 602bfad 多这些证据文档改动）。`scripts/
p2-audio-evidence.sh` 在修复后重跑通过（export exit=0、ffprobe exit=0、
ebur128 exit=0，新证据见 §3.1）。

## 5. 未验证项 / 已知差异 / 剩余风险

1. **仅本机 macOS（Apple Silicon, macOS 27.2, FFmpeg 8.1 Homebrew）验证**；
   Linux/Windows 未运行（无机器）——`editroom-audio` 为纯 Rust 跨平台代码，
   但未经这两平台编译/运行。Windows 的 `rename` 覆盖回退（`AlreadyExists →
   remove+rename`，非原子）也未实机验证；正式实现应使用 `ReplaceFileW`。
2. **变速保音高未实现**：混音器与导出对 `speed != 1` 用线性插值重采样
   （音高随速度变化，tape 模式），原版用 `.spectral`/`.timeDomain` 保音高；
   已在导出 notes 与本文档注明，未接入 ffmpeg `atempo` 或 WSOLA。
3. **Voice Isolation 是跨平台降噪替代，不是 Apple `AUSoundIsolation`**：
   中置声道谱减 + 近似固定 5 段 EQ 链润色 + 压缩/下行扩展/限幅；仅在合成
   人声+噪声上验证噪声衰减、保留率与安静尾段扩展衰减，未在真实人声/多说话
   人录音上与 Apple 原版做听感或指标对比。
4. **节拍检测仅在合成 120/90 BPM 轨上验证**（BPM、间隔、拍点相位）；没有
   真实歌曲语料；纯稳态单音会因无 onset 返回 None（比原版更保守），节拍
   时间相对原 onset 存在固定相位滞后（合成轨约 0.1–0.36 s，取决于起音形状）。
5. **响度只支持 48 kHz**（与原版混音/测量口径一致）；其它采样率应先重采样。
   混音过短/过静音时按原版跳过归一化继续导出（`normalized=false`）。
6. **reframe 仅验证尺寸、滤镜图与裁剪数学**，未做导出帧像素与 Compositor
   预览逐像素比对（视频合成器属 video-render 工作流）。视频 fade 曲线在
   导出中按线性 opacity 处理（ffmpeg `fade` 无曲线选项；非默认曲线会在
   plan notes 写明），音频 fade 曲线完整生效。
7. **AAC 编码后续 true peak 过冲**：DSP 端 −1.5 dBTP 上限在编码后实测
   −1.0 dBFS（紧贴 −1 dBTP 边界）；更高码率/不同编码器可能略有差异。
8. **App/播放器接线未改**：`editroom-app`/`editroom-editor` 仍调用
   `plan()`/`export()`（旧路径），新的混音器/EQ/电平表/刮擦 DSP 已作为库
   提供并有测试，但 UI 检查器与播放器侧的接线属 Wave 2 `ui-parity`，本分支
   未修改其他 crate 源码。
9. **WebM/MKV 容器依赖本机 ffmpeg 编码器**（libvpx-vp9/libopus）；不具备时
   `plan_with` 返回 `Unsupported` 说明缺少的编码器，不静默降级。软件 H.264
   回退为 BSD 许可的 `libopenh264`（仅 `libx264` 可用时明确 `Unsupported`；
   `libopenh264` 路径未在本机实测——本机有 VideoToolbox 与 libx264，未装
   libopenh264，仅以 fake ffmpeg 的 `-encoders` 列表做了计划单测）。
10. **纯音频时间线**：`plan_with` 没有 WAV 容器，纯音频时间线导出为整段
    黑场视频 + 音频（任何支持的视频容器）；如需 WAV 输出应走播放器/后续
    工作流。
11. **长工程内存**：`render_audio` 把可听片段解码后的 PCM 全部放入内存
    （48 kHz 立体声 f32 约 384 KB/s；1 分钟约 23 MB），mixer 只给可听轨与
    duck 参考轨分配缓冲（约每轨 384 KB/s）并 `take` 复用，长工程内存随
    「时长 × 可听轨数」线性增长，未做流式分块；未做长工程压测。
12. 新增依赖仅 `rustfft = "=6.4.1"`（MIT；传递依赖 num-complex、num-integer、
    num-traits、primal-check、strength_reduce、transpose、autocfg 均为宽松
    许可，已入 `Cargo.lock`）；`editroom-export` 新增依赖 `editroom-audio`
    与 `editroom-media`（后者使导出测试/库动态链接系统 LGPL FFmpeg 解码库，
    与播放器同一许可边界；命令行 ffmpeg 仍是独立进程）。

## 6. 复用结论（写前检索）

| 能力 | 既有实现 / 候选 | 结论 |
| --- | --- | --- |
| 音频解码与重采样 | `crates/editroom-media/src/audio.rs:46` `decode_audio` + `AudioStream`（FFmpeg 解码 + swresample）| **复用**：新增 `decode_audio_stereo`（`:88`）只做声道适配（复用 `convert_channels`），导出与混音不重造解码器/重采样器 |
| 声道布局适配 | `crates/editroom-media/src/audio.rs` `convert_channels` | **复用** |
| FFmpeg 探测 / 编码器探测 | `crates/editroom-export/src/ffmpeg.rs` `ffprobe` / `encoders` / `locate_ffmpeg` | **复用**（`plan_with` 通过 `encoders` 选容器编码器） |
| 导出进程管理、进度、取消、临时文件原子替换 | `crates/editroom-export/src/run.rs` `export` 既有 `Guard`/temp/rename 流程 | **复用**：只增加 `SideGuard` 清理渲染 WAV 与占位符替换 |
| 导出原有 API | `crates/editroom-export/src/plan.rs` `plan` / `reencode` / `stream_copy` | **保留兼容**：`plan()` 行为不变；`plan_with` 新增并行路径（共用 `video_segments`/`in_range`/`GLOBALS` 等 helper） |
| 工程模型 / 字段 | `crates/editroom-project` 的 `Clip`（`gain_db`/`fade_in`/`fade_out`/`speed`）与 `other` JSON（`eq`、`fadeInCurve`、`fadeOutCurve`、`voiceIsolation`）、`Track.duck_under`/`duck_db` | **复用只读解析**，不改 project crate（并行工作流边界）；写回仍由原版兼容 JSON 驱动 |
| FFT | 仓库无既有 FFT 实现；`rustfft 6.4.1`（MIT）已在本地 cargo 缓存/锁文件解析 | **引入固定版本依赖**，不自写 FFT（节拍 STFT 与增强 STFT 共用） |
| EQ / 限幅 / R128 / 节拍 / 增强 / 刮擦 | 仓库中无既有实现（仅有原版 Swift 对照 `EqualizerFilter.swift` 等） | 在 `editroom-audio` 单一事实源实现；`dup-ledger.py --check` 无未登记近似重复，无需新增 `docs/DUPLICATES.tsv` 行 |
| 播放期混音 | `crates/editroom-media/src/mix.rs` `mix_segment`（`TimelineClip`、`Duration` 窗口、播放线程调用） | **不合并**：它服务播放器每窗口的简单增益混音（无 eq/fade/duck 模型字段）；新多轨 DSP 混音器在 `editroom-audio::mixer` 供导出/离线使用，二者职责不同（播放器接线属 Wave 2），未复制为两份全功能混音器 |
| 测试夹具 | `crates/editroom-export/tests/common/mod.rs`（`gen_video`/`gen_audio`/`case_dir`/`probe`/`run_ffmpeg`） | **复用**（新增夹具只在测试文件里） |
