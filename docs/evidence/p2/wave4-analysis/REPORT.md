# Wave 4 route A — 分析收尾 REPORT

> 分支 `team/analysis-parity4`（基线 main `6b4c2c2`）；worktree
> `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/analysis4`。
> 改动仅在 `crates/editroom-analysis/**`（未改 `src/tags.rs` 的
> `kill_process_group`，只把 `static_path_identity` 改为 `pub(crate)`）、
> `scripts/analysis-*`、`docs/api/PUBLIC-API.md`（快照重新生成）与本目录。
> `crates/editroom-settings` **未改**（没有新增 `analysis.*` 键；
> `analysis.whisperTimeoutSecs` 语义扩展，`docs/SETTINGS.md` 建议文字见
> `FULL-PARITY-NOTES.md`）。模型权重、工具、venv、音频/视频夹具只在
> `/Volumes/DataExt/tmp/`，不入库；仓库里没有 `*.bin`/`*.onnx`/`*.wav`/图片夹具。
> 给 Leader 的回填建议（§10 / SETTINGS.md / §11）在 `FULL-PARITY-NOTES.md`。

## 0. 结论速览

| 任务 | 状态 | 关键证据 |
| --- | --- | --- |
| 1 流式抽音频 + 墙钟超时 | ✅ 60 s 窗口流式 WAV（内存与时长无关），`analysis.whisperTimeoutSecs` 成为整次调用（抽音频 + CLI）的墙钟预算；60 min 峰值 RSS 38 MB（旧 367 MB） | `extract-bench.txt`、`src/whisper_cli.rs`、新增单测 7 个 |
| 2 更多模型 + 第二种 flavor | ✅ whisper.cpp base.en/small/large-v3-turbo-q5_0/large-v3-turbo，第二种 flavor `ctranslate2` 实跑（whisper-ctranslate2 0.5.9 + CT2 small；**预设 `--model` 改为 `--model_directory`**）；6 个片段（英/中/英长/中英混说/噪声）× 3 次运行 | `model-bench.txt`、`model-bench.tsv` |
| 3 CLIP 标签集与评估 | ✅ 标签 38 → 87（对照原版 Vision 别名表 + 视频检索词），分组 softmax + 阈值 content 0.20 / attribute 0.40；30 图标注集：micro F1 0.68 / macro 0.49 / top-1 0.80；`analysis.taggerUrl` 用真实回环 CLIP 服务实跑（含关服降级） | `clip-eval.json/.txt`、`clip-labels/ground-truth.json`、`tagger-url.txt` |
| 4 降级体验复查 + README | ✅ 新路径的错误信息/缓存/降级补测试；README 更新；flake 循环与门禁见 §7 | §5、§7 |

## 1. 机器、会话与外部资产

- 机器：Darwin 27.2.0 arm64，Apple M4，10 核，16 GiB；会话**锁屏**（CLI/ML 基准不需要屏幕）。
- 运行期负载：本轮其他路线（ui4/export4/render4…）在同一台机器上并行构建与跑测试，
  `uptime` 的 load average 在 4.9–15.7 之间波动；每个基准批次的起始负载记在
  `model-bench.txt` / `extract-bench.txt` 里。**RTF/冷启动时间是带并发负载的数字**
  （取 3 次的最小/中位/最大，最小值为最接近空闲的观测）；RSS 与 WER/CER 不受负载影响。
- 基准运行 HEAD：见各 `*.txt` 的 `head:` 行（代码提交 `8c6bfd0`…`63da05c` 之后）。

| 外部资产 | 路径 | 体积 | sha256 | 许可 |
| --- | --- | ---: | --- | --- |
| whisper-cli（Wave 3 已有） | `/Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli` | 845 464 B | `89fb23ab…5385eb` | MIT（whisper.cpp 1.9.6-dev） |
| ggml base.en / small（Wave 3 已有） | `/Volumes/DataExt/tmp/models/whisper/` | 141 MiB / 465 MiB | `a03779c8…` / `1be3a9b2…` | MIT（OpenAI Whisper 权重） |
| ggml large-v3-turbo-q5_0 | `/Volumes/DataExt/tmp/models/whisper/ggml-large-v3-turbo-q5_0.bin` | 574 041 195 B | `394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2` | 同上 |
| ggml large-v3-turbo（f16） | `/Volumes/DataExt/tmp/models/whisper/ggml-large-v3-turbo.bin` | 1 624 555 275 B | `1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69` | 同上 |
| CTranslate2 small（faster-whisper 格式） | `/Volumes/DataExt/tmp/analysis-bench/models-ct2/small/`（`model.bin` 483 546 902 B + config/tokenizer/vocabulary） | 486 MB | `model.bin` sha256 `3e305921506d8872816023e4c273e75d2419fb89b24da97b4fe7bce14170d671` | MIT（Systran/faster-whisper-small，CT2 转换） |
| Python venv（faster-whisper） | `/Volumes/DataExt/tmp/analysis-bench/fw-venv` | — | — | faster-whisper 1.2.1 MIT、whisper-ctranslate2 0.5.9 MIT、ctranslate2 4.9.4 MIT、PyAV BSD-3 等 |
| CLIP ViT-B/32 ONNX + tokenizer（Wave 3 已有）+ clip-venv | `/Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32`、`analysis-bench/clip-venv` | 150 MB / 131 MB | `0898a3fa…` / `f7f3b7af…` | Xenova/clip-vit-base-patch32 MIT |
| 生成夹具（长片、混说、噪声、照片、视频） | `/Volumes/DataExt/tmp/analysis-bench/media/` | 见 `fixtures-wave4.txt` | 逐文件 sha256 在 `fixtures-wave4.txt` | 生成物 |

下载渠道说明（如实记录）：本机直连 `huggingface.co` 超时（`curl: (28) Connection timed out`），
ggml 权重经 `hf-mirror.com` 下载（该镜像会限速，large-v3-turbo f16 后半段 ~20–70 KB/s）；
CT2 small 的 `model.bin` 通过 HF API 取 LFS sha256 校验，经 `modelscope.cn` 镜像下载（hf 镜像
限速严重，`huggingface_hub` 的 `.incomplete` 停在 0 字节）。每个文件的最终 sha256 与
HuggingFace 模型库的 LFS oid 一致。PyPI 可达，`pip install faster-whisper whisper-ctranslate2`
装在外盘 venv（Python 3.14.7）。**未下载 medium / medium-q5_0**（hf 镜像速度不允许，理由见 §6）。
CIFAR-10 外部数据集尝试过（`cs.toronto.edu`），实测 ~7 KB/s，放弃（未做物体类召回评估，见 §6）。

## 2. 任务 1 — 流式抽音频 + 墙钟超时

### 2.1 实现（`crates/editroom-analysis/src/whisper_cli.rs`）

- 旧：`extract_audio_input` 调 `editroom_media::decode_audio(path, 0, duration+250ms, 16000)`
  把整段解到 `Vec<f32>`，再拼出一个 `Vec<u8>` WAV 一次性 `std::fs::write`。
- 新：按 **60 s 源时长窗口** 循环 `editroom_media::decode_audio(path, from, to, 16000)`，
  逐窗口把多声道平均成单声道 i16 写入 `work_dir/audio.wav`（`StreamingWav`）：
  开头写 44 字节头，结束时 seek 回 4 / 40 改写 RIFF 与 data 大小。每个窗口前检查
  墙钟截止时间；窗口首样本时间取自 `Pcm::start`（有损 seek 会早/晚一帧），比已写位置
  晚则补零静音、早则不回退（时间轴不漂移）；超过 4 小时上限在第 N 个窗口上按真实帧数
  报 `invalid input`（与旧行为一致）。未知时长（probe 报 0）最多解到 4 小时，遇空窗口即停。
- 超时：`transcribe` 入口 `deadline = started + timeout`，抽音频用同一个 deadline（超时返回
  `AnalysisError::Timeout { provider: "whisper-cli audio extraction", after_secs: 配置值 }`，
  不启 CLI），之后 CLI 只拿到 `deadline - now` 的剩余预算；CLI 超时错误里报告的秒数改回
  **配置的预算**（不是剩余量），并改写为 `provider whisper-cli timed out after N s and was stopped`。
  `analysis.whisperTimeoutSecs` **复用**，没有新增设置键。
- 顺带修的两个降级缺陷：
  - `Duration::from_secs_f64(1e300)` 在配置解析里会 panic（`from_sources` 只过滤了
    `is_finite() && > 0`）→ 现在超过 30 天或非法值一律回退默认 300 s（`MAX_WHISPER_TIMEOUT_SECS`，
    新增 `pub const`，API 快照已重生成）。
  - `{after_secs:.1}` 把 0.01 s 打成 `0.0 s`（Wave 3 §6.12）→ 小于 10 s 用两位小数。
- 复用了 `editroom_media::probe`（`crates/editroom-media/src/probe.rs:101`）与
  `editroom_media::decode_audio`（`crates/editroom-media/src/audio.rs:46`），没有新增 FFmpeg 调用
  或外部 `ffmpeg` 进程，没有新依赖。
- **不复用** `editroom-export/src/audio.rs:328 write_wav_f32`：那是整段 f32 的内存写入器、
  走 export 方向依赖（analysis 的产品依赖里不能引 export，且会保留整段缓冲——正是要消除的）；
  `StreamingWav`（~90 行，带大小回填）留在 `whisper_cli.rs` 私有。dup-ledger rc=0。

### 2.2 长片源实测（`scripts/analysis-extract-bench.sh` → `extract-bench.txt`）

夹具：`long_30m.mp4`（1800.0 s，7 646 735 B，160×90@2fps + 循环语音 32 kbps 单声道 AAC）、
`long_60m.mp4`（3600.0 s，15 285 458 B）。走 `real_models` + 设置文件（`analysis.whisperBin`
指向假 CLI：只记录收到的 WAV 并写最小 JSON），`cold_ms` 即抽音频耗时，RSS 取
`/usr/bin/time -l` 的 `maximum resident set size`（real_models 及其子进程的最大值）。
旧二进制：Wave 3 的 `analysis3d-8f4c5950/debug/examples/real_models`（提交 `9862841`，
提取代码与 main 相同）。

| 运行 | 源 | 峰值 RSS | wall（time -p） | provider cold_ms | 结果 |
| --- | --- | ---: | ---: | ---: | --- |
| 新 `new-30m` | 30 min | 27 852 800 B（26.6 MiB） | 0.95 s | 619.6 | ready，WAV 57 602 092 B |
| 旧 `old-30m` | 30 min | 193 970 176 B（185.0 MiB） | 0.64 s | 607.8 | ready，WAV 57 600 044 B |
| 新 `new-60m` | 60 min | 38 141 952 B（36.4 MiB） | 1.29 s | 1 254.1 | ready，WAV 115 202 092 B |
| 旧 `old-60m` | 60 min | 368 443 392 B（351.4 MiB） | 1.30 s | 1 267.7 | ready，WAV 115 200 044 B |
| 新 `new-60m-timeout`（timeout 0.6 s） | 60 min | 35 700 736 B（34.0 MiB） | 1.28 s | — | **failed**：`provider whisper-cli audio extraction timed out after 0.60 s and was stopped` |
| `ffmpeg` CLI 参照（60 min → 16 kHz 单声道 WAV → /dev/null） | 60 min | — | 0.68 s | — | exit 0 |

（`extract-bench.txt` 为最终代码 `63da05c` 之后的二进制重跑，负载 load 11.7；首轮测量
load 12–15 时 RSS 32/38 MB、wall 0.93/1.84 s，结论一致。）

- 内存与时长无关：30 min → 60 min 旧路径 +175 MB（线性），新路径 +6 MB（窗口恒定 60 s，
  多出的部分是进程/缓存噪声；每窗口 16 kHz×1 ch×4 B×60 s = 3.8 MB 级）。60 min 从 350 MiB
  降到 36 MiB（约 1/10）。
- 耗时与旧路径持平（新 cold 1 254 ms vs 旧 1 268 ms，60 窗口的 open+seek 开销在噪声内）；
  比 `ffmpeg` CLI 全量解一次（0.68 s）慢 ~0.6 s，属于每 60 s 重开容器的代价，换来内存有界。
- WAV 帧数：新 60 min = 115 202 092 B − 44 = 57 601 024 帧（3600.064 s），旧 = 57 600 000 帧
  （3600.000 s）：每窗口重采样收尾多 ≤1 帧×60 窗口 = 0.064 s/h，对 10 ms 级时间戳无影响。
- `new-60m-timeout` 的 `cold_ms` 缺失是因为 real_models 输出 `failed`；两次（cold+warm）
  各被 0.6 s 预算停住，wall 1.28 s 与预算相符。
- 负载提示：测量时 load average 4.9–15.7（其他路线并行），wall 数值偏保守；RSS 不受影响。
- 端到端：`long_30m.mp4` 经真 whisper.cpp base.en 转写（`real_models`，走流式抽取 + 默认 300 s
  预算）→ `cold_ms 46 141`（RTF 0.0256）、329 段 / 4 924 词、`warm_ms 1.5`、峰值 RSS 682 MB
  （whisper-cli 在 30 min 音频上的水位），文本为循环的英文参考句，证明抽取出的 30 min WAV 可被
  whisper.cpp 正常读取。

### 2.3 测试（`crates/editroom-analysis/src/whisper_cli.rs`、`src/config.rs`）

新增 7 个单测（`cargo test -p editroom-analysis`：lib 64 passed）：
- `streaming_extraction_patches_the_wav_header_and_keeps_window_boundaries`：3 s 8 kHz WAV 存成
  `.mov`，1 s 窗口抽取 → RIFF/data 大小回填、帧数 48000±400、每秒中段电平符号正确（三秒
  +/−/+），窗口边界两侧符号正确（无错位/重复）。
- `streaming_extraction_downmixes_stereo_to_mono`：反相立体声抵消到 ~0、同相保持 +0.5。
- `extraction_timeout_is_reported_and_no_cli_starts`：已过期 deadline 直接 `Timeout{provider:
  "whisper-cli audio extraction", after_secs: 300}`；`timeout = 0` 时假 CLI 从未启动（计数文件为空）。
- `the_timeout_budget_is_shared_between_extraction_and_the_cli`：0.6 s 预算、假 CLI `sleep 10`、
  可探测的 `.mov` → 抽音频完成后 CLI 拿到剩余预算被杀，`provider == "whisper-cli"`，
  `after_secs == 0.6`，总耗时 < 5 s。
- `ctranslate2_preset_passes_the_model_directory`、`ctranslate2_model_directory_is_accepted_and_identified`
  （目录被 `status()` 接受、whisper.cpp 仍拒绝目录、目录内文件变化改变缓存版本）。
- `out_of_range_timeouts_fall_back_to_the_default`（0/负数/NaN/inf/1e300 → 默认；600 → 600 s；
  30 天边界接受）。

## 3. 任务 2 — 更多真实模型与第二种 flavor（`scripts/analysis-model-bench.sh` → `model-bench.txt/.tsv`）

### 3.1 模型与下载

| 模型 | 格式/flavor | 体积 | sha256 |
| --- | --- | ---: | --- |
| `ggml-base.en.bin` | whisper.cpp，英文专用 | 147 964 211 B | `a03779c8…`（Wave 3 已有） |
| `ggml-small.bin` | whisper.cpp，多语 | 487 601 967 B | `1be3a9b2…`（Wave 3 已有） |
| `ggml-large-v3-turbo-q5_0.bin` | whisper.cpp，**新下载**，q5_0 量化 | 574 041 195 B | `39422170…55ffa7e2` |
| `ggml-large-v3-turbo.bin` | whisper.cpp，**新下载**，f16 | 1 624 555 275 B | `1fc70f77…b7e8e2bc69` |
| CT2 `small`（`model.bin` 等 4 个文件） | ctranslate2（whisper-ctranslate2 0.5.9 + faster-whisper 1.2.1） | 486 213 701 B | `model.bin` `3e305921…4170d671`；目录拼接 `dad81d5a…` |

全部在外盘 `/Volumes/DataExt/tmp/models/whisper/` 与 `analysis-bench/models-ct2/small/`，
sha256 与 HuggingFace 模型库 LFS oid 一致（`hf-mirror.com` API / 清单）。venv 在
`analysis-bench/fw-venv`（Python 3.14.7：faster-whisper 1.2.1、whisper-ctranslate2 0.5.9、
ctranslate2 4.9.4、PyAV 18.1.1、tokenizers 0.23.3、onnxruntime 1.32.0、numpy 2.5.5）。
`medium`/`medium-q5_0` 试下但 hf 镜像把速度压到 ~20–100 KB/s（114 MB / 539 MB 后放弃，已删残文件）。

### 3.2 第二种 flavor 的实测发现与修复

- whisper-ctranslate2 0.5.9 的 `--model` 是 argparse **choices（模型名列表）**，
  `--model /path/to/model-dir` 直接报 `invalid choice`；本地 CTranslate2 目录要用
  `--model_directory <dir>`（源码 `whisper_ctranslate2/whisper_ctranslate2.py:192-199`）。
  Wave 3 的 `CliFlavor::CTranslate2` 预设传的是 `--model {model}`——**从未对真 CLI 跑过，
  实际不可用**。本路改为 `--model_directory {model}`，`status()` 与缓存版本接受并哈希模型
  **目录**（`tags::static_path_identity`，≤2 层、排序、≤64 项）；`whisperFlavor` 不写时由
  `--help` 里的 “CTranslate2” 自动判为 `CTranslate2`（实跑确认 `flavor=Some(CTranslate2)`）。
- `openai-whisper` 预设未实跑（`pip install openai-whisper` 需拉 torch，且该 CLI 的 `--model`
  同样只收名字）：README 已写明其用法限制（`whisperModel` 指向缓存的 `.pt` 作身份 +
  `whisperArgs` 完整模板），**未验证**。

### 3.3 片段（`scripts/analysis-bench-fixtures.sh`，`fixtures-wave4.txt`）

| 片段 | 时长 | 内容 / 参考 | 备注 |
| --- | ---: | --- | --- |
| `speech_en.wav` | 16.454 s | Samantha 读英文段（45 词，Wave 3 同文本） | 同一段人工造句 |
| `speech_en_long.wav` | 61.916 s | Samantha 读 ~197 词英文长段 | WER 样本更大 |
| `speech_en_noisy.wav` | 16.454 s | `speech_en` + 粉噪（整体 RMS 比语音低 10 dB；实测 speech −18.34 dBFS、noise −28.34 dBFS、混合 −18.33 dBFS） | 带噪声 |
| `speech_zh.wav` | 15.087 s | Tingting 读中文段（59 字） | |
| `speech_zh_noisy.wav` | 15.087 s | `speech_zh` + 粉噪 10 dB SNR | 带噪声 |
| `speech_mixed.wav` | 15.050 s | **中英混说**：Samantha/Tingting 交替 5 句（英-中-英-中-英，句间 0.4 s 静音） | 参考：`This meeting is about the quarterly report. 我们先看一下销售额的数据。 The numbers look better than last quarter. 但是成本也增加了不少，我们需要小心。 Let's move on to the next slide.` |

### 3.4 结果（3 次运行；provider 路径 `real_models` 冷启动，含进程启动/模型加载/推理/解析；load 7.4–9.6）

| flavor / 模型 | RTF（全部片段，min–max） | en 16 s WER | en 长段 WER | en 噪声 WER | zh CER | zh 噪声 CER | 中英混说 CER | 峰值 RSS（MiB） |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| whisper.cpp base.en | 0.035–0.154 | 0.0444 | 0.0203 | 0.0444 | 4.136（英文专模型，无意义） | 2.661 | 0.2276 | 375–414 |
| whisper.cpp small | 0.074–0.162 | 0.0222 | 0.0203 | 0.0222 | 0.0000 | 0.0000 | 0.5772 | 806–887 |
| whisper.cpp large-v3-turbo-q5_0 | 0.159–0.547 | **0.0000** | 0.0152 | **0.0000** | **0.0000** | **0.0000** | **0.0000** | 775–880 |
| whisper.cpp large-v3-turbo（f16） | 0.185–0.624 | **0.0000** | 0.0152 | **0.0000** | **0.0000** | **0.0000** | **0.0000** | 1809–1891 |
| ctranslate2 small（whisper-ctranslate2） | 0.258–0.551 | 0.0222 | 0.0152 | 0.0222 | 0.3220* | 0.0000 | 0.5772 | 814–1017 |

每格是 3 次运行中一致的值（误差计数在 `model-bench.tsv` 的 `counts` 列；例如 small/en
`S=0 D=1 I=0`，turbo 长段 `S=2 D=0 I=1`）。冷启动（cold_ms）范围：base.en 524–2 327 ms、
small 1 377–5 292 ms、turbo-q5_0 3 015–10 217 ms、turbo f16 4 360–13 424 ms、
ctranslate2 small 4 244–20 179 ms（同一模型内差异来自片段时长与并发负载；逐项 min/中位/max
见 `model-bench.txt`，每个批次的 load 也记录在案）。

- **量化 vs f16**：`large-v3-turbo-q5_0` 与 f16 的 WER/CER 逐片段完全相同，RSS 845 MiB → 1.87 GiB
  （约 2.2×），冷启动更快（load 0.2–0.5 s vs 2.0–2.2 s），encode 也快（turbo q5 的 encode 在
  并发负载下 1.8–7.1 s，f16 1.5–5.7 s；q5 权重更小、内存带宽更省）。本机 16 GB 推荐 q5_0。
- **噪声**：10 dB SNR 粉噪对 small 及以上基本无影响（small en 0.0444→0.0222 反而少一个错；
  zh CER 0.0000；turbo 全部 0.0000）；base.en 的 zh 噪声 CER 2.66 是英文专模型输出英文词句。
- **中英混说**：`-l auto` 下 small/base.en/CT2 都判成 `zh`，**只转写中文句子、整句丢掉英文**
  （参考 123 字符，删 71 → CER 0.5772/0.2276）；turbo-q5_0 与 turbo f16 两种都完整转出 5 句
  （CER 0.0000）。这是 whisper 单语言解码的固有限制（按段切语言或分次转写才能让 small 级模型
  处理混说，本路未改产品行为，只记录）。
- ***CT2 small 的 zh CER 0.3220 = 19 个繁体/简体字形差异**（输出“今天天氣很好，我們一起去公園…
  轉寫結果”，与参考同词不同字形），噪声 zh 那次又输出简体（CER 0.0000）；识别本身与
  whisper.cpp small 等价。en 侧 `cashed`（S=1）与 Wave 3 记录一致。
- **第二种 flavor 的本机代价**：ctranslate2 在 macOS 上只有 CPU 后端（无 Metal），small 的
  RTF 0.26–0.55 vs whisper.cpp small（Metal）0.07–0.16，RSS 814–1017 MiB vs 806–887 MiB；
  冷启动含 Python 解释器 + 模型加载（4.2–20 s）。结论：本机优先 whisper.cpp/Metal；
  ctranslate2 作为可选 flavor 可用（预设已修好），在无 Metal 的 Linux/Windows 上意义更大。
- 直接 `whisper-cli` 运行的内部计时（`model-bench.txt` 下半表）：turbo 的 `decode` 恒为 0，
  解码时间在 `batchd`（batched decoder），en_long 上 turbo-q5 `encode 7.1 s / batchd 2.0 s`，
  small `encode 0.9 s / batchd 2.7 s`；load 时间 q5 0.2–0.5 s、f16 2.0–2.2 s、small 0.2–0.27 s。
- whisper.cpp 版本 1.9.6-dev（`89fb23ab…`），Metal（`use gpu = 1`，`ggml_metal_library_init`），
  默认 4 线程；所有运行均在并发负载 load 7.4–9.6 下完成（ui4 的 app 渲染 + export4 的测试），
  RTF 偏保守。

## 4. 任务 3 — CLIP 标签集、评估与 `analysis.taggerUrl` 实跑

### 4.1 标签集（`scripts/analysis-clip-tagger.py`，`LABEL_SET_VERSION = wave4.2`）

- 旧：固定 38 个 prompt，全局 softmax，阈值 0.04（未校准）。
- 新：**87 个 prompt**。按原版 `Editroom/Engine/SceneTags.swift:77-206` 的别名表键名（原版
  Vision `VNClassifyImageRequest` 的词汇表：`cityscape`、`automobile`、`foliage`、`people`、
  `sunset sunrise`、`night sky`、`park`、`forest`、`mountain`、`lake`、`river`、`ocean`、`beach`、
  `snow`、`waterfall`、`street`、`building`、`food`、`dog`、`cat`、`bicycle`、`boat`、`aircraft`、
  `train`、`crowd`、`wedding`、`celebration`、`concert`、`sport`、`soccer`、`basketball`、
  `dancing`、`cycling`、`hiking`、`swimming`、`surfing`、`skiing`、`camping`、`microphone`、
  `musical instrument`、`laptop`…）补齐场景/人物与活动/动物与车辆/物体，加上视频检索常见的
  颜色与光线（`red`…`grey`、`pink`、`black and white`、`dark`、`bright`、`colorful`）与
  `text`/`logo`/`abstract`（共 87：场景 26、人物/活动 20、动物/车辆/物体 24、`abstract`/`text`/`logo` 3、颜色 10、光线 4；内容组 73 + 属性组 14）。
  原版有但 CLIP 无法可靠看到的情绪/人脸类（`smiles`、`laughter`、`excitement`、人脸识别）未加入。
- 评分改为**两组 softmax**（内容组 73 个：scene/object/person/abstract/text/logo；属性组 14 个：
  colour/light）：全局 softmax 下强内容标签会把颜色挤掉（例：`chroma_blue.jpg` 的 `blue`
  全局 0.035、分组后 0.59；`hello_blue.jpg` 的 `blue` 0.15 → 0.84）。同一 softmax 分母里
  内容与颜色互斥，不适合作为“同时成立”的多标签。
- **单图单次 ONNX 调用**（修复实测到的批组成依赖）：量化 ONNX 图对激活做整张量动态量化，
  同一张图在不同 batch 组成下余弦差最大 ~0.011（0.3184 vs 0.3071），导致 CLI、评估脚本、
  HTTP 服务结果不完全一致；改为逐张 `session.run` 后三者一致（抽检 4 图完全相同）。
- 阈值改为评估推荐值：`--threshold`（内容）**0.20**，`--attribute-threshold`（颜色/光线）**0.40**，
  `--top` 仍 8；`--dump-scores` 输出每帧每标签的 grouped/probability/cosine 分数。
- 颜色/光线 prompt 改写更直接（`a red image`、`a white image`、`a very dark, underexposed photo`…）：
  旧 prompt（`a photo that is mostly white and bright`）下纯白图 top-3 是 grey/pink/purple，
  `white` 召回 0；改写后 `white` 只在 2 个图上仍未过阈值（见 §6）。

### 4.2 标注集与评估（`scripts/analysis-clip-eval.py` → `clip-eval.json/.txt`）

- 标注集 `clip-labels/ground-truth.json`（入库，30 项，单标注者 = 本路）：20 张 macOS
  Desktop Pictures 缩略图（`sips` 转 640 px JPEG，**图片不入库**，脚本按需生成：
  `the_beach`、`the_cliffs`、`the_desert`、`the_lake`、`peak`、`bigsur_*`、`catalina_*`、
  `chroma_*`、`grid_green`、`hello_*`、`motion_blue`、`solar_gradients`）+ 10 张合成图
  （8 个纯色、蓝→橙渐变、白底文字截图，Pillow 生成）。标签只取标签集内的词；抽象/艺术壁纸
  （`the_*`/`monterey`）没有纳入以免标注歧义。
- 指标（`(图, 标签)` 对）：micro/macro P/R/F1、每图平均标签数、至少命中一个真值的比例、top-1
  （全局 softmax 的 argmax 是否在真值内）。三种评分规则同一批分数上扫描：
  `probability`（全局 softmax）、`cosine`（逐标签余弦）、`grouped`（两组 softmax，内容阈值 ×
  属性阈值 7×9 网格）。
- 结果（30 图，87 标签）：

| 规则 | 阈值 | micro P | micro R | micro F1 | macro F1 | 标签/图 | 命中率 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| probability（全局 softmax，旧口径） | 0.04（旧默认） | 0.4524 | 0.717 | 0.5547 | 0.2942 | 2.80 | 0.9667 |
| probability | 0.12（该规则最优） | 0.8108 | 0.566 | 0.6667 | 0.439 | 1.23 | 0.8667 |
| cosine | 0.27（该规则最优） | 0.6944 | 0.4717 | 0.5618 | 0.362 | 1.20 | 0.600 |
| **grouped（采用，新默认）** | **内容 0.20 / 属性 0.40** | **0.7234** | **0.6415** | **0.680** | **0.4915** | **1.57** | **0.8333** |
| grouped | 内容 0.20 / 属性 0.35 | 0.6731 | 0.6604 | 0.6667 | 0.4701 | 1.73 | 0.8333 |
| grouped | 内容 0.20 / 属性 0.30 | 0.6481 | 0.6604 | 0.6542 | 0.4366 | 1.80 | 0.8333 |
| grouped | 内容 0.20 / 属性 0.50 | 0.7209 | 0.5849 | 0.6458 | 0.4562 | 1.43 | 0.8333 |

  推荐值即全部候选里 micro F1 最高点（`clip-eval.json.recommended_mode = grouped`，
  `recommended_threshold = 0.2`，`recommended_attribute_threshold = 0.4`）；top-1 0.80。
  完整扫描表（probability 14 档、cosine 24 档、grouped 63 档）与逐标签表在 `clip-eval.txt`。
  与旧口径对比：同一 `probability ≥ 0.04` 阈值在新 87 标签下 micro F1 0.555、2.80 标签/图
  （旧 38 标签 0.04 的 3.17 标签/图是另一标签集，不可直接相减）；采用分组后 micro F1 0.680、
  每图 1.57 个标签、命中率 0.833（0.9667 → 0.8333 是因为 `solid_black`/`solid_white` 两张纯色图
  的分组颜色分仍未过 0.40，见下）。
- 逐标签（grouped 0.20/0.40，TP/FP/FN）：`abstract` 8/5/0（P 0.62 R 1.0）、`ocean` 6/1/3
  （P 0.86 R 0.67）、`blue` 5/0/0、`mountain` 3/1/0、`dark` 2/1/4、`green`/`yellow` 各 2/0/0、
  `text` 1/1/0、`colorful` 1/0/1、`orange`/`purple`/`red`/`street` 各 1/0/0 或 1/0/1；
  漏检（FN>0 且 TP=0）：`white`（2）、`bright`（3）、`sunset sunrise`（2）、`forest`、`snow`、`black` 各 1。
  颜色/光线类靠分组 softmax 才召回（`blue` 从全局 0.40 → 1.00）；`dark`/`bright`/`white`/
  `sunset sunrise` 仍是弱项（光照与日落与强场景标签共存，CLIP prompt 难分开）。
- CLI 与评估一致性：抽检 `chroma_blue`/`solid_white`/`peak`/`catalina_sunset` 四张图，
  `analysis-clip-tagger.py` 输出标签集合与 `clip-eval.json` 的 `predicted` 完全相同。

### 4.3 `analysis.taggerUrl` 真实回环服务契约测试（`scripts/analysis-tagger-url-check.sh` → `tagger-url.txt`）

- 新脚本 `scripts/analysis-clip-tagger-server.py`：`ThreadingHTTPServer`，仅接受回环绑定
  （`127.0.0.1`/`localhost`/`::1`，其他 host 启动即拒绝 exit 2），模型与 87 条文本嵌入启动时
  加载一次；`POST` 任意路径按既有 `ExternalCmdTagger::http` 契约读
  `{"path","duration","times","frames"}` 回 `{"tags":[...]}`（`Content-Length` + `Connection: close`），
  `GET` 为健康检查；请求体上限 64 KB；stdout 为空、诊断只写 stderr；`--port 0` 自动选端口
  （脚本从 stderr 的 ready 行读端口，避免“刚释放端口保持关闭”竞态）。
- 实跑（`--port 0` 起服务 → 设置文件 `analysis.taggerUrl` → `real_models --no-transcripts`
  7 个素材：4 张图 + `slideshow.mp4` + `speech_video.mp4` + `speech_en.wav`）：
  - `REAL_ANALYSIS tagger available=true provider=http-tagger(http://127.0.0.1:54116/tag)`；
  - 4 张图各 1–2 个标签（`coast.jpg` ocean 0.31 / colorful 0.31；`mountain.jpg` mountain 0.73；
    `night.jpg` blue 0.81 / ocean 0.29；`sunset.jpg` dark 0.39 / ocean 0.37）；`slideshow.mp4`
    6 帧 5 标签（mountain 0.54@2.50/3.50 …）；`speech_video.mp4` 1 标签；`speech_en.wav`（纯音频）
    0 标签、exit 0；每素材 cold 0.9–8.9 s（负载 8 下 6 帧视频；模型已常驻，单帧 ~1 s 仍偏慢，
    见 §6）、warm 命中缓存 0.05–0.10 ms；
  - 搜索：`ocean` 命中 5（全为 tags:ocean）、`mountain` 命中 2（tags:mountain 0.73 + 文件名）、
    `blue` 命中 2（tags:blue 0.81 / 0.21）；`degraded=false`；
  - 关服后同一设置：`Outcome::Failed`，`io error: connect 127.0.0.1:54116: Connection refused (os error 61)`，
    搜索不崩，`real_models` 仍 exit 0；`tagger-url-check` 最终 exit 0。
- server 日志：13 次 POST 均 200，0 次 4xx/5xx；stdout 0 字节。

## 5. 任务 4 — 降级体验复查

新路径（流式抽取、墙钟预算、CTranslate2 模型目录、分组 CLIP、真实 HTTP 服务）下的错误信息、
缓存失效与降级：

| 情形 | 观察 | 覆盖 |
| --- | --- | --- |
| 抽音频超预算 | `Outcome::Failed`；`provider whisper-cli audio extraction timed out after 0.60 s and was stopped`；stderr 另有 `audio extraction of <path> exceeded the 0.6 s wall-clock limit (analysis.whisperTimeoutSecs) at <N> s of source`；不启 CLI；未写缓存 | 单测 + `extract-bench.txt`（`new-60m-timeout`） |
| 预算在抽音频后耗尽 | `provider whisper-cli timed out after <配置预算> s and was stopped`（报告配置值而非剩余值） | 单测 `the_timeout_budget_...` |
| 超 4 小时源 | `invalid input: <path> is ... s long; whisper.cpp audio extraction is limited to 240 minutes`（未知时长在第 N 窗口按真实帧数报同样措辞） | 既有 `extraction_duration_limit_is_reported_clearly` |
| 无音轨 | `invalid input: <path> has no audio stream to transcribe`（不变） | 既有 + Wave 3 证据 |
| 超时设置非法 | 0 / 负数 / NaN / inf / 1e300 → 默认 300 s（旧代码 `1e300` 会 panic）；>30 天回退 | 新单测 `out_of_range_timeouts_fall_back_to_the_default` |
| CTranslate2 模型目录缺失 | `available=false`，`whisper model file not found: <dir> (for the CTranslate2 flavour pass the model directory holding model.bin)` | 新单测 |
| CTranslate2 CLI 读不到音频 / 运行异常 | whisper-ctranslate2 对单文件异常 `continue` 并 exit 0（无输出文件）→ `provider whisper-cli failed: whisper CLI produced no transcript output (looked for <stem>.json, ...; stderr: ...)` | 既有 `exit_zero_without_usable_output_fails_cleanly`（同一路径） |
| 缓存失效 | 模型/参数/语言/CLI 变化照旧换键；CTranslate2 目录内容（≤2 层、排序、≤64 项）进版本哈希，目录内 `model.bin` 变化换键（单测）；流式抽取不改解析形状，版本保持 `whisper-cli/v3/…`，旧缓存仍有效 | 新单测 + 既有 |
| CLIP 标签器升级 | 脚本文件本身被 `ExternalCmdTagger` 版本哈希（size/mtime），阈值/标签集变化自动换缓存键；`source` 字段带同一 provider 名 | 既有 `tagger_version_follows_static_script_and_model_directory_identity` |
| CLIP 服务不可达 | `Outcome::Failed`：`io error: connect 127.0.0.1:<port>: Connection refused (os error 61)`，搜索不崩 | `tagger-url.txt` down 段 |
| CLIP 纯音频 / 无视频流 | `{"tags":[]}` exit 0（不变；HTTP 服务同样 0 帧 200） | 既有 3 个夹具测试 + `tagger-url.txt` |
| MCP / App 展示 | MCP `get_transcript` 把 `Failed` 映射成 `Couldn't hear what's said in <name>: <error>`（`crates/editroom-mcp/src/analysis.rs:293-296`），App 显示 `Transcription: <status>`（`crates/editroom-app/src/panels.rs:169`）——新文案直接可读，未改 app/MCP | 读代码核对 |
| 失败不落缓存 | `TranscriptStore::transcribe`/`TagStore::tag` 只在 `Ok` 时写缓存（`src/store.rs`），新超时路径走 `Err` | 既有代码路径 |

README（`crates/editroom-analysis/README.md`）已同步：Input formats（流式抽取、4 h 上限与 460 MB
工作目录、超时语义）、Caching（CTranslate2 目录身份、版本不升的理由）、Failure/degradation 表、
CLIP 标签集/分组评分/阈值/评估/HTTP 服务、Verification harnesses（新增 5 个脚本）。

## 6. 未验证 / 限制（如实记录）

1. **medium 系列未测**：`ggml-medium-q5_0.bin` 试下但 hf 镜像限速到 ~20–100 KB/s（114 MB 后放弃）；
   更大模型只有 `large-v3-turbo-q5_0` 与 `large-v3-turbo`（f16）两个（满足“至少 2 个更大的模型”）。
   16 GB 机器上 turbo f16 峰值 RSS 1.9 GB，可用但不如 q5_0（同准确率、845 MiB）。
2. **openai-whisper flavor 未实跑**：需拉 torch；该 CLI 的 `--model` 同样只收模型名，预设
   `--model {model}` 对“路径型 `analysis.whisperModel`”同样会被 argparse 拒绝——用法限制写进了
   README（用 `analysis.whisperArgs` 模板 + `.pt` 路径作身份），但**没有真跑验证**。
3. **中英混说对 small 级模型不可用**：`-l auto` 只转写中文句、英文句整句丢失（CER 0.5772）；
   只有 large-v3-turbo 系列完整转出（CER 0.0000）。产品层未做分段/多次转写，只在报告中记录。
4. **CLIP 标注集小且单标注者**（30 图：20 张 macOS 壁纸 + 10 张合成）：壁纸偏风景/抽象，
   没有人物、动物、车辆、食物、动作类样本，因此 87 标签里那 60 多个**没有评估数据**；
   per-label 数字只覆盖出现过的 23 个标签。CIFAR-10 外部数据集尝试下载 ~7 KB/s 放弃，
   物体类召回未评。阈值推荐（0.20/0.40）是在这 30 图上的 micro F1 最优，**换域（人物/物体视频）
   可能偏离**；标注文本与生成脚本入库，图片可按 `ground-truth.json` 的 `source` 复现
   （macOS Desktop Pictures 名称随系统版本可能变化，缺失项会被脚本跳过并列为 skipped）。
5. **CLIP 弱项**：`dark`（R 0.33）、`bright`（0，3 个真值全漏）、`white`（0，纯白图 top 颜色是
   grey）、`black`、`sunset sunrise`（0，被 ocean 压住）、`forest`、`snow` 在 0.20/0.40 下漏检
   多；`abstract` 精确率 0.62（5 个误报，含纯色图）。光照/日落这类“与场景共存”的标签在单组
   softmax 里仍天然竞争，彻底解决需要多标签独立阈值（cosine 阈值实测 F1 0.56，更差）或
   训练过的多标签头。
6. **CLIP HTTP 服务单帧延迟**：模型常驻后 4 张单图 ~0.9–1.2 s/请求、6 帧视频 ~8.6–8.9 s/请求，
   均在 load 8 左右的并发负载下测得（每帧一次 ONNX run）；空闲时单图流程冷启动 1.9–2.8 s
   （Wave 3 记录）。没有做常驻服务的批量/线程调优；`ThreadingHTTPServer` 并发请求时
   onnxruntime 线程池会争用，未压测。
7. **`analysis.whisperTimeoutSecs` 语义变化**：从“CLI 运行超时”变为“整次调用墙钟预算”，
   长片源用户若原来卡着 CLI 时间设的预算，现在要加上抽音频时间（60 min 约 1.3 s，4 h 约
   5 s）。已写入 README 与 `FULL-PARITY-NOTES.md` 的 SETTINGS 建议；`docs/SETTINGS.md` 由
   路线 U 拥有，**未改**。
8. **App 搜索面板接线、MCP 端到端**：`crates/editroom-app` 搜索面板的 tagger 状态仍硬编码
   unavailable（路线 U 负责），MCP `search_media` 的真实标签搜索未在本路重跑；本路的 HTTP
   实跑走的是 `real_models` + `ExternalCmdTagger::http` 代码路径。
9. **性能数字带并发负载**：模型基准与抽取基准运行期间同一台机器在跑 ui4/export4 的构建与
   测试（load 4.9–15.7）。RTF/冷启动取 3 次 min/中位/max；RSS 与 WER/CER 不受影响。若要作为
   空闲基线引用，需在机器空闲时用 `scripts/analysis-model-bench.sh` 重跑（脚本开箱即用，
   命令见 §3/§7）。
10. **锁屏会话**：本路全是 CLI/ML 基准，不依赖屏幕刷新；没有涉及 GUI 截图。
11. **`extract-bench` 的“旧二进制”** 是 Wave 3 的 `9862841` 构建，比 main 少的只是 `1022285`
    （标点 token 并入前词）与 `15717f0`（kill argv 纯函数化），提取代码与 main 相同。

## 7. 命令与门禁（本路执行）

```sh
# 自检门禁（worktree 外盘 target，-j 2）
cargo fmt --all -- --check                                             # rc=0
cargo clippy -p editroom-analysis -p editroom-settings --all-targets -j 2 -- -D warnings   # rc=0
cargo test -p editroom-analysis -j 2                                   # rc=0；102 passed（lib 64 + clip_tagger 3 + config_sources 7
                                                                       #  + contact_sheet 7 + format_matrix 1 + tagger_provider 10 + transcript_provider 10）
scripts/api-snapshot.sh --check                                        # rc=0（新 pub const MAX_WHISPER_TIMEOUT_SECS、pub(crate) static_path_identity 已重生成）
python3 scripts/dup-ledger.py --check                                  # rc=0（no unlisted duplicates）

# flake 循环（scripts/test-flake-hunt.sh，--runs 100）
#   editroom_analysis lib 二进制（64 tests）：runs=100 failed_runs=0 verdict stable（64 s）
#   clip_tagger（3 tests）：runs=100 failed_runs=0 verdict stable（22 s）
#   config_sources（7 tests）：runs=100 failed_runs=0 verdict stable
# 日志：/Volumes/DataExt/tmp/analysis-bench/wave4/flake-hunt.log（外盘）

# 基准/实跑（均从外盘夹具与设置文件出发；每个脚本自带退出码，见各自 *.txt/log）
scripts/analysis-bench-fixtures.sh                                     # exit 0
scripts/analysis-extract-bench.sh                                      # exit 0（extract-bench.txt）
scripts/analysis-model-bench.sh --no-build --runs 3 --model base.en=… --model small=… \
    --model large-v3-turbo-q5_0=… --model large-v3-turbo=… \
    --ct2 small=/Volumes/DataExt/tmp/analysis-bench/models-ct2/small   # exit 0（114 次运行）
scripts/analysis-tagger-url-check.sh --no-build                        # exit 0（tagger-url.txt）
/Volumes/DataExt/tmp/analysis-bench/clip-venv/bin/python scripts/analysis-clip-eval.py \
    --model-dir /Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32 \
    --ground-truth docs/evidence/p2/wave4-analysis/clip-labels/ground-truth.json \
    --media-dir /Volumes/DataExt/tmp/analysis-bench/clip-eval \
    --out docs/evidence/p2/wave4-analysis/clip-eval.json               # exit 0（clip-eval.txt）
```

未在本路运行 workspace 级 `scripts/gates.sh`（按派工：workspace 构建/测试前需抢
`/Volumes/DataExt/tmp/wave3-heavy.lock`，由 Leader 在合并前统一跑；本路只有第一次构建
`cargo build -p editroom-analysis --all-targets -j 2` 持锁 2m39s，之后均为包级增量命令）。

外盘占用（本轮新增）：ggml large-v3-turbo-q5_0 574 MB + large-v3-turbo 1.62 GB +
CT2 small 486 MB + fw-venv、夹具（`long_30m/60m` 共 23 MB、speech 片段 ~4 MB）、
CLIP 评估图 2.6 MB、缓存与输出 < 1 GB；仓库内新增证据文件约 0.6 MB（文本/JSON）。
