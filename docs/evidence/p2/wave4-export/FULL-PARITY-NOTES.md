# Wave 4 X — FULL-PARITY / issues backfill notes

> 给 Leader 合并时回填用（本路不改 `docs/FULL-PARITY.md`、`docs/issues/README.md`）。
> 数字与证据见 `docs/evidence/p2/wave4-export/REPORT.md`；分支 `team/export-parity4`。

## `docs/issues/README.md` issue 9（长工程音频导出内存）

建议状态：**已修复（Wave 4 X，`team/export-parity4`；`docs/evidence/p2/wave4-export/REPORT.md`）**

- 渲染改为流式：未压缩 PCM 源按 10 s 窗口（50 ms 前后保护）解码并与整段解码逐位一致，压缩源（AAC/MP3/FLAC，中段 seek 非采样精确）与
  voice-isolation 片段仍整段解码（如实记录为限制）；`editroom-audio::StreamMixer` 分块混音 + 增量 activity tracker（0.4 s 前视）；
  中间混音在内存里最多 32 MiB，更长落临时文件（drop 即删）；`WavFileWriter` 流式写 WAV；归一化各轮（含 limiter 迭代）经 `AlignedLimiter` 重放中间混音。
- 对外签名：`render_audio` 保留（同签名，但现在是**流式渲染收集进 Vec**，不是旧整段实现）；新增 `render_audio_to` / `render_audio_wav` / `WavFileWriter` / `AudioSink` / `render_frames`。
  `editroom-export` 的 `run.rs`、`editroom-editor` 的合成导出与 `editroom-mcp` 的 `format: audio` 均改走 `render_audio_wav`。
- 等价性：`crates/editroom-export/tests/streaming_audio.rs` 在测试里保留 Wave 4 之前的整段实现 `legacy_render_audio`（取自 `6b4c2c2`），
  与新 `render_audio_to` **逐位一致**：>10 s 44.1 kHz 非对齐起点（跨窗口）、8 kHz 非对齐、speed 16、AAC、voice-isolation、目标响度/limiter 轮、
  不可测/静音/空工程；`editroom-audio` 内 `StreamMixer`/`LoudnessMeter`/`AlignedLimiter`/`normalize_plan_with` 各自对
  `mix_frames`/`measure`/`limit_aligned`/`normalize_plan` 逐位一致（含 EQ/duck/speed/fade/limiter）。两处 `EqualizerFilter` 修复改变了
  **相对于 Wave 4 之前 audio crate** 的结果（收尾后残余滤波、整帧边界 span 归属）——REPORT §2.1。
- 1 h 实测（`raw.log`，服务进程 RSS）：**1 h×2 轨 delta 62.7 MiB（峰值 73.0 MiB）**、300 s×2 轨 62.7 MiB（旧整段实现同计划 +666.2 MiB，外推 1 h ≈ 7.9 GiB）、
  1 h×1 轨 55.0 MiB、**1 h 2 视频+2 音频（A2 对 A1 duck）delta 63.8 MiB（峰值 74.0 MiB）**；输出 ebur128 独立实测 −14.0 LUFS / 真峰值 −13.3 dBFS（多轨 −12.6 dBFS）。
- 残余限制：① 压缩源/voice-isolation 片段仍整段解码（内存随这类片段时长增长）——根因是 `editroom-media` 的流式读取器
  `AudioStream`/`ClipAudioReader` 未公开；建议 `editroom-media` 增加公开的 span 读取器后把 `ClipSource` 的 `Whole` 分支也换成窗口解码。
  ② app 自己的合成导出路径（`crates/editroom-app/src/backend/export_composed.rs`，路线 U 的文件）仍调用 `render_audio` + `write_wav_f32`
  （`render_audio` 现在会把整份成品收集进 Vec，且溢出文件落系统 temp 目录=内盘），未改；改为 `render_audio_wav` 是一处小改动（需路线 U 或 Leader 决定）。
  ③ 溢出临时文件在 SIGKILL/断电时可能残留（无启动清理）。

## `docs/FULL-PARITY.md` §10 两行

建议替换：

- **长工程多轨音频导出内存**：`已修复（Wave 4 X，team/export-parity4）`：流式分块混音 + 10 s 窗口解码（PCM 源）+ 32 MiB 内存上限后落临时文件；
  1 h×2 轨实测峰值 73.0 MiB（delta 62.7）、1 h 1 轨 65.3/55.0、1 h 2 视频+2 音频合成导出峰值 74.0 MiB（delta 63.8）、ebur128 −14.0 LUFS / −13.3 dBFS（`p2/wave4-export/REPORT.md` §3）；
  压缩源/voice-isolation 片段仍整段解码 + app 面板路径未改（见上）。
- **MCP 导出/下载限制**：HEVC ✅（`hevc_videotoolbox`，mp4/mov/mkv，`hvc1`；无该编码器的机器明确报「HEVC export is not available」并说明原因，
  从不使用 GPL x265）；`quality` ✅（high/web → 码控：VideoToolbox `-q:v` 65/45（H.264）、65/50（HEVC），libopenh264 码率/上限按原版 0.2/0.085 bpp，
  AAC 256k/160k，`-g` = 2 s；`not_applied` 不再列 quality）；`format:"audio"` ✅ 后台作业（`wait:false`、`timeout_seconds`、`export_status`、取消，与视频同一套 job）；
  仍存：DNS 重绑定窗口、Windows `Sources.txt` 无 `O_NOFOLLOW`、真实外网 https 未实测。

## `docs/FULL-PARITY.md` §10「HDR / Log 源色彩管理」行

HDR 工程输出仍**不支持**（结论与最小可行路径见 REPORT §5：10-bit 管线 + HEVC Main10 + HLG/PQ 色彩标签；本机 `hevc_videotoolbox` 支持
`-profile:v main10 -pix_fmt p010le`，但 ffmpeg 8.1 下色彩标签要经 `hevc_metadata` bsf 才能写进码流/mp4）。

## 其他给 Leader 的提示

- `docs/evidence/p2/GATES-INDEX.md`（本路未改）可补一行：`wave4-export` — REPORT §6；`scripts/gates.sh` 与 `scripts/mcp-smoke.sh` 的最终结果由 Leader 合并后记录。
- 本路改了 `crates/editroom-render/src/lib.rs` 的 `pub use export::{...}` 一行（加 `RateControl`/`export_composed_with`，去掉 `select_encoder`），
  因为 `export.rs` 是清单内文件、`composed.rs` 需经 crate 根调用；`docs/api/PUBLIC-API.md` 已随之再生成。
