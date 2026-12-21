# Issue 40 — 字幕导出/取帧三条路径（`team/caption-export9`）

分支 `team/caption-export9`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/caption-export9`，基点 main `c3ab77e`）。
功能提交：`9f2edcf`（analysis 共享字幕管线）、`9cdefb4`（editor 预览字幕）、`6fac9a2`（MCP `get_frame` 字幕 + 复用共享管线）、
`af34f2d`（magic CLI 合成导出字幕）、`9797208`（app headless `--export` 字幕）、`1079cee`（测试 clippy 修正）、
`b24975b`（评审修复 P2-1/P2-2：无缓存误报 unavailable 的修正 + 范围/回退测试）。
索引/台账/本报告在随后的 docs 提交里。

机器：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0 · ffmpeg 8.x（`/opt/homebrew/bin/ffmpeg`）。
worktree 自己的 target 为 `/Volumes/DataExt/tmp/cargo-targets/caption-export9-08c76cb7`（冷构建过久，先从 main 的暖 target
clone 了 registry 依赖产物；工作区 crate 按本 worktree 路径重编）。

## 0. 交付范围（issue 40 中「字幕导出/取帧路径」部分）

| 路径 | 改前 | 改后 | 位置 |
| --- | --- | --- | --- |
| `editroom-magic` CLI 合成导出（`--open room --export out.mp4`，以及 `--apply --export`） | 走 `start_composed_export_from_settings`，从不传 `caption_blocks`，字幕不画 | `composed_export_options()` 从同一 settings 建选项并带上工程的 `caption_blocks`；两条导出路径共用 | `crates/editroom-magic/src/cli.rs` |
| app headless `--export`（非合成路径） | 走 `Editor::start_export_with`（`editroom-export::plan` 的 ffmpeg 滤镜/stream-copy），字幕不画 | 有可见字幕轨且排出版块时改走合成导出（`ComposedExportOptions` + `caption_blocks`，复用 `RenderSpec::captions`），并保留工程 in/out 范围；无字幕轨/隐藏/无转写时仍走原简单路径；stderr 记 unavailable 原因，stdout 保持空 | `crates/editroom-app/src/cli.rs` |
| MCP `get_frame` | `Editor::render_preview_at`（无 `spec.captions`），字幕不画 | 新增 `Editor::render_preview_at_with_captions(t, blocks)`（`caption_overlay` → `RenderSpec::captions`，预览 compositor 缓存键加入 overlay）；`get_frame` 传入工程的 caption blocks；隐藏轨不画；无转写时文本 note 附原因；工具描述补充 captions（参数 schema 不变） | `crates/editroom-editor/src/preview.rs`、`crates/editroom-mcp/src/engine.rs`、`crates/editroom-mcp/src/tools.rs` |
| 共享转写/排版管线 | MCP `engine.rs` 私有 `caption_transcripts`；app 有异步 caption worker；magic/headless/get_frame 无 | `editroom-analysis::captions::{caption_transcripts, caption_transcripts_with, caption_blocks, caption_blocks_with}`：缓存优先、缺缓存且 provider 可用时本地 whisper 转写、跳过无音轨/离线素材，同一 `analysis.*` 设置与缓存目录；MCP `set_captions`/导出、magic、headless 都改用它 | `crates/editroom-analysis/src/captions.rs` |

**范围外（未改）**：字幕检查器/时间线 C1 块交互（`captions-ui9`）；tooltip/TabStrip/轨道头（`ui-shell9`）；
字幕块右键菜单、字体选择器等 issue 40 其它条目；未新增任何设置键、未新增 i18n key（无新增 UI 文案；日志与 MCP 描述为英文）。

## 1. 写前检索与复用结论（基点 `c3ab77e` 的行号）

| 能力 | 既有实现（file:line） | 复用结论 |
| --- | --- | --- |
| 字幕块排版 | `crates/editroom-project/src/captions.rs:335` `CaptionLayout::blocks` | 直接复用；所有路径都经它从转写词排块 |
| 字幕 overlay → RenderSpec | `crates/editroom-render/src/captions.rs:59` `caption_overlay`、`:139` `caption_text_spec_for`；`crates/editroom-render/src/spec.rs:309` `RenderSpec::captions`；`crates/editroom-render/src/compositor.rs:574` 合成器绘制（含 TextCache） | 直接复用；未另写绘制/字体/布局 |
| 合成导出带字幕 | `crates/editroom-editor/src/composed.rs:104` `ComposedExportOptions::caption_blocks`、`:457` `spec.captions = caption_overlay(...)`、`:367` `start_composed_export_from_settings` | 复用：magic 改为 `ComposedExportOptions::from_settings` + `caption_blocks` + `start_composed_export`；headless 同；不新建导出实现 |
| app 合成导出字幕 | `crates/editroom-app/src/backend/export_composed.rs:632` `spec.captions = caption_overlay(...)`；`crates/editroom-app/src/backend/editor/captions.rs:710` `blocks_for_export`、`:631` `overlay`；`crates/editroom-app/src/backend/preview_worker.rs`（overlay 注入预览缓存） | 复用思路与件；app 的异步 caption worker（`:225 run_worker`，可取消/增量消息、与 Search 单飞）保留给 GUI 实时预览，不改 |
| MCP 导出字幕 | `crates/editroom-mcp/src/engine.rs`（改前 `:3576` 起 `caption_blocks = Some(CaptionLayout::blocks(...))`） | 改为调用共享 `editroom_analysis::caption_blocks`，删掉本地重复布局 |
| MCP 转写加载 | `crates/editroom-mcp/src/engine.rs:5674` `caption_transcripts`（私有：`WhisperCli::discover()` + `TranscriptStore::with_default_dir()` + 循环转写） | **上移为共享实现**（`editroom-analysis::captions`），并补上 app worker 同款的 `has_audio` 跳过与失败原因；MCP 私有函数删除 |
| app 转写 worker 的 provider/cache | `crates/editroom-app/src/backend/editor/captions.rs:242-247`（`AnalysisConfig` → `whisper_cli`、`cache_dir`）、`crates/editroom-analysis/src/store.rs:54` `cached` / `:66` `transcribe`、`crates/editroom-analysis/src/config.rs` `AnalysisConfig::load` | 共享函数用同一套 API 与设置（同一缓存目录，GUI 缓存的转写 CLI/MCP 直接命中） |
| editor 预览帧 | `crates/editroom-editor/src/preview.rs`（`render_preview_at` 缓存 `PreviewCache`，按 revision 重建） | **扩展**：新增 `render_preview_at_with_captions(t, Option<&[CaptionBlock]>)`，同一 `render_spec_from_project` + `Compositor`；缓存键加入 overlay（与 app `preview_worker` 的缓存键思路一致），`render_preview_at` 委托为无字幕 |
| magic CLI 导出 | `crates/editroom-magic/src/cli.rs:394` 与 `:504` 两处 `start_composed_export_from_settings` | 合并为 `composed_export_options(&editor, overwrite)` 一处构造（含字幕块），两处调用 |
| headless `--export` | `crates/editroom-app/src/cli.rs:154` `start_export_with` | 有字幕块时改走 `start_composed_export`（同一 `RenderSpec::captions` 管线）；否则保持原简单路径不变 |
| 工具描述 | `crates/editroom-mcp/src/tools.rs:275` `get_frame` 描述 | 仅改描述文本（+captions），参数/必填/schema 不变 |

**不复用/保留重复的说明**：
- app 的异步字幕 worker（`backend/editor/captions.rs`）不改为调用同步共享函数：它要在 UI 线程之外分批发送 `Index`/`Update`/`Finished`、支持取消与与 Search 的单飞；同步函数供无事件循环的导出/取帧路径使用，二者共享底层 provider/store/config，不是第二份转写/缓存实现。
- 测试 `crates/editroom-app/tests/headless_captions.rs` 与 `crates/editroom-magic/tests/caption_export.rs` 各验自己的二进制端到端导出（app 还断言 stdout 空），跨 crate 无法共享测试辅助；首版近似度 0.91 曾登记台账，评审修复新增 app 范围/回退测试后相似度低于阈值，过期台账行已删除（`dup-ledger.py --check` 只剩原有 spikes 一行）。

## 2. 实现要点

- **`editroom-analysis::captions`**：`caption_transcripts_with(project, config)` 遍历 `project.captioned_clips()` 的素材：`has_audio` 为假或文件离线跳过；先用 `TranscriptStore::cached`，未命中且 `Provider::status().available` 时 `store.transcribe`（写回缓存）；provider 不可用/转写失败返回 reason。`caption_blocks(_with)` = `CaptionLayout::blocks`。`caption_transcripts`/`caption_blocks` 用 `AnalysisConfig::load()`（`analysis.*` 设置热加载，无新开关、无环境变量开关）。
- **MCP**：`get_frame` 仅当 `project.captions` 存在且未隐藏时调用 `caption_blocks`，交给 `render_preview_at_with_captions`；`caption_overlay` 再按 hidden/blocks 决定 None。`set_captions` 与导出改用共享函数；导出仍传 `Some(blocks)`（空则 overlay None）。`get_frame` 文本 note 在可见字幕轨但无转写时追加 `Captions: transcripts unavailable (…).`。
- **magic**：`composed_export_options` 在 `from_settings` 后设 `overwrite`，有字幕轨时写入 `caption_blocks`（不可用原因写 stderr）。
- **app headless**：`export_caption_blocks` 只在可见字幕轨且块非空时返回 `Some(blocks)`；`start_headless_export` 有块时用 `ComposedExportOptions::from_settings(editor.export_settings(), editor.project())`，把 `in_point`/`out_point` 存在时的范围映射到 `options.range`（与 `editroom-export::plan` 总是裁 in/out 的旧行为一致），设 `overwrite`/`caption_blocks` 后 `start_composed_export`；无块回落到 `start_export_with`。
- **editor**：`PreviewCache` 增加 `captions: Option<CaptionOverlay>`；`render_preview_at_with_captions` 以 `(revision, overlay)` 判定是否重建 compositor，`spec.captions = overlay`。`render_preview_at` 不变（等价传 None）。

## 3. 测试与红→绿证据

新增测试全部通过（单独运行与 `cargo test --workspace` 内）：

| 测试 | 内容 | 单独运行结果 |
| --- | --- | --- |
| `crates/editroom-analysis/tests/captions.rs`（3 个） | 假 whisper CLI：缓存未命中转写一次、二次命中不再调用；`CaptionLayout` 两段短语；provider 不可用退化为空块 + reason；`has_audio=false` 与离线文件跳过且不调用 CLI | 3 passed |
| `crates/editroom-editor/src/preview.rs` 单测 | 黑色 solid + 字幕轨：无块黑帧、有块出现白色像素、同 revision 去块重建缓存、隐藏轨不画 | 1 passed |
| `crates/editroom-mcp/tests/captions.rs` | 真 `editroom-mcp --stdio` 子进程 + 设置文件指向假 whisper：黑 solid + A1 音频，`set_captions` 前 `get_frame` 无亮像素，之后 >20 亮像素；**缓存命中但 provider 不可用（CLI 去掉可执行位）仍画缓存字幕且 note 不称 unavailable**；`hidden: true` 后归 0 | 1 passed |
| `crates/editroom-magic/tests/caption_export.rs` | 真 `editroom-magic --export --json` 子进程 + ffmpeg 生成黑底 tone 片源 + 假 whisper：导出帧 >20 字幕像素；**缓存命中但 provider 不可用仍画缓存字幕且 stderr 不称 without captions**；隐藏轨导出 0 像素 | 1 passed |
| `crates/editroom-app/tests/headless_captions.rs`（3 个） | 真 `editroom-app --export` 子进程：导出帧 >20 字幕像素、stdout 为空；隐藏轨 0 像素；**P2-2(a) 字幕 + in/out 0.4–1.2 s 导出时长 ≈ 0.8 s 且范围内仍有字幕像素**；**P2-2(b) 可见字幕轨、无缓存转写、provider 不可用 → 仍成功走简单路径（0 字幕像素）并在 stderr 说明** | 3 passed |

红→绿（把对应路径的字幕接线临时去掉后重跑新测试，均失败在「无字幕像素」，随后恢复并保持绿；日志在本目录）：

| 路径 | 红（临时去掉接线） | 日志 |
| --- | --- | --- |
| MCP `get_frame`（改回 `render_preview_at`） | `caption pixels: 0`（`RC=101`） | `red-mcp-get_frame.log` |
| magic CLI 导出（不设 `caption_blocks`） | `caption pixels in the export: 0`（`RC=101`） | `red-magic-export.log` |
| app headless `--export`（`export_caption_blocks` 直接 None） | `caption pixels in the export: 0`（`RC=101`） | `red-app-headless.log` |
| 评审 P2-1 magic（恢复为总是打印 unavailable） | 缓存导出仍画字幕但 stderr 误称 without captions（`RC=101`） | `red-magic-cached-unavailable.log` |
| 评审 P2-1 MCP `get_frame`（恢复为总是附 note） | 缓存字幕帧的 note 误称 `transcripts unavailable`（`RC=101`） | `red-mcp-cached-unavailable.log` |
| 评审 P2-2(a) app headless（去掉 range 映射） | `in/out range preserved: 2.000s (expected ~0.8s)`（`RC=101`） | `red-app-range.log` |

## 4. 验收门禁

（在 worktree 根运行；评审修复 `b24975b` 后在干净树重跑，退出码见 `gates/summary.txt` 与各日志）

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo test --workspace -j 3` | 0（74 个 test binary `test result: ok`，合计 1366 passed，0 failed） | `gates/test.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/evidence-build.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/evidence-clippy.log` |
| `scripts/api-snapshot.sh --check` | 0 | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0（`no unlisted duplicates, 1 ledger row(s) valid`） | `gates/dup-ledger.log` |
| `scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接指向主仓库 `.media`，跑完已删） | 0（`SMOKE OK: window rendered a non-blank frame`，2940×1846） | `gates/smoke.log` |

首次 clippy 失败（红）：新测试里的 `chunks_exact(3)` 触发 `clippy::chunks-exact-to-as-chunks`（`-D warnings`）→ 改 `as_chunks::<3>()`（提交 `1079cee`）后重跑为 0。

## 5. 风险 / 未验证项

- **headless `--export` 行为变化**：仅当工程有可见字幕轨且能排出块时切到合成导出（CPU 合成；视频按合成导出的 h264_videotoolbox → libopenh264、默认 `ExportSettings` 的 H.264 High 重编码，不再走 `editroom-export::plan` 的 stream-copy/滤镜路径）；无字幕/隐藏/无转写时仍走原简单路径。合成导出同样拒绝 HDR 工程；输出选项来自编辑器默认 `ExportSettings`（headless 没有 `--export-vertical/--export-reframe` 标志，与改前一致，均为原始画幅）。
- **同步转写阻塞（评审 P2-3）**：headless `--export` 与 MCP `get_frame` 在字幕缓存未命中时会同步调用本地 whisper 转写，没有调用级超时；每个素材受 `analysis.whisperTimeoutSecs` 限制（默认 300 s），多素材时 CLI/MCP 调用可被逐个阻塞。已写入 README；由 Leader 记 issue 跟进（如需要调用级超时/后台转写）。
- **真实 whisper 模型未在本轮跑**：三条路径的转写用假 whisper CLI + 临时缓存目录（`analysis.whisperBin/whisperModel/whisperFlavor/whisperLanguage/cacheDir` 设置键，经 `EDITROOM_SETTINGS_PATH` 隔离）；真实模型的转写质量/耗时沿用 `editroom-analysis` 既有实现，未本轮复测。
- **MCP `get_frame` 每次调用重新读设置并可能探测 whisper CLI**（与 `set_captions`/导出相同，未做进程内缓存）；只有存在可见字幕轨时才走这段。
- **预览缓存重建（评审 P2-4）**：`Editor::render_preview_at_with_captions` 的缓存键是 `(revision, overlay)`，overlay 变化（例如转写块到达/字幕文本改动）时重建 compositor 并重新跑一次 `probe_source_colors`；本轮保持原样（按 revision 缓存 probe 结果属单独优化），只影响 overlay 变化/首次带字幕的那一帧。
- **Windows / 非 unix**：三个新集成测试标 `#![cfg(unix)]`（假 whisper 是 sh 脚本、权限 0755），未在 Windows 编译运行；核心逻辑仅用跨平台 API。
- **MCP 工具文档**：仓库没有 `docs/MCP.md`；工具契约即 `crates/editroom-mcp/src/tools.rs` 的 `description`（已补充 captions；参数 schema 未变）。
- **无设置/i18n 变更**：没有新增 settings key（沿用 `analysis.*`）、没有新增 UI 文案（i18n Key 计数不变）；CLI/MCP 新日志为英文 stderr / 工具 note。
- **其他 agent 并发**：门禁期间机器上有其它 worktree 的 cargo 构建（负载 18–35）；所有退出码为实际运行结果。


## 6. 评审修复（ACCEPT WITH CHANGES → 已修，`b24975b`）

评审无 P0/P1，两条 P2 已修、另两条记录：

- **P2-1 缓存转写 + provider 不可用时误报“无字幕”**：
  - magic `crates/editroom-magic/src/cli.rs` `composed_export_options`：隐藏轨直接跳过（不加载转写、不传块）；只在 `blocks.is_empty()` 且 `unavailable` 有值时打印 `transcripts unavailable (…); exporting without captions`——缓存有词但 provider 此刻不可用时不打印。
  - MCP `crates/editroom-mcp/src/engine.rs` `tool_get_frame`：`caption_note` 只在 `blocks.is_empty()` 时保留；画出了字幕的帧不再附 `Captions: transcripts unavailable (…)`。
  - 回归测试：magic 测试在首次导出写入缓存后把假 whisper 脚本 chmod 0644（provider 不可用但 provider version 不变 → 缓存命中），再导出断言 >20 字幕像素且 stderr 不含 `without captions`/`transcripts unavailable`；MCP 测试同样在缓存命中后 chmod 0644，再 `get_frame` 断言仍 >20 像素且 note 不含 `transcripts unavailable`。红证据 `red-magic-cached-unavailable.log`、`red-mcp-cached-unavailable.log`（恢复旧逻辑时测试失败）。
- **P2-2 headless `--export` 测试缺分支**：`crates/editroom-app/tests/headless_captions.rs` 新增：
  - `headless_export_with_captions_keeps_the_in_out_range`：字幕 + `in_point=0.4`/`out_point=1.2` → 合成导出的输出时长 ≈ 0.8 s（`editroom_media::probe`）且范围内字幕仍绘制；去掉 `options.range` 映射时红（`red-app-range.log`：2.000 s）。
  - `headless_export_without_transcripts_falls_back_to_the_simple_path`：可见字幕轨、空缓存、provider 不可用 → 导出成功（简单路径）、stdout 空、stderr 含 `transcripts unavailable` 与 `exporting without captions`、0 字幕像素。
- **P2-3 同步转写/重编码**：已写入 README 与 §5（无调用级超时，每素材 `analysis.whisperTimeoutSecs`；有字幕渲染时从 stream-copy 简单路径切到合成导出 H.264 High 重编码），供 Leader 记入 `docs/issues/README.md` 跟进。
- **P2-4**：`render_preview_at_with_captions` 在 overlay 变化时重跑 `probe_source_colors`，本轮不改，已记录在 §5。
- **台账**：评审修复让 app/magic 两个端到端测试文件不再达到 0.8 近似阈值，`docs/DUPLICATES.tsv` 的过期行已删除，`dup-ledger.py --check` 重新为 0。
- 门禁在修复提交 `b24975b` 的干净树上重跑：fmt / clippy / test（1366 passed）/ evidence-build / evidence-clippy / api-snapshot / dup-ledger / dup-selftest / smoke 全部 0（§4 日志已刷新；单独运行的受影响测试 magic 1、MCP 1、app 3 均 ok）。
