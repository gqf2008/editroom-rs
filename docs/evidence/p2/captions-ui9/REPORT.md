# Issue 40 — 字幕 UI 残余（多行文本框、FontPicker、色板、字幕块右键菜单、CAPTION 折叠、滑杆 live 提交）

分支 `team/captions-ui9`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/captions-ui9`，基点 main `c3ab77e`）。
提交：`a0b2428`（editor: `remove_captions_from_clip`）、`6fda9a9`（app: 字幕 UI 残余 + 共享 context_menu 绘制修复 + 测试/脚本/文档）、
`5c06e2a`（review P1 + P2 修复 + 真实 GPUI 派发单测）、`dead112`（merge main `96bd8bd`，含 caption-export9 / ui-shell9）、
`2a6dd54`（review 证据）、`7f4f398`（merge main `452efa2`，含 misc9 / app-icon9）、
证据提交为本文件所在提交（`docs/evidence/p2/captions-ui9/`；门禁与 E2E 日志见 `gates/`、`e2e.log`）。
机器/会话：Mac16,12 · macOS 27.2.1 · Apple M4 · Rust 1.100.0；抓图时会话状态见 `e2e.log`；
离屏 `--script` 渲染（不依赖真实鼠标/窗口焦点）。

## 0. 交付范围（issue 40 的字幕 UI 部分）

| 项 | 状态 | 位置 |
| --- | --- | --- |
| 字幕文本框多行 + 光标/选区/剪贴板：可复用 `TextInput`（光标 ←/→/Home/End/↑/↓、⇧ 选区、⌘/Ctrl A/C/X/V、⇧↩ 换行 vs 普通 ↩ 提交（原版 `.onSubmit`）、Esc 回滚、1–4 行显示折行与按光标滚动、选区高亮 + 光标条）；live 编辑 + 一步 undo + 失焦提交保持 | ✅ | `crates/editroom-app/src/text_input.rs`（新，纯逻辑 + 4 测试）、`content.rs`（`edit_caption_text_key`、`caption_copy/cut/paste_core`、`caption_text_lines`）、`inspector.rs`（`caption_text_field`、`caption_line_pieces`）、`state.rs`（`caption_text: TextInput`） |
| Font 选择器：按钮显示当前家族（未知家族名照显示，空/System 显示本地化 `System`）→ 自绘弹出层（260×360，窗口根层渲染，带搜索框、过滤、Enter 选首项、列表滚动/窗口化、当前项 ✓、字体预览、System 首项、无匹配提示）；一步 undo 并关闭 | ✅ | `inspector.rs`（`caption_font_overlay`、`caption_font_choices`、`popover_position`）、`content.rs`（`open/close/pick_font_core`、`on_caption_font_scroll`） |
| 颜色：色板弹层（12 色块，6×2；含字幕模型默认白/黑/高亮 `#FFD640` + 标准色），点色块一步 undo；保留 hex 输入 + Apply 作为自定义；关闭部分（highlight/outline off）色块不可点 | ✅ | `actions.rs`（`CAPTION_PALETTE`、`caption_palette_color`）、`inspector.rs`（`caption_color_overlay`、色块按钮）、`content.rs`（`toggle_caption_color_picker_core`、`caption_pick_swatch_core`） |
| 时间线 C1 字幕块右键菜单：块上 Edit Caption / Delete Caption(s)（多选复数）/ Remove Captions from Clip / 一个分隔线 / Show·Hide Captions / Delete Caption Track（与 `TimelineCanvas.swift:1156–1170` 一致；轨道头菜单仍是 Show·Hide · 分隔线 · Delete Track）；空字幕轨只有轨道项；未选中块先选它；复用 `context_menu` 共享控件与 hit-test/root 关闭规则 | ✅ | `timeline/track_header.rs`（`caption_block_menu_items`）、`timeline/mod.rs`（lanes 右键监听）、`content.rs`（`on_lanes_right_down`、`lanes_right_down_core`、`caption_edit_block_core`、`remove_captions_from_clip_core`）、`backend.rs`/`backend/editor.rs`/`editroom-editor/src/document.rs`（`remove_captions_from_clip` 一步 undo；只统计实际失去字幕的 clip，无字幕 clip 返回 0 不记步） |
| 块标签省略号截断（不越出块边）：Wave 7 已实现 `fit_caption_label`（文字测量 + 整字符截断 + `…`）；本轮抽出纯函数 `truncate_label` 并新增测试锁定不超宽 | ✅（已存在，复核+测试） | `timeline/lanes.rs`（`fit_caption_label` → `truncate_label` + `caption_labels_truncate_with_an_ellipsis_inside_the_block`） |
| `CAPTION` 段可折叠：与 Style/Shadow/Transform 同一 `caption_section_row` + `CaptionToggleSection` 机制；默认展开、切 tab/清理回默认 | ✅ | `inspector.rs`（Caption 段）、`content.rs`（`CaptionSection::Caption`）、`state.rs`（`caption_caption_open`）、`script.rs`（`caption-section caption`） |
| 字幕滑杆拖动中 live 预览、松手一步 undo（原版 `setCaptionStyle(live: true)` + `commitLive`）：按下/移动每帧走 `Backend::set_caption_style`（editor 的 `"caption"` live 会话合并），松手应用终值并 `end_live_edit`；拖动中打开的字幕文本编辑先提交（两步 undo 不合并） | ✅ | `content.rs`（`caption_slider_start/move/release_core`、`root_mouse_move/up_core`、`inspector_slider_down`）、`script.rs`（`caption-slider-down/move/up`） |
| i18n：新增 6 个 key 四语齐全（Edit Caption / Delete Caption / Delete Captions / Remove Captions from Clip / Search fonts / No fonts match），本分支 611 → 617；合并 main（ui-shell9 的 6 个 `Tooltip*` / `TabMoreTabs*` key）后共 **623**；`docs/I18N.md` 同步为 623 | ✅ | `i18n/key.rs`、`i18n/{en,zh_hans,zh_hant,ja}.rs`、`docs/I18N.md` |
| `--script` 动词与状态：`caption-menu`、`caption-menu-pick`、`caption-font-open/close/search/pick`、`caption-color-open/close/pick`、`caption-slider-down/move/up`、`caption-section caption`；`ui.caption_text_{cursor,selection,lines}`、`ui.caption_font_picker.*`、`ui.caption_color_picker`、`ui.caption_palette`、`ui.context_menu`、`ui.slider_draft`、`ui.caption_sections.caption`；`docs/E2E.md` 同步 | ✅ | `script.rs`、`content.rs`（script_* / script_ui_state）、`docs/E2E.md` |
| 离屏证据：`scripts/e2e-captions-ui.sh` 扩到 13 张 PNG（en/zh-Hans/ja）覆盖以上新交互；证据 `docs/evidence/p2/captions-ui9/` | ✅ | 本目录 `e2e.log`、`shots/`、`gates/` |

| （发现的既有缺陷修复）共享 `context_menu` 渲染：`context_menu::overlay` 原先把绝对定位的卡片放在一个零尺寸、非定位的 `div()` flex 子项里，GPUI 不绘制这些卡片——所有右键菜单（库项/文件夹/面板/轨道头/C1 头/Caption 块）虽然状态打开且断言通过，截图像素与无菜单帧逐字节相同。给 wrapper 加 `.absolute().top_0().left_0().size_full()`（不加 `.occlude()`，root 的 move/up 仍可收到）后菜单可见；`caption_context_menu_en.png` 与 `03_caption_panels_en.png` sha256 已不同。 | ✅ | `crates/editroom-app/src/context_menu.rs::overlay` |

### Review 修复（P1 + P2，提交 `5c06e2a`）

- **P1 弹层点击穿透（必修）**：`context_menu::overlay` 主菜单卡 + 子菜单卡、`inspector::caption_font_overlay` 字体选择器卡、`inspector::caption_color_overlay` 色板卡根节点统一包 `block_popup_mouse_down`：在 bubble 阶段监听左右键 `on_mouse_down` 并 `cx.stop_propagation()`。GPUI 命中测试会收集重叠 hitbox；行自己的 `on_click` 鼠标按下记录先在本行监听器注册（卡片根监听器之前），随后卡片根阻止事件继续冒泡到下面的 lanes / 检查器 / root 控件，所以行点击仍触发而不点穿。**不用 `.occlude()`**（Wave 6/7 的 root move/up 问题）。真实 GPUI TestWindow（1920×1080）派发单测：
  - `context_menu_row_click_does_not_reach_the_lanes_under_it`：菜单压在 lanes 的 V1 clip 行上，鼠标按下 Delete Caption 行后 `caption_selection` 仍为 `["b1"]`、无 clip 被选中、无 lane 拖动；松开后行动作真正删除 b1（剩 b2）并关菜单。
  - `font_picker_row_click_does_not_press_the_size_slider_under_it`：字体选择器第一行与 `caption-size` 滑杆重叠，按下只记录行点击（picker 仍开、`slider_draft` 无、`DragState::None`、size 不变），松开选中 System 且滑杆无副作用。
  - `palette_swatch_click_does_not_reach_the_colour_swatch_under_it`：色板 slot 0 与下面的 Word highlight 色块重叠，松开只把 text 设为白色并关色板，不会额外打开 highlight 色板。
  - 源码守卫 `popup_card_roots_stop_mouse_down_without_occlude` 断言三个弹层函数都走共享 guard、overlay 主卡+子卡各一次、且这些函数无 `.occlude()`。
  - 红→绿：临时把 `block_popup_mouse_down` 改成直接返回 element，`context_menu_row_click_does_not_reach_the_lanes_under_it` 失败（`caption_selection` 被 lanes 清成 `[]`）；恢复 guard 后通过。
- **P2-1 菜单 bounds 每帧清空**：`OpenMenu::clear_bounds()` 在 `overlay` 渲染开头调用，`bounds_canvas` 仅保留本帧卡片；新增单测 `clearing_bounds_drops_the_previous_frames_cards`，子菜单切换/窗口缩放不再留旧卡片或无限增长。
- **P2-2 弹层互斥**：`close_popups_core` 纳入字幕字体选择器/色板；`open_context_menu_core`、`open_caption_font_picker_core`、`toggle_caption_color_picker_core`、`open_tab_menu_core`、Fit 缩放菜单、`confirm_save_core`、打开 dialog/侧栏/导出/marker 面板/脚本面板与 Magic 面板时都关闭其它弹层；字幕弹层打开也关闭 marker 面板。新增单测 `caption_popovers_and_other_overlays_are_mutually_exclusive` 覆盖 context↔font↔palette、dialog、侧栏、marker 面板互斥。
- **P2-3 未做项记录**：字幕文本框的鼠标点击定位光标/拖拽选区未实现，仅键盘 Home/End（逻辑行首尾）与 ↑/↓ 移动，已写入本报告 §5。
- **P2-4 注释更正**：`apply_caption_style_change_core` 旧注释写成「草稿到松手提交」；实际是滑杆拖动期间经 `set_caption_style` live 会话实时预览、松手 `end_live_edit` 一步结算（贴近原版 `onEditing` → `commitLive`），注释已改为这个真实行为。
- **P2-5 `remove_captions_from_clip` 计数**：先过滤到 `captioned == Some(true)` 的目标，只返回实际失去字幕的 clip；无字幕 clip/未知 clip 返回 0 且不记 undo；测试 `remove_captions_from_clip_takes_the_clips_captions_off_in_one_step` 增补无字幕 clip 断言。
- **P2-6 块菜单分隔线**：`caption_block_menu_items` 不再直接拼接 `caption_menu_items`（避免多出一条分隔线）：块项 + 一个 `Separator` + Hide/Show Captions + Delete Caption Track；轨道头 `caption_menu_items` 保持自己的分隔线。测试 `caption_row_menu_offers_block_items_and_track_items` 改断言 1 个分隔线与条目顺序。
- **P2-7 粘贴回退**：`caption_paste_core` 仅在无 GPUI `App`（脚本/单测）时回退内部 `text_clipboard`；真实 App 里系统剪贴板非文本时不粘贴旧内部文本。抽纯函数 `caption_paste_text` 并加单测 `caption_paste_does_not_fall_back_to_stale_internal_text_with_an_app`。
- **P2-8 干净树门禁**：见 §4 的最终 clean-tree `gates.sh` 摘要（`uncommitted files: 0`，最终 HEAD `7f4f398`）；之前的 dirty 树日志已被后续运行覆盖。
- **P2-9 变暗色块拒绝**：`caption_color_target_dim` 判定 highlight/outline 关闭时色块 inert；`toggle_caption_color_picker_core` 拒绝打开，`script_caption_color_open` 返回错误；单测 `caption_color_palette_refuses_dimmed_highlight_and_outline_targets`；`docs/E2E.md` 注明拒绝语义。

### 合并 main 与冲突解决（merge commits `dead112`, `7f4f398`）

- **第一次合并 `dead112`（main `96bd8bd`，含 caption-export9 / ui-shell9）**：唯一文本冲突 `docs/api/PUBLIC-API.md` → 用 `scripts/api-snapshot.sh` 重新生成。自动合并 `content.rs`、`state.rs`、`timeline/track_header.rs`、`backend.rs`、`backend/editor.rs`、`i18n/{key,en,zh_hans,zh_hant,ja}.rs`、`docs/I18N.md` 等。i18n key 并集：本分支 6 个 + ui-shell9 6 个 `Tooltip*` / `TabMoreTabs*` = **623**（`key.rs` pin 与 `docs/I18N.md` 更新为 623）。
- **第二次合并 `7f4f398`（main `452efa2`，含 misc9 / app-icon9）**：冲突 `crates/editroom-app/Cargo.toml`（双方分别加在文件尾：保留本分支 `[dev-dependencies] gpui test-support` + main 的 `[target.'cfg(target_os = "windows")'.build-dependencies] embed-resource`）；`docs/api/PUBLIC-API.md` 冲突 → 重新生成（并入 `editroom-platform`、`resolve_open_path`、`media_files_reporting` 等 main 新项与本分支 `TextInput`/caption 项）。`content.rs`、`cli.rs`、`main.rs`、`i18n/{en,zh_hans,zh_hant,ja}.rs`（main 的 `DialogOpenHint` 文案与我们的 6 个 key 自动合并）、`docs/E2E.md`、`editroom-magic`/`editroom-mcp`/`editroom-editor` 自动合并；key 总数仍为 **623**（无新增 key）。
- 语义核对：`tooltip.rs`/`folder_cache.rs`/Tab 溢出、`app_icon.rs`/`editroom-platform`、misc9 的绝对路径打开/MCP warnings 与本分支字幕字段/菜单/弹层代码并存；`caption_font` 旧字段已由 TextInput/FontPicker 状态替换；`cargo check --workspace --all-targets`、合并后全量 `cargo test --workspace`（gates）均通过。

**未做 / 明确范围外（按任务书）**：`editroom-magic` CLI 合成导出、headless `--export`、MCP `get_frame` 字幕接入；tooltip/hover 基础设施；TabStrip 溢出菜单。真窗口鼠标操作复验仍属 issue 38/32（本路只做 core 测试 + 离屏 `--script`）。

## 1. 写前检索与复用结论（候选 → 结论）

| 能力 | 既有实现（file:line） | 复用结论 |
| --- | --- | --- |
| 文本输入/焦点 | `content.rs:3278` `handle_key_core`、`content.rs:3414` `edit_text_core`、`content.rs:3710` `text_field_mut`、`content.rs:4852` `set_text_focus_core`、`content.rs:6287` `text_input_consumes`；`state.rs:396` `TextFocus`；`inspector.rs:2845` `text_field_box` | **扩展**：同一条键盘入口里给 `TextFocus::CaptionText` 单独分支；新增可复用 `text_input::TextInput`（多行/光标/选区/剪贴板）供后续字段复用；其它字段保持原 `String` 行为。焦点、失焦提交（`set_text_focus_core`）、点击框外 blur（`root_mouse_down_core` + `caption_field_bounds`）全部沿用 |
| 字幕 live 文本编辑 | `content.rs:1894` `caption_text_typed_core`、`content.rs:1917` `commit_caption_text_edit_core`、`content.rs:1945` `cancel_caption_text_edit_core`；`Backend::set_caption_text` + `end_live_edit`/`discard_live_edit`（`editroom-editor` 的 `"caption"` live 会话） | 直接复用；光标移动/选区/剪贴板只在缓冲变化时调用原来的 `caption_text_typed_core`，undo 仍是原 live 会话一步 |
| 字幕样式编辑/live 会话 | `actions.rs:213` `CaptionStyleChange`、`:259` `apply_caption_style_change`；`content.rs:2150` `apply_caption_style_change_core`；`inspector.rs:477` `caption_slider_change`；`editroom-editor::document::edit_live` | **复用**：滑杆拖动改为在 `"caption"` live 会话上每帧 `set_caption_style`、松手 `end_live_edit`（原版 `live: true` + `commitLive`）；离散样式仍走原 `apply_caption_style_change_core` 一步 |
| 颜色行/hex 解析 | `inspector.rs:633` `caption_color_row`、`inspector.rs:334` `color_to_hex`、`inspector.rs:345` `parse_hex_color`；`content.rs:2306` `caption_focus_color_core`、`content.rs:2333` `caption_color_apply_core` | 直接复用 hex 输入/Apply 与 `CaptionColorTarget`；新增色块按钮 + 色板 overlay，选中走同一个 `apply_caption_style_change_core` |
| 弹出层/边界/点击外关闭 | `context_menu.rs:87` `OpenMenu`、`:129` `clamp_anchor`、`:161` `point_in_any`、`:252` `overlay`；`content.rs:4383` `open_context_menu_core`、`:5128` `root_mouse_down_core`、`:5311` `root_right_mouse_down_core`；`preview.rs:493` `viewer_zoom_menu`（bounds 记录 + 点击外关闭）；`widgets.rs:697` `bounds_slot` | **复用弹出层模式**（窗口根层绝对定位 + `bounds_slot` 记录 laid-out 边界 + root mouse-down 判定内外 + Esc 关闭），不另起一套；字体选择器需要搜索框+窗口化滚动列表、色板需要网格，所以像 `viewer_zoom_menu` 一样做专用 overlay 而非硬塞进 `context_menu` 的 220pt 单列。未用 `.occlude()`（Wave 6/7 的 P0 教训：occlude 会挡住 root 的 move/up） |
| 字体列表 | `gpui::Window::text_system().all_font_names()`（gpui 0.3.0 `text_system.rs:293`，sorted + unique，含 `add_fonts` 注册的字体） | 直接用平台字体系统，不引新依赖；未知家族名保留 `style.font_name` 原文在按钮显示（原版 FontPicker `selection.isEmpty ? "System" : selection`） |
| 右键菜单项/打开方式 | `timeline/track_header.rs:167` `caption_menu_items`（C1 头菜单）、`:196` `caption_block_menu_items`；`context_menu.rs:252` `overlay`；`content.rs:5361` `lanes_right_down_core`、`:10613` `caption_hit`、`:4383` `open_context_menu_core` | 复用 `caption_menu_items` 作为轨道项，新增纯 `caption_block_menu_items` 在块上组装；lanes 增 `on_mouse_down(MouseButton::Right)` 只处理字幕行，其它区域仍由 root 的右键关闭逻辑处理；hit-test 沿用 `caption_hit` + `geometry.in_caption_row` |
| Remove Captions from Clip | `editroom-project::Project::caption_targets`/`remove_captions`（`crates/editroom-project/src/query.rs:550`、`crates/editroom-project/src/ops.rs:1693`）；`Editor::toggle_captions` 的移除分支（`crates/editroom-editor/src/document.rs:2197`）；`Backend` 默认/实现（`crates/editroom-app/src/backend.rs:402`、`.../backend/editor.rs:2303`） | **新增最小引擎 API** `Editor::remove_captions_from_clip(clip)`（一步 undo，复用 `caption_targets` + `remove_captions`），`Backend` trait + `EditorBackend` 映射 view clip id；不重写移除逻辑 |
| 标签截断 | `timeline/lanes.rs:1033` `fit_caption_label`（Wave 7）→ `:1049` `truncate_label` | 复用之；抽出纯 `truncate_label` + 测试，不改行为 |
| 折叠分段 | `inspector.rs:1252` `caption_section_row` + `content.rs:213` `UiAction::CaptionToggleSection` + `state.rs` `caption_*_open` + `content.rs:10484` `clear_transient_ui` | 直接复用；`CaptionSection` 加 `Caption` 变体，默认开、切 tab 复位 |
| i18n | `i18n/key.rs` `define_keys!` + 四语穷尽 `match`；`Key::ALL.len()` pin（本分支 611→617；合并 ui-shell9 后 623）；`docs/I18N.md` | 按既有流程加 6 key 四语，更新 pin 与文档；合并后 pin/文档为 623 |
| 脚本驱动/状态 | `script.rs` 解析/分发 + `content.rs::script_*` + `script_ui_state`；`script_caption_*` Wave 7 动词 | 扩展现有动词与状态，不新建脚本框架；测试/脚本无 `App` 时用 `UiState::text_clipboard` 兜底剪贴板 |
| 测试后端 | `content.rs` tests 的 `CaptionMock`（Wave 7） | 扩展 mock：`remove_captions_from_clip`、`set_caption_text` 按项目 `split_whitespace` 归一（换行=词间空白），不新增 mock 类型 |
| 重复台账 | `scripts/dup-ledger.py --check` | 见 §4（无新增 ≥0.8 近似文件对，不需要台账行） |

**不重复造轮子的边界**：没有新建菜单/弹出层控件（沿用 `context_menu` 的边界+root 关闭模式与 `bounds_slot`）、没有新建撤销栈（全部经 `Backend` live/edit 会话）、没有新建字体枚举（用 GPUI `all_font_names`）、没有新建颜色解析（沿用 `parse_hex_color`/`color_to_hex`）、没有新建标签测量（沿用 `text_width`）、没有新建右键关闭/命中规则（沿用 root 右键与 `caption_hit`）。新增的 `TextInput` 是唯一的新公共能力：仓库原先所有文本框都是 `String` 无光标，没有既有实现可复用以满足“光标移动与多行必须做”。

## 2. 测试

- `crates/editroom-app/src/text_input.rs`（4）：UTF-8 光标移动/Home/End、⇧ 选区扩展与折叠/替换、显示行上下移动保留列、显式换行/剪切/删除/4 行可见窗口。
- `crates/editroom-app/src/content.rs`（CaptionMock）：
  - `caption_text_field_cursor_selection_clipboard_and_newlines`：真实 key handler 驱动 ←/→/Home/⇧Home/⌘C/⌘A/⌘V/⌘X/Delete/⇧↩/↑/↓/输入/Enter/Esc；live 文本、空白归一、普通 Enter 一步 undo、Esc 回滚、4 行可见窗口。
  - `caption_block_context_menu_offers_edit_delete_remove_clip_and_track_items`：空白行菜单、块菜单条目与动作、多选复数和保留多选、`caption-menu-pick` 走 Edit/Delete/Remove Clip 核心、非字幕行不打开、一次 undo 恢复。
  - `caption_section_folds_and_clears_like_the_other_sections`：CAPTION 段折叠状态、脚本/清理复位、未知段报错。
  - `caption_sliders_preview_live_during_a_drag_and_commit_one_undo_step`：down/move 立即改 snapshot 样式但不记 undo、up 一步 undo 回原值；拖前打开的字幕文本先提交成两步；错误阶段/字段报错。
  - 原 `caption_transient_state_clears_and_style_changes_are_discrete_steps` 增：FontPicker 开/搜/选/未知家族保留/System 清空/Esc 关闭；色板开/选/关与拒绝未打开时 pick。
  - 原 `caption_field_click_outside_blurs_and_commits` 改：字体弹层/色板弹层点击内保留、点击外关闭且不改样式。
- `crates/editroom-app/src/inspector.rs`（2）：`caption_line_pieces_place_selection_and_cursor`（选区分段/光标条位置/空行/软换行边界）、`caption_popovers_open_below_then_flip_and_clamp_inside_the_window`。
- `crates/editroom-app/src/timeline/track_header.rs`：`caption_row_menu_offers_block_items_and_track_items`（菜单项/标签/动作/复数/隐藏态/无 clip id 省略 Remove）。
- `crates/editroom-app/src/timeline/lanes.rs`：`caption_labels_truncate_with_an_ellipsis_inside_the_block`（纯测；不超宽、多字节、极窄）。
- `crates/editroom-editor/src/document.rs`：`remove_captions_from_clip_takes_the_clips_captions_off_in_one_step`（一步 undo、无 captions 的 clip 不记步）。
- `crates/editroom-app/src/script.rs`：`parses_the_caption_interaction_verbs` 扩新动词。
- i18n：`every_key_has_a_non_empty_translation_in_all_four_languages` / `placeholder_signatures_match_english_in_every_language` / key 数 623（合并后）；合并 main 后新增真实 GPUI 派发单测（§0）。

## 3. 离屏 E2E 证据

- 命令：`CARGO_JOBS=3 E2E_OUT_DIR=docs/evidence/p2/captions-ui9 bash scripts/e2e-captions-ui.sh`
  结果：`e2e-captions-ui PASS: 13 shots, log docs/evidence/p2/captions-ui9/e2e.log`（exit 0；最终运行在干净树 `HEAD 7f4f398`，`tracked changes outside docs/evidence/p2/captions-ui9: 0`）。
- 做法：与 Wave 7 相同——`ffmpeg` 生成 4 s 640×360 testsrc2+正弦 clip，假 whisper CLI 输出 3 句，假模型+隔离 `analysis.cacheDir`；
  `--script` 在离屏 1480×940 窗口里驱动真实 `Workspace`；设置文件隔离在 worktree target 下
  （`EDITROOM_SETTINGS_PATH`，不是环境变量行为开关）。日志三次运行 `stdout bytes: 0`、`exit=0`（run 1：203 步；run 2/3：各 8 步）。
- 新增覆盖（run 1 en，`e2e.log` 的 `## run 1 script (en)`，203 步）：
  - 多行文本框：`caption-edit 0` 后 `ui.caption_text_cursor=11`、`ui.caption_text_lines=1`；`key shift-home` → `selection=[0,11]`；
    `key cmd-c`/`cmd-a`/`key right`/`key cmd-v` 粘贴为 `"quick brownquick brown"`、块文本同步；`cmd-a`+`backspace` 清空、
    `cmd-v` 还原；`key end`+`key shift-enter` → `lines=2`、`cursor=12`；`key up`→0、`key down`→12；`key escape` 回滚原文；
    第二次 `caption-edit` + `shift-enter` + 逐键 `f/o/x` → `lines=2`、`cursor=15`、块文本 `"quick brown fox"`（截图 `08_caption_multiline_en`）；
    `key enter` 提交一步、`key cmd-z` 还原为 `"quick brown"`。
  - 滑杆 live 预览：`caption-slider-down size 0.2` → `ui.slider_draft.id=caption-size` 且 `captions.style.size>=30`；
    `caption-slider-move size 0.9` → `size>=300`（截图 `12_caption_slider_drag_en`）；`caption-slider-up size 0.9` → `ui.slider_draft=null`；
    一次 `key cmd-z` → `captions.style.size=88`（证明整次拖动只记一步 undo）。
  - Font 选择器：`caption-font-open` → `open=true`、`text_focus=caption_font_search`、`fonts>=1`；搜索 `zzz-no-such-font` → `matches=0`
    （截图 `09_caption_font_picker_en`）；选 `"Helvetica Neue"` → `captions.style.font_name="Helvetica Neue"` 且关闭；
    选未知 `"No Such Font"` 保留原样；`key escape` 关闭；选 `system` → `font_name=null`。
  - 色板：`caption-color-open text` → `ui.caption_color_picker=text`（截图 `10_caption_palette_en`）；`caption-color-pick text 2` →
    `text_color=[1, 0.84, 0.25]`（`#FFD640`）且关闭；`outline` 色板选 0（白）→ `outline_color=[1,1,1]`；之后恢复 `#FFE066`/`#000000`。
  - 字幕块右键菜单：`caption-menu 0` → `ui.context_menu.kind=caption`、items 0..4 为
    `caption-edit/caption-delete/caption-remove-clip/caption-hidden/caption-delete-track`（截图 `11_caption_context_menu_en`）；
    `caption-menu-pick caption-edit` → 菜单关闭、`text_focus=caption_text`、`caption_edit_request=null`、单选 1；`key escape` 退出；
    `caption-delete` → `captions.count=2`，undo 回 3；`caption-remove-clip` → `captions.present=false`，undo 回 `present=true` 且 count≥3。
  - CAPTION 段折叠：`caption-select 0`；`caption-section caption false` → `ui.caption_sections.caption=false`（截图 `13_caption_section_folded_en`）；
    `caption-section caption true` 还原。
- Run 2/3（`zh-Hans`/`ja`）从同一保存的 `captions.room` 打开，断言 `captions.count=3`、`ui.caption_inspector=true` 并各拍一张（`06_caption_zh_hans`、`07_caption_ja`）。
- 截图（2940×1846 离屏 PNG；每张均 < 1 MB；sha256 见 `e2e.log` 的 `## shots`）：
  `01_caption_selected_en`（682406 B）、`02_caption_editing_en`（677629 B）、`03_caption_panels_en`（681103 B）、
  `04_caption_shadow_transform_en`（659425 B）、`05_caption_style_focus_en`（675235 B）、`06_caption_zh_hans`（671228 B）、
  `07_caption_ja`（706575 B）、`08_caption_multiline_en`（687985 B，两行草稿）、`09_caption_font_picker_en`（638410 B，搜索无匹配）、
  `10_caption_palette_en`（679951 B，色板弹层）、`11_caption_context_menu_en`（698783 B，右键菜单）、
  `12_caption_slider_drag_en`（743415 B，滑杆拖动草稿）、`13_caption_section_folded_en`（687638 B，CAPTION 折叠）。
- 红→绿记录：
  - `e2e-captions-ui.sh` 首次运行 PASS 但复核 `## shots` 发现 `11_caption_context_menu_en.png` 与 `03_caption_panels_en.png` sha256 完全相同（菜单状态断言通过但没画出来）→ 定位到 `context_menu::overlay` 的零尺寸非定位 wrapper → 加 `.absolute().top_0().left_0().size_full()` 后重跑，shot 11 与 03 sha256 不同，菜单可见。
  - 单测红→绿（编写期）：全文 `cargo test -p editroom-app` 先失败 2 项（palette 改动后旧颜色断言 `#FFFFFF`；`caption_row_menu` 分隔线数应为 2）→ 修测试期望后 277 passed；另修 7 个编译错误（slider_draft f64、`ws.caption_text_lines()` 调用、Font 搜索框无 `.id` 导致无 `on_click`、两个 overlay 返回 `Stateful<Div>`、测试 `size` 缺 `px`）。
  - Review P1 真实派发测试红→绿：临时把 `block_popup_mouse_down` 改成 no-op 时 `context_menu_row_click_does_not_reach_the_lanes_under_it` 失败（`caption_selection` 被 lanes 清成 `[]`）；恢复 guard 后通过（见 §0）。
  - 合并 main 后最终 E2E 在干净树（HEAD `7f4f398`，outside dirty 0）上重跑 PASS（13 shots、run 1 203 步、三次 stdout 0）。

## 4. 验收门禁

最终日志在 `docs/evidence/p2/captions-ui9/gates/`（`summary.txt` 是干净树上的全量 `scripts/gates.sh` 运行；P2-8 的旧 dirty 树摘要已被覆盖）：

```
gates @ 2026-12-21 15:05:49 +0800 · HEAD 7f4f398 · uncommitted files: 0 · rustc 1.100.0 (0ef1bc386 2026-11-09) · cargo 1.100.0
CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/captions-ui9-cf1ebf32
build            exit=0   25s  cargo build --workspace -j 3
test             exit=0  124s  cargo test --workspace -j 3
clippy           exit=0    6s  cargo clippy --workspace --all-targets -j 3 -- -D warnings
fmt              exit=0    1s  cargo fmt --all -- --check
build-evidence   exit=0   15s  cargo build -p editroom-app --features evidence -j 3
clippy-evidence  exit=0    3s  cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings
api-snapshot     exit=0    0s  scripts/api-snapshot.sh --check
dup-ledger       exit=0    1s  python3 scripts/dup-ledger.py --check
dup-selftest     exit=0    0s  python3 scripts/dup-ledger.py --selftest
smoke            exit=0    5s  scripts/smoke.sh
summary: build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0
GATES GREEN
```

| 命令 | 退出码 | 日志 |
| --- | --- | --- |
| `cargo build --workspace -j 3` | 0 | `gates/build.log` |
| `cargo test --workspace -j 3` | 0 | `gates/test.log`（76 个 test binary 全部 `ok`，1423 passed / 0 failed / 6 ignored；含新增 GPUI 派发测试） |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy.log` |
| `cargo fmt --all -- --check` | 0 | `gates/fmt.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `gates/build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `gates/clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0 | `gates/api-snapshot.log`（合并后重新生成 `docs/api/PUBLIC-API.md`） |
| `scripts/dup-ledger.py --check` | 0 | `gates/dup-ledger.log`（`no unlisted duplicates, 1 ledger row(s) valid (1 pair(s) above 0.8)`） |
| `scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log`（自测负向夹具输出后 `selftest ok`） |
| `CARGO_JOBS=3 scripts/smoke.sh` | 0 | `gates/smoke.log`（`SMOKE OK: window rendered a non-blank frame`，2940×1846，202094 colours） |
| `CARGO_JOBS=3 E2E_OUT_DIR=docs/evidence/p2/captions-ui9 bash scripts/e2e-captions-ui.sh` | 0 | `e2e.log`（13 shots，PASS） |

说明：`smoke.sh` 需要 `.media/demo`；门禁期间用临时 `.media -> 主仓库 .media` 符号链接（git-ignored），跑完已删除，不入库。
门禁前 `scripts/api-snapshot.sh` 重新生成并入库了公开 API 快照（`TextInput`/新 core/Editor API/`CaptionColorTarget::key` 等 + 移除 `caption_font_apply_core`；合并 main 后为双方并集）。
`gates.sh` 在开始时统计树状态：最终运行 `HEAD 7f4f398`、`uncommitted files: 0`（仅未入库的 `.media` 符号链接被脚本排除）；门禁日志随后入库。

红→绿记录（门禁/测试失败→修复→重跑）：
- 首次全量门禁 `build/test/fmt` 绿，`clippy --workspace --all-targets -D warnings` 红 5 项：`content.rs` 4 处 `f64::from(ratio)` / `f64::from(RULER_HEIGHT)` 冗余转换（`ratio` 与常量本来就是 f64）；`text_input.rs::move_horizontal` 嵌套 `if`（`collapsible_if`）。改为直接传值 + let-chain 后复跑 clippy 仍红 1 项：测试闭包 `let mut modifiers = gpui::Modifiers::default(); modifiers.shift=…`（`field_reassign_with_default`）→ 改为结构体字面量 `Modifiers { shift, platform, ..Default::default() }`；再跑 clippy exit 0。
- 合并 main `96bd8bd` 后 `cargo test --workspace -j 3` 首轮 exit 0；合并 main `452efa2` 后 `cargo check --workspace --all-targets` exit 0，随后干净树 `scripts/gates.sh` 10/10 exit 0（上表，HEAD `7f4f398`）。
- Review 修复期：`cargo clippy -D warnings` 先因测试用 `thread_local!` 上的 `///` 注释报 `unused_doc_comments` → 改普通 `//` 注释后 clippy exit 0。P1 事件顺序红→绿见 §0。
- `cargo test -p editroom-app` 首次红 2 项（均为新测试期望）：palette 测试把 text_color 改为 `#FFD640` 后，后面旧的 `caption_color == "#FFFFFF"` 断言未更新；块菜单分隔线断言应为 2（块项后 + 轨道项前）→ 修后期望后 277 passed。Review 后新增测试调整：`caption_field_click_outside_blurs_and_commits` 把手工写入的弹层 bounds 移到打开之后（打开时清旧 bounds 是有意行为）；互斥测试清掉 dialog 后再开色板。
- 编译期错误（首轮）7 项已修：`slider_draft` 是 `(String, f64)` 不是 f32、测试误调 `ws.ui.caption_text_lines()`（应为 `ws.caption_text_lines()`）、字体搜索框缺 `.id` 无法挂 `on_click`、两个 popover 返回 `Stateful<Div>` 而声明 `Div`、测试 `gpui::size(150.0, 28.0)` 缺 `px()`。
- `scripts/e2e-captions-ui.sh` 首次 PASS 后复核截图 sha256 发现 `11_caption_context_menu_en.png == 03_caption_panels_en.png` → 定位共享 `context_menu::overlay` 的零尺寸非定位 wrapper（菜单状态对但没绘制）→ 加 `.absolute().top_0().left_0().size_full()` → 重跑 E2E PASS 且 11 的 sha256 与 03 不同。

## 5. 风险 / 未验证项

- **字幕文本框无鼠标定位/选区（P2-3，明确未做）**：字幕文本框只支持键盘光标移动（←/→/Home/End/↑/↓）与 ⇧ 选区，不支持鼠标点击定位光标或拖拽选区（Home/End 是逻辑行首/尾，不是屏幕折行视觉行）；如后续需要，可复用 `TextInput` 扩展鼠标命中转换。
- **真窗口鼠标**：字体选择器/色板/右键菜单/多行文本框/滑杆的真实指针点击/拖动未在真窗口（物理屏幕）验证；本轮新增的真实 GPUI TestWindow 派发单测覆盖了弹层卡片的按下冒泡顺序与点穿防护（见 §0 Review 修复），但离屏 `--script` 仍不走真实指针；真窗口鼠标属 issue 38/32，且本机 ToDesk 会吞合成鼠标。
- **系统剪贴板**：真实窗口里 ⌘C/⌘X/⌘V 走 GPUI `App::write_to_clipboard`/`read_from_clipboard`；`--script`/单测无 `App` 时用 `UiState::text_clipboard` 兜底，因此系统剪贴板往返未在真窗口实测（代码路径与脚本共用核心的插入/删除逻辑；只有读/写 clipboard 的调用分支未真窗口验证）。
- **软换行宽度估算**：字幕文本框的折行用保守字符宽度估算（ASCII 7.4 / 空白 3.4 / 非 ASCII 12.0，pt），不是真实字形测量；字距较宽的字体可能比实际更早折行，字段 `overflow_hidden` 保证不溢出。原版 SwiftUI 自动换行按真实排版；若后续需要精确折行可改用 `text_system().shape_text` 宽度。
- **4 行上限**：按原版 `lineLimit(1...4)` 实现为“最多显示 4 行，更多行随光标滚动窗口”；内容本身不截断（粘贴超过 4 行仍保留全部文字），与 SwiftUI 一致。
- **FontPicker 细节**：打开时未像原版 `ScrollViewReader` 那样自动滚到当前选中项（列表从顶部开始，当前项有 ✓）；未做 hover 高亮（原版有 hover 背景）。
- **色板来源**：原版使用 macOS `ColorPicker`/`NSColorPanel`，仓库中并无固定色板表；本轮取字幕模型默认值（白 `#FFFFFF`、黑 `#000000`、默认高亮 `#FFD640` = 1.0/0.84/0.25）加一组常用色，共 12 色；自定义仍走 hex。色板无透明通道（原版 `supportsOpacity: false` 同样不提供透明度）。
- **折叠态不持久化**：同其它检查器段，CAPTION 折叠存 `UiState`（每 tab），切 tab 回默认展开（原版存 UserDefaults）。
- **右键菜单**：多选时在已选块上右键保留多选（原版行为），Edit Caption 会把选择收成该一块再聚焦文本框（与 Wave 7 双击一致；原版在保留多选时请求可能不被消费，这里做了更可用的收敛）；块无 `clip_id` 时省略 Remove Captions from Clip。
- **Remove Captions from Clip 在真实编辑器上的 undo 恢复 blocks**：依赖 `refresh_captions` 在 undo 后依据 `TranscriptStore` 缓存/重算重新布局；E2E 用假 whisper（cacheDir 隔离）走过一遍真实恢复，但未用真实 whisper 模型复验。
- **i18n 译文**由模型按 `docs/I18N.md` 术语表产出，未经母语者校对（同全项目声明）。
- **块标签截断**：Wave 7 已实现；本轮仅加纯函数测试，未改变截图上的块文字表现。
- **首次 post-merge E2E 的一次不可复现失败**：合并 main `96bd8bd` 后第一次 E2E 在 run 1 的 `key cmd-z` 后曾报 `captions.blocks.0.text` 为 `quick brown f`（而非 `quick brown`）；随后加调试打印重跑、移除调试后的普通重跑以及 5 次连续循环全部 PASS，第二次合并 main `452efa2` 后最终 E2E 在 `7f4f398` 上也 PASS（`e2e.log` 为最终记录）。未能复现或定位根因（怀疑当时高负载/首次重建下的编辑时间窗，未证实）；保留为残存风险，未改行为。
