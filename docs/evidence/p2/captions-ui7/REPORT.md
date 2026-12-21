# Issue 35 — 字幕 UI 收尾（C1 轨、字幕检查器、文字编辑、E2E 证据）

分支 `team/captions-ui7`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/captions-ui7`，基点 main `4c75fef`）。
提交：`a14c874`（时间线 C1 行的几何/布局）、`423fefb`（字幕轨 UI、检查器、文字编辑、i18n、脚本动词与证据脚本）、
`83ba176`（首版证据）；**`4bf2a63` 合并 main `98c7c70`**（export-formats7：WAV/FCPXML 导出与设置键，设置总数 28；冲突见 §6）
与 `7969e43`（证据脚本的干净树判定排除自身证据目录）、`01903c0`（合并后证据）；
评审修复：`33cf4f2`（P1-1 轨道头列与 lanes 对齐）、`38f3927`（P2-1/P2-2/P2-3 字幕字段 blur/Apply 与 undo 步拆分）、
`2e8ffde`（修复后证据）；复核修复：`2493f89`（P1 双击聚焦被 root blur 清掉 + P3 发丝线/Apply 置灰），
以及随后只刷新本目录的证据提交（见 §7、§8）。

机器/会话：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0；worktree 自己的 target
`/Volumes/DataExt/tmp/cargo-targets/captions-ui7-0b9cc157`（`scripts/lib/target-dir.sh` 计算，未 export 其他 target）；
抓图时会话**已解锁**（`e2e.log` 的 lock state 记录），离屏 `--script` 渲染（不依赖真实鼠标/窗口焦点）。

## 0. 交付范围（对应 issue 35）

| 项 | 状态 | 位置 |
| --- | --- | --- |
| 时间线 C1 字幕行布局（仅 `captions.present`；30 pt 行 + 1 pt 间隙在视频区上方；无字幕工程布局与之前逐值一致） | ✅ | `crates/editroom-editor/src/timeline_map.rs`（`TimelineSnapshot.captions`）、`interaction.rs`（`TimelineGeometry.caption_y`/`in_caption_row`/`caption_rect`/`caption_rect_content`、`HitTarget::CaptionRow`）、`crates/editroom-app/src/timeline/geometry.rs`（`YLayout::with_captions`） |
| C1 轨绘制：块（start/end × pps，最小宽 2，选中 1.5 pt 描边，hidden 变暗、文字截断、状态空提示） | ✅ | `crates/editroom-app/src/timeline/lanes.rs` |
| C1 轨头：`C1`、眼睛 mini_key（`set_captions_hidden`）、`Captions` 标签（点击 `focusCaptions`）、右键 Show/Hide Captions / Delete Caption Track | ✅ | `crates/editroom-app/src/timeline/track_header.rs` |
| 交互：单击选块、⇧ 切换、空白清空并框选、框选（content 坐标）相交选择、双击选中+seek 到中点+聚焦检查器文本框、点片段/空轨/头释放字幕、Delete 删所选字幕词（一步 undo） | ✅ | `crates/editroom-app/src/content.rs`（`caption_row_down_core`、`caption_marquee_move_core`、`caption_hit`、`delete_selected_captions_core`、`sync_caption_state_from_snapshot`） |
| 检查器字幕面板激活条件与标题：字幕轨存在且（`captions_focused` 或字幕选择非空）且无片段选中；标题 `Captions` / `Caption` / `{} captions` + 字幕图标；点片段/切 tab 清理 | ✅ | `crates/editroom-app/src/inspector.rs`（`caption_inspector_shown`、`caption_body`）、`state.rs` |
| 检查器 Caption 段：单块文本框（聚焦/双击进入，live `set_caption_text`，Enter 提交一步 undo，Esc `discard_live_edit` 回滚，失焦提交，空白文本输入不提交、提交时清空该块词=删除）；修正说明 | ✅ | `inspector.rs`、`content.rs`（`focus_caption_text_core`、`caption_text_typed_core`、`commit_caption_text_edit_core`、`cancel_caption_text_edit_core`） |
| 检查器 Style 段：Font（文本框，空/System=系统）、Weight、Size（对数 28..400，取整）、Tracking（−50..100，0.1 取整、0→None）、Align、Words+帮助行、Text 色 / Word highlight（eye+色）/ Outline（eye+色）、Style Reset（`reset_caption_style`，保留 shadow/x/y，仅 style≠plainStyle 时启用）、状态行（Listening/Unavailable/Error/NoSpeech）与 `notes` 列表 | ✅ | `inspector.rs`、`actions.rs`（`CaptionStyleChange`/`apply_caption_style_change`/`plain_caption_style`）、`content.rs`（`apply_caption_style_change_core`、`caption_reset_style_core`、`caption_color_apply_core`、`caption_font_apply_core`） |
| 检查器 Shadow 段：默认折叠+marked（`shows_shadow`）、右 eye 开关、Color/Opacity/Blur/Distance/Angle（180°→None）、字段编辑自动 `on=true`、Reset→`shadow=None` | ✅ | `inspector.rs`（`caption_slider_*`、`caption_slider_row`、`caption_color_row`）、`actions.rs` |
| 检查器 Transform 段：默认折叠+marked（x 或 y≠restY）、X/Y 像素相对静止位置（`X=(across−restX)·W`、`Y=(y−restY)·H`，0→None、写回 `rest + px/size`）、Reset | ✅ | `inspector.rs`、`actions.rs` |
| 所有样式编辑走 `Backend::set_caption_style`；离散控件各一步 undo（`set_caption_style` 后 `end_live_edit`），滑杆拖动中草稿预览、松手提交一步；失败 toast+stderr | ✅ | `content.rs`、`inspector.rs` |
| i18n：41 个新 key × en / zh-Hans / zh-Hant / ja（总 597 = main 556 + 字幕 41；设置键说明 28 条不变），`docs/I18N.md` 同步与未翻译清单（provider reason/notes 原样） | ✅ | `crates/editroom-app/src/i18n/*`、`docs/I18N.md` |
| `--script`：`caption-select` / `caption-toggle` / `caption-focus` / `caption-edit` / `caption-type` / `caption-commit` / `caption-cancel` / `caption-delete` / `caption-section`；`ui.text_focus` 与 `ui.caption_*`、`ui.caption_selection_count`、`ui.caption_sections`、`ui.caption_inspector` | ✅ | `crates/editroom-app/src/script.rs`、`content.rs`、`docs/E2E.md` |
| 离屏证据：`scripts/e2e-captions-ui.sh`（假 whisper CLI + 生成 4 s 片源，run 1 英文、run 2 简中、run 3 日文），7 张 PNG + `e2e.log` | ✅ | 本目录 `shots/`、`e2e.log` |

**未做 / 明确范围外**：字幕轨右键菜单（Edit Caption / Delete Caption / Remove Captions from Clip）；
真窗口鼠标操作复验（属 issue 38，需要无远控会话的解锁环境/人工鼠标）；原版 FontPicker 字体列表弹层。

## 1. 写前检索与复用结论（候选 → 结论）

| 能力 | 既有实现（file:line） | 复用结论 |
| --- | --- | --- |
| 字幕块/状态/样式视图模型 | `crates/editroom-app/src/view_model.rs:479-553`（`CaptionsView`/`CaptionBlockView`/`CaptionStatusView`） | 直接复用；检查器/时间线/脚本都读它，不新建模型 |
| 字幕后端编辑 | `crates/editroom-app/src/backend.rs:332-376`（`set_caption_style`/`reset_caption_style`/`set_captions_hidden`/`remove_caption_track`/`set_caption_text`/`caption_block`/`end_live_edit`/`discard_live_edit`）；`backend/editor.rs:2030-2084`；`editroom-editor/src/document.rs:2287-2380`（live `"caption"` 会话） | 直接复用；UI 只做编排（选中/缓冲/一次 undo 的提交边界），没有新增后端 API |
| 时间线行布局的单一事实源 | `crates/editroom-editor/src/interaction.rs`（`TimelineGeometry`、`hit_test`、`row_at`、`clip_rect`）；`crates/editroom-app/src/timeline/geometry.rs`（`YLayout`） | **扩展**：`TimelineSnapshot.captions` + `TimelineGeometry.caption_y` 等，`YLayout::with_captions` 照原版 `TimelineLayout.captionY` 同步；两侧由 `y_layout_caption_row_matches_the_original_and_interaction_geometry` 锁死。没有新建第二套命中/行布局；字幕块点击留在 app（`caption_hit`），因为字幕块只在 `CaptionsView` 而不在 `TimelineSnapshot` |
| 原版换算/校验语义 | `crates/editroom-project/src/captions.rs:38-166`（`CaptionStyle::SIZE_RANGE`/`TRACKING_RANGE`/`resting_across`/`alignment`/`is_bold`/`reveals`/`shows_shadow`）；`editroom-editor/src/document.rs:2709-2838`（`validate_caption_style`）；`reset_plain_style`（`document.rs` 的 `reset_caption_style`） | 复用常量与 helper；`apply_caption_style_change` 纯函数镜像原版 inspector 闭包的取整/None 规则；`plain_caption_style` 与 `Editor::reset_caption_style` 同一公式（Style Reset 启用条件只在 app 侧用，实际重置仍调 `Backend::reset_caption_style`） |
| 检查器控件与样式 | `inspector.rs`：`small_button`（:1362）、`text_field_box`（:1326）、`section`（:1390）、`slider_row_with`（:1429）、`bounds_recorder`（:1478）、`widgets::slider`/`value_box`/`icon_button`/`mini_key`/`section_label`、`color_to_hex`/`parse_hex_color`（:322/:333）、`action_listener` | 复用这些控件与 hex 解析/格式化；新写 `caption_slider_row`/`caption_color_row`/`caption_section_row` 是因为它们的值域依赖 `CaptionStyle` 与项目尺寸（`CaptionSlider` 经 `SliderAction::Caption` 复用同一 `DragState::Slider` 拖动/草稿机制），不是重复实现 |
| 时长线比例映射 | `crates/editroom-app/src/timeline/geometry.rs` `needle()` | 检查器字幕滑杆的 ratio 映射改为 f64 同公式（经过 `needle` 的 f32 会造成 64pt 往返漂移 >1e-6，故在 `caption_slider_ratio` 内联同一线性/对数公式，注释说明） |
| 菜单弹层 | `crates/editroom-app/src/context_menu.rs`（`OpenMenu`/`MenuItem`/`MenuEntry`/`overlay`）、`content.rs::open_context_menu_core`（与 marker/zoom/tab 菜单互斥） | 复用；C1 头右键菜单只是 `caption_menu_items()` 纯列表（同 `track_menu_items` 模式）+ `open_context_menu_core("caption", …)` |
| 时间线交互骨架 | `content.rs`：`lanes_down_clicks_core`、`lanes_move_core`、`lanes_up_core`、`run_command_core`（Delete 命令拦截）、`DragState`、`is_lanes_drag` | 在既有状态机上加入 `DragState::CaptionMarquee`（content 坐标，同原版 `captionMarquee`）与字幕选中/焦点/请求字段；Delete 命令在 `run_command_core` 入口分流，工具栏 Delete 亮起由 render 的 `command_enabled_for_ui` 覆盖 |
| 切 tab / 清理 | `content.rs::clear_transient_ui`、`switch_tab`、`remove_tab_at` | 字幕选中/焦点/编辑缓冲/折叠态随 `clear_transient_ui` 清理；切 tab/关 tab 前提交字幕文本框（失焦提交语义）；渲染时 `sync_caption_state_from_snapshot` 照原版 `didChange` 剪枝选中与关闭字段 |
| 脚本驱动 | `script.rs`（`ScriptStep`/`parse_script`/`step_name`/runner）、`content.rs::script_*`、`backend/editor/wave1.rs:1867+`（`script_state`） | 复用 `caption-style`/`caption-text` 等既有动词；只补交互向动词和 `ui.*` 字段；`caption-*` 状态全部经 `script_ui_state` 暴露 |
| 图标 | `crates/editroom-app/src/icons.rs`（16-grid 线图标族） | 新增 `Icon::Captions`（`captions.bubble` 的线图标），其余复用 Eye/EyeSlash/ChevronDown |
| 测试后端 | `content.rs` tests 的 `editor_workspace(backend)`（任意 `impl Backend`） | 新增测试内 `CaptionMock`（只为字幕 UI 核心：块/样式/隐藏/present、live 会话合并与 undo 栈、调用记录），不需要真实 whisper；真实 `EditorBackend` 的字幕路径已由 `captions-engine7` 的测试覆盖 |
| 重复台账 | `scripts/dup-ledger.py --check` | 通过：无新增 ≥0.8 近似的文件对，无需登记新行（`action_caption_style_change` 等新代码与既有文件无近似） |

**不重复造轮子的边界**：没有新建 dialog/菜单/滑块/文本框/颜色解析/上下文菜单组件；没有新建撤销栈（全部经 `Backend` 的 `end_live_edit`/`discard_live_edit`/`undo`）；没有另做一份转写缓存或字幕布局（沿用 `captions-engine7` 的 `CaptionsView` 块与 `CaptionLayout`）。

## 2. 测试

- `crates/editroom-editor/tests/interaction.rs`：`caption_row_offsets_the_layout_by_its_row_and_gap`（captions 行 +31 偏移、所有 clip rect、`caption_rect`/`caption_rect_content` 最小宽 2、滚动、无字幕工程不变）、`hit_test_reports_the_caption_row_before_the_tracks`（`CaptionRow`、1 pt 间隙 `Nothing`、NewVideoTrack 起点、V1 clip 命中）。
- `crates/editroom-app/src/timeline/geometry.rs`：`y_layout_caption_row_matches_the_original_and_interaction_geometry`（app 与 editor 布局逐行一致 + 内容高度）。
- `crates/editroom-app/src/timeline/track_header.rs`：`caption_menu_offers_show_hide_and_delete_track`。
- `crates/editroom-app/src/inspector.rs`：`caption_sliders_round_trip_and_map_to_the_original_changes`（Size 对数/取整、Tracking 格式化与 0→None、Shadow 字段与 on 自动开启/eye/Reset、X/Y 像素换算与左对齐 restX、Transform Reset、Style Reset 的 plainStyle 保留 shadow/x/y、Font 空/System、Weight/Align/Words 的 nil 规则、颜色 hex 往返/拒绝）。
- `crates/editroom-app/src/content.rs`（`CaptionMock`）：
  - `caption_row_click_selects_toggles_and_blank_clears`（单击/⇧ 切换/空白清空/清片段选择/±2 pt 命中边缘）
  - `caption_marquee_selects_intersecting_blocks`（空白起框、缩小、⇧ 基点、块上起框）
  - `caption_double_click_selects_seeks_to_the_middle_and_focuses_the_text_field`（双击 seek 中点、request 消费、点字段聚焦）
  - `caption_clip_click_and_header_focus_release_captions`（点 clip/空轨/头释放字幕与片段选择）
  - `caption_delete_hidden_remove_track_and_prune_are_one_step_each`（隐藏一步 undo、Delete 所选字幕一步 undo、命令表 `delete` 分流、删轨、块消失剪枝、渲染同步）
  - `caption_text_typing_is_live_commits_on_enter_and_rolls_back_on_escape`（live 输入、Enter 提交一步 undo、Esc 回滚、空白不发送、空文本提交=删词、失焦提交）
  - `caption_transient_state_clears_and_style_changes_are_discrete_steps`（`clear_transient_ui`、离散样式各一步 undo、Style Reset 保留 shadow/x/y、Font Apply、颜色 hex 目标与非法颜色 toast）
  - `caption_script_verbs_drive_selection_focus_edit_and_delete`（新脚本动词 + `script_ui_state`）
- `crates/editroom-app/src/script.rs`：`parses_the_caption_interaction_verbs`。
- i18n：`Key::COUNT` 597 与四语非空/占位符一致测试（既有 `every_key_has_a_non_empty_translation_in_all_four_languages`、`placeholder_signatures_match_english_in_every_language`、`key_table_is_exhaustive`）全部通过。

## 3. 离屏证据

- 命令：`CARGO_JOBS=3 bash scripts/e2e-captions-ui.sh`（产物在 `docs/evidence/p2/captions-ui7/`）。
- 做法：`ffmpeg` 生成 4 s 640×360 testsrc2+正弦 clip；假 whisper CLI 输出 3 句（quick brown / fox jumps / over lazy）→ `select 1; command captions` 经后台 worker 生成字幕块（无真实模型/网络）；设置文件 `EDITROOM_SETTINGS_PATH` 隔离在 worktree target 下、`analysis.cacheDir` 隔离。
- 断言（`e2e.log`）：`captions.present=true`、`count=3`、`status=ready`、块文本/起始时间、`ui.caption_selection_count=1`、`ui.caption_inspector=true`、`text_focus=caption_text`、`caption_edit_request=null`、live 输入后块文本变化、`caption-cancel` 回滚原文、样式字段（size 88 / align left / reveal true / shadow on / distance 10 / angle 30 / x 0.3 / y 0.6）、`caption-focus` 后 `captions_focused=true`、`caption_selection_count=0`；简中/日文两轮从 `--open` 重新打开已保存工程并选中字幕块（`count=3`、`caption_inspector=true`）。
- 截图（2940×1846 离屏 PNG，每张 ≈ 0.65–0.72 MB，均 < 1 MB；sha256 见 `e2e.log`）：
  `01_caption_selected_en`（C1 行 + 选中块 + Caption 文本框 + Style）、
  `02_caption_editing_en`（文本框聚焦、播放头在块内、预览字幕）、
  `03_caption_panels_en`（样式改动后的面板）、
  `04_caption_shadow_transform_en`（滚动到 Shadow/Transform，Opacity 60% / Blur 14 / Distance 10 / Angle 30° / X 442 / Y −194）、
  `05_caption_style_focus_en`（点 C1 头后的标题 `Captions` 与无单选状态）、
  `06_caption_zh_hans`、`07_caption_ja`。
- 日志头部记录 `HEAD: 7969e43…`、`tracked changes outside docs/evidence/p2/captions-ui7: 0`（证据目录之外的树干净）、`stdout bytes: 0`（三次运行）、lock state `unlocked`（离屏渲染不依赖锁屏状态）；`## shots` 段记录每张 PNG 的字节数与 sha256。

## 4. 验收门禁（worktree 根，复核修复后 HEAD `2493f89`，日志在 `gates/`）

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo test --workspace -j 3` | 0 | `gates/test.log`（66 个 test binary 全部 `test result: ok`，0 failed，合计 1282 passed） |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/evidence-build.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/evidence-clippy.log` |
| `scripts/api-snapshot.sh --check` | 0 | `gates/api-snapshot.log` |
| `scripts/dup-ledger.py --check` | 0 | `gates/dup-ledger.log`（`no unlisted duplicates, 1 ledger row(s) valid`） |
| `CARGO_JOBS=3 scripts/smoke.sh` | 0 | `gates/smoke.log`（`SMOKE OK: window rendered a non-blank frame`，2940×1846，19183 colours） |

合并 main 后、评审修复后与复核修复后均重跑：8 条命令全部 0（`gates/` 为复核修复后 HEAD 的日志）；`scripts/e2e-captions-ui.sh`
在复核修复后的干净树 (`2493f89`) 重跑 PASS（7 张 PNG 已刷新，新 sha256 见 `e2e.log`；对齐测量仍为 0 px 偏差）。

红→绿记录（合并前首次门禁的失败项，均为流程问题而非功能缺陷，已修复后重跑）：
- `cargo fmt --check` 失败：`script.rs` 新增的 `CaptionSection` 变体/分发未格式化 → `cargo fmt --all` 后 commit `423fefb` 包含格式化结果；
- `api-snapshot.sh --check` 失败：新增的 `pub(crate) fn script_caption_section` 未进快照 → 重新生成 `docs/api/PUBLIC-API.md`（2695 行）；
- `scripts/smoke.sh` 退出码 5：worktree 下 `.media/demo` 测试片源缺失（git-ignored，由 `scripts/gen-demo-media.sh` 生成；与共享 target 残留二进制无关）→ 生成片源后重跑为 0；
- 其余项首次即 0：clippy、workspace test、evidence build/clippy、dup-ledger。

## 5. 风险 / 未验证项

- **真窗口鼠标**：字幕块单击/双击/框选、C1 头点击/眼睛/右键菜单、检查器所有行按钮/滑杆/文本框的真实指针操作未在真窗口验证（本路只跑 core 级测试 + 离屏 `--script`；issue 38 负责真窗口复验）。
- **文本框是单行**：原版 `CaptionTextField` 为 1–4 行自动换行 `TextField(axis: .vertical)`；本 app 的所有文本输入（含标题 TextString）都是单行 div+缓冲，无光标移动/选区/多行；Enter 提交、失焦提交、Esc 取消，语义同原版。
- **字体选择**：提示允许“字体选择器替代方案”——用文本框（空或 `System` = 系统粗体，其他为字体家族名）+ Apply/Enter，替代原版 `FontPicker` 字体列表 popover；未见真机字体渲染差异的额外验证（渲染侧由 `editroom-render` 已有测试覆盖字体链）。
- **颜色**：用 hex 文本框（`#RRGGBB`/`#RRGGBBAA`）+ 色块 + Apply 替代 macOS NSColorPanel 颜色井；非法颜色 toast 提示、不改样式。
- **滑杆实时性**：拖动中只更新数值草稿（与原检查器其它滑杆一致），松手才 `set_caption_style`+`end_live_edit`；原版是拖动中 live 改样式（预览逐帧更新）。每个拖动仍是一步 undo。
- **折叠态不持久化**：原版把 section 折叠存 `UserDefaults`；本 app 存在 `UiState`（每 tab），切 tab/清理回默认（Style 开、Shadow/Transform 折）。
- **字幕块右键菜单未做**：C1 行上的右键 Edit Caption / Delete Caption / Remove Captions from Clip 未实现（只做了 C1 头的 Show/Hide Captions / Delete Caption Track）；双击与 Delete 命令覆盖了主要入口。
- **文字截断**：GPUI 画布无路径裁剪文本，字幕块标签按块宽截断加 `…`，原版是裁剪到圆角块内。
- **状态文案**：Listening 只显示原版提示句，不展示 done/total；Unavailable/Error 用本地化标签包住后端英文 reason，`notes` 标题本地化、正文原样（已在 `docs/I18N.md` 未翻译清单注明）。
- **i18n 译文**由模型生成并按 `docs/I18N.md` 词表对齐，未经母语者人工校对（同全项目声明）。
- **多块删除在真实后端上的一步 undo**：由 mock 断言调用序列（`end_live_edit` 前后各一次 + 逐块 `set_caption_text(id,"")`），依赖 `captions::block_by_id` 在首块删词重排版后仍能按 id 解析其余块（id 由首词源时间+clip 组成，未受影响）；未用真实 whisper 后端做端到端 undo 层数断言。

## 6. 合并 main `98c7c70`（merge commit `4bf2a63`）

- 冲突（2 处文本 + 1 处合并后编译错误）：
  - `crates/editroom-app/src/i18n/key.rs`：`Key::ALL.len()` pin，取 **597**（main 556 + 字幕 41）；枚举体/四语 `match` 自动合并（两边 key 都保留，穷尽 match 编译校验）。
  - `docs/I18N.md`：`key.rs` 表行取 **597**；main 的 28 条设置 key 说明/导出格式覆盖段与字幕覆盖段并存。
  - `crates/editroom-app/src/content.rs`（合并后编译错误）：main 给 `WorkspaceView` 加了 `in_point`/`out_point`，测试用 `CaptionMock::snapshot` 的初始化补 `None`。
- 自动合并无冲突且已核对并存：`script.rs`（新增 `caption-select`/`caption-toggle`/`caption-focus`/`caption-edit`/`caption-type`/`caption-commit`/`caption-cancel`/`caption-delete`/`caption-section` 与 main 的 `export-set format` 等三套动词）；`content.rs`（导出面板/格式/摘要/预览/热关闭 + 字幕 UI/`ui.caption_*`/`clear_transient_ui`/`run_command_core` Delete 分流/render `command_enabled_for_ui`；`export_overlay` 仍无 `.occlude()`，源码守卫测试通过；Esc 顺序/弹层互斥未变）；`docs/E2E.md`（字幕动词表 + export 格式覆盖表都在）；`state.rs`/`view_model.rs`/`backend/editor.rs`/`document.rs`/`export_composed.rs`/`editroom-render` 等。
- `docs/api/PUBLIC-API.md`：合并后重新生成（2708 行）并随 merge 提交。
- `docs/I18N.md` 里 `I18N` 键数 597，设置 key 说明仍 28（`i18n/mod.rs` 测试 `keys::all().len() == 28` 通过）。

## 7. 独立评审修复（ACCEPT WITH CHANGES → 已修）

### P1-1 轨道头列与 lanes 行 y 错位（提交 `33cf4f2`）
- 根因：`track_header_column` 在 `body` 的 ruler 行（自带 176 pt corner）之后又放了一个 26 pt `corner()`（整列下移 26 pt）；
  `add_zone`/`track_header`/`divider_band` 无 `flex_none` 被 flex 列压缩；且几个单元高度各自带 `+1`（zone 27、divider 10）与 lanes 的
  `YLayout` 不一致。
- 修法：删掉重复 `corner()`；新增纯函数 `timeline::geometry::header_cells(tracks, captions, row_height)`，直接由
  `YLayout::with_captions` 产出每个头单元（`HeaderCellKind::{Caption, AddVideo, Track(i), Divider, AddAudio}` + `top` + `height`）：
  caption 30+1、+ Video 区 26、每轨 `row_height`+1、divider 9、+ Audio 区 26；`track_header_column` 只按该表渲染，
  所有单元 `.flex_none()`（溢出交给 `overflow_hidden`），C1/V/A 行高与顺序和 lanes、`TimelineGeometry` 逐段一致。
- 单元测试：`header_cells_align_with_the_lane_bands_with_and_without_captions`（有无字幕两种；单元连续、首顶 0、末底 = content_height，
  每个 `top/height` 等于 `YLayout` 的 caption_y/video_zone_y/track_top/divider_y/audio_zone_y，轨道行与 `TimelineGeometry::rows` 逐项相等）。
- 视觉/像素测量（刷新后的 `shots/01_caption_selected_en.png`，2940×1846 = 2×，头列取 x=10 px、lanes 取 x=1200 px，
  按 1pt=2px 的 2px 发丝线定位）：
  - C1 头 1268..1330 px（30pt 底 + 1pt 线）与 C1 字幕行 1268..1328 px（+发丝到 1330）**同顶 1268 px**；
  - 头列（x=10）发丝线起点：1328（C1 底）、1380（+Video 底）、1490（V2 底）、1600（V1 底）、1618（divider 底）、1728（A1 底）；
  - lanes（x=1200）发丝线与头列重合于 **1328 / 1490 / 1600 / 1618 / 1728 px，偏差 0 px**（V2 顶 1382、V1 顶 1492、A1 顶 1620、A2 顶 1730 两侧一致；lanes 额外命中的
    1266 是 ruler 底线、1626/1720 是 clip 描边、1814 是底部条边界，不是行界）。
  - 修复前评审量得 C1 差 ≈19.5pt、A1 差 16pt、A2 差 28.5pt；修复后全部 0 px。

### P2-1 改字中改样式合并 undo / Esc 失效（提交 `38f3927`）
- `apply_caption_style_change_core`（滑杆松手提交、Bold/Align/Words/高亮眼/Shadow/Transform Reset 等都经它）与
  `caption_reset_style_core`、`caption_hidden_core`、删轨/删词入口在 `set_caption_style` 之前先
  `commit_caption_text_edit_if_focused()`（`commit_caption_text_edit_core` + 清 `text_focus`），使“文字”和“样式/Reset/显示隐藏”各为一步 undo。
- 回归测试 `caption_text_edit_and_style_edits_stay_separate_undo_steps`：type → style → undo×2（先回样式、再回文字）；
  type → style → Esc 不回滚已提交文字（`text_focus` 已清），undo×2 仍分两步；Style Reset 与 Transform Reset 同样先提交文字。

### P2-2 Font/Color 的 Apply 读陈旧/未聚焦缓冲与错误目标（提交 `38f3927`）
- `UiAction::CaptionColorApply(CaptionColorTarget)` 携带目标；`caption_color_apply_core(target)` 与 `caption_font_apply_core()`
  只在对应字段仍持有焦点（颜色还要求 target 相同）时才应用草稿，否则 no-op（不会把字体改回 System、不会报 “Invalid colour”、不会写到别的颜色行或凭空 shadow 颜色新建阴影）。
- Apply 按钮按下时 `stop_propagation`，root 的 click-elsewhere blur 不会在 click 前清掉草稿；Enter（字体/颜色）改为先应用再清焦点。
- 测试（`caption_transient_state_clears_and_style_changes_are_discrete_steps` 扩充）：未聚焦 Font Apply 不改样式；聚焦后 Apply 生效；“System”/空白回系统字体；
  Text 焦点草稿在 Outline Apply 下不写任何字段，再点 Text Apply 才写入；未聚焦空颜色缓冲不报错。

### P2-3 点别处不 blur 字幕文本框/字体框/颜色框（提交 `38f3927`）
- `UiState::caption_field_bounds` 记录字幕文本框/字体框/4 个颜色框的布局 bounds（由 inspector 的 `bounds_recorder` 记录，`clear_transient_ui` 清空）；
  `root_mouse_down_core` 对 `TextFocus::{CaptionText,CaptionFont,CaptionColor}` 做与 TrackName 相同的 click-outside 处理：点在当前字段 bounds 内保留焦点与草稿，
  点外则 `set_text_focus_core(None)`（文本框提交为一步 undo，字体/颜色仅丢焦点）；`Focus`/`caption_focus_color_core` 在字段已聚焦时不重灌缓冲。
- 测试 `caption_field_click_outside_blurs_and_commits`：框内点击保留；框外点击提交文字一步 undo（随后样式编辑是第二步）；字体/颜色框内保留、框外清焦点且不改样式。

轻微项（未改，记入风险）：`geometry_for` 不写 `ui.scroll_y`（当前恒 0）；`CAPTION` 段不参与折叠（原版可折叠，Style 段默认展开）。

## 8. 复核修复（P1 回归 + P3，提交 `2493f89`）

### P1 真实鼠标双击字幕块：聚焦被同一按键的 root click-outside blur 清掉
- 根因：第 2 次按下（`click_count=2`）先到 lanes 的 `on_lanes_down`（冒泡不 stop_propagation）→ `lanes_down_clicks_core`
  → `caption_row_down_core` → `request_caption_edit_core`/`take_caption_edit_request_core` 设 `TextFocus::CaptionText`、
  `caption_edit_block` 与草稿；同一事件继续冒泡到 root `on_root_mouse_down` → `root_mouse_down_core` 的 P2-3 blur：
  焦点是 CaptionText 但按键点在时间线（不在 `caption_field_bounds`）→ `set_text_focus_core(None)` 立刻提交并清掉刚设的焦点/草稿。
  脚本路径绕过 `root_mouse_down_core`，旧单测/E2E 测不到。
- 修法：`root_mouse_down_core` 的 caption 字段 blur 只在按键点**不在 `ui.lane_bounds` 且不在 `ui.ruler_bounds`** 内时执行。
  时间线内的按下由 `lanes_down_clicks_core` / `ruler_down_core` 自己处理（它们开头 `set_text_focus_core(None)` 提交旧焦点，
  随后双击重新聚焦合法）；检查器/轨道头等时间线外区域仍由 root blur。
- 回归测试 `caption_double_click_focus_survives_the_same_event_root_mouse_down`：按真实冒泡顺序先
  `lanes_down_clicks_core(300,15, click_count=2)` 再以同一点 `root_mouse_down_core(300,15)` → 断言 `text_focus == CaptionText`、
  `caption_edit_block == Some("b1")`、草稿 `"hello world"`、`caption_edit_request == None`，继续输入走 live 编辑；随后 lanes 单击
  由 lanes 处理器自行提交旧焦点（root 不再越权）；ruler 内按下同样不 blur；时间线外的检查器点击仍 blur 并提交。
  既有 `caption_field_click_outside_blurs_and_commits` 调整为时间线外的字段 bounds（窗口右侧）并保留。
- 截图：`shots/*` 已按此 HEAD 刷新（e2e.log 新 sha256；`02_caption_editing_en.png` 仍显示双击后文本框聚焦的态）。

### P3（顺手）
- `timeline/mod.rs` ruler 行左侧 176 pt corner 补 `.border_b_1()`（颜色同 ruler 底线 `stroke_alpha`），删掉重复 corner 后
  ruler 底线在头列宽内保持连续。
- `caption_apply_button` 增加 `enabled`：仅当该字段聚焦时为可用（按下 `stop_propagation` + 应用草稿）；未聚焦时置灰（opacity 0.4）
  且不挂点击/不拦传播，点它像普通“别处”点击一样会 blur 当前聚焦字段（不再出现“既不生效也不 blur”）。
