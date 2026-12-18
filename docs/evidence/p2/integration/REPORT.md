# P2 integration-parity — 编辑器内核 / 导出 / 工具层接通报告

分支：`team/integration-parity`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/integration-parity`，基于 `main 263d3ac`）。
范围：`crates/editroom-editor/**`（合成预览、合成导出、`apply_project`/`set_in_out`）、`crates/editroom-render/**`（adapter、导出、字幕、transform 动画）、
`crates/editroom-export/**`（音频计划公开入口 + typed 字段）、`crates/editroom-magic/**`（apply / CLI 导出，最小修改）、
`crates/editroom-mcp/src/**`（engine/tools/tests）、`scripts/{p2-integration-evidence,mcp-smoke.*,magic-evidence}.sh`、本文档与 `docs/evidence/p2/{integration,mcp,magic}/`。
不改 `crates/editroom-app/**`（由 ui-parity 并行接入）；无新增外部依赖（仅在 workspace 增加 `editroom-editor → editroom-render` 路径依赖，`Cargo.lock` 随之更新）。

## 提交

- `c4e1a21` feat(editor): composed preview and composed export wiring render, audio DSP and ffmpeg
- `a2f1e81` fix(editor,render): keep Editor Send (media provider per preview call); clippy cleanup
- `cb53308` feat(magic): apply plans through Editor::apply_project as one undo step; composed export in CLI
- `18fc2d0` feat(mcp): wire grade, transition, speed, text, edit, effects, transform, track, sequence tools
- `895b5b5` feat(render): caption overlay API, transform zoom/move animation, RenderPlan parity test
- 本证据提交：docs/evidence（integration/mcp/magic）、scripts、API snapshot。

## 1. 编辑器合成预览 API（editroom-editor）

| 项 | 位置 |
| --- | --- |
| `PreviewFrame { width, height, data }`（BGRA8 straight alpha）+ `to_bgra_frame(t)` + `mean_abs_diff` | `crates/editroom-editor/src/preview.rs:23` |
| `PreviewCache`（按 `Editor::revision` 缓存 `Compositor`、LUT 烘焙与文字栅格缓存、notes） | `crates/editroom-editor/src/preview.rs:77` |
| `Editor::render_preview_at(&mut self, t) -> Result<PreviewFrame, EditorError>` | `crates/editroom-editor/src/preview.rs:97` |
| `Editor::preview_notes(&self) -> Vec<String>`（渲染器 notes + provider notes） | `crates/editroom-editor/src/preview.rs:137` |
| `EditorError::Render(editroom_render::RenderError)`（+ From/Display/source） | `crates/editroom-editor/src/error.rs:13` |

行为与性能口径：

- 每次调用用 `render_spec_from_project(&project)` 编译 `RenderSpec`，再 `Compositor::render_frame(t, &mut MediaProvider)`。
  revision 变化（任何编辑/撤销/重做）才重建 `Compositor`（校验 spec、加载 `.cube` 并烘焙 33³ 表）；否则复用缓存。
- **`MediaProvider` 每次调用新建**：其 FFmpeg 解码器集合不是 `Send`，放进 `Editor` 会让 `Editor` 不再是 `Send`（MCP worker 需要 `Send`）。
  代价是预览每帧重开解码器（普通视频走 `editroom-media::VideoDecoder`，alpha 走 ffmpeg 管道并缓存 probe 于本次调用内）；合成器的 LUT/文字缓存仍跨帧保留。
  `preview.rs` 的文档注释已与本实现一致（只缓存 compositor，不缓存 media provider）。
- 失败语义：非有限 `t` → `EditorError::Unsupported`；坏 spec/缺失 LUT/字体/解码 → `EditorError::Render(...)`（不可解码的媒体层由合成器跳过并记入 `preview_notes`，不伪造像素）。
- 帧耗时：CPU 合成器单线程；1080p 调色满帧在并发构建负载下实测中位 174–199 ms/帧（口径：`render_frame` only，Apple M4 release，见
  `docs/evidence/p2/render/REPORT.md` §4.1），不是实时播放路径；预览适合静止/拖动 scrub 帧。640×360 证据工程导出 72 帧整条流水线（含音频混合、H.264 编码、抽帧比较）
  用时 6518 ms（`summary.txt`，同时机器上有并行负载，仅作量级口径，不是纯合成帧基准）。

测试（`crates/editroom-editor/tests/integration.rs`，经 `Editor` 调用看到像素差异）：

| 测试 | 断言 |
| --- | --- |
| `preview_shows_a_grade_change` | `set_grade`（曝光 +0.8/对比 +12/饱和 +20）后与基线 mean abs diff > 2.0；`clear_grade` 恢复 < 1e-6 |
| `preview_shows_a_lut_look` | 17³ `warm.cube` 作为 look 后与基线 diff > 1.0 |
| `preview_shows_a_dissolve_midpoint` | 对第二个 clip `set_transition(Dissolve 0.5)`，cut 前 0.2 s 与无转场 diff > 1.0 |
| `preview_shows_title_text` | `add_text` 空标题无变化；`apply_project` 写入 `"Integration Title"` 后 diff > 0.2 |
| `preview_shows_freeze_and_speed` | `freeze=Some(true)` 与基线 diff > 2.0（undo 恢复 < 1e-6）；`set_speed(2.0)` 与 1× diff > 2.0 |

## 2. 合成导出（真实生效）

主路径：`Editor::start_composed_export`（旧 `start_export` / `start_export_with` 不变，仍走 `editroom-export::plan/export`）。
分工：旧路径负责简单时间线的流拷贝/过滤重编码（P1 契约）；合成路径负责 grade/LUT/转场/叠加/文字/定格/变速/倒放/reframe + DSP 音频 + ffmpeg 编码。两路径无文件级近似重复（`dup-ledger --check` 绿）。

| 能力 | 位置 |
| --- | --- |
| `ComposedExportOptions`（container mp4/mov/mkv/webm、`Reframe{shape,height,center}`、`loudness_lufs`、`true_peak_db`、`include_audio`、`range: Option<(f64,f64)>`、`overwrite`、`protected_paths`、`encoder`/`audio_encoder`/`ffmpeg`） | `crates/editroom-editor/src/composed.rs:53` |
| `ComposedExportOptions::from_settings(&ExportSettings, &Project)`（format→container、shape/custom_size→Reframe、`rangeOnly`→in/out；WAV/FCPXML 与显式 crop 明确拒绝） | `crates/editroom-editor/src/composed.rs:110` |
| `Editor::start_composed_export(output, options) -> Result<ExportJob, EditorError>` | `crates/editroom-editor/src/composed.rs:240` |
| `Editor::start_composed_export_from_settings(output, overwrite)` | `crates/editroom-editor/src/composed.rs:332` |
| 导出线程：`render_spec_from_project` → 音频计划/渲染/WAV → `export_composed` → ffprobe 汇总 | `crates/editroom-editor/src/composed.rs:345` |
| 目标守卫（共享 `editroom_export::paths_same`：存在文件按 Unix dev+inode 比较硬链接/符号链接，缺失目标用 canonical 父目录+文件名，仅 macOS/Windows 大小写折叠；拒绝目录、工程文件、素材、protected、已存在且未 overwrite） | `crates/editroom-export/src/paths.rs:17`、`crates/editroom-editor/src/composed.rs:203,240` |
| 时间范围（帧取整）+ 后合成 reframe（cover 缩放 + 中心裁剪，源自 `ExportSettings.canvas_and_offset` 数学） | `crates/editroom-render/src/export.rs:453`、`crates/editroom-render/src/reframe.rs:189` |
| 编码器：H.264 容器 `h264_videotoolbox → libopenh264 → Export 错误`（拒绝 x264/x265）；WebM `libvpx-vp9 → libvpx` + `libopus → opus → libvorbis → vorbis` | `crates/editroom-render/src/export.rs:212,292` |
| 容器 mkv/webm 分支、`Container::is_webm()`、`ReframeOutput`、`ExportReport.command` | `crates/editroom-render/src/spec.rs:420` 起 |
| 音频计划公开入口 `editroom_export::audio_render_plan(project, options, range)`；typed `clip.eq`（关闭时也不回落到 legacy `other.eq`）、`fade_*_curve`、`voice_isolation` 优先；clip 级 `other["muted"]`（Magic `SetMute`，也覆盖 linked 画面 clip 的 mute）跳过且不解码 | `crates/editroom-export/src/plan.rs:1119,976` |
| 音频 DSP：`render_audio`（48 kHz stereo、EQ/曲线 fade/mute/solo/duck/speed、EBU R128 两遍 + true-peak limiter）→ `write_wav_f32` 临时 WAV（任何退出路径删除） | `crates/editroom-export/src/audio.rs:160`、`crates/editroom-editor/src/composed.rs:345` |

一致性与安全：返回同一个 `ExportJob`（进度单调 0→1、`cancel()`、`wait()`、`result()`、`active_export()` 忙碌语义）；输出写目标目录临时文件、
ffmpeg 成功后才原子 rename；失败/取消/回调 panic 由 `editroom-render` 的 `ChildGuard`/`TempGuard` 与 editor 的 `WavGuard` 清理；
`ExportReport` 由 render 报告 + ffprobe（`MediaSummary`）+ `AudioRenderReport` 组成。

端到端测试（`crates/editroom-editor/tests/integration.rs`）：

- `composed_export_e2e_vertical_loudness_and_preview_parity`：两段视频（第一段 `warm.cube` look + 曝光/对比/饱和 + dissolve 0.5 s 进第二段）、
  V2 ProRes 4444（`yuva444p10le`，50 % 红）alpha overlay、V3 标题、A2 音乐（增益 −6 dB、fade 0.2/0.4、EQ bass +2 dB）、
  `Reframe{Vertical}`、`-14 LUFS`、`-1.5 dBTP`。断言 ffprobe：h264、180×320、30 fps、aac 48 kHz 2ch、时长=时间线（transition 让 clip2 缩到 3.5 s → 7.5 s）；
  ffmpeg `ebur128=peak=true` 测得 integrated 在 −14 ±1.5 LU、true peak ≤ −0.4 dBFS；导出抽帧 vs `render_preview_at(1.0)`（序列画布经同一 `reframe_centered`）mean abs diff **2.3179/255**（阈值 14）。
- `composed_export_range_and_overwrite_guards`：`range=(1.0,3.0)` 输出 2.0 s；已存在目标无 overwrite 拒绝、overwrite 成功；target 等于 protected path / 工程文件拒绝且文件字节不变；无关输出在 protected 设置下成功。
- `composed_export_cancel_leaves_no_output_or_temp_files`：取消后无输出、无 `.audio.wav`/临时文件残留。
- `composed_export_options_from_export_settings`：shape/loudness/rangeOnly→range 映射；WAV 与显式 crop 被拒绝（不静默忽略）。
- `composed_export_aligns_audio_to_the_video_frame_count`：非帧对齐 range `(0.0, 1.01)` @30 fps 取整为 30 帧 = 1.0 s；`AudioRenderReport.frames == 48_000`，ffprobe 视频/音频流时长均 ≈1.0 s 且相差 <0.02 s（音频长度与视频帧数对齐，不依赖 `-shortest`）。
- `crates/editroom-export/tests/plan.rs::muted_clip_is_skipped_by_the_audio_plan_and_typed_eq_has_no_legacy_fallback`：clip 级 mute 跳过且不解码（缺失文件不报错）并写 note；解除 mute 后到达缺失文件错误；typed `eq` 关闭时不回落 `other.eq`。
- `crates/editroom-render/tests/parity.rs`：`core_render_plan_and_render_spec_agree_on_the_sample_project`（见 §5）；`compositor_applies_typed_transform_zoom_animation`。
- render 单元测试：`only_allowed_encoders_are_accepted_per_container`、`reframe_centered_covers_and_crops_around_the_center` 等。

## 3. Magic 接通新能力（editroom-magic）

- `Editor::apply_project(project, label)`（`crates/editroom-editor/src/document.rs:694`）：先 `Project::to_json()` 校验（非法数值拒绝，文档不变），
  再以一次 `edit` 记录 undo 步（内容相同不记步），revision 递增使预览缓存失效。
- `apply_plan(&mut Editor, &plan)`（`crates/editroom-magic/src/apply.rs:79`）：`apply_plan_draft` 生成目标工程后经 `Editor::apply_project` 一步装入；
  **24 种 `MagicEdit` 全部生效**，`step_supported` 全为 true（`apply.rs:169`），`unsupported_steps=0`。
  每步状态由草稿逐步应用求出（applied/unchanged），整个计划 `undo_steps=1`（记在最后一个变化步上）；`SetLoudness` 在改动任何状态前校验
  范围（LUFS ∈ −70…0，dBTP ≤ 0），目标工程先 `to_json` 校验，再先写导出设置、后 `apply_project`，失败时恢复旧导出设置并返回错误
  （测试 `loudness_targets_are_validated_before_anything_changes`）。clip 级 `SetMute` 写 `clip.other["muted"]`，由音频计划在导出/混音中跳过该 clip
  （见 `muted_clip_is_skipped_by_the_audio_plan_and_typed_eq_has_no_legacy_fallback`），不再是“只写字段不生效”。单测覆盖：look/grade/frame、
  title Place/Type/FadeIn/FadeOut、Move/SetSpeed/SetSpeedRamp/SetFreeze/Transition/SetZoom/ClearZoom/SetMute(Clip+Track)/AddTrack/Relayout/SetInOut/SetLoudness、Place+Blade 映射。
- `Editor::set_in_out(in_point, out_point)`（`crates/editroom-editor/src/document.rs:644`）：一次 undo 步；两者都给时 out≤in 拒绝；交叉时清除另一端。
- magic CLI（`crates/editroom-magic/src/cli.rs:365,393,502`）：`--export` 改走 `Editor::start_composed_export_from_settings`，并把
  `project.other.loudness`（Magic `SetLoudness`）映射到 editor 导出设置；完整提示词（含标题/转场）现在可导出（`scripts/magic-evidence.sh` 的
  `full-export` 期待 exit 0，`docs/evidence/p2/magic/ffprobe-full.txt` 记录产物；REPORT 由脚本重新生成）。

## 4. MCP 工具接通新能力（editroom-mcp）

`crates/editroom-mcp/src/engine.rs`：

| 工具 | 实现位置 | 语义 |
| --- | --- | --- |
| `get_grade` / `set_grade` | `engine.rs` | 读/写 typed `ColorGrade`；字段照原版：look（内置名/.`cube` 存在且可读校验，`"none"` 清除）/look_intensity/exposure/contrast/saturation/temperature/tint/**shadows_level/midtones_level/highlights_level**/enabled/**look_expects(log|rec709)**；仅 video/image（audio/title/solid 明确报错）；范围 clamp 同原版；多 clip 一步 undo |
| `add_transition` / `set_transition` | `engine.rs` | `Editor::set_transition`（dissolve/dipToBlack/wipe/none），自动让位 |
| `set_speed` | `engine.rs` | `Editor::set_speed` 0.05..100，链接片段跟随 |
| `set_speed_ramp`（新增定义） | `engine.rs` | 原版 schema：`clip_id, speed, from, to, ease(0.4), around(1), remove`；文件秒→points 换算与 `Project::set_ramp`（sticky=false，后续片段跟随），`remove` 经 `retime` 清 ramp；一步 undo |
| `duplicate` / `duplicate_clip` | `engine.rs` | `Project::duplicate_clips` + 可选 `start` 移动副本（一步 undo） |
| `detach_audio` | dispatch 内 | `Editor::detach_audio` |
| `freeze_frame` | `engine.rs` | `Editor::freeze_frame`（at 默认中点，seconds 默认 2） |
| `add_text` / `add_title` | `engine.rs` | 原版默认轨规则：无 `track` 时选 V1 之上第一个空闲视频轨（无则新建轨），**不裁让 V1**；显式 `track` 才 `resolve_overlaps` 裁让；start/duration 帧对齐，duration 做 `MIN_CLIP`/一帧校验；一步 undo（回归 `default_add_text_never_trims_v1_and_image_durations_are_not_capped_to_five_seconds`） |
| `reverse_clip`（新增定义） | `engine.rs` | `Editor::reverse` |
| `add_track`（新增定义） | `engine.rs` | kind (+可选 label)；加轨与 label **同一步 undo** |
| `set_sequence`（新增定义） | `engine.rs` | `Project::set_sequence` + 可选 fps/hdr，一步 undo |
| `set_effects`（新增定义） | `engine.rs` | 原版 schema：`clip_id` + 顶层 `voice_isolation/equalizer/hue_saturation/levels/mask/blend/grain/green_screen`；每项接受对象/`{remove:true}`/false，未知字段拒绝、范围钳制；声音效果落到 audio clip 或 video 的 linked 音频 clip；render 未消费的已存效果在结果 `unsupported_effects` 中列出（mask/green_screen/hue_saturation/levels/grain）并附 note；一步 undo |
| `set_transform`（新增定义） | `engine.rs` | 原版 schema：`clip_id, scale(0.05..10), x/y(±5), focus_x/focus_y, zoom(in|in_out|out|off), zoom_from/seconds/start/smooth, x_move/y_move + from/focus/seconds/start/smooth, reset(别名 remove)`；写入 core `ClipTransform` 的 `ZoomMove`/`AxisMove`；仅 video/image/solid（title/audio 明确报错）；一步 undo |
| `set_in_out` | `engine.rs` | 改走 `Editor::set_in_out`，in+out 同设为 **1 个 undo 步**（原为 2 步） |
| `add_clip` | `engine.rs` | 任意 `start`/`source_start`/`duration`（帧对齐；越界/锁定轨/类型校验在改文档前完成）；视频带声生成 linked 对；重叠片段 `resolve_overlaps` 裁让；**1 个 undo 步**（+ 需要时的 Import 步）；图片 duration 上限放宽到 3600 s（默认 5 s），`source_start` 对图片归 0 同原版 |
| 未知参数 | `engine.rs::validate_known_args` + `tools.rs` definitions | 每个工具的调用参数按 `tools/list` JSON Schema `properties` 校验，未声明键一律报错 `unknown argument ...`，不再静默丢弃 |
| `move_clip` / `move_clips` | 已有 | 不变（同轨移动；换轨仍明确 unsupported） |

`tools.rs`：62 个工具定义（原 56 + 6 新定义 `set_speed_ramp`/`reverse_clip`/`add_track`/`set_sequence`/`set_effects`/`set_transform`），
更新了所有此前标 unsupported 的描述与 schema；别名（add_title/duplicate_clip/set_transition/save_project）不变。安全守卫（Host/Origin/路径/保存/导出/规范化比较）未变。
测试：`cargo test -p editroom-mcp` 53 passed（39 lib 单测 + flow 1 + http 9 + stdio 4）；`scripts/mcp-smoke.py` **183 checks 全 PASS**（`docs/evidence/p2/mcp/mcp.log`）。
仍保留的受限项（非整工具 unsupported）：`set_track` label/gain、`set_audio` fade_in/fade_out、`set_marker` 修改既有 marker / 非 yellow color、`export` 仍走旧 P1 导出（不支持 format/shape/loudness）；原版 45 工具中未列入 tools/list 的 13 个（download_media/analyze_media/get_transcript/look_at_media/note_media/get_frame/set_captions/remove_range/list_looks/auto_edit/set_title_style/add_solid/set_solid_color）原因见 MCP REPORT 第 9 节。

## 5. render adapter 补全

| 项 | 位置 |
| --- | --- |
| Caption blocks 渲染 API（消费 `editroom_project::CaptionLayout::blocks` 的 `CaptionBlock`）：`caption_text`（活动期整句）、`caption_active_word`、`caption_text_spec_for(style, block, t, w, h)`（字号/描边/阴影按 `min(w,h)/1080` 缩放，同原版 `CaptionRenderer.swift:126`；reveal 用 `TextSpec.visible_chars` 画整句但未说词透明保持居中；highlight 用 `TextSpec.highlight` 给当前词着色）、16:9 兼容包装 `caption_text_spec`、`composite_captions`（逐块文字栅格化合成；`CaptionAlign` → `TextAlign`） | `crates/editroom-render/src/captions.rs:106,213`、`crates/editroom-render/src/text.rs:83` |
| Transform 动画：`RenderLayer.animation: Option<editroom_project::ClipTransform>`（adapter 映射 typed transform 的 zoom/xMove/yMove），`effective_transform` 每帧按 `ClipTransform::at(t - start)` 求值（`at` 返回 None = 满帧 identity），compositor 的 solid/media 路径共用 | `crates/editroom-render/src/compositor.rs:292`、`spec.rs`、`project.rs` |
| `RenderPlan`（core）vs `RenderSpec`（render）一致性测试 | `crates/editroom-render/tests/parity.rs`：同一工程（grade+filmPrint、zoom 动画、blend Screen+opacity 75 %、fade 曲线、freeze、speed 1.5、reversed、dissolve、solid、中英标题+描边/阴影、音频 EQ/duck、字幕样式）逐项比对层序/时间/来源/grade 数值/transform/混合/文本/fade/转场 span，并在 9 个采样时间比较 `frame_at` 的 source_time（reversed 对 file_time）、freeze/reversed 标志与动画 transform；全部一致。 |
| 字幕渲染测试 | `captions::tests`：reveal 整句居中且只绘制已说词（早期帧与整句帧同左边界/垂直带）、字号/描边按 `min(w,h)/1080` 缩放（360×640 vs 1080×1920 像素高度 1:3）、highlight 颜色出现在当前词像素、`composite_captions` 块内改像素/块外不动。 |
| 动画像素测试 | `compositor_applies_typed_transform_zoom_animation`：zoom 从 1.0 到 base 0.5，角像素由蓝变黑、中心保持。 |

## 6. 证据

`docs/evidence/p2/integration/`（由 `CARGO_JOBS=2 scripts/p2-integration-evidence.sh` 生成，exit 0）：

- 场景（`crates/editroom-editor/examples/integration_evidence.rs`）：序列 640×360@30；V1 clip-a `clip-a.mp4`（0–1.4 s，source 0.5，`warm_print.cube` look + 曝光 0.35/对比 10/饱和 15/色温 6）经 Smooth dissolve 0.5 s 到 clip-b（`clip-b.mp4`，source 0.5，Golden hour look 0.8）；V2 `overlay.mov`（ProRes 4444 `yuva444p10le`，50 % 红）；V3 标题 `Editroom · Integration`（Helvetica 粗体，72，描边 6，阴影 10/5）；A2 `music.m4a` 0–2.4 s（增益 −6 dB、fade 0.2/0.4、EQ bass +2/treble +1）。导出：vertical 9:16 → 360×640，−14 LUFS，−1.5 dBTP，mp4，`h264_videotoolbox` + `aac`。
- `ffprobe.txt`：h264 360×640 yuv420p **30/1 fps**，`nb_read_frames=72`，duration **2.400000**；aac 48 kHz stereo 2.400 s；size 131897 bytes。
- `ebur128.txt`（`ffmpeg -filter_complex ebur128=peak=true`）：**Integrated I = −14.0 LUFS**（最终摘要行），`Peak: −7.0 dBFS`。
  口径说明：混音后 DSP 报告（`summary.txt`）：归一化前 −15.58 LUFS / true peak −8.57 dBTP → 增益 +1.58 dB → −14.00 LUFS（limiter ceiling −1.5 dBTP 已启用但信号峰值仅 −6.99 dBTP，未触限幅）。
- `compare.txt`：t=1.10 s（dissolve 中点）`render_preview_at` 的 640×360 帧经同一 `reframe_centered(360×640, 0.5, 0.5)` 与 `composed.mp4` 抽帧比较：
  **mean abs diff = 2.0267 / 255**（阈值 14，PASS）。口径：导出为 H.264 有损编码 + VT 编码器 yuv420p 色彩转换；预览是同一合成器的 BGRA 直接帧。
- `summary.txt`（本次重跑，评审修复后）：`elapsed 3095.8 ms`、`bytes 131897`（同时机器上有并行负载，仅作量级参考）。
- `frame_direct_1.10s.png`（360×640，预览 reframe 后）与 `frame_export_1.10s.png`（从 composed.mp4 抽取）入库；`composed.mp4`（132 KB）入库；`summary.txt`/`warm_print.cube` 入库。
- MCP 证据：`docs/evidence/p2/mcp/mcp.log`（**210 checks PASS**，HEAD 由脚本注入为评审修复代码提交 `7bfc757`）。
- Magic 证据：`docs/evidence/p2/magic/` 由 `scripts/magic-evidence.sh` 重建（完整提示词导出成功 + `ffprobe-full.txt` + 重新生成的 REPORT.md）。
- 门禁日志：`docs/evidence/p2/integration/gates/`（`LOG_DIR=docs/evidence/p2/integration/gates scripts/gates.sh`，见 §8）。

## 7. 复用与重复登记（写前检索结论）

| 候选既有实现 | 位置 | 结论 |
| --- | --- | --- |
| 视频合成（调色/LUT/转场/叠加/alpha/文字/定格/变速/倒放/reframe） | `editroom-render`（`Compositor`/`render_spec_from_project`/`export_composed`） | **复用**并扩展：没有在 editor 重写合成；预览和导出都调它。 |
| 音频混音/响度/EQ/fade/duck/limiter | `editroom-export::audio_render_plan`/`render_audio`（内部 `editroom-audio::mix`） | **复用**：新增公开 `audio_render_plan`，editor 只做编排与临时 WAV 生命周期；未复制 DSP。 |
| ffmpeg 定位/ffprobe/编码器列表 | `editroom-export::{locate_ffmpeg, ffprobe}`；`editroom-render::export` | **复用**；`editroom-render` 编码器选择补 `select_encoder_for`/`select_audio_encoder` 并移除 libx264（旧 `select_encoder` 保留签名但只允许 videotoolbox→openh264）。`editroom-export::plan_with` 的旧 filter-graph 视频路径未删除（旧 API 兼容），与合成路径职责分工已在 §2 写明；`dup-ledger --check` 无新增近似文件对（仅既有 1 行 spike 台账）。 |
| 预览 `BgraFrame` | `editroom-media::BgraFrame` | `PreviewFrame` 保持同布局并提供 `to_bgra_frame(t)`；不把 decoder 塞进 Editor（见 §1）。 |
| 整工程一步撤销 | `editroom-magic::draft::apply_plan_with_history` | 复用其草稿逻辑；在 editor 加 `apply_project` 公开入口（最小实现，不复制草稿）。 |
| 字幕排版 | `editroom-project::CaptionLayout::blocks` | **复用**：render 只消费 `CaptionBlock`，不重做切词/停顿/修正逻辑。 |
| MCP 新工具逻辑 | `Editor`/`Project` 公开 API（`set_grade`/`set_transition`/`set_speed`/`duplicate_clips`/`resolve_overlaps`/`apply_project`…） | **复用**，engine 不直接改 private 字段；多步编辑走 `apply_project_change`。 |
| 依赖 | workspace 内 `editroom-render` | 无新外部 crate；许可/供应链不变（`ab_glyph`/`serde_json` 已在 `Cargo.lock`）。 |

## 8. 门禁与命令结果

环境：macOS arm64（Darwin 27.2.0），Rust 1.100.0；所有 cargo `-j 2`；使用本 worktree 自己的外盘 target 目录
（`/Volumes/DataExt/tmp/cargo-targets/integration-parity-c30a629d`，未覆盖主仓库/其他 worktree）。
门禁：在干净树（HEAD `a3376b8`，`uncommitted files: 0`，2026-12-18 16:40:59 +0800）上运行
`CARGO_JOBS=2 LOG_DIR=docs/evidence/p2/integration/gates scripts/gates.sh`，结果 **GATES GREEN**，10 项全 0（日志见 `gates/`；
`.media/demo` 已在本次会话生成，故未再触发 `demo-media`）：
`build=0 (17s) test=0 (66s) clippy=0 (5s) fmt=0 (1s) build-evidence=0 (7s) clippy-evidence=0 (1s) api-snapshot=0 (0s)
dup-ledger=0 (0s) dup-selftest=0 (0s) smoke=0 (3s)`；`gates/summary.txt` 记录该 HEAD 与未提交文件数 0
（门禁日志与本节回填随后的文档提交不改源码）。另单跑：
`cargo test -p editroom-editor --test integration`（10 tests）、`cargo test -p editroom-render`（110 lib + 2 parity + 1 doc）、
`cargo test -p editroom-magic`（80 lib + 7 cli）、`cargo test -p editroom-mcp`（54：40 lib + flow 1 + http 9 + stdio 4）、
`MCP_SMOKE_LOG=docs/evidence/p2/mcp/mcp.log CARGO_JOBS=2 scripts/mcp-smoke.sh`（210 checks PASS）、
`CARGO_JOBS=2 scripts/p2-integration-evidence.sh`（exit 0）、`CARGO_JOBS=2 scripts/magic-evidence.sh`（见 magic.log / REPORT）。

## 9. 未验证 / 剩余风险

- **app 接线不在本分支**：ui-parity 需调用 `Editor::render_preview_at`（监视器静止帧）、`ComposedExportOptions::from_settings` +
  `Editor::start_composed_export_from_settings`（导出面板）与 Magic/MCP 状态展示；本分支只提供稳定 API，不改 `editroom-app`。
- **预览语义**：`render_preview_at` 总是序列画布尺寸（不应用导出 shape/reframe；导出才 reframe）；字幕 overlay 未自动叠加到预览/导出（render 提供
  `composite_captions`，调用方需按 `CaptionLayout::blocks` 结果自行叠加）；每帧新建 `MediaProvider`（无跨帧解码器复用，alpha overlay 每帧一个 ffmpeg 子进程）。
- **合成导出限制**：显式 `crop` 矩形与 WAV/FCPXML 不支持（`from_settings` 明确 Err）；mkv/webm 与 mov 分支只有编码器选择单测，未做端到端 ffprobe 证据
  （本机唯一端到端为 mp4/H.264/AAC）；WebM 需本机 ffmpeg 含 libvpx/opus（未实测）；HDR 项目拒绝（SDR Rec.709 only）；HEVC alpha 依赖 ffmpeg 解码出 alpha，否则按 render 报告的
  fallback 记 note 并走不透明；音频 clip 级 `SetMute`（Magic 写 `clip.other["muted"]`）尚未被 DSP 混音器/导出读取（仅轨道 mute/solo 生效）；
  音频变速仍为线性重采样（tape）非保音高；范围导出按帧对齐后时长可能比请求范围差 <1 帧；`Reframe` 的 crop 中心只用于 aspect 裁剪，不改变 AR 相同的缩放。
- **Magic**：CLI 的 apply 走 Project+History 草稿路径（一步撤销），Editor 路径走 `apply_project`（单测覆盖）；两条路径由 `apply_plan_draft` 共用同一目标；Magic 的
  `SetLoudness` 在 Editor 路径写入 editor 导出设置、在 CLI 路径经 `project.other.loudness` 映射到导出设置；其余未移植项仍见 magic REPORT。
- **MCP**：仍是 headless 独立进程（不连 GUI）；`add_clip` 重叠时按 `resolve_overlaps` 裁让而非报错；`set_effects` 只存模型字段（render 目前仅对 EQ/alpha 等部分效果消费，
  mask/greenScreen/grain/hueSaturation/levels/dropShadow 的渲染在 render 报告中仍列为未实现）；`export` 仍为旧 P1 路径；`move_clip` 跨轨、`get_frame`/`auto_edit` 等未接。
- **平台**：只在 macOS arm64 验证；Linux/Windows 未实机运行（mkv/webm/rename 语义等未测）。
- **合成后 reframe 的锐度**：导出先按序列画布合成（BGRA），再单次双线性 `reframe_centered` 缩放到输出尺寸（cover + 中心裁剪）；与“在 cover 画布上直接合成再裁剪”相比，多一次重采样（尤其竖屏放大时文字/边缘略软），且缩放为 f32 浮点（非精确有理数）。未做两种路径的像素差/锐度对比，列为未验证。
- **render parity 测试的独立性**：`RenderPlan`（core）与 `RenderSpec`（render）共享同一份 typed `ClipTransform` 与 `Project`，两者都调用 `ClipTransform::at` 计算动画，因此一致性测试主要覆盖字段映射、转场 span、时间/速度/倒放/冻结语义与合成器对 `animation` 的消费（另有像素测试 `compositor_applies_typed_transform_zoom_animation`），不是两个独立实现的交叉验证；`at`/`ZoomMove` 数学本身的正确性由 project crate 单测负责。
- **音频计划与视频帧对齐**：合成导出在编排层把 range 取整到 `frames/fps` 后再生成音频计划（`AudioRenderReport.frames` 与视频帧数严格对应），不是依赖 ffmpeg `-shortest`；非帧对齐 range 已测 `(0.0, 1.01)` → 1.0 s。
- **并发负载**：证据生成时机器上可能仍有并行构建/测试，`summary.txt` 的 elapsed 只作量级参考，非纯净基准。
