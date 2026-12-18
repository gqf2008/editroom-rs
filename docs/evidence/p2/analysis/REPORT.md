# P2 analysis-parity — REPORT

> 分支 `team/analysis-parity`（基线 `main` d55b3ff）。新增 crate `crates/editroom-analysis/**`，
> 根 `Cargo.toml` members 追加、`docs/evidence/p2/analysis/**`、`scripts/analysis-*`；不改其他 crate 源码。
> 原版参照只读：`/Volumes/DataExt/GitHub/Editroom`（v1.3.7）；`Engine/Transcripts.swift`、`Engine/SceneTags.swift`、
> `MCP/ContactSheet.swift`、`Engine/MediaStore.swift`、`Magic/MediaAnalyzer.swift` 已读。

## 0. 结论速览

| 交付 | 状态 | 关键位置 |
| --- | --- | --- |
| 类型 `Transcript`/`Segment`/`Word`、`TranscriptRequest`、`Provider` trait | 完成 | `transcript.rs:15`(`Word`)/`:26`(`Segment`)/`:66`(`Transcript`)、`provider.rs:57`(`TranscriptRequest`)/`:89`(`Provider`) |
| 转写缓存（path+size+mtime+provider version hash，可失效） | 完成 | `cache.rs:55`(`AssetFingerprint`)/`:114`(`JsonCache`)、`store.rs:21`(`TranscriptStore`) |
| `WhisperCli`（PATH 探测 / 可配模板 / 超时 / stderr / JSON+SRT+VTT 解析） | 完成 | `whisper_cli.rs:150`(`WhisperCli`)/`:512`(`detect_program_in`)/`:584`(`parse_whisper_json`)/`:862`(`parse_srt`)/`:900`(`parse_vtt`) |
| 无 provider/无模型 → `available=false` + reason + `Outcome::Unavailable` | 完成 | `provider.rs:19`(`ProviderStatus`)/`:108`(`Outcome`)、`whisper_cli.rs` `status()`、`store.rs:21` |
| 转写全文/词级搜索纯函数（时间范围过滤、命中列表） | 完成 | `transcript.rs:346`(`search_transcript`)、`:34`(`TimeRange`) |
| `AssetTags`/`Tagger`/`SearchIndex`/`ExternalCmdTagger`（命令 + 本地 HTTP） | 完成 | `tags.rs:47`(`Tag`)/`:60`(`AssetTags`)/`:415`(`Tagger`)/`:432`(`TaggerBackend`)/`:450`(`ExternalCmdTagger`)/`:717`(`parse_tags_json`)、`search.rs:103`(`SearchIndex`)/`:278`(`match_tags`) |
| 无模型降级（元数据+文件名+转写），`degraded: true` + reason | 完成 | `search.rs:103` (`SearchIndex::query`) |
| 联系人表抽帧网格 JPEG | 完成 | `contact_sheet.rs:21`(`ContactSheetOptions`)/`:54`(`ContactSheet`)/`:71`(`contact_sheet`) |
| 格式矩阵测试（MXF/MKV/WebM/AVI/MOV → probe/缩略图/导出） | 完成（7/7 通过，0 跳过） | `tests/format_matrix.rs`、`scripts/analysis-format-matrix.sh` |
| 长工程压测（400 片段）与内存数字 | 完成（数字见 §5，`stress.log` exit 0） | `examples/stress.rs`、`scripts/analysis-stress.sh` |
| 文档（whisper 安装 / 模型路径 / 降级行为） | 完成 | `crates/editroom-analysis/README.md` |

模型权重不入库：仓库内没有任何 `*.bin`/`*.gguf`/`*.onnx`；所有 provider 默认都指向用户本机安装的工具和模型。

## 1. 转写（Transcripts）

### 1.1 数据与搜索（`src/transcript.rs`）

- `Word { start, end, text, confidence? }`、`Segment { start, end, text }`、
  `Transcript { language, provider, provider_version, words, segments }`；
  `Transcript` 字段全部 `#[serde(default)]`，JSON 缓存跨版本可读。
- 原版 `Transcripts.swift` 语义逐项保留：`text()`、`speech(gap)`、`sentences(gap)`、`says(phrase, typing)`
  （最后一个词按前缀匹配）、`snippet`（前后 3/4 词 + `…`）、`occurrences`（前后 4/5 词上下文）、
  `tokens`（小写 + 字母数字与 `'`）。
- 新增按时间范围过滤：`TimeRange::{new, overlaps, contains}`、`Transcript::words_in_range` /
  `segments_in_range` / `says_in`、`search_transcript(&transcript, phrase, range, typing) -> Vec<TranscriptHit>`
  （命中词起止时间 + 上下文）；源只有 segment 级别时间时按字符权重均分到词（`split_words`）。

### 1.2 Provider 契约与状态（`src/provider.rs`）

- `Provider` trait：`name()`, `version()`, `status() -> ProviderStatus`, `available()`（默认取 `status().available`）,
  `transcribe(&TranscriptRequest) -> Result<Transcript>`。
- `ProviderStatus { provider, available, reason: Option<String>, version: Option<String> }` —— UI 直接据此标注。
- `Outcome<T> { Ready(T), Unavailable { provider, reason }, Failed { provider, error } }`；
  `TranscribeResult = Outcome<Transcript>`、`TagResult = Outcome<AssetTags>`；`is_unavailable()/is_failed()/reason()/into_result()`。
- `TranscriptRequest { asset_path, language: Option<String>, word_timestamps: bool }`（`new`/`language`/`word_timestamps` builder）。

### 1.3 `WhisperCli`（`src/whisper_cli.rs`）

- 探测：`WhisperCli::discover()` / `WhisperCli::new(WhisperCliConfig)`；`detect_program_in(dirs)` 按
  `whisper-cli` → `whisper-ctranslate2` → `main` → `whisper` 搜索；通用名字（`main`/`whisper`）要求 `--help`
  提到 whisper 才接受（避免误认无关的 `main`）。flavour 由 `--help` 文本判定（whisper.cpp / CTranslate2 / OpenAI），
  可用 `EDITROOM_WHISPER_FLAVOR` 覆盖。
- 配置：`EDITROOM_WHISPER_BIN`、`EDITROOM_WHISPER_MODEL`、`EDITROOM_WHISPER_FLAVOR`、
  `EDITROOM_WHISPER_LANGUAGE`、`EDITROOM_WHISPER_TIMEOUT_SECS`、`EDITROOM_WHISPER_ARGS`（空白分隔的模板）。
  代码中 `WhisperCliConfig { program, model, flavor, args, language, timeout, word_timestamps }`。
- 命令模板占位符：`{input}` `{model}` `{language}` `{output_dir}` `{output_base}`；未设语言时
  whisper.cpp 用 `-l auto`，ctranslate2/openai 删掉 `--language` 及其占位符。
- 预设：whisper.cpp `-m {model} -f {input} -l {language} -of {output_base} -ojf`（无词级时间戳时 `-oj`）；
  ctranslate2/openai `{input} --model {model} --output_dir {output_dir} --output_format json [--language {language}] [--word_timestamps True]`。
- 进程：stdin null、stdout/stderr 各线程排空（避免管道死锁）、5 ms 轮询 `try_wait` 超时后 kill + wait；
  非 0 退出返回 `AnalysisError::Provider { message: "exited with status N: <stderr 末 2KB>" }`；超时返回
  `AnalysisError::Timeout { provider, after_secs }`。
- 输出解析优先级：`{stem}.json` / `output.json` → stdout 以 `{`/`[` 开头 → `{stem}.srt` → `{stem}.vtt`；
  全无则 `Provider` 错误列出找过的文件名与 stderr 末尾。
  - `parse_whisper_json`：whisper.cpp `transcription`（`offsets` ms / `timestamps` 字符串 / 无 tokens 时按文本均分）、
    ctranslate2/openai `segments`（含 `words`）、顶层 `words`、裸数组；whisper.cpp `tokens` 合并成词：
    以空白开头的 token 起新词，标点并入前词；`t0/t1` 以 10 ms 为单位（若数值只符合毫秒则按毫秒），自动丢弃
    `[_..]` / `<|..|>` 特殊 token。
  - `parse_srt` / `parse_vtt`：块解析、`-->` 时间行（兼容 `,`/`.` 与 `MM:SS`）、去除 `<...>` / `{...}` 标记、
    跳过 `WEBVTT`/`NOTE`/`STYLE`/`REGION`；`clean_cue_text` 合并多行。

### 1.4 缓存（`src/cache.rs`、`src/store.rs`）

- `AssetFingerprint { path, size, modified_secs, modified_nanos, provider, version }`；
  key = FNV-1a 64（16 位十六进制）覆盖以上字段 + 请求选项（language、word_timestamps）。
  `WhisperCli::version()` 是对 flavour、程序身份（path+size+mtime）、模型身份（path+size+mtime）、
  参数模板、word_timestamps 设置的哈希 —— 文件、模型、模板、语言任一变化都换 key，旧条目自动失配。
- `JsonCache`：`<dir>/<namespace>/<key>.json`，写入先写同目录临时文件再 rename（原子）；读损坏条目打印
  stderr 并当 miss；`default_cache_dir()` = `EDITROOM_ANALYSIS_CACHE` / `XDG_CACHE_HOME` / `~/.cache` / OS temp。
- `TranscriptStore::transcribe(provider, request) -> TranscribeResult`：先查 `available`（false → `Unavailable`），
  再查缓存，再调用 provider 并在成功时写回（写缓存失败只打印 stderr，不丢结果）。

### 1.5 假 CLI 端到端测试（`tests/transcript_provider.rs`，`#![cfg(unix)]`；7 个测试，第 79 行起）

| 测试 | 覆盖 | 假 CLI 行为 |
| --- | --- | --- |
| `whisper_cpp_json_is_parsed_cached_and_invalidated_on_change` | whisper.cpp JSON+tokens 解析、`-ojf`/`-l auto` 参数、缓存命中、内容变化后失效重跑 | shell 脚本解析 `-of`/`-f`，把 JSON 写到 `$out.json`，在文本里嵌入输入字节数，并追加调用计数 |
| `ctranslate2_json_with_words_is_parsed` | ctranslate2 预设、`--output_dir` 文件命名、`words` 解析、无语言时不传 `--language` | 写 `$outdir/<stem>.json` |
| `srt_and_vtt_fallbacks_are_parsed` | 无 JSON 时 SRT → VTT 回退解析、去标记、词切分 | 只写 `$out.srt` / `$out.vtt` |
| `nonzero_exit_captures_stderr_and_fails_without_panicking` | 非 0 退出码 + stderr 采集、`Outcome::Failed` | `exit 7` + stderr |
| `timeout_kills_the_provider` | 150 ms 超时杀进程，不挂住 | `exec sleep 10` |
| `missing_program_or_model_degrades_to_unavailable` | 无模型 / 程序不可执行 → `available=false` + reason、`Unavailable`、`into_result` | 不存在路径 |
| `detection_picks_known_names_and_ignores_unrelated_main` | PATH 探测优先级、通用名 `main` 的 help 校验、flavour 判定 | `--help` 输出 whisper.cpp / CTranslate2 / 无关文本 |

（红→绿验证见 `docs/evidence/p2/analysis/red-green.log`：变异 `SearchIndex::query` 的 degraded 标志与 `AssetFingerprint::key` 的 size/mtime 后对应测试分别以 exit 101 失败，`git checkout` 恢复后同测试 exit 0 通过。）

## 2. 内容标签与搜索

### 2.1 类型与匹配（`src/tags.rs`）

- `Tag { name, confidence, times, kind: TagKind(Scene/Object/Person/Other), source }`、
  `AssetTags { tags, provider, version }`；`AssetTags::new` 规范化名字（小写、下划线转空格、合并重复：置信度取最大、
  times 取并集）。
- 原版 `SceneTags.swift` 的别名表（125 条，逐条移植）与匹配规则移植为 `aliases(name)`、`singular`、`same_stem`、
  `AssetTags::shows` / `matching` / `matching_with`（支持多词查询：每个 token 都匹配标签名或别名），`top(n)`。
- `TagRequest { asset_path, duration, times, frames }`，`sample_times()` 复刻原版
  `(i+0.5)*duration/n`（n∈1..=20）与显式 times。
- `Tagger` trait：`name/version/status/available/tag`。

### 2.2 `ExternalCmdTagger`（`src/tags.rs`）

- 后端 `TaggerBackend::Command { program, args, timeout }` 或 `TaggerBackend::Http { url, timeout }`。
- `discover()` / `discover_in(dirs)`：`EDITROOM_TAGGER_CMD`（不存在 → unavailable 并给出 reason）+
  `EDITROOM_TAGGER_ARGS` → `EDITROOM_TAGGER_URL` → PATH 上的 `editroom-tagger`；都没有 →
  `ExternalCmdTagger::unavailable("no local tagger configured: …")`。
- 命令模板占位符 `{input} {duration} {times} {frames}`；默认参数
  `--input {input} --duration {duration} --times {times} --frames {frames}`。
- HTTP 端点：`http://host:port/path` 的 POST JSON `{"path","duration","times","frames"}`；仅支持 `http://`
  （其它 scheme → `InvalidInput`），std `TcpStream` + 超时，解析 `Content-Length` 与 `Transfer-Encoding: chunked`，
  非 2xx → `Provider` 错误包含 `HTTP <status>: <body 末段>`。
- `parse_tags_json`：接受 `{"tags":[...]}` / `labels` / `results` / 裸数组；每项 `name|label`、`confidence|score|probability`
  （>1 视为百分数）、`times|at`、`kind|category`、`source`；错误形状返回 `Provider` 错误。

### 2.3 搜索与降级（`src/search.rs`）

- `SearchEntry { asset_id, path, name, duration, tags, transcript, metadata_keywords }`；
  `SearchIndex::new(entries, tagger_status)`；`query(query, &SearchOptions{typing,range,limit}) -> SearchResponse`。
- 检索来源与计分：标签 `100 + 10×confidence`（仅 `tagger_status.available` 时）、转写 `50 + 5×min(hits-1,4)`、
  文件名 30、元数据 20；按分数稳定降序，`limit` 截断；`SearchHit` 带 `sources`、`tag_matches`、`transcript_hits`。
- 标签不可用时：`SearchResponse { degraded: true, reason: Some(..), searched_tags: false,
  searched_transcript: true, searched_metadata: true }`，每个 `SearchHit.degraded = true`；标签不参与匹配，
  仍按文件名/元数据/转写命中。
- 纯函数：`match_tags(&AssetTags, query, typing) -> Vec<TagMatch>`、`search_transcript(...)`。
- 单元测试（`src/search.rs` `#[cfg(test)]`）：标签别名命中、降级模式（不命中标签但仍命中文件名/元数据/转写，
  `degraded/reason` 正确）、时间范围过滤（标签 times 与转写命中）、typing 前缀与 limit、空查询保留降级标记。

### 2.4 假 tagger 端到端测试（`tests/tagger_provider.rs`；6 个测试，第 32 行起）

| 测试 | 覆盖 |
| --- | --- |
| `command_tagger_tags_caches_and_invalidates` | 假命令输出 JSON 标签、参数模板展开（duration/times/frames）、缓存命中、文件变化失效 |
| `command_tagger_failure_and_timeout_are_reported` | 非 0 退出 + stderr；150 ms 超时杀进程 |
| `http_tagger_posts_json_and_parses_the_response` | 本机回环 `TcpListener`（127.0.0.1:0）收到 POST 路径/body，响应解析 |
| `http_tagger_supports_chunked_responses_and_reports_errors` | chunked 响应解码、HTTP 500 → `Provider` 错误、`https://` → `InvalidInput` |
| `discovery_reports_unavailable_with_a_reason_when_no_tagger_exists` | 空目录 → unavailable + reason；存在 `editroom-tagger` → available |
| `parse_tags_json_handles_bad_payloads` | 非法 JSON / 缺 tags 数组报错、空数组合法 |

## 3. 联系人表（`src/contact_sheet.rs`）

- `contact_sheet(path, &ContactSheetOptions) -> Result<ContactSheet { jpeg, times, width, height, columns, rows }>`。
- 布局照 `MCP/ContactSheet.swift`：最多 12 帧、列数 1–4（5–6 帧用 3 列）、4 px 间距、深灰底（26,26,26）、
  每帧左上角时间标签 `format!("{:.1}s", t)`（自带 5×7 位图数字/`.`/`s`/`:`/`-` 字形，带暗底）。
- 抽帧：`editroom_media::probe` 取时长；默认时间 `(i+0.5)*duration/n`；显式 times 夹到 `[0, duration-0.05]` 并截到 `max_frames`；
  每帧用 `editroom_media::thumbnail(path, at, cell_width)`（FFmpeg 软件解码）后按最长边 `cell_width` 等比缩放（默认 360）。
- 拼图：`image::RgbImage`；`BgraFrame` 内存序 B,G,R,A → 写 RGB 时按 `r=data[2], g=data[1], b=data[0]`；
  不同尺寸帧最近邻居中；`JpegEncoder::new_with_quality`（默认 80）。
- 静态图（PNG/JPEG）走 `still_image_sheet`：单格、无时间标签、`times=[]`。
- 测试（`tests/contact_sheet.rs`，ffmpeg 缺失时打印 SKIP 并跳过；5 个测试，第 68 行起）：
  - `video_contact_sheet_has_the_expected_grid_and_frames`：4 帧 320×180 → 160×90/格，宽 `4*160+3*4=652`、高 90，
    JPEG SOI、可解码尺寸一致、非空白（>20 种颜色）；
  - `explicit_times_are_clamped_and_limited`：越界时间夹取、超 12 帧截断 → 4 列 × 3 行；
  - `frames_keep_their_colours_bgra_to_rgb`：纯红视频中心像素 R>150 且 B<80（验证通道序）；
  - `still_images_make_a_single_cell_sheet`：生成的 80×60 PNG → 单格 80×60、`times=[]`；
  - `unreadable_and_missing_files_fail_cleanly`：缺失/损坏文件返回 `Media` 错误。

## 4. 格式矩阵（`tests/format_matrix.rs`、`scripts/analysis-format-matrix.sh`）

在既有 `editroom-media` / `editroom-export` 能力上验证，不改它们的源码（测试入口 `tests/format_matrix.rs:268`）。每个夹具由本机 ffmpeg 生成
（320×240 或 1280×720、25 fps、1 s，H.264/HEVC/VP9/MPEG-2/DNxHD/MPEG-4 带音频），依次执行：

1. `editroom_media::probe`：断言容器、视频 codec、分辨率、时长（±0.15 s）、音频 codec；
2. `editroom_media::thumbnail(path, 300ms, 160)`：断言尺寸按比例缩到宽 160、非空白；
3. 构造单 clip `Project` → `editroom_export::plan` + `export` → 输出 mp4 非空、ffprobe 读回有 H.264/HEVC 视频流和音频流。

结果表（原始行见 `docs/evidence/p2/analysis/format-matrix.log`）：

| 用例 | 源夹具 (probe) | 缩略图 | 导出 (`editroom-export`) | 大小 源→mp4 | 导出耗时 |
| --- | --- | --- | --- | --- | --- |
| `mxf_mpeg2` | container `mxf`，`mpeg2video` 320×240 1.00 s，音频 `pcm_s16le` | OK 160×120 非空 | `Reencode { h264_videotoolbox }` → `h264+aac`，ffprobe 读回一致 | 494 137 → 78 704 B | 540 ms |
| `mxf_dnxhd` | container `mxf`，`dnxhd` 1280×720 1.00 s，音频 `pcm_s16le` | OK 160×90 非空 | `Reencode { h264_videotoolbox }` → `h264+aac` | 7 815 213 → 458 781 B | 684 ms |
| `mkv_h264` | container `matroska,webm`，`h264` 320×240 1.02 s，音频 `aac` | OK 160×120 非空 | `StreamCopy` → `h264+aac` | 101 312 → 102 014 B | 129 ms |
| `mkv_hevc` | container `matroska,webm`，`hevc` 320×240 1.02 s，音频 `aac` | OK 160×120 非空 | `StreamCopy` → `hevc+aac`（输出带 hvc1 tag） | 43 165 → 44 075 B | 164 ms |
| `webm_vp9` | container `matroska,webm`，`vp9` 320×240 1.01 s，音频 `opus` | OK 160×120 非空 | `Reencode { h264_videotoolbox }` → `h264+aac` | 40 089 → 88 685 B | 522 ms |
| `avi_mpeg4` | container `avi`，`mpeg4` 320×240 1.04 s，音频 `mp3float`（FFmpeg 解码器名，MP3-in-AVI） | OK 160×120 非空 | `Reencode { h264_videotoolbox }` → `h264+aac` | 126 102 → 89 518 B | 543 ms |
| `mov_h264` | container `mov,mp4,m4a,3gp,3g2,mj2`，`h264` 320×240 1.00 s，音频 `aac` | OK 160×120 非空 | `StreamCopy` → `h264+aac` | 102 049 → 101 998 B | 123 ms |

原始输出：`docs/evidence/p2/analysis/format-matrix.log`（`FORMAT_MATRIX ...` 行 + `SUMMARY passed=7 skipped=0 failed=0`，脚本 exit 0）。

结论：7 个夹具全部通过 `editroom_media::probe`、`thumbnail` 解码与 `editroom_export` 导出，无失败项、无跳过项。
mp4 可直接容纳的源（H.264/HEVC + AAC）走 `StreamCopy`，其余（MXF MPEG-2/DNxHD、WebM VP9/Opus、AVI MPEG-4/MP3）走重编码到 H.264 + AAC；
导出文件均非空、ffprobe 读回有 H.264/HEVC 视频流和音频流。补充观察：`probe` 的 `format` 对 MKV/WebM 都是 `matroska,webm`；
AVI 里的 MP3 解码器名是 `mp3float`；MKV/AVI 探到的时长比 1.0 s 多 1–4 帧（容器对齐，断言容差 0.15 s）。

## 5. 长工程压测（`examples/stress.rs`、`scripts/analysis-stress.sh`）

- 构造：`Project::new(1920,1080,30)`，1 个缺失路径的视频资产（`has_audio=true`），
  `append_asset` × 200 → 400 个片段（200 视频 + 200 链接音频）；保存 `.room` 再 `Editor::open`；
  背景缩略图任务对缺失文件立即失败并 `poll_jobs` 收完，不进入计时。
- 计时口径：单次调用/单次循环迭代的墙钟微秒（`Instant::now()` 包住一次调用；`--rounds` 次取 mean/min/max；
  `hit_test` 用 20 000 个确定性伪随机点覆盖全时间线像素范围）。编辑操作每轮重新打开工程（打开不计入），
  取 10 轮 mean/min/max。内存用 `/usr/bin/time -l` 的 `maximum resident set size` 与 `peak memory footprint`
  （整个进程，含 cargo 之外的二进制本身；baseline 为 0 片段同进程，差值即 400 片段工程的增量）。
- 环境与并发：Apple M4（10 核）/ 16 GB / macOS 27.2.1 / Rust 1.100.0 / FFmpeg 8.1，release profile；
  **测量时有其它 6 个并行 worktree 在编译/运行（7 路并行会话）**，系统非空载 —— 绝对数字偏悲观，
  同一次运行内的相对比较有效；没有做 CPU 隔离。

原始输出：`docs/evidence/p2/analysis/stress.log`（`scripts/analysis-stress.sh` exit 0；profile release；
`rustc 1.100.0`，Darwin 27.2.0 arm64 / Apple M4 / 10 核 / 16 GB；`FFmpeg 8.1`）。

| 阶段 | 片段数 | 次数 | mean | min | max | 备注 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `Editor::open`（含背景任务收敛） | 400 | 1 | 4.54 ms | — | — | 工程 JSON 342 310 B（0 片段基线 1 562 B）；构建 project 1.16 ms |
| `timeline_snapshot` | 400 | 30 | 45.85 µs | 27.67 µs | 242.04 µs | 每次克隆 400 行的字符串/值 |
| `TimelineGeometry::for_timeline` | 400 | 30 | 0.73 µs | 0.04 µs | 17.38 µs | 6 行（2 视频轨+2 音频轨+2 条新轨区） |
| `interaction::hit_test` | 400 | 20 000 点 | 3.568 µs/次 | — | — | 总 71.36 ms，约 280k 次/秒；确定性伪随机点覆盖全时间线 |
| `interaction::snap_targets` | 400 | 600 | 1.02 µs | — | — | 每帧/每拖动一次的候选快照 |
| `interaction::edit_points` | 400 | 600 | 14.50 µs | — | — | 另一轮负载下曾测到 46.7 µs |
| `Editor::split` | 400 | 10 | 1533.05 µs | 1353.08 µs | 1752.21 µs | 10/10 成功（含 linked 音轨对） |
| `Editor::trim`（Tail） | 400 | 10 | 1486.74 µs | 1372.00 µs | 1759.50 µs | 10/10 成功 |
| `Editor::delete` | 400 | 10 | 1535.43 µs | 1433.88 µs | 1825.88 µs | 10/10 成功 |
| `Editor::add_marker` | 400 | 10 | 1616.81 µs | 862.50 µs | 1904.46 µs | 10/10 成功（一个 marker 也与整工程克隆同量级） |
| `Editor::undo` | 400 | 10 | 1.26 µs | 0.17 µs | 7.38 µs | 10/10 返回 true |
| `Editor::redo` | 400 | 10 | 0.16 µs | 0.08 µs | 0.29 µs | 10/10 返回 true |
| `Editor::move_clips` | 400 | 1 | 0.21 µs | — | — | **`supported=false`**：返回 `Unimplemented`（editor 现有桩） |

内存（`/usr/bin/time -l`，整个进程口径）：

| 运行 | maximum resident set size | peak memory footprint |
| --- | ---: | ---: |
| baseline `--clips 0 --rounds 5 --hits 2000`（1 次 open，无编辑） | 8 306 688 B（7.92 MiB） | 2 081 200 B（1.98 MiB） |
| full `--clips 400 --rounds 30 --hits 20000`（约 50 次 open + 10 轮编辑） | 19 644 416 B（18.73 MiB） | 13 435 360 B（12.81 MiB） |
| 差值 | +11 337 728 B（+10.81 MiB） | +11 354 160 B（+10.83 MiB） |

口径说明：两行都是整进程高水位（二进制本身、工程 JSON、历史快照、线程/分配器回收页都算在内），
full 运行还包含每轮重新 `Editor::open`（50 次）与 undo 历史对 400 片段工程的克隆，所以差值**不是**单独的
「400 片段数据结构大小」；它量的是「打开并反复编辑一个 400 片段工程的峰值进程内存增量」。
三次连续运行的波动（同一 release 二进制）：`hit_test` mean 2.44–5.12 µs、`timeline_snapshot` mean 25.4–45.9 µs、
`edit_points` mean 14.5–46.7 µs、`delete` 一轮出现 17.6 ms 离群值 —— 与 7 路并行会话的瞬时负载一致，故只看量级与同轮内的相对关系。

瓶颈与建议：
1. **编辑操作每次 ~1.3–1.6 ms，与操作种类无关**（`add_marker` 与 `split`/`trim`/`delete` 同量级）：
   `Editor` 的每个 undo 步都把整个 `Project` 克隆进 `History`（`editroom-editor/src/document.rs` 的
   `edit_project`/`History`），400 片段时一次克隆约 342 KB JSON 对应的内存对象。内存高水位 +10.8 MiB 与
   这个整工程快照机制吻合。建议（不改 editor 源码，留给 core-parity）：历史改成命令/逆操作或只存被改片段
   （结构共享的 `Arc<Project>` 或 diff 快照），把每次编辑降到 O(改动)；在那之前 UI 侧避免每帧编辑、批量操作用一次 undo 步。
2. **`edit_points` 比同族纯函数贵一个数量级**（14.5 µs，负载高时 46.7 µs，而 `snap_targets` 1.0 µs、`hit_test` 3.6 µs）：
   每次调用重新分配并收集全部片段边界；建议按 `Editor::revision()` 缓存或调用方在 revision 不变时复用结果。
3. **`timeline_snapshot` 每次 28–46 µs**（400 片段，克隆每行名字字符串）：编辑器已有 `revision()`，
   app 可以直接按 revision 缓存快照（现在的文档语义是「revision 变化才重建」，但每次重建本身是 O(片段数)）；
   不是当前瓶颈，片段数 ×10 时需要留意。
4. **`hit_test` 3.6 µs/次（~280k 次/秒）与 `TimelineGeometry` 0.7 µs 可以接受**；内存方面 400 片段工程
   JSON 仅 342 KB，编辑器会话本身不是内存大户，增量主要来自 50 次 open + 历史快照的分配器高水位。
5. **`Editor::move_clips` 目前是 `Unimplemented` 桩**（`crates/editroom-editor/src/document.rs:457`）：
   压测如实记录 `supported=false failures=1`，不把它算成通过；这是 core-parity 的 `move_clips` 待办项。

## 6. 模型安装与降级路径

完整步骤在 `crates/editroom-analysis/README.md`：

- whisper.cpp：`brew install whisper-cpp`（或源码 cmake 构建出 `build/bin/whisper-cli` / 旧版 `main`）；
  模型在仓库外，例如 `~/Library/Caches/editroom-models/ggml-base.en.bin`（`download-ggml-model.sh`）；
  环境变量 `EDITROOM_WHISPER_BIN` / `EDITROOM_WHISPER_MODEL`（/ `_LANGUAGE` / `_TIMEOUT_SECS` / `_FLAVOR` / `_ARGS`）
  或在代码中构造 `WhisperCliConfig`。模型、脚本、权重均不入库。
- 本地 tagger：`EDITROOM_TAGGER_CMD`（ONNX/CLIP 包装脚本）+ 可选 `EDITROOM_TAGGER_ARGS`，
  或 `EDITROOM_TAGGER_URL=http://127.0.0.1:port/tag`，或 PATH 上的 `editroom-tagger`；没有时
  `ExternalCmdTagger::status()` 为 `available:false` + reason，`SearchIndex` 返回 `degraded:true` + reason，
  仅搜元数据/文件名/转写。
- 转写无 CLI / 无模型：`ProviderStatus` available=false + 明确 reason（缺哪个环境变量/文件路径）；
  `TranscriptStore::transcribe` 返回 `Outcome::Unavailable`；CLI 失败/超时返回 `Outcome::Failed`，不 panic。

## 7. 依赖与供应链

新增外部依赖仅 `image = 0.25.10`（MIT OR Apache-2.0；启用 `jpeg`+`png` features）、
`serde = 1.0.230`、`serde_json = 1.0.157`（MIT OR Apache-2.0）——全部已在 workspace `Cargo.lock` 中、
与 `editroom-project`/`editroom-export`/`editroom-app` 同一精确版本，`Cargo.lock` 仅新增 `editroom-analysis` 包条目。
`editroom-media` 为 workspace 依赖；dev-dependencies 为 `editroom-project` / `editroom-editor` / `editroom-export`。
没有新增外部二进制、没有网络客户端（仅 std `TcpStream` 访问用户配置的本机 `http://` 端点）、无 GPL 链接、
无模型权重。

## 8. 未验证项 / 剩余风险

- **真实 whisper.cpp / ctranslate2 / openai-whisper 未运行**：本机没有安装 whisper 与模型，所有转写路径由假 CLI
  脚本端到端验证；`--output-json` 字段形状按 whisper.cpp 公开格式实现（tokens `t0/t1` 10 ms 单位带 ms 兜底），
  真实二进制的 `--help`/JSON 细节需在装有 whisper.cpp 的机器上复核。
- **真实 ONNX/CLIP tagger 模型未运行**：只验证了命令 JSON 契约与本地 HTTP 端点；准确率/延迟无数据
  （ARCHITECTURE §7 P3 的「50 个标注样本 ≥80%」未测）。
- **`Editor::move_clips` 当前在 `editroom-editor` 中是 `Unimplemented` 桩**（不在本工作流 ownership，未改）：
  压测只记录其返回，不算作成功操作；等 core-parity 实现后需重测。
- **格式矩阵依赖本机 ffmpeg 的编码器**：若 ffmpeg 缺某编码器，该用例在测试中打印 `SKIP generation` 并通过；
  本次结果见 §4。导出统一落到 H.264/AAC mp4（现有 exporter 行为），不验证以 MXF/MKV 等作为导出目标（未实现）。
- **压测数字受并行负载影响**（见 §5 口径），不是隔离环境下的基准；hit_test/快照的微秒级数字只用于发现
  数量级瓶颈，不能直接当性能承诺。
- **跨平台**：provider 探测与进程/HTTP 代码用 `std` 写，无 `unsafe`，Windows 下 `executable_name` 加 `.exe`、
  shell 假 CLI 测试 `#![cfg(unix)]` 自动跳过；但只在 macOS 实际编译/运行过，Linux/Windows 未验证。
- `MediaAnalyzer.swift` 的人脸/美学评分、镜头切点与节拍检测不在本次交付范围（REFERENCE-MAP 标为部分不可移植；
  属 audio/magic 工作流或后续），未移植。

## 9. 门禁

```
gates @ 2026-12-18 13:54:25 +0800 · HEAD b805762 · uncommitted files: 0 · rustc 1.100.0 (0ef1bc386 2026-11-09) · cargo 1.100.0
```

| 门禁 | 退出码 | 耗时 | 命令 |
| --- | ---: | ---: | --- |
| `build` | 0 | 1045 s | `cargo build --workspace -j 2` |
| `test` | 0 | 119 s | `cargo test --workspace -j 2` |
| `clippy` | 0 | 212 s | `cargo clippy --workspace --all-targets -j 2 -- -D warnings` |
| `fmt` | 0 | 1 s | `cargo fmt --all -- --check` |
| `build-evidence` | 0 | 38 s | `cargo build -p editroom-app --features evidence -j 2` |
| `clippy-evidence` | 0 | 3 s | `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` |
| `api-snapshot` | 0 | 0 s | `scripts/api-snapshot.sh --check` |
| `dup-ledger` | 0 | 0 s | `python3 scripts/dup-ledger.py --check` |
| `dup-selftest` | 0 | 0 s | `python3 scripts/dup-ledger.py --selftest` |
| `demo-media` | 0 | 19 s | `scripts/gen-demo-media.sh` |
| `smoke` | 0 | 4 s | `scripts/smoke.sh` |

完整逐条日志与 `summary.txt` 在 `docs/evidence/p2/analysis/gates/`；总判定：**GATES GREEN**。
