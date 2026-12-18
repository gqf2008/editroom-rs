# P2 ui-parity — 交付报告

分支：`team/ui-parity`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/ui-parity`，基于 `main 263d3ac`）。
范围：只改 `crates/editroom-app/**`、`scripts/e2e-p2.sh`、`docs/evidence/p2/ui/**` 与要求的 `docs/api/PUBLIC-API.md`；
另以 `git cherry-pick -x cb35505` 同步了 main 上同名的 render 合并后修正提交（把 clippy-clean 的 `editroom-render/src/project.rs`
带进本分支，使 `cargo clippy --workspace --all-targets -- -D warnings` 可全绿；本分支未自行修改该文件）。
无新增第三方依赖（`editroom-render/export/audio/analysis/magic` 为仓库内 path crate；`serde_json = "=1.0.157"` 已在
Cargo.lock 中由 project/export/magic 固定，MIT OR Apache-2.0，无新下载）。未 push / 合并 / 派生代理。

## 提交

- `67a72d9` feat(app): wire Wave-1 capabilities into the GPUI shell (inspector, preview compose, export, timeline, panels, E2E script)
- `97a45f7` fix(render): record the clippy-clean typed adapter that the render merge gates ran on（cherry-pick main `cb35505`）
- `905b91a` test(app): drive Media SearchIndex search from the E2E script and assert the degraded flag
- `870243f` docs(evidence): p2 ui report, E2E log + 8 screenshots
- `827775a` docs(evidence): record clean-tree gates
- `374c2bf` fix(app): review P1/P2 — sticky trim path, export range/true-peak/custom, script hardening, targeting and caching
- 本提交：docs(evidence): refresh E2E log (89 steps) / screenshots / report for the review fixes + gates

## 写前检索 / 复用结论

| 能力 | 既有实现（file:line） | 结论 |
| --- | --- | --- |
| 58 条命令表 / enabled / 菜单标题 | `crates/editroom-editor/src/commands.rs:154-360` | 直接复用 `commands()` / `CommandSpec::{enabled,run,title}`；app 只做门控、菜单与 `ShellRequest` / `TabStep` 消费（`content.rs:413`、`main.rs:54-116`） |
| 编辑 API（move/ripple/sticky/detach/freeze/duplicate/text/reverse/grade/transition/speed/ramp/fade/eq/track switch/relink/export settings） | `crates/editroom-editor/src/document.rs:676-1658` | 全部经公开 API 调用，一步撤销；`wave1.rs:596` 的 `inspector_apply` 仅做取值/映射 |
| 合成帧 / 渲染 IR | `editroom_render::render_spec_from_project`（`crates/editroom-render/src/project.rs:32`）、`Compositor::render_frame`、`MediaProvider` | 复用；预览只在有特效时走合成（`preview_worker.rs:160,193`），无特效保持 P1 解码帧路径 |
| 合成导出 | `editroom_render::export_composed`（`crates/editroom-render/src/export.rs:330`）、`editroom_export::{render_audio, write_wav_f32, locate_ffmpeg}`、`editroom_render::available_encoders` | 复用；app 侧 `export_composed.rs:260-608` 只做选项解析、reframe 尺寸、音频 plan 拼装与 ffmpeg 封装/混流/原子安装 |
| 内容搜索 / 转写缓存 | `editroom_analysis::{SearchIndex::query, TranscriptStore::cached, WhisperCli::discover}`（`search.rs:143`、`store.rs:52`、`whisper_cli.rs:183`） | 复用；`wave1.rs:948` 建索引并保留 `degraded` + reason + transcript status |
| Magic 规划/预览/应用 | `editroom_magic::{LocalRules::plan, MagicContext::from_project, apply_plan, describe_edit, MagicHistory?}`（`planner.rs:321`、`apply.rs:145`、`provider.rs:96`） | 复用；app 侧 `wave1.rs:1069,1158` 只做面板状态与调用（未重造规划器） |
| 电平表 | `editroom_editor::Editor::audio_levels`（`document.rs:1230`，读缓存波形的 RMS 包络 + 峰值） | 复用；口径在 inspector 文案与本文「口径」写明 |
| 播放质量 | `editroom_editor::Playback::stats()`（`playback.rs:92`，`PlayerStats`） | 复用；transport 右侧与 `--stats` 输出（`preview.rs`、`capture.rs`、`script.rs`） |
| UI 组件/布局 | `crates/editroom-app/src/{widgets,icons,theme,timeline/*}.rs` 现有原件 | 复用；demo 后端（`--demo`）仍走原静态 inspector（`inspector.rs` 的 `static_body`），P1 对齐路径保留 |

未复用而新写的内容仅为 app 层编排（预览 worker 槽位、导出 job、脚本解析/驱动、面板视图），它们不存在既有同职责实现，
且都由上述 crate 的公开 API 组合而成，没有在 app 里重写媒体/渲染/音频/搜索/Magic 算法。

## 功能对照清单

### 1. 命令面（`crates/editroom-app`）
- 全部 58 条命令可运行：`content.rs:413` `run_command_core` 取 `commands::find(id)` → `CommandSpec::enabled` 门控 →
  `Backend::run_command`（编辑器后端 `editor.rs` 调 `spec.run`）→ 消费 `CommandOutcome.playhead` / `shell` / `tab`。
  `addDissolve`、`rippleTrimStart/End`（Q/W，含 `ripple_preview` 高亮区间）、`move`（拖动+吸附 ghost，`lanes_move_core`→
  `EditorBackend::plan_move`→`move_clips_with`，`content.rs:1322,1400`）、sticky trim（`finish_trim_core` 用 `sticky_delta(preview, edge_time)` 直接调 `Editor::sticky_trim`，`content.rs`；
  不再经过对非 Normal kind 恒返回 `None` 的 `TrimDrag::finish`，相邻 clip 被携带移动并有 app 单测 + E2E 断言）、
  `detachAudio`、`freezeFrame`、`duplicate`、`addText`、`reverse`、`copy/pasteProperties`、`copy/pasteGrade`（inspector 按钮同路径）、
  `captions`、`evenOutLevels`、in/out/clear、markers 等全部经命令表运行。
- `CommandSpec::enabled` 反映到菜单 `MenuItem::disabled`（`main.rs:72-116` 每 150ms 依据 `command_enabled`/`command_title`
  刷新 `cx.set_menus`）与快捷键门控（`run_command_core` 不满足时显示 “… is not available right now”）；工具栏 Split/Delete
  在禁用时降透明（`timeline/mod.rs` toolbar）。
- 动态标题：`captions` 在 `wave1.rs` `command_title` 中随 `Editor::all_captioned` 切换 “Add Captions” / “Remove Captions”。
- `CommandOutcome.tab`：消费 `TabStep::Previous/Next`，当前单工程单窗口，明确 no-op 并在状态栏写出原因（`content.rs:449-457`）。
- 错误可见：命令/检查器/导出/Magic 失败写入状态栏 toast + stderr；无未实现命令静默吞掉。
- `ShellRequest` 全部分支处理（`handle_shell_core`，`content.rs:479`）；`ToggleStickyEdges` 现真正启用 sticky trim，
  `ToggleAudioScrubbing` 仍不支持并明确提示。

### 2. 检查器面板（`inspector.rs:308` 交互式 body，`wave1.rs:161` 模型映射，`wave1.rs:596` 编辑）
- 调色：Exposure/Contrast/Saturation/Temperature/Tint 滑杆；Shadows/Midtones/Highlights 色轮（可拖，圆盘约束）；
  三色 Level 滑杆；内置 Looks 循环选择（Warm film/Golden hour/Film print/Teal and orange/Pastel/Bleach bypass/Mono/Cool night）；
  Look 强度；LUT 路径（`.cube`）输入框 + Apply/Clear（写入 `grade.look`）；Grade 开关（eye，`grade.off`）；Reset（`clear_grade`）；
  Copy/Paste Grade 按钮。全部 `Editor::set_grade` / `clear_grade` / `copy_grade` / `paste_grade`（各一步撤销）。
- 转场：当选中 clip 有 `transitionIn` 或选中边界存在可加转场目标（`Project::dissolve_target`）时出现；kind 循环
  Dissolve / Dip to Black / Wipe；duration 滑杆；Wipe 时方向循环 4 向 + softness 滑杆；Remove；无转场但可加时显示 Add Dissolve。
  经 `Editor::set_transition / remove_transition / add_dissolve`。
- 变速：Speed 滑杆（0.25×–4× 对数刻度，`Editor::set_speed`）；SpeedRamp 显示 + Add Speed Ramp / Start/End 速度滑杆
  （`Editor::set_ramp`，带当前 ramp 数值显示）。
- 文本/标题：文本片段选中时显示 string、fontName、size、x/y、bold、outline/shadow 开关状态；
  **只读**，正文下方注明显式原因（`editroom-editor` 尚无 `set_text_style` 公开 API，见「未验证/缺口」）。
- 几何/变换：显示 scale/x/y、opacity、blend；**只读**，同样注明显式原因（无 `set_transform` 公开 API）。
- 音频：Gain 滑杆（`set_clip_gain`）；VIDEO/AUDIO FADE 滑杆 + 曲线循环（Linear/Exponential/Logarithmic/S-Curve，
  `set_fade` 的 `FadeCurve`）；EQ 预设循环（Off/Clearer Voice/Background Music/Fuller/Crisper/Phone Call，`set_eq`）；
  EQ on/off；轨 Mute/Solo/Lock（`set_track_switch`）；电平表 + “Peak x dB · RMS y dB”，
  口径：来自 editor 缓存波形的 RMS 包络与峰值（dBFS），无波形时提示等待解码（`document.rs:1230` 原文）。
- 拖动预览：滑杆/色轮拖动期间只更新 `UiState` 草稿值与视觉，松开鼠标时提交一次 `InspectorAction`（一步撤销）；
  每次提交后 editor revision 变化触发合成预览刷新。
- 每个编辑成功/失败均在状态栏显示后端返回的消息或错误。

### 3. 时间线绘制（`timeline/lanes.rs`）
- 转场标记：dissolve 斜线纹理 + `DISS` 标签、dipToBlack 深色块 + `DIP`、wipe 细斜纹 + `WIPE`（`paint_lanes` 过渡段）。
- 淡入淡出曲线：按 `fadeInCurve/fadeOutCurve` 采样 8 段绘制曲线（`draw_fades`，`lanes.rs:544`）；速度百分比标签保留，
  并增加 `· FREEZE` / `· REV` / `· RAMP` 标记。
- 文本 clip：标签显示 `Aa <text>`（`text_string`，`view_model.rs` `ClipView` 扩展）。
- sticky trim 预览：沿 P1 `trim_preview` 竖线（sticky 拖拽走同一拖拽状态并实时更新）；松手时 `finish_trim_core` 以
  `sticky_delta(preview, edge_time)` 调 `Backend::sticky_trim`（`Editor::sticky_trim`），E2E 拖动 clip 1 尾边缘到 4.8s
  断言相邻 clip 3 被携带到 4.8s、undo 一并恢复；ripple trim 预览：Q/W 触发前由
  `Backend::ripple_range` 计算区间并以 SNAP 色带高亮（`ui.ripple_preview`）。
- 移动拖动：`DragState::Move` + `Manager::plan_move`（吸附到其它片段边缘/标尺 0 点、8px 容差、ghost 矩形 +
  snap 引导线，`content.rs:1322-1394`；松开提交一次 `move_clips`）。
- 多选：沿用 P1 选中边框 + 链接高亮（`linked_selected` 用 accent 边框）。
- 缩放/滚动：Zoom In/Out 锚定播放头（`zoom_request`，`content.rs:580`），横向滚轮滚动（`on_timeline_scroll`），
  播放时播放头超出右边界自动滚动跟随（render 中，`content.rs`）。

### 4. 预览与导出
- 合成预览：`backend/preview_worker.rs` 后台线程（最新请求覆盖旧请求、结果带 seq 丢弃过期帧），`wave1.rs:410`
  `composed_preview` 在 revision/playhead 变化时提交；仅当 `project_needs_compositing` 为真（grade/look/transition/
  text/solid/freeze/reverse/speed/ramp/fade/transform/blend/多视频轨重叠/被动 pass-through 字段）才启用；否则保持 P1
  解码静帧/播放帧路径。预览宽 ≤640px（`preview_spec`）。暂停时等合成帧到达（`ready` 依赖 composed_ready），播放中
  接受 0.5s 内的最近合成帧，否则回退播放器解码帧；合成错误记入 stderr 与 `decode_failures`（capture/script 会失败）。
- 导出面板（`content.rs:2324` `export_overlay`）：容器 mp4/mov/mkv/webm、画幅 Original/Vertical 9:16/Square 1:1/Custom
  （custom 宽高 ±120 步进）、高度 2160/1440/1080/720/480/Source、Quality High/Web、响度 As mixed/−14/−16/−23 LUFS、
  True peak 循环（Format default/−1.0/−1.5/−2.0 dBTP）、Range Whole/In→Out、Audio On/Off、覆盖确认、进度条、取消、结果。
- 导出实现（`backend/export_composed.rs:166-608`）：`start` 校验/防覆盖/保护工程与素材路径 → 线程 `run_export`：
  1) `render_spec_from_project` + 目标尺寸/`FitMode::Fill` 画幅裁切 → `export_composed`（grade/LUT/transition/text/
  overlay/freeze/speed/ramp/reverse/fade）写临时 H.264 视频；2) 自建 `AudioRenderPlan`（gain/fade+curve/EQ/voice isolation/
  mute/solo/duck/loudness+true-peak）→ `render_audio` → `write_wav_f32`；3) `mux` 到目标容器（mp4/mov/mkv copy+acc，
  webm libvpx-vp9+libopus；Quality=Web 以计算码率重编码；-ss/-t 处理 In→Out range）→ 临时文件成功后原子 rename；
  取消 kill ffmpeg / 清理临时文件；`shutdown` 有界等待。
- 播放质量：transport 右侧显示 `f shown/late | a underruns | u unsupported | p50 p95 ms`（`Playback::stats()`，`preview.rs`）；
  `--stats` 在 capture/script/退出时向 stderr 打印同一组计数（`capture.rs`、`script.rs`、`main.rs`）。

### 5. 内容面板（`panels.rs`、`main.rs` title bar 按钮）
- 媒体库搜索：`UiState.search` → `Backend::set_search` → `wave1.rs:948` 用 `editroom_analysis::SearchIndex` 查询
  （名称/元数据/缓存转写），响应 `degraded/reason/searched_tags/searched_transcript` 进 `SearchView`；库网格按命中过滤。
  无本地 tag 模型时显示 degraded 标注与原因；whisper CLI 不可用时 `transcript_status` 显示原因（`WhisperCli::discover` +
  `TranscriptStore::cached` 读缓存转写）。
- Search & Transcript 面板（`panels.rs:118`）：查询框（焦点转媒体搜索框）、degraded/原因/是否搜标签与转写、转写 provider 状态、
  命中列表（名称/来源/score/snippet，点击选中库项）。
- Magic 面板（`panels.rs:218`）：prompt 输入、Plan、Confirm Apply、Cancel、provider 列表与状态（local 默认可用；
  openai-compat/anthropic 远端默认关并显示配置说明）、步骤预览、应用结果（applied/unsupported/undo steps）、错误与历史。
  `wave1.rs:1069` 用 `LocalRules` + `MagicContext::from_project` 规划；`wave1.rs:1158` 调 `editroom_magic::apply_plan`
  应用到当前 Editor，并如实报告步数与 unsupported 原因。
- 设置面板（`panels.rs:332`）：命令表快捷键列表、主题（Editroom Dark）、隐私说明、路径/日志约定。
- MCP 面板（`panels.rs:364`）：`editroom-mcp --http new` / `--http <project.room>` / `--stdio` 启动提示、
  端点 `http://127.0.0.1:47920/mcp`、Host/Origin 回环校验与 56 工具说明（app 自身不开 socket）。
- Relink：库内选中 offline 项后在网格上方显示离线标记与 “Relink…” 按钮（`library.rs`）→ 路径对话框
  （`DialogKind::Relink`）→ `Backend::relink` → `Editor::relink`，refreshed 后 `missing_assets` 即时恢复 offline 标记。
- 标题栏增加 Search / MCP / Settings 按钮（仅 editable 后端显示，`--demo` 对齐截图路径不变）。

### 6. E2E 自动化钩子
- CLI：`--script <file>`、`--capture-dir <dir>`、`--stats`（`capture.rs` 参数解析；非 evidence 构建明确报错）；
  `main.rs:255` 启动 `script::runner::ScriptRun`。
- 脚本语言（`script.rs:119` `parse_script`；纯解析/断言函数有单测）：`key`、`command`、`click x y`、`drag x1 y1 x2 y2`、
  `click-clip`、`drag-edge`、`drag-clip`、`select`、`grade`、`look`、`transition-kind`、`transition-duration`、`prompt [--apply]`、
  `magic-apply`、`seek`、`search`、`export-set`、`export`、`save`、`open`、`wait`、`shot`、`compare-shot`、
  `assert <path=value>`、`assert-exists`。
- 驱动真实路径：`key` → `handle_key_core`（窗口 `on_key_down` 同一函数）；`command` → `run_command_core`；
  `click`/`drag` 在窗口坐标系经 `lane_bounds`/`ruler_bounds` 走 `lanes_*_core`/`ruler_*_core` 命中与拖拽逻辑；
  `click-clip`/`drag-edge`/`drag-clip` 由快照几何算窗口坐标后走同一 hit-test / TrimDrag / Move 逻辑。
- 日志全部 stderr，stdout 为空（e2e-p2.sh 断言 stdout bytes 0）；截图用 `Window::render_to_image`（离屏，无需屏幕录制）。
- `scripts/e2e-p2.sh`：**89 步**，覆盖初始项目保存、SearchIndex 搜索（degraded + 命中）、trim 拖尾边缘、move 拖拽、
  click-clip + seek + ⌘K split、⌘Z/⇧⌘Z undo/redo、**sticky trim 拖尾边缘（携带相邻 clip 并 undo）**、
  调色 exposure + Golden hour look（预览像素 mean abs diff **2.034**）、addDissolve 转场、addText 文字片段 + 拖拽裁切、
  Magic plan 预览 + Confirm Apply 加 marker、保存 final.room、导出面板截图、竖向 1080×1920 + −14 LUFS + mp4 合成导出、
  重新打开工程并断言 grade/transition/marker 持久化、**in/out 1..3s range 导出（2.0s，重编码路径）**。
- 普通单测：`preview_worker`（合成判定/预览缩放）、`export_composed`（尺寸/custom+height、曲线映射、audio_plan range/
  true-peak/EQ force_limit、mux args range 重编码、overwrite 拒绝）、`script`（解析/断言/shot 名称校验）、
  `state`（导出选项→请求）、`inspector`（滑杆反演/曲线/wipe 循环）、`backend::editor`（sticky_trim 携带相邻 clip+一步
  undo、plan_move 吸附/clamp/提交+undo、inspector_apply grade/transition 目标 clip/audio 轨 mute），以及原有 app 单测
  （共 **59 个**，`cargo test -p editroom-app` 全过）。

## E2E 证据

- 日志：`docs/evidence/p2/ui/e2e.log`（HEAD `374c2bf`，`exit=0`，stdout 0 bytes，89 步 `script OK`）。
- 导出校验（日志内）：`out_vertical.mp4` h264+aac 48k stereo，`1080x1920`（1920×1080 序列按 Vertical 9:16 reframe），
  `duration=7.5s`，`size=520889`；ffmpeg ebur128 测得 **−14.0 LUFS**（请求 −14 LUFS）。
- range 导出（`out_range.mp4`，in=1s out=3s）：`duration=2.000000`、`1080x1920`、audio `aac`（range mux 走重编码而非 copy）。
- 调色预览像素证据：`compare-shot 03_before_grade 0.2` → mean abs diff **2.034**（阈值 0.2）。
- 截图（全分辨率 2940×1846 PNG，8 张，`docs/evidence/p2/ui/shots/`）：
  `01_initial.png`、`02_after_trim.png`、`03_before_grade.png`、`04_after_grade.png`、`05_transition_text.png`、
  `06_magic_preview.png`、`07_export_sheet.png`、`08_final.png`。
- 其他脚本回归：`scripts/smoke.sh` exit 0、`CARGO_JOBS=2 scripts/ui-align.sh` exit 0、`scripts/p1-evidence.sh` exit 0
  （运行产生的 out-of-scope 证据文件已还原，未改动 `docs/evidence/p1` 与 `docs/evidence/ui-alignment`）。

## 口径说明

- 电平表：`Editor::audio_levels` 返回缓存波形（clip 源区间的 RMS/峰值序列）算出的 RMS 包络 dB 与峰值 dB（dBFS），
  不是实时播放输出测量；无波形时显示等待提示。
- 预览合成尺寸：≤640px 宽（项目更窄时取原尺寸）；导出按目标输出尺寸全尺寸合成。
- 导出进度：0–700‰ 为合成帧进度（按 total_frames），720‰ 音频混音完成，780‰ 进入混流，950/1000‰ 安装完成；
  混流阶段无细粒度进度（ffmpeg 子进程无 `-progress` 解析）。
- 播放统计：`Playback::stats()` 自 Player::open 起单调计数（frames_shown/late、audio_underruns、lateness p50/p95）。

## 独立评审修复（ACCEPT WITH CHANGES：0 P0 / 1 P1 / 12 P2）

修复提交 `374c2bf`；回归在 `cargo test -p editroom-app`（59 个）与 `scripts/e2e-p2.sh`（89 步）中。

| 条目 | 修复 | 测试/证据 |
| --- | --- | --- |
| P1 sticky trim 死路径 | `content.rs` `finish_trim_core(drag, preview)`：sticky 分支不再调 `drag.finish()`（对非 Normal 恒 `None`），改用 `sticky_delta(preview, edge_time)` → `Backend::sticky_trim` → `Editor::sticky_trim`；正常 trim 仍走 `drag.finish()` | 单测 `backend::editor::tests::sticky_trim_moves_the_following_clip_and_undoes_in_one_step`、`content::tests::sticky_trim_delta_follows_the_previewed_edge`；e2e sticky 步骤（断言 clips.1.duration=0.3、clips.3.start=4.8、undo 恢复 0.5/5） |
| P2-1 `Box::leak` | `widgets::pill_prominent` 改收 `impl Into<SharedString>`；`card_button` 直接传 `label.to_string()` | 编译/clippy |
| P2-2 true peak As mixed 无效 | `audio_plan`：`force_limit = request.true_peak.is_some() \|\| any_eq`（含 eq/voice_isolation on） | `audio_plan_applies_range_clips_and_true_peak_limits` |
| P2-3 range + copy | `build_mux_args`：`range_start>0` 或 Web 质量时对 mp4/mov/mkv 选编码器重编码（libopenh264→videotoolbox→libx264；无编码器报错），仅 High 无 range 时 copy | `mux_args_reencode_for_a_range_and_copy_for_a_plain_high_export`；e2e 1..3s range 导出 2.0s/1080x1920/aac |
| P2-4 custom Height | `output_size` custom：`height Some` 时按 `h * cw / ch` 求宽（修死公式）；导出面板 custom 时隐藏 Height 行（用下方 W/H 步进） | `output_sizes_follow_the_shape_options`（960x720、608x1080 用例） |
| P2-5 脚本静默覆盖 | `ScriptStep::Export { path, overwrite }`，`export <path> [--overwrite]`；默认 `overwrite=false`，`begin_export_core` 返回 Result 并透传错误 | `script::tests::parses_the_script_verbs_and_rejects_bad_lines`、`an_existing_target_is_refused_without_overwrite` |
| P2-6 shot 名/脚本参数 | `safe_shot_name` 只允许单段 `[A-Za-z0-9_-]`（shot/compare-shot）；capture 参数拒绝 `--script` 与 `--capture` 同给 | 解析负向测试（`../evil`、`a/b`、`/etc/passwd`、`..`） |
| P2-7 SearchSelect | `UiAction::SearchSelect` 同步 `Backend::select_library(id)` | 代码路径 |
| P2-8 Magic provider 行 | 仅状态展示：移除 `on_click`/`MagicProvider` 动作与 `magic_provider` 状态，不可用行降透明并标 `off` | 面板渲染 |
| P2-9 性能 | `project_needs_compositing` 按 revision 缓存（`composed_revision`）；`SearchIndex`/转写缓存按素材签名缓存（`search_library_key`/`search_index`/`search_meta`），仅库变化时重建，编辑 revision 不重建 | 代码路径；E2E 全部步骤照常通过 |
| P2-10 音频区指向错轨 | `inspector_detail` 用 audio target 的 track 计算 `track_muted/solo/is_audio`；`TrackSwitch { audio: true }` 在 `inspector_apply` 解析 audio target 轨 | `inspector_actions_edit_the_model_in_one_step_and_target_the_right_clip_and_track`（选视频 clip，mute 落在 A1，V1 不动，detail 显示音频轨状态） |
| P2-11 转场目标 | 转场动作携带 `clip`（`TransitionDetail.clip_id` 视图 id），`inspector_apply` 经 `ids.clip_by_view` 直接定位，不再按 selection/playhead 重新推导（删除 `resolve_transition_target`）；`SliderAction::TransitionDuration/Softness` 也带 clip | 同上测试（选 C、playhead 0 仍精确改 clip B 的 transition） |
| P2-12 单测 | 新增 sticky/move/inspector_apply/audio_plan/range(mux args)/overwrite/sticky_delta/script 安全名等测试；未覆盖项见下节 | 59 app tests |

## 未验证项 / 缺口（如实）

1. **文本样式与几何/变换编辑为只读**：`editroom-editor` 当前公开 API 没有 `set_text_style` / `set_transform` / opacity /
   blend 的 setter，app 不越权改其他 crate，故 inspector 显示真实模型值并带原因说明，但控件不可写。需要 core 侧补
   `Editor::set_text_style` / `set_clip_transform`（或通用 `edit_project` 入口）后才能闭环；本分支未伪造编辑或撤销。
2. **Magic 应用覆盖**：`editroom_magic::apply_plan` 只应用其支持的步骤（Place/Trim/Blade/Remove/Gain/Marker/SetMute(Track)/
   SetInOut），对 grade/look/transition/speed/freeze/text/frame/zoom/move/loudness/addTrack 等返回 unsupported 并在面板与
   状态栏如实显示；虽然 Editor 已有其中部分 setter，本分支不复制 Magic 的 ID 映射与草稿逻辑（避免与 magic crate 重复实现，
   需 magic 侧升级 apply_plan）。E2E 使用其支持的 AddMarker 计划（1 步、1 undo step）。
3. **标签页**：单工程单窗口；`previousTab/nextTab` 消费后明确 no-op（状态栏说明），未实现多工程 tab 列表。
4. **LUT `.cube` UI 路径**：输入框/Apply 已接到 `grade.look`（与 render 适配器一致），E2E 未在界面层加载真实 `.cube`
   文件（render crate 的 LUT 单测已覆盖解析/采样）；界面层 LUT 实时预览属未验证。
5. **导出画质细粒度**：`export_composed` 的编码参数固定（VideoToolbox q65 / OpenH264 6Mbps / x264 crf18）；
   High 且无 range 时直接 copy（未改动合成出的 H.264），Web 画质或 In→Out range 在混流阶段重编码（range 不再 copy，
   避免只切到关键帧；无可用 H.264 编码器时报错而非静默近似 copy）；Bitrate 数值不可自定义滑杆。
   In→Out range 仍在合成阶段渲染完整时间线、混流阶段 `-ss/-t` 裁剪（音频 plan 同步按 range 生成），多花合成时间。
6. **导出像素级对照**：E2E 验证了导出文件的尺寸/时长/音轨/响度与格式，但未做「导出抽帧 vs 预览帧」逐像素对照
   （不同尺寸/编码损失）；grade/transition/text 生效由合成路径与预览像素差（2.348）间接近证，导出抽帧比对为未验证。
7. **解锁会话真实上屏**：本机运行 e2e 时会话为 unlocked，但全部截图仍用 `Window::render_to_image` 离屏渲染，未做
   `screencapture` 真实上屏；原生标题栏隐藏的解锁效果延续 P1 未验证项。
8. **Search 转写/标签**：无本机 tag 模型与 whisper CLI 的降级路径已运行（degraded=true、原因可见）；带真实缓存转写
   的命中/片段高亮与本地 tag 模型可用路径未在本机验证。
9. **Linux/Windows**：仅 macOS 构建/测试运行；跨平台字体/窗口未验证（沿用 P1 结论）。
10. **Audio Scrubbing** 仍未实现（命令保持提示）；**Sticky trim** 已修复并端到端验证（e2e 拖动 clip 1 尾边缘使
    相邻 clip 3 被携带、undo 恢复；app 单测 `sticky_trim_moves_the_following_clip_and_undoes_in_one_step`）。
11. **演示后端**：`--demo` 的静态 inspector 保持不变；editor 后端的标题栏多出 Search/MCP/Settings 按钮与时间线转场
    徽标，ui-align 会生成新的对比图（脚本 exit 0），对齐证据不在本分支更新范围。

## 门禁

干净树（`HEAD 905d644`，uncommitted files: 0，评审修复 `374c2bf` 之后）上运行
`CARGO_JOBS=2 LOG_DIR=docs/evidence/p2/ui/gates scripts/gates.sh`，全部退出码 0，`GATES GREEN`；
日志与汇总在 `docs/evidence/p2/ui/gates/`（`summary.txt` + 各 gate `.log`）。

| gate | 退出码 | 耗时（本次） | 命令 |
| --- | ---: | ---: | --- |
| build | 0 | 7s | `cargo build --workspace -j 2` |
| test | 0 | 31s | `cargo test --workspace -j 2` |
| clippy | 0 | 4s | `cargo clippy --workspace --all-targets -j 2 -- -D warnings` |
| fmt | 0 | 1s | `cargo fmt --all -- --check` |
| build-evidence | 0 | 0s | `cargo build -p editroom-app --features evidence -j 2` |
| clippy-evidence | 0 | 1s | `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` |
| api-snapshot | 0 | 0s | `scripts/api-snapshot.sh --check` |
| dup-ledger | 0 | 0s | `python3 scripts/dup-ledger.py --check` |
| dup-selftest | 0 | 0s | `python3 scripts/dup-ledger.py --selftest` |
| smoke | 0 | 2s | `scripts/smoke.sh` |

summary: `build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0`，`GATES GREEN`。

另在干净树上单独运行并通过：`scripts/e2e-p2.sh`（exit 0，89 步，见上）、`CARGO_JOBS=2 scripts/ui-align.sh`（exit 0）、
`scripts/p1-evidence.sh`（exit 0）、`scripts/smoke.sh`（exit 0）。
说明：克隆到本分支的 `97a45f7` 只带来 main 已有的 `crates/editroom-render/src/project.rs` clippy 清理
（main 提交 `cb35505`），否则基于 `263d3ac` 的分支在 merge 后工作区上 workspace clippy 无法通过；本分支未新增对该 crate 的改动。

