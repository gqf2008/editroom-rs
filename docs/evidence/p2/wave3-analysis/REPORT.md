# Wave 3 route D — 真实模型分析 REPORT

> 分支 `team/analysis3d`（基线 main `3d2bf04`）；改动仅限 `crates/editroom-analysis/**`、
> `crates/editroom-settings/src/keys.rs`（键文档）、`scripts/analysis-clip-tagger.py`、
> `scripts/analysis-real-bench.sh`、`docs/SETTINGS.md`、`docs/api/PUBLIC-API.md`（快照重新生成）与本目录证据。
> 模型权重、运行库、生成素材与缓存全部在外盘 `/Volumes/DataExt/tmp/**`，**不入库**；仓库内没有
> `*.bin` / `*.onnx` / `*.gguf` / `*.wav` 夹具（`git status` 只含小体积文本/JSON 证据；本目录约 430 KiB，其中
> `outputs/` 约 132 KiB）。本报告已按独立评审（ACCEPT WITH CHANGES）修订，修复记录见 §7。

## 0. 结论速览

| 任务 | 状态 | 关键证据 |
| --- | --- | --- |
| 1 配置收尾（`analysis.*` 设置、热加载、参数拼装） | ✅ `analysis.whisperArgs`/`taggerArgs` 语义修正（占位符按 provider 拆分）；`whisperLanguage` 进缓存版本；whisper.cpp 视频容器先抽音频；本机实跑（2 模型、英/中、视频）通过 | `crates/editroom-analysis/src/{config,tags,whisper_cli,transcript}.rs`、`tests/config_sources.rs`、`run-*.log` |
| 2 真实转写基准（WER/CER、RTF、内存、SRT/VTT/JSON） | ✅ base.en + small 对比；英文 WER 4.44% / 2.22%，中文 CER 0.00%；provider RTF 0.027–0.129；CLI peak RSS 342–851 MiB | 下表、`bench-summary.txt`、`bench-script.log`、`outputs/direct-*` |
| 3 内容搜索 / CLIP / 场景模型 | ✅ **真实 CLIP ViT-B/32 ONNX**（外盘下载、`scripts/analysis-clip-tagger.py`）打标 + 搜索；修复 CJK 分词/标点合并使中文查询与跨标点短语可命中 | `run-base.en-en.log` / `run-small-zh.log`、`outputs/clip-4images.log`、§3 |
| 4 降级体验（无模型/无二进制/模型缺失/超时/损坏/坏 tagger 模型） | ✅ 6 个降级场景实跑 exit 0、原因可读、搜索不崩、缓存正确；新增/既有测试 | §4、`run-degraded-*.log/json` |
| 5 证据与可复现脚本 | ✅ 本文、`machine.txt`、`fixtures.txt`、`bench-summary.txt`、`bench-script.log`（完整 stdout + 每条 exit + 最终 rc）、`scripts/analysis-real-bench.sh` | 本目录 |
| 6 FULL-PARITY 回填说明 | ✅ 见 `FULL-PARITY-NOTES.md`（未改 `docs/FULL-PARITY.md` checkbox 行） | 本目录 |

## 1. 机器、会话与外部资产

来源：`machine.txt`（基准运行时生成）。

- 时间：2026-12-18 22:05:22 +0800；基准运行 HEAD `9862841b4f290e2c0bb5b68203c56cd7b9f3b7f5`。`machine.txt` 的
  `worktree changes: 26 file(s)` 是本次运行正在重写的证据文件（run 日志/JSON/`outputs/` 等），不是源码改动。
- 机器：Darwin 27.2.0 arm64，Apple M4，10 核，16 GiB（17179869184 bytes），macOS 27.2.1（26B131）。
- 会话状态：**锁屏**（`CGSSessionScreenIsLocked: true`）。本路是 CLI/ML 基准，不依赖 display link；whisper.cpp 在锁屏下仍以 Metal（MTL0）运行成功。
- 工具链：rustc 1.100.0（0ef1bc386 2026-11-09），ffmpeg 8.1，Python 3.14.7，onnxruntime 1.32.0，tokenizers 1.0.0，numpy 2.4.6，whisper.cpp 1.9.6-dev。
- 运行方式：脚本先 `cargo build -p editroom-analysis --example real_models -j 2`（外盘 target `/Volumes/DataExt/tmp/cargo-targets/analysis3d-8f4c5950`，经 `scripts/lib/target-dir.sh` 计算，未动 main 的 target），构建结束后再依次跑基准；基准期间本路没有并发编译。单次运行，未做多次取均值（波动见 §2.4）。

| 外部资产 | 路径 | 体积 | sha256 | 许可 |
| --- | --- | ---: | --- | --- |
| whisper-cli 二进制 | `/Volumes/DataExt/tmp/tools/whisper.cpp/build/bin/whisper-cli` | 845 464 B（源码/构建目录 94M） | `89fb23abde21695528f68d6f8140747386e14357fb357217af3ffcfcde5385eb` | whisper.cpp MIT |
| whisper 模型 base.en | `/Volumes/DataExt/tmp/models/whisper/ggml-base.en.bin` | 147 964 211 B（141 MiB） | `a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002` | MIT（OpenAI Whisper 权重，ggml 转换） |
| whisper 模型 small | `/Volumes/DataExt/tmp/models/whisper/ggml-small.bin` | 487 601 967 B（465 MiB） | `1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b` | 同上 |
| CLIP ViT-B/32 量化 ONNX | `/Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32/onnx/model_quantized.onnx` | 153 695 702 B（146.6 MiB） | `0898a3facfdb27f0a041e57649b4989cfd094e4a0040d6ae75ed69917dfc7328` | HF `Xenova/clip-vit-base-patch32` 标注 license `mit`（revision `6b7c523703ae26e39be4b03774966f8571c7f523`） |
| CLIP tokenizer | `.../clip-vit-base-patch32/tokenizer.json` | 2 224 119 B | `f7f3b7af117d467b58374797691a6438d3e6b9e9cef800dfd5dced7f697a90cd` | 同上 |
| Python 运行库 venv | `/Volumes/DataExt/tmp/analysis-bench/clip-venv` | 131M | —（onnxruntime 1.32.0、tokenizers 1.0.0、numpy 2.5.5 wheel 等） | onnxruntime MIT、tokenizers Apache-2.0、numpy BSD-3、Pillow HPND/MIT-CMU |
| 生成夹具 + 缓存 + 输出 | `/Volumes/DataExt/tmp/analysis-bench/{media,out,cache,settings,...}` | 171M（含 venv） | 逐文件见 `fixtures.txt` | 生成物，不入库 |

外盘体积清点（`machine.txt`）：`/Volumes/DataExt/tmp/tools` 94M；`/Volumes/DataExt/tmp/models` 757M（whisper 606M + clip 150M）；
`/Volumes/DataExt/tmp/analysis-bench` 171M（含 venv 131M）。whisper 两个模型的 sha256 与参考分发一致；CLIP 为**本次从
HuggingFace 在线下载**的量化权重（外盘此前只有 whisper 模型与 `fixtures/`，没有 CLIP/ONNX 权重）。

## 2. 配置收尾与真实转写基准

### 2.1 配置链路（任务 1）

- 开关只认设置文件：`analysis.whisperEnabled` / `analysis.taggerEnabled`（无 env 开关，既有测试 `enabled_switches_come_from_nowhere_but_the_settings_default`）。
  路径/命令/语言/超时/缓存目录走 `analysis.*`（`AnalysisConfig::from_settings`，`Origin::File` 优先）；对应的旧 `EDITROOM_*` 环境变量
  （`EDITROOM_WHISPER_BIN/MODEL/FLAVOR/LANGUAGE/TIMEOUT_SECS/ARGS`、`EDITROOM_TAGGER_CMD/ARGS/URL`、`EDITROOM_ANALYSIS_CACHE`）
  仍然保留为**兼容回退**，仅在设置键缺失时生效，不能当开关。基准的每一次运行都写 `settings-*.json`（仅 `analysis.*` 键）并用
  `EDITROOM_SETTINGS_PATH`（文档定义为**设置文件位置**，非行为开关）指向它，实际跑通的是 `AnalysisConfig::from_settings` →
  `WhisperCli::from_config` / `ExternalCmdTagger::from_config` 链路。
- `analysis.whisperArgs` / `analysis.taggerArgs`：文档写「额外参数」，原实现整体替换预设模板（会导致 `whisperArgs="-t 8"` 时丢掉 `-m/-f/-of/-ojf`）。
  现改为：**不含该 provider 的占位符** → 追加在预设/默认模板之后；**含占位符** → 作为完整模板替换（兼容旧 `EDITROOM_*_ARGS`）。
  占位符名单按 provider 拆分并与 `docs/SETTINGS.md` 一致：whisper 5 个（`{input}` `{model}` `{language}` `{output_dir}` `{output_base}`），
  tagger 4 个（`{input}` `{duration}` `{times}` `{frames}`）；taggerArgs 里写 `{model}` 不会被当成模板（负向测试覆盖）。
  `settings-base.en-args.json` 用 `"analysis.whisperArgs": "-t 8 -osrt"` 跑真实 whisper-cli 成功（exit 0，WER 0.0444）。
- `analysis.whisperFlavor`：本机 `whisper-cli` 未写 flavor 时由 `--help`/文件名判定为 `WhisperCpp`（日志 `flavor=Some(WhisperCpp)`）；
  三种 flavor 的 argv 预设（whisper.cpp `-m -f -l -of -ojf`；ctranslate2/openai `{input} --model ... --output_dir ... --output_format json --language ... --word_timestamps True`）
  由单测覆盖；**本机没有 ctranslate2/openai-whisper 可执行文件，未实跑**（见 §6）。
- `analysis.whisperLanguage` 之前未并入 provider version，改语言后缓存会继续返回旧语言转写；已把 `lang` 纳入 `compute_version`；
  provider 缓存版本现为 `whisper-cli/v3/...`（v2 用于 CJK 拆词，v3 用于标点并入前词后的解析形状变化）。
- **视频容器**：真实运行发现 whisper.cpp CLI 只解码 `wav/flac/mp3/ogg`（miniaudio），`.media` 这类 mp4/mov 全部失败。
  `WhisperCli` 对 whisper.cpp 的非原生扩展名先用 `editroom_media::probe` + `decode_audio`（FFmpeg）抽成 16 kHz 单声道 16-bit WAV
  到私有 work 目录再交给 CLI（时间戳与源音频对齐）。抽取有 **4 小时上限**（超限返回 `invalid input` 并打印 stderr 原因，解码后再按帧数复核），
  每次转写开始清理 `work/` 下超过 24 小时的残留目录（按 `<pid>-<nanos>-<counter>` 目录名或 mtime 判定，失败只写 stderr）；
  无音轨文件返回清晰 `invalid input: <path> has no audio stream to transcribe`。`speech_video.mp4`（h264+aac, 18.52s）因此转写成功。
- **CJK 分词与标点**：真实中文运行发现 whisper.cpp 中文 token 无前导空格，整句被并成 1 个 Word；且 ASCII `,` 作为独立 token
  会产生纯标点 Word 并切开短语。现：CJK token 按字/假名拆词；纯标点 token 并入前一个 Word（`current` 为空时并入 `words.last_mut()`
  并扩展 end）；`join_words` 对 CJK 相邻及夹在其间的 ASCII 标点不加空格；`word_units` 不产出纯标点单元（前导标点并入下一个词）；
  `tokens()` 逐 CJK 字符出 token 并忽略标点，跨标点短语（`很好我们`）可命中。真实 small-zh 输出 `text()` 为
  `今天天气很好,我们一起去公园散步吧。…`（59 个 Word，无纯标点 Word），`公园` / `语音转写` / `测试录音` 查询命中。
- 复用结论（AGENTS §8 写前检索）：
  - 复用 `editroom_media::probe`（`crates/editroom-media/src/probe.rs:101`）与 `editroom_media::decode_audio`
    （`crates/editroom-media/src/audio.rs:46`）做容器抽音频；不新增 FFmpeg 调用或外部 `ffmpeg` 进程。
  - 复用既有 `expand_placeholders`（`crates/editroom-analysis/src/tags.rs`）做单趟占位符展开；
    `WhisperCli::build_args`（`src/whisper_cli.rs`）、`ExternalCmdTagger::from_config_in`（`src/tags.rs`）扩展参数语义，未另起新 provider。
  - 复用 `TranscriptStore`/`TagStore`/`SearchIndex`/`WhisperCli`/`ExternalCmdTagger` 与 `parse_whisper_json`/`parse_srt`/`parse_vtt`；
    `sample_times`、缓存键、`Outcome` 形状未变；tagger 版本哈希扩展为包含静态文件/目录参数身份（wrapper 脚本、模型目录），见 §3。
  - `scripts/analysis-clip-tagger.py` 是新的外部工具包装（仓库内此前只有「`editroom-tagger` 约定名」，没有实现文件），不复制任何既有函数；
    `scripts/lib/target-dir.sh` 复用为外盘 target 计算。`scripts/dup-ledger.py --check` rc=0（无未登记重复）。

### 2.2 夹具

`fixtures.txt`（外盘，生成脚本可复现）：

| 夹具 | 来源 | 时长 | 大小 / sha256 前缀 |
| --- | --- | ---: | --- |
| `speech_en.wav` | `say -v Samantha` + ffmpeg 16k mono PCM；参考文本 `speech_en.ref.txt` = say 输入 | 16.454 s | 526 612 B / `86531c79…` |
| `speech_zh.wav` | `say -v "Tingting (中文（中国大陆）)"` + ffmpeg；参考文本 `speech_zh.ref.txt` | 15.087 s | 482 848 B / `35937bb6…` |
| `speech_video.mp4` | `coast.jpg` 静帧 + `speech_en.wav`（h264 yuv420p + aac） | 18.520 s | 318 502 B / `914af2e3…` |
| `slideshow.mp4` | `coast.jpg` 2s + `mountain.jpg` 2s + `sunset.jpg` 2s（h264，无音轨） | 6.000 s | 83 636 B / `9d60d7d9…` |
| `coast.jpg` / `mountain.jpg` / `night.jpg` / `sunset.jpg` | macOS `Desktop Pictures/.thumbnails/*.heic` 经 `sips` 转 JPEG（1024px） | — | `fixtures.txt` 有逐文件 sha256 |

### 2.3 真实转写结果（通过 `real_models` + 设置文件；final run @ `9862841`）

口径：`cold_ms` = `TranscriptStore::transcribe` 在**先删除缓存条目**后的一次完整调用墙钟（含 spawn whisper-cli、模型加载、解码、写缓存 JSON、读回解析；
视频还含 FFmpeg 抽音频）；`RTF = cold_ms / 1000 / 音频时长`；`warm_ms` = 同进程第二次调用命中磁盘缓存的读取耗时。
`WER/CER` 由 `real_models` 对 `<stem>.ref.txt` 计算：拉丁文本按小写词（保留撇号）做 Levenshtein；CJK 文本按**字母数字字符**做
Levenshtein（`real_models` `accuracy()` 的 `chars_of` 过滤掉标点，`S/D/I` = 替换/删除/插入）。

| 模型 | 语言 | 素材（时长） | cold_ms | RTF | warm_ms | 准确率（参考长度） |
| --- | --- | --- | ---: | ---: | ---: | --- |
| `ggml-base.en.bin` | en | `speech_en.wav`（16.454 s） | 836.8 | 0.0509 | 0.259 | **WER 0.0444**（S=1 D=1 I=0 / 45） |
| `ggml-small.bin` | en | `speech_en.wav`（16.454 s） | 1509.6 | 0.0917 | 0.062 | **WER 0.0222**（S=0 D=1 I=0 / 45） |
| `ggml-small.bin` | zh | `speech_zh.wav`（15.087 s） | 1943.5 | 0.1288 | 0.306 | **CER 0.0000**（S=0 D=0 I=0 / 59） |
| `ggml-base.en.bin` | en | `speech_video.mp4`（18.520 s，抽音频） | 506.7 | 0.0274 | 0.074 | —（无 ref 文件） |
| `ggml-small.bin` | en | `speech_video.mp4`（18.520 s，抽音频） | 1088.0 | 0.0587 | 0.055 | — |
| `ggml-base.en.bin`（`whisperArgs="-t 8 -osrt"`） | en | `speech_en.wav`（16.454 s） | 719.6 | 0.0437 | 0.062 | WER 0.0444（与无额外参数一致） |

- 错误明细：base.en 输出 `quick brown fox …`（句首 `The` 被删，D=1）且把 `cached` 写成 `cashed`（S=1）；small 英文仅同样丢掉句首
  `The`（D=1），其余完全一致。
- **CER 口径**：参考中文本含中文全角逗号/句号，whisper 输出为 ASCII `,` 与 `。`；CER 只统计 59 个字母数字字符（`chars_of` 过滤标点），
  因此标点差异**不计入**这 0.0000；若把标点算进去，两者会有若干标点替换（未测量，不声称标点完全一致）。
- small 中文 `Transcript::text()`（标点并入前词后）：`今天天气很好,我们一起去公园散步吧。本地语音转写可以保护隐私,转写结果会被缓存起来。第二次搜索几乎不需要等待。这是第四段测试录音。`
  `words=59`，无纯标点 Word（修复前是 61 个 Word、含独立的 `,`，显示为 `很好 , 我们`）。
- `speech_video.mp4` 与 `speech_en.wav` 文字相同但视频容器经抽取路径，转写文本与 WAV 一致（base.en 为逗号连写的 3 段，small 为 5 段）。
- 无音轨素材（`slideshow.mp4`、`coast.jpg`）不再交给 whisper-cli 报神秘错误，而是 `invalid input: … has no audio stream to transcribe`，
  `Outcome::Failed`，`real_models` 继续运行（exit 0），搜索与打标不受影响。

### 2.4 直接 whisper-cli 口径（`/usr/bin/time -l`，只量 CLI 进程）

命令：`/usr/bin/time -l whisper-cli -m <model> -f <wav> -l <lang> -of <base> -ojf -osrt -ovtt -otxt`（默认 4 线程；有 Metal MTL0）。

| 运行 | 时长 | wall_s | rtf_wall | max RSS（bytes → MiB） | peak footprint（bytes） | whisper 内部 load / encode / decode / total（s） |
| --- | ---: | ---: | ---: | --- | ---: | --- |
| base.en / en | 16.454 s | 0.790 | 0.0480 | 358 678 528（342.1 MiB） | 388 580 408 | 0.237 / 0.095 / 0.008 / 0.685 |
| small / en | 16.454 s | 1.680 | 0.1021 | 849 592 320（810.2 MiB） | 885 573 048 | 0.639 / 0.250 / 0.007 / 1.567 |
| small / zh | 15.087 s | 1.590 | 0.1054 | 892 043 264（850.7 MiB） | 883 934 648 | 0.341 / 0.260 / 0.007 / 1.450 |

- 口径差异：`real_models` 的 `cold_ms` 比直接 wall 多出 provider 开销（缓存键计算、进程管理、JSON 解析与缓存写入），数字不一致属口径不同；
  RSS 是 whisper-cli 单进程的 `maximum resident set size`（`/usr/bin/time -l`），不含 `real_models` 本身与（视频）抽出 WAV 的缓冲。
- 波动提示：多次运行观察到 `cold_ms` 约 base.en 635–1191 ms、small-en 1311–1763 ms、small-zh 1440–2171 ms（RTF 0.039–0.072 /
  0.080–0.107 / 0.095–0.144），RSS 变化较小（base.en 342–376 MiB、small 810–852 MiB）；应为共享机器负载/文件缓存所致，
  方向稳定（small 约慢 1.5–2×、RSS 约 2.2× base.en）。表中为最终提交的那次运行。
- 输出格式：`outputs/direct-base.en.{json,srt,vtt,txt}` 与 `outputs/direct-small*.{json,srt,vtt,txt}`（外加 `.stderr` 原始日志、`.metrics.txt`）。
  JSON 为 `-ojf` 全量（含 tokens，16 KB/16.8 KB），SRT/VTT 各 225–406 B（base.en SRT 3 条 cue；small-zh VTT 单条 00:00:00.000→00:00:15.000）。
  provider 解析优先读 `-ojf` JSON；SRT/VTT 回退解析由 `tests/transcript_provider.rs::srt_and_vtt_fallbacks_are_parsed` 与
  `src/whisper_cli.rs` 单测覆盖。

## 3. 内容搜索 / CLIP / 场景模型（任务 3）

- 既有接口：`ExternalCmdTagger`（命令 `analysis.taggerCmd` / 模板 `analysis.taggerArgs`，或 loopback HTTP `analysis.taggerUrl`）、
  `TagStore` 缓存、`SearchIndex::query`（`degraded` + reason）、`parse_tags_json`（`tags`/`labels`/`results`、`name`/`confidence`/`times`/`kind`/`source`）。
- 本机情况：`/Volumes/DataExt/tmp/models` 原先没有 CLIP/ONNX 权重，本机也没有 torch/onnxruntime/tokenizers。
  网络可用，故把 **真实 CLIP 模型**（`Xenova/clip-vit-base-patch32`，ViT-B/32，量化 ONNX 150 MB，MIT）下载到外盘
  `/Volumes/DataExt/tmp/models/clip/`，并用外盘 venv 装 `onnxruntime` + `tokenizers` + `numpy`（+ 系统 Pillow）。
  **未使用 Apple Vision、也不是 ffmpeg 启发式回退**：打标来自 CLIP 图像/文本联合嵌入（zero-shot 对 38 条固定 prompt 做 softmax）。
- 新脚本 `scripts/analysis-clip-tagger.py`：遵循默认 tagger 契约（`--input/--duration/--times/--frames` 加 `--model-dir`），
  图片直接标签；视频按请求时间点用 ffmpeg 抽帧（`-f image2pipe`，不落临时文件）。**错误契约（评审 P2-1）**：只有 ffprobe 确认无视频流
  的纯音频才输出 `{"tags":[]}` 并 exit 0；ffprobe 失败/不存在、或确认有视频流但抽不出任何帧时，stderr 写原因并 exit 1；模型/运行库
  缺失 exit 2。媒体探测在模型检查之前（纯音频不需要模型）。配置见 `settings-*.json`（`analysis.taggerCmd` = venv python，
  `analysis.taggerArgs` = 含 4 个 tagger 占位符的完整模板加 `--model-dir`）。
- **缓存键身份（评审 P2-4）**：`ExternalCmdTagger` 的 version 除程序与模板外，还哈希模板中非占位符且存在的文件/目录参数身份
  （wrapper 脚本的 size/mtime；模型目录最多两层、最多 64 项）；换脚本或换模型权重会换缓存键（测试 `tagger_version_follows_static_script_and_model_directory_identity`）。
  `analysis.taggerUrl` 的真实模型服务未搭（loopback HTTP 契约仍由既有测试覆盖）。

真实打标（final run；`tags` 的 `cold_ms` = 一次 tag 调用墙钟，含启动 Python + import onnxruntime + 加载 150 MB 量化模型 +
抽帧 + 推理；`warm_ms` = `TagStore` 缓存命中；每个素材是一次独立进程，启动成本占大头）：

| 素材（base.en 运行） | cold_ms | warm_ms | 标签（confidence@times） |
| --- | ---: | ---: | --- |
| `coast.jpg` | 848.6 | 0.053 | ocean 0.29；mountain 0.08；beach 0.07；colorful 0.06；lake 0.05；blue 0.05；red 0.04 |
| `slideshow.mp4`（6 帧） | 1462.8 | 0.066 | mountain 0.63@2.50/3.50；ocean 0.26@0.50/1.50/4.50/5.50；sunset sunrise 0.18@4.50/5.50；lake 0.11@0.5/1.5；desert 0.09@2.5/3.5；bright 0.09@4.5/5.5；blue 0.07@0.5/1.5/4.5/5.5；beach 0.07@0.5/1.5 |
| `speech_video.mp4`（6 帧） | 1845.3 | 0.070 | ocean 0.25；mountain 0.10；lake 0.10；blue 0.08；beach 0.07；red 0.05；orange 0.04（6 个采样时刻） |
| `speech_en.wav`（纯音频） | 99.0 | 0.048 | 0 个标签（ffprobe 确认无视频流，不加载模型） |

small 模型运行打标结果一致，cold 分别为 speech_en 87.8 / video 1667.5 / slideshow 1735.5 / coast 997.3 ms（`run-small-en.log`；
small-zh 的 slideshow 2440.0 ms、speech_zh 170.4 ms）。**4 张图单独实测**（原始日志 `outputs/clip-4images.log`，含命令、
`/usr/bin/time -p` 与退出码）：coast 1.73 s、mountain 1.22 s、night 1.21 s、sunset 1.00 s（`real` 含 Python 启动+ORT 导入+模型加载+推理）；
标签 coast → ocean 0.2932 / mountain 0.0768 / beach 0.0727…；mountain → `mountain 0.7857`（唯一超过阈值）；night → blue 0.635 / ocean 0.1013；
sunset → ocean 0.3252 / mountain 0.1889 / sunset sunrise 0.1029 / dark 0.0459。

搜索（`SearchIndex`，tag 索引非降级：`degraded=false`）：

| 查询 | 命中 |
| --- | --- |
| `beach` | `coast.jpg` / `slideshow.mp4` / `speech_video.mp4`（tags:beach，score 100.7） |
| `mountain` | `slideshow.mp4`（tags:mountain 0.63，106.3）> `speech_video.mp4` 0.10 > `coast.jpg` 0.08 |
| `sunset` | `slideshow.mp4`（tags:sunset sunrise 0.18，101.8） |
| `red` | `speech_video.mp4`（tags:red 0.05，100.5）> `coast.jpg` 0.04 |
| `quick brown` / `local transcription` | `speech_en.wav`、`speech_video.mp4`（transcript ×1，50.0） |
| `公园` / `语音转写` / `测试录音`（small-zh） | `speech_zh.wav`（transcript ×1，50.0） |

## 4. 降级体验（任务 4）

`real_models` 的输出契约：状态行 `REAL_ANALYSIS whisper available=… reason=…` / `tagger available=… reason=…`，搜索响应
`degraded=true reason=…`；所有降级场景 `real_models` 均 **exit 0**（错误写到 stderr 与 JSON 的 `outcome/reason`），不 panic、不挂起。

| 场景（settings 文件） | 观察（`run-degraded-*.log/json`） |
| --- | --- |
| 什么都没配（`degraded-empty`） | whisper：`available=false`，`no whisper-compatible CLI found (set analysis.whisperBin in the settings file or EDITROOM_WHISPER_BIN; looked on PATH for whisper-cli, whisper-ctranslate2, main, whisper); install whisper.cpp`；tagger：`available=false`，`no local tagger configured: set analysis.taggerCmd or analysis.taggerUrl in the settings file …`；`search degraded=true`，仍按文件名命中（`coast`→coast.jpg 30.0 filename、`speech`→speech_en.wav） |
| 两个开关关闭（`degraded-switches-off`） | whisper：`transcription is disabled in the settings file (analysis.whisperEnabled = false)`；tagger：`content tagging is disabled in the settings file (analysis.taggerEnabled = false); searching metadata, file names and transcripts only`；`degraded=true`，文件名仍命中 |
| 模型路径/标签器不存在（`degraded-missing`） | whisper：`whisper model file not found: …/missing-model.bin`（`available=false`，不启动 CLI）；tagger：`the tagger command (analysis.taggerCmd; environment fallback EDITROOM_TAGGER_CMD) points to …/missing-tagger which does not exist`；`degraded=true`，文件名命中 |
| 模型文件损坏（`degraded-corrupt-model`，文本伪造 .bin） | status `available=true`（文件存在），调用后 `Outcome::Failed`：`provider whisper-cli failed: exited with status 3: … whisper_model_load: invalid model data (bad magic) … error: failed to initialize whisper context`；warm 尝试同样失败并输出 `warm-transcript … outcome=failed`（不再误报 cache-hit）；搜索继续（tags 关闭 → `degraded=true`） |
| 超时（`degraded-timeout`，`analysis.whisperTimeoutSecs: 0.01`） | `provider whisper-cli timed out after 0.0 s and was killed`（进程组被杀，立即返回；warm 同样失败），退出 0 |
| CLIP 模型缺失（`degraded-clip-missing`） | tagger 命令存在 → `available=true`（静态状态），调用后 `Outcome::Failed`：`exited with status 2: clip-tagger: CLIP model not found: …/missing-clip/onnx/model_quantized.onnx (pass --model-dir)`；搜索按文件名命中且 `degraded=false`（见 §6 说明） |
| 无音轨素材（正常配置下 `slideshow.mp4`、`coast.jpg`） | 不再是 whisper-cli 的 `failed to read audio file` 噪声，而是 `invalid input: <path> has no audio stream to transcribe`；`Outcome::Failed`，打标/搜索正常 |

缓存行为：`analysis.cacheDir` 生效（各 run 写各自 cache 目录）；cold 先删除条目再跑、warm 命中（转写 0.06–0.31 ms、标签 0.05–0.13 ms）；
损坏缓存条目按 miss 并打印 stderr（`cache.rs::cache_round_trip_and_corrupt_entry_is_a_miss` 单测）；模型/参数/语言变化换缓存键
（`AssetFingerprint` + `WhisperCli::version`，新增 `lang=/word=/args` 断言）；provider 版本 v3 使旧中文缓存失效；
tagger 脚本/模型目录变化换缓存键（§3）。

界面/CLI 可观察提示：
- CLI：`examples/real_models.rs` 的 `REAL_ANALYSIS whisper/tagger/search …` 与 JSON `status/outcome/reason/degraded`（本次证据即来自它）；
  `bench-script.log` 保留完整 stdout（每个 `REAL_MODELS`/`DIRECT … exit=`、4 图 CLIP 日志与脚本最终 `analysis-real-bench exit=0`）。
- App：搜索面板显示 `Search: degraded · tags searched: … · transcript searched: … · <reason>` 与 `Transcription: <reason>`
  （`crates/editroom-app/src/panels.rs:155-172`），数据来自 `WhisperCli::discover()` 的状态（`backend/editor/wave1.rs:980-1004`）。
- MCP：`get_transcript` 返回 `status: unavailable/failed` + note（`crates/editroom-mcp/src/analysis.rs:289-296`），
  `search_media` 在 tagger 不可用时附 note（`analysis.rs:342`）。
- **已知缺口（本路未改 app/MCP 代码）**：app 搜索视图的 tagger 状态是硬编码 unavailable（`wave1.rs:991-994`，不调用
  `ExternalCmdTagger::discover()`，也不读 `TagStore` 缓存标签），搜索索引本身也只在素材库签名变化时重建（`refresh_search` 的
  `library_changed` 分支，`wave1.rs:957-1016`）——因此真实 CLIP 标签在 `real_models`（以及 MCP `search_media` 的代码路径）可见，
  但在 App 搜索面板尚不可见；App 接线不在本路范围，见 §6。

新增/相关测试（评审后）：`tests/config_sources.rs`（`extra_args_without_placeholders_append_to_the_defaults` 含 taggerArgs
`{model}` 负向用例、`settings_file_timeout_and_missing_model_reach_the_provider`）、`tests/transcript_provider.rs`
（`whisper_cpp_video_input_is_extracted_to_a_wav_before_running_the_cli`）、`tests/tagger_provider.rs`
（`tagger_version_follows_static_script_and_model_directory_identity`）、`tests/clip_tagger.rs`（3 个 ffprobe/抽帧夹具测试）、
`src/whisper_cli.rs`（`extra_args_append_to_the_preset_while_a_template_replaces_it`、
`parses_cjk_tokens_into_separate_words_and_finds_chinese_phrases`、
`ascii_punctuation_tokens_join_the_previous_word_and_keep_phrases_searchable`、`stale_work_directories_are_removed_and_fresh_ones_kept`、
`extraction_duration_limit_is_reported_clearly`）、`src/transcript.rs`（`cjk_is_tokenised_per_character_and_joined_without_spaces`、
`chinese_phrase_search_works_on_split_words`、`ascii_punctuation_in_cjk_segments_keeps_text_tight_and_searchable`）；
既有覆盖：无二进制/无模型/模型缺失、超时、非零退出/坏 JSON/坏 SRT/无输出、搜索降级、缓存损坏。

## 5. 命令与门禁（本路执行）

```sh
cargo test -p editroom-analysis -j 2
# lib 56 passed; clip_tagger 3; config_sources 7; contact_sheet 7; format_matrix 1;
# tagger_provider 10; transcript_provider 10; doc 0 — 0 failed（共 94）
cargo clippy -p editroom-analysis -p editroom-settings --all-targets -j 2 -- -D warnings   # rc=0
cargo fmt --all -- --check                                                                # 干净（提交前已 fmt）
scripts/api-snapshot.sh --check     # rc=0（重新生成并提交 docs/api/PUBLIC-API.md）
python3 scripts/dup-ledger.py --check     # rc=0（no unlisted duplicates）
python3 scripts/dup-ledger.py --selftest  # rc=0
scripts/analysis-real-bench.sh > docs/evidence/p2/wave3-analysis/bench-script.log 2>&1
# rc=0；链接后面的 `analysis-real-bench exit=0` 在 bench-script.log 末尾
```

完整脚本 stdout（含 10 条 `REAL_MODELS … exit=0`、3 条 `DIRECT … exit=0`、4 图 CLIP 日志与最终
`analysis-real-bench exit=0`）见 `bench-script.log`。

未在本路运行 workspace 级 `scripts/gates.sh`（按派工：workspace 构建/测试前需抢 `/Volumes/DataExt/tmp/wave3-heavy.lock`，由 Leader 在合并前统一跑）。

## 6. 未验证 / 限制（如实记录）

1. **其它 flavor 未实跑**：本机只有 whisper.cpp 的 `whisper-cli`，没有 `whisper-ctranslate2` 或 Python `openai-whisper`；两者的预设 argv
   （`--output_dir`/`--output_format json`/`--word_timestamps True`，无语言时省略 `--language`）只有单测覆盖，未用真实 CLI 验证。
2. **仅 2 个 whisper 模型**：外盘只有 `ggml-base.en.bin` 与 `ggml-small.bin`；未跑 medium/large（16 GB 机器）或量化（q5/q8）模型，故无量化对比。
3. **基准是单次运行**：cold 数值在不同运行间有 ±30–50% 波动（见 §2.4），未做多次统计；跑时机器可能有其它会话负载。
4. **CLIP 为在线下载**：本次从 HuggingFace 取 `Xenova/clip-vit-base-patch32` ONNX 到外盘（此前外盘无 CLIP 权重）；离线环境需预先放置模型目录。
   标签集是固定 38 条 prompt（场景/物体/人物/主色），confidence 是 label 上的 softmax 概率（非校准值），未与参考标注做准确率评估；
   视频每素材一次进程（冷启动约 1–2.4 s）未做常驻服务优化。
5. **`analysis.taggerUrl`** 未用真实 CLIP HTTP 服务实跑（只有既有 loopback HTTP 契约/拒绝非 loopback 测试）。
6. **tagger 状态是命令级静态检查**：CLIP 模型缺失时 `status().available` 仍为 true，失败发生在调用层（`Outcome::Failed`，
   搜索不会标 degraded 但错误在 stderr/JSON 可见）；如需「模型缺失即降级」，可在 wrapper 加 `--check` 或在 status 中探测 `--model-dir`，本路未改契约。
7. **App 搜索面板未接入真实 tagger**（硬编码 unavailable，`wave1.rs:991-994`），且搜索索引按素材库签名缓存、不随 `analysis.*` 热更新；
   MCP `search_media` 代码路径已用 `ExternalCmdTagger::discover()` + `TagStore::cached`，但本路未启动 MCP 服务器端到端跑真实标签搜索。
8. **超长媒体抽音频**：whisper.cpp 容器抽取上限 **4 小时**（超出报 `invalid input` + stderr，解码后按帧数复核），仍把整段解码到内存
   （16 kHz f32 → 16-bit WAV；1 小时约数百 MB），且解码本身**没有墙钟超时**（只受 4 小时时长与调用方超时限制，后者在 CLI 启动后才计）；
   被强杀留下的 `work/` 目录在 24 小时后由下一次转写清理。长音频未压测（只测 15–19 s 片段）。
9. **默认缓存目录在内盘**：`analysis.cacheDir` 为空时 `default_cache_dir()` 回退到 `$XDG_CACHE_HOME/editroom-analysis` /
   `$HOME/.cache/editroom-analysis`（macOS 上是内盘 `~/.cache`）；本基准的每个 settings 文件都显式把 `analysis.cacheDir` 指到外盘
   `/Volumes/DataExt/tmp/analysis-bench/cache/...`，故本次缓存/工作目录都在外盘。用户若留空，whisper 的 work 目录与缓存会写到 `~/.cache`。
10. **证据中的 settings 文件是 worktree/机器相关样例**：`settings-*.json` 里的 `taggerArgs` 含
    `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/analysis3d/scripts/analysis-clip-tagger.py` 等绝对路径（合并/换机后路径不同）；
    `scripts/analysis-real-bench.sh` 重新生成时会用其运行时的 `$repo` 与 `--work-dir` 覆盖；App 不会自动加载这些样例。
11. **锁屏会话**：本路不需要屏幕/refresh；未涉及 GUI 截图。GUI 类验证需解锁会话另测。
12. **`degraded-timeout` 的 `after_secs` 打印为 0.0 s**（`{:.1}` 格式，实际 0.01 s）；原因文本仍含 `timed out`，可读性可再打磨。

## 7. 评审修复记录（ACCEPT WITH CHANGES）

| 编号 | 修法 | 验证 |
| --- | --- | --- |
| P1-1 标点 token/CJK 短语 | `words_from_token_values` 纯标点 token 并入前词（`current` 为 None 时并入 `words.last_mut()` 并扩展 end）；`join_words` 把 CJK 相邻与 ASCII 标点都视为无空格连接；`word_units` 不产出纯标点单元（前导标点并入下一词）；`tokens()` 仍忽略标点 → 跨逗号短语可命中；缓存版本升 v3 | 新测试 `ascii_punctuation_tokens_join_the_previous_word_and_keep_phrases_searchable`（真实 token 序列 `"很好", ",", "我们"`：text `很好,我们`、无纯标点 Word、`says("很好我们")`/`search_transcript`/`occurrences` 命中）与 `ascii_punctuation_in_cjk_segments_keeps_text_tight_and_searchable`；真实 small-zh `text()` 无空格、`words=59` |
| P1-2 `bench-script.log` | 重跑脚本并把完整 stdout（含所有 `REAL_MODELS`/`DIRECT … exit=`、4 图 CLIP 日志、脚本末尾 `analysis-real-bench exit=0`）提交为 `bench-script.log`；REPORT 改为引用它；原「4 张图手测 0.7 s」改为脚本生成的 `outputs/clip-4images.log` 原始日志（1.73/1.22/1.21/1.00 s） | `bench-script.log` 5.6 KB，rc=0；`outputs/clip-4images.log` 存在 |
| P2-1 tagger 脚本错误 | `video_stream_present` 区分 ffprobe 失败（含无法启动）；有视频流但 0 帧抽出 → `RuntimeError` → stderr + exit 1；仅 ffprobe 确认无视频流才 `{"tags":[]}` exit 0；媒体探测提前到模型检查前 | `tests/clip_tagger.rs` 3 个夹具测试（ffprobe 失败/缺失、纯音频、有视频流零帧） |
| P2-2 抽音频上限/清理 | 4 小时上限（解码前 + 解码后按帧数复核），超限 `InvalidInput` + stderr；转写开始清理 24 小时前的 `work/` 残留（名字时间戳或 mtime），错误只写 stderr | 新测试 `extraction_duration_limit_is_reported_clearly`、`stale_work_directories_are_removed_and_fresh_ones_kept`；REPORT §6.8/§6.9 补口径（含默认 cacheDir 在内盘 ~/.cache） |
| P2-3 占位符名单 | `WHISPER_PLACEHOLDERS`（5）与 `TAGGER_PLACEHOLDERS`（4）按 provider 传入 `contains_placeholder(token, names)`，与 `docs/SETTINGS.md` 一致 | 负向测试：taggerArgs `["--model","{model}"]` 保留默认模板并追加（`extra_args_without_placeholders_append_to_the_defaults`） |
| P2-4 tagger 缓存键 | version 哈希静态非占位符参数中存在的文件/目录身份（脚本 size/mtime；目录两层≤64 项）；版本前缀 v2 | 新测试 `tagger_version_follows_static_script_and_model_directory_identity`（换模型文件/改脚本各触发一次 cache miss） |
| P2-5 注释错位 | 把漂移到 `is_cjk_char` 上方的 `normalize_transcript` 文档注释归位；README 的 Input formats 段独立成 `### Input formats` | 编译/文档检查 |
| P2-6 文档口径 | `config.rs` 模块文档改为「设置文件优先，旧 `EDITROOM_*` 路径变量保留为兼容回退，开关只认设置文件」，删除「settings store 正在建设中」的过期表述；REPORT 收窄 App 搜索索引按素材库签名缓存、App 接线不在本路 | 文档 diff |
| P2-7 CER/settings 说明 | CER 明确为字母数字字符（过滤标点）口径、标点差异不计入；`settings-*.json` 为 worktree/机器相关样例，脚本重跑会用 `$repo` 重写路径 | REPORT §2.3 / §6.10、§6.11 |
