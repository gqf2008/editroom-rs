# Issue 44/41 — backend low-priority residuals (no special environment needed)

分支 `team/core13`（基点 `main` `e9870b1`）。提交（逐项小步，见 `git log e9870b1..HEAD`）：

- `ba59275` `refactor(editroom-audio): export the mixer's clip-read overlap bound as MAX_CLIP_READ_OVERLAP_FRAMES`（项 1）
- `a8d69c4` `test(editroom-export): rename the sequential-window eviction measurement labels to be truthful`（项 2）
- `44cde7d` `test(editroom-media): report pixel-identical frames honestly in the VideoToolbox open-GOP test`（项 3）
- `a465331` `docs(editroom-media): warn that any third test in pool_allocations must take allocation_lock`（项 7）
- `526f5b4` `perf(editroom-editor): cache the preview's source-colour probe across overlay-only rebuilds`（项 4）
- `344e214` `feat(editroom-mcp): tell get_frame when only some captions' transcripts are missing`（项 5）
- `f52d79c` `test(editroom-app): cover a multi-second range composed export with real ffmpeg media`（项 6）
- `5737e6b` `refactor(editroom-export): share the plan-to-StreamTrack mapping between render and the mixer test`（项 1 复用整理）
- `588ccd2` `style(editroom-analysis): use unwrap_or_else for the provider-unavailable reason`（项 5 小整理）
- 后续：README §44 行更新、门禁日志与本 REPORT 回填

## 0. 机器、会话与构建

- 机器 Apple M4 10 核 / 16 GiB / macOS 27.2.1 arm64；rustc 1.100.0（`0ef1bc386 2026-11-09`）、cargo 1.100.0、ffmpeg 8.1（Homebrew，libx264/libx265）。
- 本路只改 `editroom-audio` / `editroom-export` / `editroom-media`（测试）/ `editroom-editor`（preview）/ `editroom-mcp` / `editroom-app` 导出测试 / `editroom-render`（probe 注入点）/ `editroom-analysis`（字幕失败明细）/ 文档；未改 app 界面/文本输入/TabStrip/字幕 UI（另一路 `ui13` 范围）。
- 构建产物落外盘（`cargo` 包装按 worktree 计算 `CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/core13-56205766`）。同机有 `ui13` 的 `editroom-app` cargo 构建并行（耗时数字不作基准）。

## 1. 逐项处置

### 项 1（完成）—— 顺序流 overlap 常量与 mixer 耦合

**写前检索（候选实现与复用）**

- 公式所在：`crates/editroom-audio/src/mixer.rs` 的 `StreamMixer::ensure_raw`（`lo = floor((piece_first - start_frame) * speed)`、`hi = ceil((piece_last - start_frame) * speed) + 1.0`）。相邻 piece 边界 `b = (piece_last - start_frame) * speed` 的重复读帧数 = `ceil(b)+1 - floor(b)`，整数帧时 1、非整数时 2；`+1` 是线性插值 lookahead。
- 原常量：`crates/editroom-export/src/audio.rs` 的 `SEQUENTIAL_OVERLAP_FRAMES = 2`（手推再平移到 export）；使用点 `SequentialStream::evict_cache`、`ClipDecoders::evict` 及两个既有测试。
- 既有测试：`audio.rs::tests::evicting_a_sequential_window_keeps_the_forward_overlap_without_a_restart`（1/2 帧重叠 + 向后读）与 `clip_decoders_evict_sequential_windows_without_restarting_forward_reads`（140 片真实 48 MiB 预算路径）——原样保留。
- 复用：在 `editroom-audio::mixer` 新增 `pub const MAX_CLIP_READ_OVERLAP_FRAMES: usize = 2`（文档写明上述公式与两种取值），`editroom-audio::lib` 重导出；`editroom-export` 的 `SEQUENTIAL_OVERLAP_FRAMES` 改为 `= editroom_audio::MAX_CLIP_READ_OVERLAP_FRAMES` 的别名（单一定义）。未新建第二套公式描述。新增测试复用 `plan_clip`/`ClipDecoders`/`StreamMixer`，并把 `render_audio_to` 里「plan → StreamTrack」的映射提成私有 `stream_tracks(plan)` 供生产路径与新测试共用（不在测试里重抄映射）。
- 新测试 `the_mixer_two_frame_overlap_survives_eviction_bit_exactly`：真 `StreamMixer` + `ClipDecoders`，140 个重叠 1.1 s AAC 片段、`speed = 1.0001`（`48_000 × 1.0001 = 48_004.8` 帧，分片边界落在源帧之间 → 第二次读从 `floor(48004.8)=48004` 开始而上次产出到 `ceil(48004.8)+1=48006`，重叠 2 帧）；140 个首块窗口（约 384 KiB/流，~52.5 MiB）超过 48 MiB 预算触发 LRU 淘汰。断言：淘汰发生（`evicted_clips > 0`）、无淘汰参考 `evictions == 0`、被淘汰后所有流 `restarts == 0`、实际观察到的最大重叠 == `MAX_CLIP_READ_OVERLAP_FRAMES`（2）、两次混音输出逐位相等（`to_bits`）、非静音。无淘汰参考通过 `ClipDecoders.cache_budget = usize::MAX`（私有字段，默认 `MAX_CACHED_PCM_BYTES`，生产行为不变）走同一真 mixer。

**红→绿**：临时把 `evict_cache` 的 `keep` 改为 0（等同修复前清空窗口），测试红：`assertion left == right failed: an evicted stream restarted instead of serving the forward overlap  left: 9  right: 0`（`logs/red-mixer-overlap.log`）；恢复后绿。

### 项 2（完成）—— 顺序流“no-evict”测量标签

**写前检索**：`crates/editroom-export/tests/streaming_audio_memory.rs::sequential_window_eviction_restart_cost_is_measured`（`#[ignore]`）的 label `audio-20s-aac-120clips-no-evict` 与 `MEM_EVICT_JSON` 键；media-long10 REPORT §3 已说明 120 片段也因 Vec capacity 记账翻倍而淘汰（~768 KiB/流，120 流 ≈ 92 MiB > 48 MiB），所以 "no-evict" 不真实；`memory.log` 为历史证据不改。

**改动**：label 改 `audio-20s-aac-120clips-near-budget` / `audio-20s-aac-140clips-over-budget`，`MEM_EVICT_JSON` 键改 `clips_near_budget`/`clips_over_budget`、`millis_near_budget`/`millis_over_budget`、`per_clip_near_budget_us`/`per_clip_over_budget_us`、`ratio_over_budget_vs_near_budget`、`peak_near_budget_mib`/`peak_over_budget_mib`；函数文档说明两者都淘汰、比较的是每 clip 开销，断言不变。无其它代码/脚本解析该 JSON（`rg` 确认）。历史 `docs/evidence/p2/media-long10/memory.log` 与 REPORT 不改（REPORT §3 的文字已准确说明两行都淘汰）；media-long10 REPORT:99 的表头列名 "evicting/no-evict" 同样是历史标签（其正文与 §3 已说明 120-clip 行也淘汰），保留原样不改写历史证据。

### 项 3（完成）—— PSNR 哨兵对 identical 打印 99.0 dB

**写前检索**：`crates/editroom-media/tests/decode.rs::open_gop_hevc_seek_before_a_cra_returns_the_covering_frame_on_videotoolbox` 的 `assert_hw_frame_matches` 把 `common::psnr` 的 `None`（identical，`tests/common/mod.rs::psnr` 中 `sum == 0`）转成 `f64::INFINITY`，汇总打印 `if min_psnr.is_finite() { min_psnr } else { 99.0 }`。

**改动**：`assert_hw_frame_matches` 先断言宽高一致并直接比较像素字节 `frame.data == expected.data`；逐位相同的帧计入 `identical` 并直接返回（不再合成 dB 值），其余帧才计算 PSNR 并保留原 ≥35 dB 断言与最小值统计。汇总改为 `all N frames pixel-identical with the software decode` 或 `K frames pixel-identical, M compared (min PSNR X dB, floor 35 dB)`。未削弱断言（identical 现在按逐位相等明确断言；不同帧仍需 ≥35 dB）。本机实测输出：`4 targets matched the software covering frames (all 12 frames pixel-identical with the software decode)`。

### 项 4（完成）—— `render_preview_at_with_captions` overlay 变化重跑 `probe_source_colors`

**写前检索**：`crates/editroom-editor/src/preview.rs` 的 `PreviewCache`（`revision` + `captions` 键，重建时 `Compositor::new`）；`render_preview_at_with_captions` 每次 stale 都重建 `RenderSpec` 并 `editroom_render::probe_source_colors(&mut spec, &ffmpeg)`（`crates/editroom-render/src/source_color.rs::probe_source_colors`，每 distinct path 一次 ffprobe → 子进程）；其它调用点（`composed.rs`、`preview_worker.rs`、`export_composed.rs`）不在本项范围，保持直接探测。既有缓存模式：`PreviewCache` 按 revision/overlay；`probe_source_colors` 内部只做调用内 path 去重，无跨调用缓存。

**改动**：
- `editroom-render::source_color`：新增 `pub fn probe_source_colors_with(spec, probe: impl FnMut(&Path) -> Result<SourceColor, String>) -> Vec<String>`，把层筛选（跳过非 Media/空 path/已有显式 `source_color`）、每 path 去重、`source_color = Some` 填充与 notes 文案原样搬入；原 `probe_source_colors(spec, ffmpeg)` 改为委托它并传入 `probe_source_color(path, ffmpeg)`（行为完全一致）。
- `editroom-editor`：`Editor` 新增 `preview_probe: Option<PreviewProbeCache>`（`document.rs`）；`PreviewProbeCache` 键 = 文档 `revision` + ffmpeg 路径 + 探测输入集合（每个 `LayerSource::Media` 且 path 非空且 `source_color.is_none()` 的 `(layer id, path)`，按 spec 顺序）——覆盖所有影响 probe 的参数（layer id 因 notes 文案带 id；显式 source_color 的层不参与探测、也不入键）。键命中时闭包从 `results: HashMap<PathBuf, Result<SourceColor, String>>` 取缓存（不跑 ffprobe），否则调用 `probe_source_color` 并写入；notes 与重新探测完全相同。subscription: overlay-only 重建键不变 → 复用；revision 变化或素材层集合/ffmpeg 变化 → 新建空 cache 重探测。
- 测试 `source_colour_probe_is_reused_across_overlay_rebuilds_and_rerun_on_a_revision`（`preview.rs::tests`，`#[cfg(test)]` thread-local 计数真实 ffprobe 调用）：项目含一个 media 片段（离线路径使探测快速失败并产生 note）；首次 `render_preview_at_with_captions(Some(blocks))` probe ≥1 次且 note 含 `source colour probe failed`；同 revision 切到无 overlay（`render_preview_at`，触发 compositor 重建）probe 0 次且 note 仍保留；`set_captions_hidden(true)` 升 revision 后再渲染 → probe 次数与首次相同。无 ffmpeg 的机器打印原因跳过。

**红→绿**：临时令 `reusable = false`，测试红：`assertion left == right failed: an overlay-only rebuild must reuse the cached probe results  left: 1  right: 0`（`logs/red-preview-probe-cache.log`）；恢复后绿。

### 项 5（完成）—— MCP `get_frame` 部分转写失败 note 不提示缺失

**写前检索**：`crates/editroom-mcp/src/engine.rs::tool_get_frame`（仅当 `blocks.is_empty()` 用 `unavailable` 作 note，blocks 非空时 `caption_note = None`）；`editroom-analysis/src/captions.rs::caption_transcripts_with` 只保留首个失败 reason，逐资产失败信息丢失；现有 MCP 字幕集成测试 `crates/editroom-mcp/tests/captions.rs`（真实 `editroom-mcp --stdio` 二进制 + 假 whisper CLI + 设置文件）与 analysis 集成测试 `crates/editroom-analysis/tests/captions.rs`。

**改动**：
- `editroom-analysis::captions`：内部 `caption_transcripts_detailed` 返回 `(words, reason, failures)`；`caption_transcripts_with` / `caption_blocks_with` 返回值不变（`caption_blocks_with` 委托新 report）。新增 `CaptionFailure { asset_id, name, reason }`、`CaptionBlocksReport { blocks, unavailable, failures }`、`caption_blocks_report(project)` / `caption_blocks_report_with(project, config)`。失败定义：有音频且文件在线、但缓存未命中且 provider 不可用或转写失败（离线/无音频仍按设计跳过，不算失败）；同一素材只处理一次（`seen` 集合，避免失败素材被重复转写/重复列出）。`reason`（legacy）仍是首个失败原因，保持 `!status.available && reason.is_none() && !map.is_empty()` 的旧语义。
- `editroom-mcp::engine`：`get_frame` 改为取 `caption_blocks_report`：blocks 空 → 原 `Captions: transcripts unavailable (reason).`；blocks 非空且 `failures` 非空 → 追加 `Captions: partial transcripts (N failed/unavailable: name (reason); ...).`（`caption_failure_summary` 限 3 个素材、reason 截 80 字符、余下 `+M more`）；纯成功仍无 caption note；track 隐藏仍不探测/不提示。工具描述 `get_frame` 补一句 note 会说明 transcripts unavailable / partial；参数 schema 未变。
- 测试：
  - `crates/editroom-analysis/tests/captions.rs`：`partial_transcript_failures_are_reported_alongside_the_successful_blocks`（两素材，假 whisper 对 `fail-voice` 退出 1：blocks 非空、`failures.len()==1`、name=`fail-voice.wav`、`unavailable.is_some()`，且与 `caption_blocks_with` 结果一致）；`a_cached_asset_still_reports_blocks_while_another_asset_has_no_provider`（好素材已缓存后把 CLI chmod 0644 变不可用：blocks 非空、1 个失败 `other-voice.wav`、reason 含 not executable/unavailable）。
  - `crates/editroom-mcp/tests/captions.rs`：`get_frame_reports_partial_transcripts_when_some_assets_fail`（真实 stdio：两 wav 导入并 captioned，假 whisper 只对 `fail-tone` 失败；`get_frame(0.3)` 字幕像素 >20 且 text 含 `partial transcripts (1 failed/unavailable:`、`fail-tone`，不含 `transcripts unavailable`；删掉好 wav 后再取帧 → 像素 0、text 含 `transcripts unavailable` 且不含 `partial transcripts`，验证全失败语义未变）。

**红→绿**：临时把 blocks 非空分支改回不附 partial note（旧行为），MCP 测试红（`get_frame_reports_partial_transcripts_when_some_assets_fail` FAILED，`logs/red-mcp-partial-transcripts.log`）；恢复后绿。

### 项 6（完成）—— app 导出测试仅 1 s 源

**写前检索**：`crates/editroom-app/src/backend/export_composed.rs` 的测试模块只有 `composed_export_streams_the_audio_mix_beside_the_output_and_cleans_up` 走真实 ffmpeg 合成导出（`testsrc2 ... d=1` + `sine ... duration=1`，项目 1 s）；其它 app 导出测试（`export_format_checks_and_fcpxml_output`、`range_exports_hand_the_in_out_span_to_the_compositor` 等）是纯函数/WAV/FCPXML 或对范围参数的单元断言，不覆盖真实合成；`crates/editroom-app/tests/headless_captions.rs` 用 2 s 源覆盖的是 headless `--export` 字幕路径（非本测试模块的合成导出 API）。因此确实缺 3–5 s 源的真实合成导出测试。

**改动**：新增 `composed_export_renders_a_multi_second_range_with_audio_and_video`（保留原 1 s 快速测试）：ffmpeg 生成 4 s 320×240@30 testsrc2 + 48000 Hz 立体声 AAC 源，项目视频+音频 clip 各 4 s，`project.in_point=1.0`、`out_point=3.0`，`ExportRequest { range_only: true, loudness: Some(-14.0), ..Default::default() }` 走 `start()` 真实合成导出；断言 `summary.audio`、`summary.frames == 60`（只渲染 1..3 s 的 60 帧，不是 120）、`editroom_media::probe` 输出时长 ≈ 2.0 s（±0.25）且同时有 video/audio 流、输出目录无临时/scratch 残留。无 ffmpeg 时打印原因跳过。

### 项 7（完成）—— issue 42 P3 注释

`crates/editroom-media/tests/pool_allocations.rs` 模块头与 `allocation_lock` 文档加明显提示：本进程级 `BIG_ALLOCATIONS` 计数由计数 `#[global_allocator]` 维护，任何新增（第 3 个）读取/断言该计数的测试必须整段持有同一把 `allocation_lock`，否则重新引入 issue 42 的共享计数 flake；不触碰计数的新测试应放别的文件。仅注释，无语义改动。

### 项 8（评估后不做，未改代码）—— headless `--export` / MCP `get_frame` 同步转写无调用级超时

评估：两条路径都经 `editroom_analysis::caption_transcripts` 逐素材调用 whisper CLI，每个素材已有 `analysis.whisperTimeoutSecs` 的墙钟上限（默认 300 s，含音频提取，`whisper_cli.rs` 的 `deadline_after`），所以单次调用不会无限挂起；N 个未缓存素材最坏为 N × 每素材上限的串行耗时。加「调用级总超时」必须新增一个文件式设置键（Owner 铁律禁止环境变量开关）、`docs/SETTINGS.md` 文档、Settings 面板可切换项与测试——其中 Settings 面板属 app UI（本路被要求不碰，与 `ui13` 重叠），且用户已可用每素材上限收敛单次代价、MCP 客户端自身也有请求超时；收益低、面扩大。结论：判定不必要/收益低，不改代码，留作后续（若要做的建议形态：`analysis.whisperTotalTimeoutSecs` 设置，`caption_transcripts_detailed` 维护整体 deadline 并用现有 `CancelToken`/deadline 检查在素材间早停，返回 partial + timeout 说明）。

## 2. 复用结论汇总

- 项 1：常量单一事实源（`editroom-audio::mixer::MAX_CLIP_READ_OVERLAP_FRAMES`）；`plan → StreamTrack` 映射抽成 `audio.rs::stream_tracks` 供 `render_audio_to` 与新测试共用。
- 项 4：复用 `PreviewCache` 既有的 revision/overlay 键思路，新增独立于 compositor 生命周期的 `PreviewProbeCache`；探测逻辑没有复制，`probe_source_colors_with` 是 `probe_source_colors` 的唯一实现，后者委托前者。
- 项 5：复用 `editroom-analysis::captions` 既有缓存/提供者/`Outcome` 管线（`caption_transcripts_detailed` 是 `caption_transcripts_with` 的唯一实现）；MCP 复用 `caption_blocks_report`；测试复用现有假 whisper CLI / `Session` / `project_with_captioned_audio` 夹具。
- 项 6：复用现有 `export_composed.rs` 测试的 `scratch_dir`/`start`/`ExportRequest` 与 `editroom_media::probe`。
- `docs/DUPLICATES.tsv` 未新增条目（`dup-ledger.py --check` 绿，仅有原 1 条 spike 台账）。

## 3. 门禁与红绿日志

最终代码 HEAD `d291365`（干净树，`uncommitted files: 0`；`scripts/smoke.sh` 用临时 `.media` 符号链接指向主 worktree 的 `.media`，跑完已删除），
`CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/core13/gates scripts/gates.sh` 10/10 全 0（日志在 `docs/evidence/p2/core13/gates/`：`summary.txt` + 各 `*.log`）：

```text
gates @ 2026-12-22 13:52:11 +0800 · HEAD d291365 · uncommitted files: 0 · rustc 1.100.0 (0ef1bc386 2026-11-09) · cargo 1.100.0
CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/core13-56205766
build            exit=0   65s  cargo build --workspace -j 3
test             exit=0  269s  cargo test --workspace -j 3
clippy           exit=0   88s  cargo clippy --workspace --all-targets -j 3 -- -D warnings
fmt              exit=0    1s  cargo fmt --all -- --check
build-evidence   exit=0   19s  cargo build -p editroom-app --features evidence -j 3
clippy-evidence  exit=0    3s  cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings
api-snapshot     exit=0    1s  scripts/api-snapshot.sh --check
dup-ledger       exit=0    0s  python3 scripts/dup-ledger.py --check
dup-selftest     exit=0    0s  python3 scripts/dup-ledger.py --selftest
smoke            exit=0    6s  scripts/smoke.sh
summary: build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0
GATES GREEN
```

- 测试汇总（`gates/test.log` 的 78 条 `test result:` 行）：**1460 passed / 0 failed / 10 ignored**（较 main `e9870b1` 基线 1454 passed 多 6 个新默认测试：项 1 mixer 级淘汰测试 1、项 4 探测缓存测试 1、项 5 analysis 2 + MCP 1、项 6 app 4 s 范围导出 1）。
- 红→绿日志：`logs/red-mixer-overlap.log`（项 1，恢复修复前 `keep=0` 时 `restarts` 9≠0）、`logs/red-preview-probe-cache.log`（项 4，绕过缓存时 overlay-only 重建 probe 1≠0）、`logs/red-mcp-partial-transcripts.log`（项 5，旧行为无 partial note 时 MCP 测试 FAILED）。
- 公开 API 快照已随各自提交重生成（`editroom-audio` 新常量、`editroom-render::probe_source_colors_with` + `editroom-editor::PreviewProbeCache`、`editroom-analysis` 的 `CaptionFailure`/`CaptionBlocksReport`/`caption_blocks_report(_with)`）。
- `scripts/api-snapshot.sh --check`、`scripts/dup-ledger.py --check`（未新增台账行）、`scripts/dup-ledger.py --selftest` 均 0。
- 评审 P2-1 后对两个提交只改了标题前缀（`perf`→`refactor`、`style`→`refactor`，经无交互 replay；11 个提交的 tree 与改写前逐一相同、`Co-Authored-By` trailer 均在），代码树与 `d291365` 完全相同；上面的门禁是在同一棵树上取得（summary 记录改写前的 commit 哈希 `d291365`）。后续仅新增文档提交，改后复跑 `cargo fmt --all -- --check`、`scripts/api-snapshot.sh --check`、`scripts/dup-ledger.py --check`、`scripts/dup-ledger.py --selftest`（均 0，代码未变）。

## 4. 未验证 / 风险

- 项 4 缓存键不含磁盘文件内容（ffprobe 结果按 path 缓存到下一次 revision 变化）；若同一 revision 期间外部替换了媒体文件，预览仍用缓存的 source colour，直到文档改动/重新打开（与 `PreviewCache` 按 revision 失效的既有语义一致，且素材重载/导入会升 revision）。未在真实 GUI 预览中做上屏计时对比（只做了调用计数单测）。
- 项 5 partial note 的文案/长度阈值（3 个素材、80 字符 reason）为自行选取；未在真窗口/客户端 UI 中检查长文案展示（MCP 文本 note）。
- 项 6 只用 320×240 4 s 片源（CPU 合成 60 帧），未覆盖 1080p 长范围合成导出的耗时/内存（既有路径与 Wave 4/10 证据覆盖其它维度）。
- 项 8 未实现调用级总超时（理由见 §1 项 8）。
- 项 5 的 partial note 里 `name (reason)` 的 name 不做截断（reason 截 80 字符、最多列 3 个素材并 `+M more`）；极长素材名可能让 note 偏长（低风险，未处理）。
- 项 1 测试的 48 MiB 淘汰余量较薄：140 个首块窗口 140 × 384,048 B = 53.8 MB，仅比 50,331,648 B 预算高约 7%；测试断言 `evicted_clips > 0`（当前稳定通过），若将来窗口大小/预算常量变化需同步调整 CLIPS。
- 其它平台（Linux/Windows）未实机运行（本路测试在 macOS 上跑；`#[cfg(unix)]` 的假 CLI 测试依赖 Unix shell）。
