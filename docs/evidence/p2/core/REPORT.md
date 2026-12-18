# P2 core-parity — 交付报告

分支：`team/core-parity`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/core-parity`，基于 `main d55b3ff`）。
范围：只改 `crates/editroom-project/**` 与 `crates/editroom-editor/**`，另加 `docs/api/PUBLIC-API.md` 与本报告。
无新增依赖；未改其他 crate 源码；未 push / 合并 / 派生代理。

## 提交

- `9579824` feat(project): full-parity data model, editing ops and render IR
- `f39d0b7` feat(editor): full-parity session commands and complete command table
- 后续本提交：docs(evidence): core-parity report, API snapshot, captionFixes interop test

## 1. 模型补全（`editroom-project`）

JSON 键名照原版 `Project.swift` / `ColorGrade.swift` / `SpeedRamp.swift` / `Equalizer.swift` /
`Captions.swift` / `ZoomMove.swift` / `Exporter.swift`；每个新结构带 `#[serde(flatten)] other`
逐字保留未知字段；可选字段仅设置时写出（与原版 `encodeIfPresent` 一致）。数值在
`validate_project`（`src/project.rs:557` 起）做有限性/范围校验。

- 调色：`ColorGrade`（look/lookIntensity/exposure/contrast/saturation/temperature/tint/三色轮与
  Level/off/lookIsLog；`is_neutral`/`is_graded`/`has_cube_look`/`keeps_log`/`look_label`/
  `level_offset`；内置与 retired looks 名单；`WheelPoint::offset`）`src/grade.rs:42`，`GradeCopy`
  `src/grade.rs:197`，`Clip.grade` `src/model.rs:239`。
- 转场：`TransitionKind`(dissolve/dipToBlack/wipe)、`Transition`(kind/duration；原版 v1.3.7 仅此
  两字段，其余未知键保留)、`TransitionEdge`/`TransitionPlan`/`TransitionSpan`、`AudioCrossfade`/
  `FadeSpan` `src/transition.rs`；`Clip.transitionIn` `src/model.rs:247`。
- 变速：`SpeedRamp`(对数缓动 `speed_at`、`span` Simpson、`source_after` 二分、`shifted`/`mirrored`/
  `drawn`、`extremes`) 与 `SourceClock` `src/ramp.rs:15,237`；`Clip` 的 `source_time_at`/
  `timeline_span`/`source_length`/`speed_at_source`/`speed_range`/`retime`/`file_time_at`（倒放）
  `src/model.rs:445-540`。
- 文本：`Rgba`/`TextStyle`(string/fontName/bold/size/color/x/y/outline/shadow/tracking)/
  `TextOutline`/`TextShadow::offset` `src/text.rs`；`Clip.text` `src/model.rs:237`。
- 音频：`Equalizer`（on/cutRumble/bass/mid/treble，读入钳制 ±12 dB；5 个预设 + bands/active/preset）
  `src/effects.rs:927`、`EqualizerSpan :1095`、`FadeCurve` `:15`；`Clip.fadeInCurve/fadeOutCurve/eq`；
  `Track` gain/mute/solo/duck 沿用 + `Track::rename`；`ExportSettings`（format/height/codec/quality/
  includeAudio/loudness LUFS/truePeakDb/shape original·vertical·square·portrait/customSize/reframe/
  crop/rangeOnly；`render_size`/`crops`/`crop_window`/`ceiling_db`/`video_bitrate`/`LOUDNESS_TARGETS`）
  `src/export.rs:88`。
- 叠加/效果：`ClipTransform`(scale/x/y/zoom/xMove/yMove + `at(u)`)、`ZoomMove`/`AxisMove`、
  `ClipBlend`/`BlendMode`(18 种 + key)、`ClipMask`(含 drop_shadow)、`ChromaKey`、`HueSaturation`、
  `LevelsAdjust`、`FilmGrain`、`VoiceIsolation`、`CopiedProperties` `src/effects.rs`。原版没有独立
  clip opacity/overlay 字段：不透明度 = fade + `ClipBlend.opacity`，叠加 = 轨道顺序 + blend/transform。
- 字幕：`CaptionTrack`/`CaptionStyle`/`CaptionAlign`/`CaptionFix`/`TranscriptWord`/`CaptionBlock`
  与 `CaptionLayout`（短语切分、停顿/句断）`src/captions.rs`；`Project.captions`/`captionFixes`
  （读对象与 Swift 交替数组，写交替数组）`src/project.rs`、`src/serde_uuid.rs:42`。

## 2. 编辑命令（一步一标签；`Editor::edit` `src/document.rs:1597`）

| 功能 | project | editor | 命令表 |
| --- | --- | --- | --- |
| move_clips（链接组/吸附/轨道与时间边界/覆盖） | `ops.rs:553` + `resolve_overlaps :466` | `document.rs:709/717`、`MoveOptions` | — |
| ripple trim Q/W | `ops.rs:716 ripple_remove` | `document.rs:741 ripple_trim_range` / `:828 ripple_trim` | `commands.rs:934` |
| sticky trim R | `ops.rs:1008 sticky_trim_group` + `carried`/`fits`/`trim_blockers` | `document.rs:855 sticky_trim` | 工具栏 Sticky 开关（shell 拖拽调用） |
| detach audio ⇧⌘L | `ops.rs:455 unlink` | `document.rs:875` | `commands.rs:800` |
| freeze frame ⌥F | `ops.rs:1093` | `document.rs:886` | `commands.rs:824` |
| duplicate ⇧⌘D | `ops.rs:1200` + `placed_clips` | `document.rs:903` | `commands.rs:812` |
| add text ⌃T / solid | `ops.rs:1229` / `:1248` | `document.rs:910` / `:916` | `commands.rs:966` / `:975` |
| reverse ⌥R | `ops.rs:1267` | `document.rs:924` | `commands.rs:835` |
| grade set/clear/copy/paste | `ops.rs:178-231` | `document.rs:931-999`，`Editor::copied_grade` | `commands.rs:864/873` |
| properties copy/paste | `ops.rs:233-305` | `document.rs:1003-1043`，`Editor::copied_properties` | `commands.rs:846/855` |
| transition add/set/remove/room | `ops.rs:1331/1380`、`dissolve_target :1347` | `document.rs:1046/1069/1084` | `commands.rs:781` |
| speed / ramp | `ops.rs:1436/1454/1475` | `document.rs:1091/1107` | — |
| fade curves / eq | `ops.rs:419/443` | `document.rs:1126/1143` | — |
| loudness / true peak / reframe / crop | `export.rs` | `document.rs:1513-1556` | — |
| even out levels | `ops.rs:1549/1598` | `document.rs:1153 audio_levels` + `:1196` | `commands.rs:790` |
| clear_in_out / clear_markers | 已有 / markers=None | `document.rs:783` / `:1570` | — |
| relink + offline 即时刷新 | `missing_assets` 每次按当前项目路径现查（无缓存） | `document.rs:292 relink`（既有） | 回归 `tests/session.rs:relink_refreshes_missing_assets_immediately` |
| gaps/tracks/captions/sequence | `ops.rs:812/839/57/145/1621` | `document.rs:1241+` / `:1389` / `:1466` | `closeAllGaps`/`addVideoTrack`/`addAudioTrack`/`captions`/`matchSequence` |

命令表 `commands.rs:1287`：覆盖 `Shortcuts.swift:106–114` 全部 49 个 `ShortcutAction`（id/title/
默认键/顺序逐项核对）加 9 个无 ShortcutAction 的菜单项（clearMarkers、thumbnails、evenOutLevels、
matchSequence、closeAllGaps、addSolid、addVideoTrack、addAudioTrack、captions），共 58 条；
菜单归属/顺序照 `EditroomApp.swift:242–355`（新增 `MenuLocation::Tabs`）；`enabled`/`run` 全为真实
实现，无 `Unimplemented`。`CommandOutcome` 新增 `tab: Option<TabStep>`（不新增 ShellRequest 变体，
避免破坏 editroom-app 的穷尽匹配）。

## 3. Render IR（`editroom-project::render`）

- `RenderPlan::compile` `src/render.rs:463`，`frame_at(t)` `:507` / `frame_index(i)` 输出逐帧
  `FramePlan { frame, time, layers }`。
- `RenderLayerPlan` `:101`：z 顺序、含 leadIn/tailOut 的时间窗、`LayerSource`、`SourceClock`
  （speed/ramp/freeze/倒放）、`RenderTransition`（reveal/conceal 边与 kind）、fade 曲线、
  `ClipTransform`、`GradePlan` + `LutRef{path,intensity,is_log}` + keeps_log、`LayerEffects`
  （mask/chroma key/grain/blend/shadow/hue-sat/levels）、`TextDraw`（按输出高度缩放的像素尺寸）。
- `FrameLayer`：`source_time`/`file_time`、`transform.at(u)`、`opacity`（fade×reveal×conceal×blend）、
  `fade_opacity`、reveal/conceal 进度、wipe 量；`LayerSource`/grade/effects/text。
- 音频：`AudioPlan` `:425`，`AudioClipPlan` `:341`（源区间、speed/ramp/speed_range、reversed/freeze、
  clip+track gain、audible、fades 曲线、EQ、voice isolation、crossfade、`DuckSpec` + `gain_at`）、
  `LoudnessPlan{target_lufs,true_peak_db}`；`ExportSettings` 提供输出尺寸/crop。
- 单测覆盖：speed ramp 映射、freeze、倒放 file 时间、dissolve 边界（leadIn+双图层）、dip-to-black、
  wipe、overlay 顺序/隐藏轨/混合不透明度/zoom 关键帧、text 缩放、grade+LUT 传递、音频指令、
  竖屏/custom crop 几何。

## 4. 复用结论

- 原版 Swift 只读参照，语言不同无代码复用；逐项按源码行号直译。
- 仓内复用：project 的 `linked`/`unlocked`/`split_ids`/`new_clip`/`check_trim`/`trim_*`/
  `clamp_fades`、`History`、`query.rs` 既有查询；editor 的 `edit`/`edit_project`/`changed_since`、
  `commands.rs` 的 `selection_group`/`split_targets`/`freeze_target`/`revealable_asset`、`visuals.rs`
  波形缓存（`audio_levels`）。`visuals.rs` 的私有 `is_freeze` 副本删除，改用 `Clip::is_freeze()`
  与 `clip.source_time_at(t)`，`timeline_map::is_freeze` 委托给类型化字段（消除 R2 遗留重复）。
- 未通过 `interaction::TrimDrag` 接线 sticky（其 `TrimKind::Sticky` 仍只算范围，应用走
  `Editor::sticky_trim`；见未验证项）。
- `scripts/dup-ledger.py --check`：无新增 ≥0.80 近似文件（既有 1 行有效），无需新增台账行。

## 5. 测试红→绿证据

- editroom-project 首跑 9 个单测失败（ramp 期望、BlendMode::key 双下划线、Level midtones_at、
  export crop 方向、transform shift 夹取、ramp source_after 范围、render crop 宽高、crossfade
  起播前增益、ceiling 格式上限），按原版语义修正后 67 lib 单测 + 17 parity 集成测试全绿。
- editroom-editor `tests/commands.rs` 首跑 3 失败（跨样例 ctx 选择、copy 不算 undo 步的标签计数、
  audio 也可 reverse），修测试后 17 个测试全绿。
- `tests/session.rs` 首跑 1 失败（sticky 拉长首 clip 超过素材长度被上限夹为 0），改用链接组缩短
  0.5 s 并断言邻接 clip 左移，18 个测试全绿。

## 5b. 独立评审修复（ACCEPT WITH CHANGES，0 P0 / 3 P1 / ~12 P2）

P1：
1. **波形测量相对索引**（`document.rs` `Editor::audio_levels`）：缓存波形按 clip 自身的 source span 生成
   （`visuals::Span::of` 的 `from = source_start`），不再用绝对源时间 `source_start * pps` 索引；
   改为整段相对波形（`0..len`）。回归：`document::tests::audio_levels_read_the_cached_waveform_relative_to_the_clip`
   （source_start = 5 s 的 clip 读出 -20 dB 包络/峰值；修复前 `lo=50 > len=20` 返回 None）与
   `even_out_levels_measures_clips_with_deep_source_starts`（source_start 5/7 s 的两个 clip 拉平到
   约 -20 dB，撤销恢复）。
2. **WAV 默认真峰值上限**：`ExportSettings.true_peak_db` 改为 `Option<f64>`（`None` 按格式：
   WAV −1.1 dBTP，视频 −1.5；`Some` 显式覆盖）；`ceiling_db()` 随之修正；
   `Editor::set_true_peak(Option<f64>)` 校验有限性。测试 `export::tests::ceiling_follows_format_and_bitrate_quality`
   与 `render::tests::audio_plan_carries_gain_fades_eq_duck_and_loudness`（WAV → −1.1）已更新。
3. **Captions 三目语义**：`toggle_captions` 删除路径直接用 `project.caption_targets(selection)`；新增路径
   `caption_targets_for_add` 保留原版 `everything && !talking.isEmpty ? talking : captionTargets(selection)`
   （删除了错误的全选→全部 clip 分支）；`can_caption` 对齐原版 `!captionTargets(selection).isEmpty`。
   回归：`document::tests::caption_targets_follow_the_originals_three_way_rule`（空选择只标默认 talking
   不标纯音乐；全选且 music 已标时一次移除 2 个 target；纯音乐工程空选择加 0 不记步、全选可加可删）。

P2：
- **Render IR**：`grade` 仅对 video/image 且 `ColorGrade::is_graded()`（剔除 off/neutral；solid/text 无 grade）
  （`render.rs build_layer`，测试 `grade_and_lut_reference_travel_to_the_frame` 增补）；
  `OutputSpec` 新增 `canvas_width/canvas_height`，`TextDraw` 字号/描边/阴影按 `canvas_height/1080` 缩放
  （不是 output height）（测试 `cropped_output_scales_text_by_the_sequence_canvas_not_the_output`，竖屏序列
  在 1920×1080 输出下 canvas 3413 → font_px 316.0）；`DuckSpec` 仅挂在可听 audio track 且 voice 为可听
  audio track（muted/soloed-out/视频轨 id 均不触发；测试 `inaudible_or_silent_voice_track_does_not_duck`）；
  `AudioClipPlan` 增 `file_length`、`source_at(t)` 与 `playback_window()`（把 crossfade lead_in/tail_out
  折算进播放区间与源区间；`gain_at` 已含 crossfade 增益；测试 `reversed_audio_and_crossfade_playback_window`
  覆盖倒放音频与 dissolve 尾出）；`RenderPlan` 文档写明 caption blocks 由消费方用
  `CaptionLayout::blocks(project, transcript)` 排版（`caption_style`/`captions_hidden` 随计划给出）。
- **setter 有限性校验**：`set_transition`(duration 非负有限)、`set_ramp`(points 有限)、`set_grade`(所有
  grade 数值有限，`validate_grade`)、`set_eq`/`Project::set_clip_eq`(NaN 报错不 clamp；`Equalizer::clamped`
  亦把非有限归 0)、`set_reframe`/`set_export_crop`/`set_export_settings` 返回 `Result` 并整体校验
  （居中点有限、crop 有限正且在画幅内、loudness/peak 有限、尺寸为正）；`Project::move_clips` 拒绝超出文档
  时间上限（1e9 s）的移动。回归：`session::validated_setters_refuse_bad_numbers_and_keep_state`。
- **set_in_point/set_out_point** 改为 `Result<(), EditorError>`：非法 `Some` 返回 `Unsupported` 并保留旧值
  （不再静默清空）；`None` 仍清除；命令 `run_set_in/out` 传播错误；调用方（测试、demo 示例）同步更新。
- **其它**：`EqualizerPreset::ALL` 顺序对齐原版（ClearerVoice, BackgroundMusic, Fuller, Crisper, PhoneCall）
  + 测试；`CaptionBlock::id` 改为 Swift 的截断 `Int(source * 1000)`，重叠 caption 的结束裁剪改为
  `max(start + 0.05, next.start)` 并加两个单测；`set_hdr` 重复调用 guard（不记步、不锁设置）+ 测试；
  `set_fade` 的 `None` 曲线保留现有曲线 + 测试；`resolve_overlaps` 用 `HashSet` 做 keeping 判定与
  `HashMap` 分组；`placed_clips`/`duplicate_clips` 注明与原版 placeholder 新轨的差异（复用既有未锁轨，
  否则 `NoUnlockedTrack`）；`Editor::move_clips_with` 文档声明帧网格/播放头吸附由 shell 提供。
- **REPORT**：BlendMode 数量修正为 18；门禁小节绑定最终干净树 HEAD；Wave 2 备注：app 侧还缺 tabs 菜单
  标签切换接线与 captions 菜单动态标题（Add/Remove Captions）渲染，属于 ui-parity；`render_plan` 的
  captions 排版与 `Interaction` sticky 拖拽接线同样待 shell/UI 工作流。

## 6. 未做 / 未验证项

- 未取得原版 App 真存的 `.room` 互读证据（键名/默认值/省略对照 Project.swift + sample.room 往返
  + captionFixes 两种编码往返）；未在 macOS 用原版 Editroom 打开本仓输出实测。
- 像素/解码/导出/DSP 属其他工作流：LUT 烘焙与像素、转场混合、文字栅格化、蒙版/色键、倒放逆
  解码、EQ 双二阶、LUFS/限幅、duck 活动区间、变速音频重采样；本工作流交付模型、命令与 render IR。
- reverse 仅模型/时间映射 + 命令；真正倒放逆向解码需媒体/渲染层缓冲。
- sticky trim 的 UI 拖拽接线未做（`interaction::TrimDrag` `TrimKind::Sticky` 仍返回空，shell 需调用
  `Editor::sticky_trim`）。
- `evenOutLevels`：纯 `level_gains` 数学有测试；`Editor::even_out_levels` 依赖缓存波形，未做真实
  波形端到端断言（无波形按原版留空）。
- captions 命令只处理 clip 标记/track/fixes；转写与 "No speech" 检查属 analysis-parity。
- 原版字段差异：`Transition` 仅 kind+duration（未知键保留）；`TextStyle` 无对齐/独立变换字段
  （固定居中，位置 x/y，未知键保留）；无独立 clip opacity/overlay 字段。
- `matchSequence` 标准帧率表照源码实现，未对原版逐帧率比对。
- 应用层 Wave 2（不属于本工作流）：`editroom-app` 的菜单尚未消费 `CommandOutcome.tab`（切标签按钮）与
  `captions` 命令的动态标题（Add Captions / Remove Captions），也未把 `Editor::sticky_trim` 接到时间线
  拖拽；`RenderPlan` 只提供 caption 样式，blocks 需消费方以 `CaptionLayout::blocks` 排版。
- 带 speed ramp 的 clip 在 P1 语义下仍拒绝 trim/split（`EditError::SpeedRampUnsupported`；现有
  P1 一致性测试覆盖）；ramp 时间映射已实现并可供渲染消费，`split_ids` 本身已按 ramp 计算源时间。

## 7. 门禁（本 worktree，`-j 2`）

| 命令 | 退出码 |
| --- | --- |
| `cargo fmt --all -- --check` | 0 |
| `cargo clippy --workspace --all-targets -j 2 -- -D warnings` | 0 |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` | 0 |
| `cargo test --workspace -j 2` | 0（`test result: ok` ×31 个测试二进制，无失败/跳过失败） |
| `CARGO_JOBS=2 scripts/smoke.sh` | 0（`SMOKE OK`，2940×1846 px，18493 colours） |
| `scripts/api-snapshot.sh --check` | 0 |
| `python3 scripts/dup-ledger.py --check` | 0（无未登记重复，1 条台账有效） |

说明：worktree 初始没有 `.media/demo`，先运行 `scripts/gen-demo-media.sh`（exit 0）生成 demo 素材，
smoke 才通过；`.media` 不入库。`cargo test --workspace` 首次编译因 worktree 独立 target 目录较慢
（约 20+ 分钟，机器上另有 6 路并行构建），缓存后复跑全绿。

整条 `CARGO_JOBS=2 LOG_DIR=docs/evidence/p2/core/gates scripts/gates.sh` 在干净树（HEAD `b2ee3cf`，
uncommitted files: 0）上重跑，结果：**GATES GREEN**，10 项全 0：
`build=0 (25s) test=0 (31s) clippy=0 (2s) fmt=0 (1s) build-evidence=0 (2s) clippy-evidence=0 (2s)
api-snapshot=0 (1s) dup-ledger=0 (0s) dup-selftest=0 (0s) smoke=0 (5s)`；逐项日志见 `gates/`，
`gates/summary.txt` 记录了门禁时的 HEAD `b2ee3cf` 与 `uncommitted files: 0`（随后仅追加门禁日志与
报告引用的文档提交，不改源码）。
