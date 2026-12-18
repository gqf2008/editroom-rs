# Wave 3 C — 长工程（1 h）导出内存与 export 补齐证据

> 分支 `team/mcp3c`；原始输出：`docs/evidence/p2/wave3-mcp-export/raw.log`（由脚本直接写出，本报告数字逐项摘自该文件）。
> 复现命令：

```bash
cargo build -p editroom-mcp -j 2
python3 scripts/mcp-long-export.py \
  --bin "$CARGO_TARGET_DIR/debug/editroom-mcp" \
  --work /Volumes/DataExt/tmp/mcp3c-long-export \
  --log docs/evidence/p2/wave3-mcp-export/raw.log
```

## 1. 机器与口径

- 机器：macOS 27.2.1 arm64 (Apple Silicon)，10 CPU，16 GB 内存（`raw.log` 头）。
- 负载：运行期间 `load_average` 9.88 → 9.59（同机其它成员的并行构建，见 `raw.log` 的 `load_average_start/end`）。
  因此**耗时是并发负载下的墙钟数字**；RSS 不受 CPU 争用影响。
- 工具：`scripts/mcp-long-export.py`；起真实 `editroom-mcp --http <room> --port 0`，走 MCP Streamable HTTP
  调用 `export`（`wait: true`），每 20 ms 用 `ps -o rss= -p <server pid>` 采样服务进程 RSS，取峰值。
- 口径：`baseline_rss_mib` 是 initialize 后、导出前的服务进程 RSS；`peak_rss_mib` 是导出全过程中采到的最大值；
  `delta_rss_mib = peak - baseline`。`MiB = KiB / 1024`，含 `editroom-mcp` 服务进程本身（不含 ffmpeg 子进程的 RSS）。
- 视频用例：1 h **时间线**（3600 s，3 条 solid 视频轨叠加，64×36，**fps 1** → 3600 帧），组成导出 `include_audio: false`。
  缩放依据：composed export 逐帧流式渲染/送入 ffmpeg，单帧缓冲只取决于输出画幅（与时长无关），所以帧数按 30→1 fps 缩小 30×；
  这里验证的是「1 h 时长的时间线上内存不随时长增长」，不是 1080p30 的耗时基准。
- 音频用例：8 kHz 单声道 WAV 音调铺到 1 或 2 条音频轨，`format: "audio"`（MCP 的 WAV 导出，走 `editroom-export` 的
  DSP 混音 + 响度/限幅），分别 60 s/1 轨、300 s/1 轨、300 s/2 轨。完整 1 h 多轨音频导出**未运行**：
  300 s/2 轨已实测 666.2 MiB 增量并线性外推到 ~8 GB，在 16 GB 机器 + 并行成员构建下运行有 OOM 风险；
  缩放依据见 §3 的两点测量（60→300 s 比例与 1→2 轨比例）。

## 2. 结果（原文见 `raw.log`）

| 用例 | 时间线 | 轨 | 基线 RSS | 峰值 RSS | 增量 | 耗时 | 产物 / ffprobe |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `video-1h-3tracks` | 3600 s (64×36 @1fps, 3600 帧) | 3 video | 10.1 MiB | 11.4 MiB | **+1.2 MiB** | 1.88 s | 0.09 MiB mp4，ffprobe 3600.0 s，done |
| `audio-60s-1track` | 60 s | 1 audio | 10.2 MiB | 93.9 MiB | +83.7 MiB | 0.40 s | 21.97 MiB wav，ffprobe 60.0 s，done |
| `audio-300s-1track` | 300 s | 1 audio | 10.2 MiB | 401.5 MiB | +391.3 MiB | 1.75 s | 109.86 MiB wav，ffprobe 300.0 s，done |
| `audio-300s-2tracks` | 300 s | 2 audio | 10.2 MiB | 676.4 MiB | +666.2 MiB | 1.98 s | 109.86 MiB wav，ffprobe 300.0 s，done |

缩放读数（`SCALE_JSON` / `EXTRAPOLATE_JSON`）：

- 单轨 60 s → 300 s（5×）：增量 83.7 → 391.3 MiB，比值 **4.68**（接近线性 5×）。
- 300 s 单轨 → 双轨：391.3 → 666.2 MiB，比值 **1.70**（第二轨额外加了裁剪 PCM 与混音开销，仍随可听轨数线性增）。
- 双轨 300 s 外推：2.2207 MiB/s → **1 h 增量 ≈ 7994.4 MiB（~7.8 GiB），峰值 ≈ 8004.6 MiB（~7.8 GiB）**。

## 3. 结论

1. **`export` 已走合成导出且选项完整**：`engine.rs::tool_export` 调用 `Editor::start_composed_export`（渲染 IR + CPU 合成 +
   DSP 音频混音 + ffmpeg 编码），支持 `name / path / format(video|audio) / shape / height / codec / quality /
   include_audio / loudness / range_only / reframe_x / reframe_y / wait / overwrite / timeout_seconds`，返回 `settings` 回显；
   `format: "audio"` 用 `editroom-export` 的 `audio_render_plan + render_audio + write_wav_f32` 写 32-bit float WAV
   （含 `loudness_lufs / true_peak_dbtp`）。`codec: "hevc"` 明确报错（合成导出只允许 H.264 编码器：`h264_videotoolbox` →
   `libopenh264`，不链接 x265/x264）；`quality` 接受 `high|web` 但当前合成导出固定用编码器默认码控（不生效，已在 REPORT 限制项写明）。
   `scripts/mcp-smoke.sh` 323 checks PASS 覆盖了 WAV、命名导出、竖屏 range + `include_audio:false`、`wait:false` 后台导出与负向参数。
2. **1 h 多轨纯视频（无音频）合成导出内存受控**：3600 s × 3 条视频轨的时间线，峰值 RSS 11.4 MiB、增量 1.2 MiB，与时间线时长无关
   （逐帧流式，单帧缓冲只取决于输出尺寸）。耗时为 64×36@1fps 下的缩放数字，不能外推到 1080p30。
3. **带可听音频的长工程内存不受控（如实记录）**：DSP 音频混音在内存中保留每条裁剪 PCM、混音缓冲与归一化/测量副本，
   RSS 随「时长 × 可听轨数」线性增长（实测 60→300 s 比值 4.68，2 轨比 1 轨 1.7×；线性 PCM 本身 48 kHz 立体声 f32 为
   0.366 MiB/s/份 ≈ 1.29 GiB/1 h/份）。按实测外推 1 h 双轨音频导出增量 ≈ 7.8 GiB，**16 GB 机器上属于高风险**；
   因此本实验没有硬跑 1 h 多轨音频（见 §1 的缩放依据）。这与 `docs/REVIEW-P2.md` §4「长工程内存随 PCM 线性增长」一致，
   建议后续把 `render_audio` 改为分块流式混音 + 流式归一化/限幅（技术债，未在本路修）。

## 4. 未验证 / 限制

- 视频用例用 solid clip + 64×36@1 fps（3600 帧）避免解码器与编码耗时干扰；未测 1 h 真实 1080p30 素材的解码/合成耗时。
- 音频 1 h 多轨未实跑（原因见上）；外推基于 60 s/300 s 与 1/2 轨的线性关系，未考虑交换/压缩等系统干扰。
- ffmpeg 子进程 RSS 未计入（只计 `editroom-mcp` 服务进程）；对 64×36 视频可忽略，对长音频 WAV 的 ffprobe 也足够小。
- 时间数字在 `load_average ≈ 10` 的并行构建负载下测得，只作参考；RSS 结论不受此影响。
